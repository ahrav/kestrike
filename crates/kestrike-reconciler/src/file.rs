//! `read` rejects a FIFO with `FileError::NotRegular`, leaving a waiting writer blocked.
//! `read` accepts
//! only a regular file of at most its limit that belongs to root or to the process's user and whose group and other
//! write bits are clear. A key file ([`Access::Private`]) must belong to the process's user and give no permission
//! to its group or to others. The checks read the opened file, the inode whose bytes `read` returns; the
//! directories above it are the deployment's to protect.
//!
//! ONE-WALK: one resolution of the path gives the file that is checked and read and the directories that
//! [`read_passed`] and [`passed`] return. The walk holds an `O_PATH` descriptor of the process's root and looks
//! each name up in the directory it holds, a link unfollowed. It reads a link's text from the held link, takes
//! `.` and `..` through the held directory, and follows at most [`LINKS_MAX`] links. The last descriptor is the
//! pin of the checks and of the read, so the file read is the one the walk ended at. Each [`Passed`] holds its
//! directory open, so the numbers it gives name that directory while it lives. A link of procfs that names an
//! object and no path, as an entry of `/proc/<pid>/fd` does, is followed by its text like any other link.

use std::ffi::{CStr, CString};
use std::fmt;
use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, Read};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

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

/// A directory in which a walk looked a name up.
#[derive(Debug)]
pub(crate) struct Passed {
    place: Place,
    /// Keeps the directory's inode, so no other directory takes `place` while this value lives.
    _held: File,
}

impl Passed {
    pub(crate) fn place(&self) -> Place {
        self.place
    }
}

/// The kernel follows at most this many symbolic links in one path resolution, links inside a link's target
/// among them, and answers `ELOOP` at the next.
const LINKS_MAX: usize = 40;

enum Step {
    /// `.` or `..`, which the kernel looks up in the directory it stands in.
    Dots(&'static CStr),
    Name(CString),
}

/// `steps` returns the components of `path` in reverse, so `Vec::pop` yields them in path order. A separator at
/// the path's end reads as a `.` behind it: the kernel requires a directory there. The caller starts an
/// absolute path at the root.
///
/// # Errors
///
/// `InvalidInput` for a name that holds a NUL byte.
fn steps(path: &[u8]) -> io::Result<Vec<Step>> {
    let mut steps = Vec::new();
    for name in path.split(|byte| *byte == b'/') {
        steps.push(match name {
            b"" => continue,
            b"." => Step::Dots(c"."),
            b".." => Step::Dots(c".."),
            name => Step::Name(CString::new(name).map_err(|_| io::ErrorKind::InvalidInput)?),
        });
    }
    if path.ends_with(b"/") {
        steps.push(Step::Dots(c"."));
    }
    steps.reverse();
    Ok(steps)
}

/// An `O_PATH` descriptor of the entry `name` in the directory `at` holds, opened with `flags` beside.
fn opened(at: &File, name: &CStr, flags: libc::c_int) -> io::Result<File> {
    let flags = libc::O_PATH | libc::O_CLOEXEC | flags;
    // SAFETY: `at` is an open descriptor for the call, and `name` is NUL-terminated and outlives it.
    let descriptor = unsafe { libc::openat(at.as_raw_fd(), name.as_ptr(), flags) };
    if descriptor < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `openat` returned `descriptor` as a new descriptor that no other value owns.
    Ok(unsafe { File::from_raw_fd(descriptor) })
}

/// The entry `name` of the directory `at` holds, a symbolic link as the link itself. The first open asks for a
/// directory, so the kernel mounts an automount point that stands at the name, as it does at each name but the
/// last of a longer path; an entry that is no directory answers `ENOTDIR` there and is opened as it stands.
fn entry(at: &File, name: &CStr) -> io::Result<File> {
    match opened(at, name, libc::O_NOFOLLOW | libc::O_DIRECTORY) {
        Err(error) if error.raw_os_error() == Some(libc::ENOTDIR) => {
            opened(at, name, libc::O_NOFOLLOW)
        }
        entry => entry,
    }
}

/// The text of the symbolic link that `link` holds, read from the held link.
///
/// # Errors
///
/// `ENOENT` for an empty text, as the kernel answers it, and `ENAMETOOLONG` for a text of `PATH_MAX` bytes or
/// more, which no link holds.
fn target(link: &File) -> io::Result<Vec<u8>> {
    let mut text = vec![0; libc::PATH_MAX as usize];
    // SAFETY: the empty name is NUL-terminated and names the link `link` holds, and `text` is writable for its
    // length, which bounds what the kernel writes.
    let length = unsafe {
        libc::readlinkat(
            link.as_raw_fd(),
            c"".as_ptr(),
            text.as_mut_ptr().cast(),
            text.len(),
        )
    };
    let length = usize::try_from(length).map_err(|_| io::Error::last_os_error())?;
    match length {
        0 => Err(io::Error::from_raw_os_error(libc::ENOENT)),
        length if length == text.len() => Err(io::Error::from_raw_os_error(libc::ENAMETOOLONG)),
        length => {
            text.truncate(length);
            Ok(text)
        }
    }
}

fn root() -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_DIRECTORY)
        .open("/")
}

/// `passed` returns each directory in which the resolution of the absolute `path` looks a name up, the
/// directories that a symbolic link's target passes among them, each one once.
///
/// # Errors
///
/// [`walked`]'s errors.
pub(crate) fn passed(path: &Path) -> Result<Vec<Passed>, FileError> {
    walked(path).map(|(passed, _)| passed)
}

/// `walked` resolves the absolute `path` as the kernel does (ONE-WALK) and returns [`passed`]'s directories with
/// an `O_PATH` descriptor of the entry the path names.
///
/// # Errors
///
/// [`FileError::Relative`], or [`FileError::Io`] with the error of the lookup that failed: `ELOOP` at a
/// symbolic link behind [`LINKS_MAX`] followed ones, `ENOTDIR` where a name is looked up in an entry that is no
/// directory, and `EMFILE` where the walk passes more directories than the process may hold descriptors.
fn walked(path: &Path) -> Result<(Vec<Passed>, File), FileError> {
    if !path.is_absolute() {
        return Err(FileError::Relative);
    }
    resolved(path.as_os_str().as_bytes()).map_err(FileError::Io)
}

fn resolved(path: &[u8]) -> io::Result<(Vec<Passed>, File)> {
    let mut rest = steps(path)?;
    let mut at = root()?;
    let mut passed: Vec<Passed> = Vec::new();
    let mut links = 0;
    while let Some(step) = rest.pop() {
        let name = match step {
            Step::Dots(dots) => {
                at = opened(&at, dots, libc::O_DIRECTORY)?;
                continue;
            }
            Step::Name(name) => name,
        };
        let held = at.metadata()?;
        let place = (held.dev(), held.ino());
        if !passed.iter().any(|seen| seen.place == place) {
            let _held = at.try_clone()?;
            passed.push(Passed { place, _held });
        }
        let found = entry(&at, &name)?;
        if !found.metadata()?.is_symlink() {
            at = found;
            continue;
        }
        links += 1;
        if links > LINKS_MAX {
            return Err(io::Error::from_raw_os_error(libc::ELOOP));
        }
        let text = target(&found)?;
        if text.starts_with(b"/") {
            at = root()?;
        }
        rest.extend(steps(&text)?);
    }
    Ok((passed, at))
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
/// `read` checks the path, walks it (ONE-WALK), checks the file's type, its owner, its group and other write bits
/// and, for a key file, that it is private, then reads, and returns the first failure: [`FileError::Relative`],
/// [`FileError::NotRegular`], [`FileError::Owner`], [`FileError::Writable`], [`FileError::Shared`],
/// [`FileError::TooLarge`], or [`FileError::Io`] for a failed lookup, metadata read or read.
pub fn read(path: &Path, limit: u64, access: Access) -> Result<Vec<u8>, FileError> {
    read_passed(path, limit, access).map(|(bytes, _)| bytes)
}

/// `read_passed` returns [`read`]'s bytes and [`passed`]'s directories, from the one walk that opened the file.
///
/// # Errors
///
/// [`read`]'s errors.
pub(crate) fn read_passed(
    path: &Path,
    limit: u64,
    access: Access,
) -> Result<(Vec<u8>, Vec<Passed>), FileError> {
    let (passed, pin) = walked(path)?;
    checked(&pin, access)?;
    Ok((bytes(&pin, limit)?, passed))
}

/// `checked` applies [`read`]'s checks to the file that `pin` holds.
fn checked(pin: &File, access: Access) -> Result<(), FileError> {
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
    Ok(())
}

fn bytes(pin: &File, limit: u64) -> Result<Vec<u8>, FileError> {
    let file = reopened(pin).map_err(FileError::Io)?;
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(FileError::Io)?;
    if bytes.len() as u64 > limit {
        return Err(FileError::TooLarge(limit));
    }
    Ok(bytes)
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

#[cfg(test)]
#[path = "file_tests.rs"]
mod tests;
