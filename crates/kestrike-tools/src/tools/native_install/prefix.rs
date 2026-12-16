//! `prefix PREFIX` prints the path a controlled native build installs under: PREFIX with each
//! link, `.`, `..` and repeated slash resolved.
//!
//! - PREFIX is absolute, and each byte of PREFIX and of the resolved path stands in [`LISTED`]:
//!   the build hands the path to `sed` and Make, which read `#`, `&`, `\` and `$` as syntax.
//! - An existing PREFIX must resolve to an empty directory that the real user can search and
//!   write.
//! - An absent PREFIX must end in a name other than `.` and `..`, and its parent must resolve to
//!   a directory that the real user can search and write.
//!
//! A lookup that fails with another error than `ENOENT` is a refusal that carries the error.
//!
//! The kernel looks PREFIX up as spelled before `canonicalize` runs. A regular file in a
//! nonfinal component causes `ENOTDIR`, also where a C library's `realpath` simplifies
//! `file/..` lexically.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use crate::tools::fis_controller::writable_and_searchable;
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
    resolved_by(prefix, |path| fs::canonicalize(path))
}

/// `stat` walks every component of the spelled path in the kernel, so `file/../empty` fails the
/// lookup with `ENOTDIR` before `canonicalize` runs. Where `canonicalize` simplifies
/// `file/../empty` lexically, it looks up the sibling `empty` alone.
fn resolved_by(
    prefix: &OsStr,
    canonicalize: impl FnOnce(&Path) -> io::Result<PathBuf>,
) -> Result<PathBuf, String> {
    let spelled = prefix.as_bytes();
    let named = shown(spelled);
    if !spelled.starts_with(b"/") {
        return Err(format!("{named} is relative; name an absolute path"));
    }
    listed(spelled, &named)?;
    let path = Path::new(prefix);
    let real = match fs::metadata(path).and_then(|_| canonicalize(path)) {
        Ok(real) => real,
        // The lookup fails with `ENOENT` for a missing entry and for a link whose target is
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
