//! `read` rejects a FIFO with `FileError::NotRegular`, leaving a waiting writer blocked.
//! `read` accepts
//! only a regular file of at most its limit that belongs to root or to the process's user and whose group and other
//! write bits are clear. A key file ([`Access::Private`]) must belong to the process's user and give no permission
//! to its group or to others. The checks read the opened file, the inode whose bytes `read` returns; the
//! directories above it are the deployment's to protect.

use std::ffi::OsString;
use std::fmt;
use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};

use sha2::{Digest, Sha256};

#[derive(Debug)]
pub enum FileError {
    Relative,
    /// Opening the path, reading its metadata or reading its contents failed.
    Io(io::Error),
    NotRegular,
    /// The file belongs to a user other than root and the process's user.
    Owner,
    /// The file's group or others may write it.
    Writable,
    /// A key file belongs to another user or grants a permission to its group or to others.
    Shared,
    /// The file holds more bytes than this limit.
    TooLarge(u64),
}

impl fmt::Display for FileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Relative => f.write_str("the path is not absolute"),
            Self::Io(error) => write!(f, "{error}"),
            Self::NotRegular => f.write_str("not a regular file"),
            Self::Owner => f.write_str("it belongs to a user other than root and this process's user"),
            Self::Writable => f.write_str("its group or others may write it"),
            Self::Shared => f.write_str(
                "a key file must belong to this process's user and grant no group or other permission",
            ),
            Self::TooLarge(limit) => write!(f, "larger than {limit} bytes"),
        }
    }
}

/// Who may read an input file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// A file without secrets: root or the process's user owns it, and neither its group nor others may write it.
    Readable,
    /// A key file: the process's user owns it, and it grants no permission to its group or to others.
    Private,
}

/// The process's effective user, the owner of `/proc/self` as the store client's watermark log also reads it.
pub(crate) fn user() -> io::Result<u32> {
    Ok(std::fs::metadata("/proc/self")?.uid())
}

/// Whether `meta` names an entry of the process's effective user with no group or other permission bit set.
pub(crate) fn private(meta: &Metadata) -> io::Result<bool> {
    Ok(meta.uid() == user()? && meta.mode() & 0o077 == 0)
}

/// Whether a file of `owner` is one a process of `user` trusts for input: root's or its own.
fn trusted(owner: u32, user: u32) -> bool {
    owner == 0 || owner == user
}

/// A file's or a directory's device and inode numbers.
pub(crate) type Place = (u64, u64);

/// `passed` applies this limit to the entire path resolution, including nested symbolic links.
const LINKS_MAX: usize = 40;

enum Step {
    Root,
    Up,
    Name(OsString),
}

/// `steps` returns the components in reverse, so `Vec::pop` yields them in path order.
fn steps(path: &Path) -> Vec<Step> {
    let step = |component| match component {
        Component::RootDir => Some(Step::Root),
        Component::ParentDir => Some(Step::Up),
        Component::Normal(name) => Some(Step::Name(name.to_owned())),
        Component::CurDir | Component::Prefix(_) => None,
    };
    path.components().rev().filter_map(step).collect()
}

/// `passed` identifies, by device and inode number, each directory in which the resolution of the absolute `path`
/// looks a name up, including the directories that a symbolic link's target passes.
///
/// # Errors
///
/// `passed` returns `ELOOP` when resolution encounters a symbolic link after following [`LINKS_MAX`] links.
pub(crate) fn passed(path: &Path) -> Result<Vec<Place>, FileError> {
    route(path).map(|(passed, _)| passed)
}

pub(crate) fn walked(path: &Path) -> Result<Vec<Place>, FileError> {
    let (mut passed, end) = route(path)?;
    passed.push(end);
    Ok(passed)
}

pub(crate) fn regular(path: &Path) -> io::Result<File> {
    let pin = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH)
        .open(path)?;
    if !pin.metadata()?.is_file() {
        return Err(io::Error::other("not a regular file"));
    }
    reopened(&pin)
}

/// `route` returns [`passed`]'s directory identities and the resolved entry's `(device, inode)` pair.
fn route(path: &Path) -> Result<(Vec<Place>, Place), FileError> {
    let mut rest = steps(path);
    let mut at = PathBuf::from("/");
    let mut passed = Vec::new();
    let mut links = 0;
    while let Some(step) = rest.pop() {
        let name = match step {
            Step::Root => {
                at = PathBuf::from("/");
                continue;
            }
            Step::Up => {
                std::fs::metadata(at.join(".")).map_err(FileError::Io)?;
                at.pop();
                continue;
            }
            Step::Name(name) => name,
        };
        let held = std::fs::metadata(&at).map_err(FileError::Io)?;
        passed.push((held.dev(), held.ino()));
        let entry = at.join(name);
        let meta = std::fs::symlink_metadata(&entry).map_err(FileError::Io)?;
        if !meta.is_symlink() {
            at = entry;
            continue;
        }
        links += 1;
        if links > LINKS_MAX {
            return Err(FileError::Io(io::Error::from_raw_os_error(libc::ELOOP)));
        }
        let target = std::fs::read_link(&entry).map_err(FileError::Io)?;
        rest.extend(steps(&target));
    }
    let end = std::fs::metadata(&at).map_err(FileError::Io)?;
    Ok((passed, (end.dev(), end.ino())))
}

/// `pin` must be an `O_PATH` descriptor of the calling thread. `/proc/thread-self/fd` names that thread's
/// descriptor table; `/proc/self/fd` names the thread group leader's.
fn reopened(pin: &File) -> io::Result<File> {
    let reopen = |error: io::Error| {
        let named = format!("the reopen of the checked file through /proc/thread-self/fd: {error}");
        io::Error::new(error.kind(), named)
    };
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(format!("/proc/thread-self/fd/{}", pin.as_raw_fd()))
        .map_err(reopen)?;
    let opened = file.metadata().map_err(reopen)?;
    let pinned = pin.metadata().map_err(reopen)?;
    if (opened.dev(), opened.ino()) != (pinned.dev(), pinned.ino()) {
        return Err(io::Error::other(
            "the reopen through /proc/thread-self/fd reached another file than the checked one",
        ));
    }
    Ok(file)
}

/// The bytes of the regular file at the absolute `path`, at most `limit` of them, under the rule `access` names.
///
/// # Errors
///
/// `read` checks the path, opens it, checks the file's type, its owner, its group and other write bits and, for a
/// key file, that it is private, then reads, and returns the first failure: [`FileError::Relative`],
/// [`FileError::NotRegular`], [`FileError::Owner`], [`FileError::Writable`], [`FileError::Shared`],
/// [`FileError::TooLarge`], or [`FileError::Io`] for a failed open, metadata read or read.
pub fn read(path: &Path, limit: u64, access: Access) -> Result<Vec<u8>, FileError> {
    bytes(&pinned(path, access)?, limit)
}

/// `read_passed` returns [`read`]'s bytes and [`passed`]'s directory identities, read while the checked file is
/// held open.
///
/// # Errors
///
/// `read_passed` returns [`FileError::Io`] when the walk ends at another file than the checked one.
pub(crate) fn read_passed(
    path: &Path,
    limit: u64,
    access: Access,
) -> Result<(Vec<u8>, Vec<Place>), FileError> {
    let pin = pinned(path, access)?;
    let (passed, end) = route(path)?;
    let meta = pin.metadata().map_err(FileError::Io)?;
    if end != (meta.dev(), meta.ino()) {
        return Err(FileError::Io(io::Error::other(
            "the path came to name another file while it was read",
        )));
    }
    Ok((bytes(&pin, limit)?, passed))
}

/// `pinned` returns a descriptor for the file that passed [`read`]'s checks.
fn pinned(path: &Path, access: Access) -> Result<File, FileError> {
    if !path.is_absolute() {
        return Err(FileError::Relative);
    }
    let pin = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH)
        .open(path)
        .map_err(FileError::Io)?;
    let meta = pin.metadata().map_err(FileError::Io)?;
    if !meta.is_file() {
        return Err(FileError::NotRegular);
    }
    if !trusted(meta.uid(), user().map_err(FileError::Io)?) {
        return Err(FileError::Owner);
    }
    if meta.mode() & 0o022 != 0 {
        return Err(FileError::Writable);
    }
    if access == Access::Private && !private(&meta).map_err(FileError::Io)? {
        return Err(FileError::Shared);
    }
    Ok(pin)
}

fn bytes(pin: &File, limit: u64) -> Result<Vec<u8>, FileError> {
    held(pin, limit).map(|(_, bytes)| bytes)
}

fn held(pin: &File, limit: u64) -> Result<(File, Vec<u8>), FileError> {
    let file = reopened(pin).map_err(FileError::Io)?;
    let mut bytes = Vec::new();
    (&file)
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(FileError::Io)?;
    if bytes.len() as u64 > limit {
        return Err(FileError::TooLarge(limit));
    }
    Ok((file, bytes))
}

pub(crate) fn read_held(
    path: &Path,
    limit: u64,
    access: Access,
) -> Result<(File, Vec<u8>), FileError> {
    held(&pinned(path, access)?, limit)
}

/// The `format` field of the JSON object `bytes` holds, read with every other field ignored, so a file of another
/// format reports its format before its shape is checked.
///
/// # Errors
///
/// The parser's error for text that is not a JSON object with an unsigned 32-bit `format`.
pub fn format(bytes: &[u8]) -> Result<u32, serde_json::Error> {
    #[derive(serde::Deserialize)]
    struct Format {
        format: u32,
    }
    serde_json::from_slice::<Format>(bytes).map(|probe| probe.format)
}

/// The 32 bytes that `text`, 64 lowercase hexadecimal digits, spells, `None` for any other text.
pub fn key(text: &str) -> Option<[u8; 32]> {
    let digits = text.as_bytes();
    if digits.len() != 64 {
        return None;
    }
    let nibble = |digit: u8| match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        _ => None,
    };
    let mut key = [0; 32];
    for (byte, [high, low]) in key.iter_mut().zip(digits.as_chunks::<2>().0) {
        *byte = (nibble(*high)? << 4) | nibble(*low)?;
    }
    Some(key)
}

pub fn sha256(bytes: &[u8]) -> String {
    let digest: [u8; 32] = Sha256::digest(bytes).into();
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
#[path = "file_tests.rs"]
mod tests;
