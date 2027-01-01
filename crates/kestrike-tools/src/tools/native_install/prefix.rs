//! `prefix PREFIX` checks the directory a controlled native build installs into against the
//! rules below and prints two lines.
//! The first line prints PREFIX with links, `.`, `..` and repeated slashes resolved.
//! The second line prints `directory DEVICE INODE` for an existing PREFIX and `parent DEVICE INODE`
//! for a PREFIX that names no entry.
//! DEVICE and INODE are the decimal numbers that `stat -c '%d %i'` prints for that directory.
//!
//! - PREFIX is absolute, and each byte of PREFIX and of the resolved path stands in [`LISTED`]:
//!   the build hands the path to `sed` and Make, which read `#`, `&`, `\` and `$` as syntax.
//! - PREFIX as spelled and the resolved path, or the parent of each where PREFIX is absent, must
//!   resolve to the same device and inode, and their mount IDs must match when `statx` reports them.
//! - `prefix` rejects PREFIX if any step of path or link resolution reaches a root in
//!   [`PER_PROCESS`], one of its descendants or an entry on a procfs.
//! - An existing PREFIX must resolve to an empty directory that the real user owns and can search
//!   and write, with the group and other write bits clear.
//! - An absent PREFIX must end in a name other than `.` and `..`, and its parent must resolve to
//!   a directory that the real user owns and can search and write, with the group and other write
//!   bits clear.
//!
//! A lookup that fails with another error than `ENOENT` is a refusal that carries the error.
//! `prefix` checks each path using the filesystem state at the time of its lookup, and checks
//! PREFIX alone: the configure options and the environment of the build belong to its caller.
//!
//! The kernel looks PREFIX up as spelled before `canonicalize` runs. A regular file in a
//! nonfinal component causes `ENOTDIR`, also where a C library's `realpath` simplifies
//! `file/..` lexically.
//!
//! `identity PATH` prints `DEVICE INODE` for the entry PATH resolves to through its links, in the
//! decimal form of the second line of `prefix`.

use std::collections::VecDeque;
use std::ffi::{CString, OsStr};
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use crate::fis_controller::bound::{Unbound, bound};
use crate::ownership::{SHARED, real_uid};
use crate::tools::fis_controller::writable_and_searchable;
use crate::tools::json_field::document::Stop;
use crate::tools::pre_push_checks::{held_on_procfs, statx};
use crate::verify_receipts::open_at;

pub const LISTED: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789/._+-";

/// The kernel resolves a name under these roots for the process that asks.
/// On Linux `/dev/stdin`, `/dev/stdout` and `/dev/stderr` are links into `/proc/self`.
pub const PER_PROCESS: [&str; 2] = ["/proc", "/dev/fd"];

/// The kernel follows at most 40 links in one lookup.
const LINKS: usize = 40;

#[derive(Debug, PartialEq, Eq)]
pub struct Admitted {
    /// PREFIX with links, `.`, `..` and repeated slashes resolved.
    pub path: PathBuf,
    /// `directory` where `identity` is that of PREFIX's directory.
    /// `parent` where PREFIX names no entry and `identity` is that of its parent.
    pub of: &'static str,
    pub identity: Identity,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Identity {
    /// The device number in the form `stat -c %d` prints.
    pub device: u64,
    pub inode: u64,
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seen {
    pub identity: Identity,
    /// `None` when the answer's mask lacks `STATX_MNT_ID`.
    pub mount: Option<u64>,
    /// The owner's user ID and the mode, or `None` when the answer's mask lacks either.
    pub holder: Option<(u32, u16)>,
}

/// # Errors
///
/// `read` fails when the answer's mask lacks `STATX_INO`.
fn read(found: &libc::statx) -> io::Result<Seen> {
    if found.stx_mask & libc::STATX_INO == 0 {
        return Err(io::Error::other("the kernel's statx answered no inode"));
    }
    let named = |bits: u32| found.stx_mask & bits == bits;
    Ok(Seen {
        identity: Identity {
            device: libc::makedev(found.stx_dev_major, found.stx_dev_minor),
            inode: found.stx_ino,
        },
        mount: named(libc::STATX_MNT_ID).then_some(found.stx_mnt_id),
        holder: named(libc::STATX_UID | libc::STATX_MODE)
            .then_some((found.stx_uid, found.stx_mode)),
    })
}

/// `view` follows links in `path`.
fn view(path: &Path) -> io::Result<Seen> {
    let name = CString::new(path.as_os_str().as_bytes())?;
    let mask = libc::STATX_INO | libc::STATX_MNT_ID | libc::STATX_UID | libc::STATX_MODE;
    read(&statx(libc::AT_FDCWD, Some(&name), 0, mask)?)
}

/// What [`view`] sees of `path`, behind the identity that two looks of one directory share: the
/// device, the inode and the mount ID.
fn looked(path: &Path) -> io::Result<((Identity, Option<u64>), Seen)> {
    view(path).map(|seen| ((seen.identity, seen.mount), seen))
}

/// The refusal of a PREFIX `named` whose spelling names another directory than `real`.
fn another(named: &str, real: &Path) -> String {
    format!(
        "{named} names another directory than {}, the path its links resolve to by their text; \
         name PREFIX through that path",
        real.display()
    )
}

/// `canonicalize` resolves link text, but the kernel follows `/proc/<pid>/root` into the named
/// process's filesystem view, so `spelled` can name another directory than `real`, or the same
/// one through another mount.
fn same(spelled: &Path, real: &Path, named: &str) -> Result<Seen, String> {
    let seen =
        |path: &Path| looked(path).map_err(|error| format!("{named} cannot be looked up: {error}"));
    let ((by_spelling, _), (by_text, seen)) = (seen(spelled)?, seen(real)?);
    if by_spelling == by_text {
        return Ok(seen);
    }
    Err(another(named, real))
}

/// On failure, `private` returns a reason the caller can append to the directory path.
fn private(seen: &Seen, user: u32) -> Result<(), String> {
    let Some((owner, mode)) = seen.holder else {
        return Err("cannot be looked up: the kernel's statx answered no owner and mode".into());
    };
    if owner != user {
        return Err(format!(
            "belongs to user {owner}, and user {user} runs the build"
        ));
    }
    if u32::from(mode) & SHARED != 0 {
        return Err(format!(
            "has mode {:04o}, which lets its group or others write it",
            mode & 0o7777
        ));
    }
    Ok(())
}

/// `O_PATH` with `O_NOFOLLOW` opens `entry` itself, a link at its last name included, and needs
/// search access to the directories above it alone. The open is [`open_at`]'s direct `openat`
/// call, so `O_PATH` reaches the kernel under every C library: the standard library's open clears
/// the bits of `O_ACCMODE` from its custom flags, and musl's `O_ACCMODE` holds the bit of
/// `O_PATH`. `on_procfs` repeats an open that a signal interrupts.
fn on_procfs(entry: &Path) -> io::Result<bool> {
    let name = CString::new(entry.as_os_str().as_bytes())?;
    let opened = loop {
        match open_at(None, &name, libc::O_PATH) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            opened => break opened,
        }
    };
    match opened {
        Ok(opened) => held_on_procfs(&opened),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn names(path: &[u8]) -> impl DoubleEndedIterator<Item = &[u8]> {
    path.split(|byte| *byte == b'/')
        .filter(|name| !matches!(*name, b"" | b"."))
}

/// `shared` walks the absolute path `spelled` name by name and replaces each link with its text.
/// It refuses a walk that reaches an entry of [`PER_PROCESS`] or one of its descendants, by the
/// entry's name, and a walk that reaches an entry on a procfs under any name, by the file system
/// type [`on_procfs`] reads from each entry it opens.
/// The caller has resolved `spelled`, or its parent when the last name is absent.
fn shared(spelled: &[u8], named: &str) -> Result<(), String> {
    let mut rest: VecDeque<Vec<u8>> = names(spelled).map(<[u8]>::to_vec).collect();
    let mut at = PathBuf::from("/");
    let mut links = 0;
    while let Some(name) = rest.pop_front() {
        if name == b".." {
            at.pop();
            continue;
        }
        at.push(OsStr::from_bytes(&name));
        let by_name = PER_PROCESS.iter().any(|root| at.starts_with(root));
        let by_type = !by_name
            && on_procfs(&at).map_err(|error| format!("{named} cannot be looked up: {error}"))?;
        if by_name || by_type {
            return Err(format!(
                "{named} passes through {}, a name the kernel resolves for each process on its \
                 own; name PREFIX by a path every process of the build resolves alike",
                shown(at.as_os_str().as_bytes())
            ));
        }
        let target = match fs::read_link(&at) {
            Ok(target) => target,
            // `read_link` fails with `EINVAL` for an entry that is no link.
            Err(error) if error.kind() == io::ErrorKind::InvalidInput => continue,
            Err(error) if error.kind() == io::ErrorKind::NotFound && rest.is_empty() => continue,
            Err(error) => return Err(format!("{named} cannot be looked up: {error}")),
        };
        links += 1;
        if links > LINKS {
            return Err(format!("{named} passes through more than {LINKS} links"));
        }
        let text = target.as_os_str().as_bytes();
        if text.starts_with(b"/") {
            at = PathBuf::from("/");
        } else {
            at.pop();
        }
        for name in names(text).rev() {
            rest.push_front(name.to_vec());
        }
    }
    Ok(())
}

/// `absent` judges a PREFIX whose lookup failed with `ENOENT`. `spelled` starts with `/`, so the
/// parent is the text ahead of its last slash, or `/` where that slash is the first byte.
fn absent(spelled: &[u8], named: &str) -> Result<Admitted, String> {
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
    let seen = same(parent, &real, named)?;
    shared(spelled, named)?;
    if !writable_and_searchable(real.as_os_str()) {
        return Err(format!(
            "{named} names no entry, and its parent {} is no directory this user can search and \
             write",
            real.display()
        ));
    }
    private(&seen, real_uid()).map_err(|reason| {
        format!(
            "{named} names no entry, and its parent {} {reason}; the controlled build makes \
             PREFIX in a directory its own user owns and alone writes",
            real.display()
        )
    })?;
    Ok(Admitted {
        path: resolved,
        of: "parent",
        identity: seen.identity,
    })
}

/// # Errors
///
/// `resolved` reports the first failed PREFIX check.
pub fn resolved(prefix: &OsStr) -> Result<Admitted, String> {
    resolved_by(prefix, |path| fs::canonicalize(path))
}

/// `resolved_by` judges PREFIX with `canonicalize` as the resolution of
/// [`bound`](crate::fis_controller::bound::bound), whose lookup walks every component of the
/// spelled path in the kernel, so `file/../empty` fails the lookup with `ENOTDIR` before
/// `canonicalize` runs. Where `canonicalize` simplifies `file/../empty` lexically, it looks up
/// the sibling `empty` alone. `bound` holds the resolved path to the directory that lookup
/// found, for the reason [`same`] states.
fn resolved_by(
    prefix: &OsStr,
    canonicalize: impl FnOnce(&Path) -> io::Result<PathBuf>,
) -> Result<Admitted, String> {
    let spelled = prefix.as_bytes();
    let named = shown(spelled);
    if !spelled.starts_with(b"/") {
        return Err(format!("{named} is relative; name an absolute path"));
    }
    listed(spelled, &named)?;
    let path = Path::new(prefix);
    let (real, seen) = match bound(path, looked, canonicalize) {
        Ok((real, seen)) => (real, Ok(seen)),
        Err(Unbound::Unseen(real, error)) => {
            (real, Err(format!("{named} cannot be looked up: {error}")))
        }
        Err(Unbound::Another(real)) => {
            let refusal = another(&named, &real);
            (real, Err(refusal))
        }
        // The lookup fails with `ENOENT` for a missing entry and for a link whose target is
        // missing; `symlink_metadata` finds the link.
        Err(Unbound::Unresolved(error)) if error.kind() == io::ErrorKind::NotFound => {
            return match fs::symlink_metadata(path) {
                Err(lookup) if lookup.kind() == io::ErrorKind::NotFound => absent(spelled, &named),
                Err(lookup) => Err(format!("{named} cannot be looked up: {lookup}")),
                Ok(_) => Err(format!(
                    "{named} names an entry that resolves to none: {error}"
                )),
            };
        }
        Err(Unbound::Unresolved(error)) => {
            return Err(format!("{named} cannot be resolved: {error}"));
        }
    };
    let bytes = real.as_os_str().as_bytes();
    let real_named = shown(bytes);
    listed(bytes, &format!("{named} resolves to {real_named}, which"))?;
    let seen = seen?;
    shared(spelled, &named)?;
    empty(&real_named, fs::read_dir(&real))?;
    if !writable_and_searchable(real.as_os_str()) {
        return Err(format!(
            "{real_named} is no directory this user can search and write; the controlled build \
             installs into it"
        ));
    }
    private(&seen, real_uid()).map_err(|reason| {
        format!(
            "{real_named} {reason}; the controlled build installs into a directory its own user \
             owns and alone writes"
        )
    })?;
    Ok(Admitted {
        path: real,
        of: "directory",
        identity: seen.identity,
    })
}

pub fn judged(prefix: &OsStr) -> Result<String, Stop> {
    match resolved(prefix) {
        Ok(Admitted { path, of, identity }) => Ok(format!(
            "{}\n{of} {} {}\n",
            path.display(),
            identity.device,
            identity.inode
        )),
        Err(reason) => Err(Stop::refused(reason)),
    }
}

pub fn identity(path: &OsStr) -> Result<String, Stop> {
    match view(Path::new(path)) {
        Ok(Seen {
            identity: Identity { device, inode },
            ..
        }) => Ok(format!("{device} {inode}\n")),
        Err(error) => Err(Stop::refused(format!(
            "{} cannot be looked up: {error}",
            shown(path.as_bytes())
        ))),
    }
}

#[cfg(test)]
#[path = "prefix_tests.rs"]
mod tests;
