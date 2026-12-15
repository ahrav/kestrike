//! `prefix PREFIX` checks the directory a controlled native build installs into against the
//! rules below and prints its path: PREFIX with each link, `.`, `..` and repeated slash resolved.
//!
//! - PREFIX is absolute, and each byte of PREFIX and of the resolved path stands in [`LISTED`]:
//!   the build hands the path to `sed` and Make, which read `#`, `&`, `\` and `$` as syntax.
//! - PREFIX as spelled and the resolved path, or the parent of each where PREFIX is absent, must
//!   resolve to the same device and inode, and their mount IDs must match when `statx` reports them.
//! - An existing PREFIX must resolve to an empty directory that the real user can search and
//!   write.
//! - An absent PREFIX must end in a name other than `.` and `..`, and its parent must resolve to
//!   a directory that the real user can search and write.
//!
//! A lookup that fails with another error than `ENOENT` is a refusal that carries the error.
//! `prefix` checks each path using the filesystem state at the time of its lookup, and checks
//! PREFIX alone: the configure options and the environment of the build belong to its caller.

use std::ffi::{CString, OsStr};
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use crate::fis_controller::writable_and_searchable;
use crate::tools::json_field::document::Stop;

pub const LISTED: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789/._+-";

/// `shown` escapes `path` so that a refusal stays one line of ASCII.
fn shown(path: &[u8]) -> String {
    path.escape_ascii().to_string()
}

fn listed(path: &[u8], what: &str) -> Result<(), String> {
    match path.iter().find(|byte| !LISTED.as_bytes().contains(byte)) {
        None => Ok(()),
        Some(byte) => Err(format!(
            "{what} holds the byte `{}`; the controlled build takes a PREFIX whose bytes, as \
             spelled and as resolved, stand in `{LISTED}`",
            byte.escape_ascii()
        )),
    }
}

/// `empty` takes the listing of the directory `named` as a value, so a caller can pass the
/// failure of the open or of a read.
fn empty<T>(
    named: &str,
    listing: io::Result<impl Iterator<Item = io::Result<T>>>,
) -> Result<(), String> {
    let unlisted = |error: io::Error| {
        format!(
            "{named} cannot be listed: {error}; the controlled build installs into a PREFIX it \
             lists as empty"
        )
    };
    let mut entries = match listing {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotADirectory => {
            return Err(format!(
                "{named} is no directory; the controlled build installs into an empty directory"
            ));
        }
        Err(error) => return Err(unlisted(error)),
    };
    match entries.next() {
        None => Ok(()),
        Some(Ok(_)) => Err(format!(
            "{named} is occupied; the controlled build installs into an empty PREFIX"
        )),
        Some(Err(error)) => Err(unlisted(error)),
    }
}

/// `view` returns the device, the inode and the mount of the entry the kernel reaches by `path`,
/// links followed. The mount is `None` on a kernel whose `statx` reports none.
fn view(path: &Path) -> io::Result<(u32, u32, u64, Option<u64>)> {
    let name = CString::new(path.as_os_str().as_bytes())?;
    let mut found = std::mem::MaybeUninit::<libc::statx>::zeroed();
    let mask = libc::STATX_INO | libc::STATX_MNT_ID;
    type Word = libc::c_long;
    // SAFETY: `name` is a NUL-terminated string that outlives the call, and `found` is writable
    // for one `statx`. The arguments are long words for `syscall`; the kernel's `statx` reads
    // five.
    let read = unsafe {
        libc::syscall(
            libc::SYS_statx,
            Word::from(libc::AT_FDCWD),
            name.as_ptr() as usize as Word,
            0 as Word,
            mask as Word,
            found.as_mut_ptr() as usize as Word,
        )
    };
    if read != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the zeroed bytes are a valid `statx`, and a call that returned 0 wrote the mask and
    // each field the mask names.
    let found = unsafe { found.assume_init() };
    let mount = (found.stx_mask & libc::STATX_MNT_ID != 0).then_some(found.stx_mnt_id);
    Ok((
        found.stx_dev_major,
        found.stx_dev_minor,
        found.stx_ino,
        mount,
    ))
}

/// `canonicalize` resolves link text, but the kernel follows `/proc/<pid>/root` into the named
/// process's filesystem view, so `spelled` can name another directory than `real`, or the same
/// one through another mount.
fn same(spelled: &Path, real: &Path, named: &str) -> Result<(), String> {
    let seen =
        |path: &Path| view(path).map_err(|error| format!("{named} cannot be looked up: {error}"));
    if seen(spelled)? == seen(real)? {
        return Ok(());
    }
    Err(format!(
        "{named} names another directory than {}, the path its links resolve to by their text; \
         name the directory by that path",
        real.display()
    ))
}

/// `absent` judges a PREFIX whose lookup failed with `ENOENT`. `spelled` starts with `/`, so the
/// parent is the text ahead of its last slash, or `/` where that slash is the first byte.
fn absent(spelled: &[u8], named: &str) -> Result<PathBuf, String> {
    let cut = spelled.iter().rposition(|byte| *byte == b'/').unwrap_or(0);
    let (parent, name) = (&spelled[..cut.max(1)], &spelled[cut + 1..]);
    if matches!(name, b"" | b"." | b"..") {
        return Err(format!(
            "{named} names no entry and ends in an empty component, `.` or `..`; name the last \
             component of an absent PREFIX by a plain name"
        ));
    }
    let parent = Path::new(OsStr::from_bytes(parent));
    let real = fs::canonicalize(parent).map_err(|error| {
        format!(
            "{named} names no entry, and its parent {} cannot be resolved: {error}",
            parent.display()
        )
    })?;
    let resolved = real.join(OsStr::from_bytes(name));
    let bytes = resolved.as_os_str().as_bytes();
    listed(
        bytes,
        &format!("{named} resolves to {}, which", shown(bytes)),
    )?;
    same(parent, &real, named)?;
    if !writable_and_searchable(real.as_os_str()) {
        return Err(format!(
            "{named} names no entry, and its parent {} is no directory this user can search and \
             write",
            real.display()
        ));
    }
    Ok(resolved)
}

/// # Errors
///
/// `resolved` reports the first failed PREFIX check.
pub fn resolved(prefix: &OsStr) -> Result<PathBuf, String> {
    let spelled = prefix.as_bytes();
    let named = shown(spelled);
    if !spelled.starts_with(b"/") {
        return Err(format!("{named} is relative; name an absolute path"));
    }
    listed(spelled, &named)?;
    let path = Path::new(prefix);
    let real = match fs::canonicalize(path) {
        Ok(real) => real,
        // `canonicalize` fails with `ENOENT` for a missing entry and for a link whose target is
        // missing; `symlink_metadata` finds the link.
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return match fs::symlink_metadata(path) {
                Err(lookup) if lookup.kind() == io::ErrorKind::NotFound => absent(spelled, &named),
                Err(lookup) => Err(format!("{named} cannot be looked up: {lookup}")),
                Ok(_) => Err(format!(
                    "{named} names an entry that resolves to none: {error}"
                )),
            };
        }
        Err(error) => return Err(format!("{named} cannot be resolved: {error}")),
    };
    let bytes = real.as_os_str().as_bytes();
    let real_named = shown(bytes);
    listed(bytes, &format!("{named} resolves to {real_named}, which"))?;
    same(path, &real, &named)?;
    empty(&real_named, fs::read_dir(&real))?;
    if !writable_and_searchable(real.as_os_str()) {
        return Err(format!(
            "{real_named} is no directory this user can search and write; the controlled build \
             installs into it"
        ));
    }
    Ok(real)
}

pub fn judged(prefix: &OsStr) -> Result<String, Stop> {
    match resolved(prefix) {
        Ok(path) => Ok(format!("{}\n", path.display())),
        Err(reason) => Err(Stop::refused(reason)),
    }
}

#[cfg(test)]
#[path = "prefix_tests.rs"]
mod tests;
