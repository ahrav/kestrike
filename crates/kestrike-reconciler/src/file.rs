//! `read` rejects a FIFO with `FileError::NotRegular`, leaving a waiting writer blocked.
//! `read` accepts
//! only a regular file of at most its limit that belongs to root or to the process's user and whose group and other
//! write bits are clear. A key file ([`Access::Private`]) must belong to the process's user and give no permission
//! to its group or to others. The checks read the opened file, the inode whose bytes `read` returns; the
//! directories above it are the deployment's to protect.
//!
//! [`read`] opens the path as the kernel resolves it. `check`, `verdict` and each tick's reread of the directory
//! file read so: they compare no directory with a state directory.
//!
//! ONE-WALK: for `init` and `run`, one resolution of the path gives the file that is checked and read and the
//! directories that [`read_passed`] and [`passed`] return. The walk holds an `O_PATH` descriptor of the process's
//! root and looks each name up in the directory it holds, a link unfollowed. It reads a link's text from the held
//! link, takes `.` and `..` through the held directory, and follows at most [`LINKS_MAX`] links. The last
//! descriptor is the pin of the checks and of the read, so the file read is the one the walk ended at. Each
//! [`Held`] of a [`Walked`] keeps its directory or file open, so the numbers it gives name that entry while it
//! lives. A symbolic link that stands on procfs can name an object and no path, as an entry of `/proc/<pid>/fd`
//! does, so the walk refuses each one with [`FileError::Procfs`]. Behind the walk one open of the whole path
//! through the kernel carries the kernel's own refusals of a link, a mount's `nosymfollow` and the
//! protected-symlink rule among them; its file is compared with nothing.

use std::ffi::{CStr, CString};
use std::fmt;
use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, Read};
use std::os::fd::{AsFd, AsRawFd, FromRawFd};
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
    /// The walk met a symbolic link that stands on procfs.
    Procfs,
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
            Self::Procfs => f.write_str(
                "the path passes a symbolic link of procfs, which can name an object and no path",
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

/// The calling thread's effective user, the owner of `/proc/thread-self`.
pub(crate) fn user() -> io::Result<u32> {
    #[cfg(test)]
    if let Some(user) = tests::AS_USER.get() {
        return Ok(user);
    }
    Ok(std::fs::metadata("/proc/thread-self")?.uid())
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

/// A directory in which a walk looked a name up, or the file a walk ended at.
#[derive(Debug)]
pub(crate) struct Held {
    place: Place,
    /// Keeps the entry's inode, so no other entry takes `place` while this value lives.
    _held: File,
}

impl Held {
    pub(crate) fn place(&self) -> Place {
        self.place
    }
}

/// What one walk gives the guard: the directories it passed, each one once, and the file it ended at.
#[derive(Debug)]
pub(crate) struct Walked {
    pub(crate) passed: Vec<Held>,
    pub(crate) file: Held,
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

/// [`opened`] repeats an open that a signal interrupts this many times and answers `Interrupted` at the next.
const OPEN_RETRIES: u32 = 8;

/// An `O_PATH` descriptor of `path`, opened with `flags` beside: the entry of that name in the directory `at`
/// holds, or with no directory the file an absolute `path` resolves to. The open is a direct `openat`, so
/// `O_PATH` reaches the kernel under every C library. The standard library's open clears the bits of `O_ACCMODE`
/// from its custom flags, and the `O_ACCMODE` of musl holds the bit of `O_PATH`: its open would there be one
/// for reading, which waits at a FIFO with no writer ahead of the check of the file's type. That reading is of
/// the two libraries' sources: no musl build of this crate ran.
fn opened(at: Option<&File>, path: &CStr, flags: libc::c_int) -> io::Result<File> {
    let at = at.map_or(libc::AT_FDCWD, AsRawFd::as_raw_fd);
    let flags = libc::O_PATH | libc::O_CLOEXEC | flags;
    let mut interrupted = 0;
    loop {
        // SAFETY: `at` is `AT_FDCWD` or a descriptor that its borrow keeps open for the call, and `path` is
        // NUL-terminated and outlives it. The call passes a mode, which `openat` reads under some flags.
        let descriptor = unsafe { libc::openat(at, path.as_ptr(), flags, 0) };
        if descriptor >= 0 {
            // SAFETY: `openat` returned `descriptor` as a new descriptor that no other value owns.
            return Ok(unsafe { File::from_raw_fd(descriptor) });
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted || interrupted == OPEN_RETRIES {
            return Err(error);
        }
        interrupted += 1;
    }
}

/// The entry `name` of the directory `at` holds, a symbolic link as the link itself. The first open asks for a
/// directory, so the kernel mounts an automount point that stands at the name, as it does at each name but the
/// last of a longer path; an entry that is no directory answers `ENOTDIR` there and is opened as it stands.
fn entry(at: &File, name: &CStr) -> io::Result<File> {
    match opened(Some(at), name, libc::O_NOFOLLOW | libc::O_DIRECTORY) {
        Err(error) if error.raw_os_error() == Some(libc::ENOTDIR) => {
            opened(Some(at), name, libc::O_NOFOLLOW)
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
    opened(None, c"/", libc::O_DIRECTORY)
}

/// `passed` walks the absolute `path` (ONE-WALK) and returns its directories and the file it ended at, with no
/// check of the file and no read of it.
///
/// # Errors
///
/// [`walked`]'s errors.
pub(crate) fn passed(path: &Path) -> Result<Walked, FileError> {
    let (passed, pin) = walked(path)?;
    let meta = pin.metadata().map_err(FileError::Io)?;
    let place = (meta.dev(), meta.ino());
    let file = Held { place, _held: pin };
    Ok(Walked { passed, file })
}

/// `walked` resolves the absolute `path` a name at a time (ONE-WALK) and returns each directory in which the
/// resolution makes a lookup, `.` and `..` among the names and the directories that a symbolic link's target
/// passes among the directories, each one once, with an `O_PATH` descriptor of the entry the path names.
///
/// # Errors
///
/// [`FileError::Relative`]; [`FileError::Procfs`] at a symbolic link that stands on procfs; or [`FileError::Io`]
/// with the error of the lookup that failed: `ENAMETOOLONG` for a path of `PATH_MAX` bytes or more, which the
/// kernel takes in no open, `ELOOP` at a symbolic link behind [`LINKS_MAX`] followed ones, `ENOTDIR` where a
/// name is looked up in an entry that is no directory, `EMFILE` where the walk passes more directories than the
/// process may hold descriptors beside the ones it holds, and the error of the kernel's own open of `path`.
fn walked(path: &Path) -> Result<(Vec<Held>, File), FileError> {
    if !path.is_absolute() {
        return Err(FileError::Relative);
    }
    let failed = FileError::Io;
    let spelled = path.as_os_str().as_bytes();
    if spelled.len() >= libc::PATH_MAX as usize {
        return Err(failed(io::Error::from_raw_os_error(libc::ENAMETOOLONG)));
    }
    let named = CString::new(spelled).map_err(|_| failed(io::ErrorKind::InvalidInput.into()))?;
    let mut rest = steps(spelled).map_err(failed)?;
    let mut at = root().map_err(failed)?;
    let mut passed: Vec<Held> = Vec::new();
    let mut links = 0;
    while let Some(step) = rest.pop() {
        let held = at.metadata().map_err(failed)?;
        let place = (held.dev(), held.ino());
        if !passed.iter().any(|seen| seen.place == place) {
            let _held = at.try_clone().map_err(failed)?;
            passed.push(Held { place, _held });
        }
        let name = match step {
            Step::Dots(dots) => {
                at = opened(Some(&at), dots, libc::O_DIRECTORY).map_err(failed)?;
                continue;
            }
            Step::Name(name) => name,
        };
        let found = entry(&at, &name).map_err(failed)?;
        if !found.metadata().map_err(failed)?.is_symlink() {
            at = found;
            continue;
        }
        if crate::local_fs::type_of(found.as_fd()).map_err(failed)? == libc::PROC_SUPER_MAGIC {
            return Err(FileError::Procfs);
        }
        links += 1;
        if links > LINKS_MAX {
            return Err(failed(io::Error::from_raw_os_error(libc::ELOOP)));
        }
        let text = target(&found).map_err(failed)?;
        if text.starts_with(b"/") {
            at = root().map_err(failed)?;
        }
        rest.extend(steps(&text).map_err(failed)?);
    }
    opened(None, &named, 0).map_err(failed)?;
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

pub(crate) fn regular(path: &Path) -> io::Result<File> {
    let named = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    let pin = opened(None, &named, 0)?;
    if !pin.metadata()?.is_file() {
        return Err(io::Error::other("not a regular file"));
    }
    reopened(&pin)
}

/// An `O_PATH` descriptor of the regular file that the absolute `path` names, the pin of a read through
/// `/proc/thread-self/fd`. The last name is opened as it stands, a symbolic link there unfollowed, and the
/// file's type is read on the pin, so the open runs no device's open and waits at no FIFO. A symbolic link
/// above the last name is followed, as the kernel resolves a path. The open applies no rule of trust: it reads
/// neither the file's owner nor its mode, so it is no open of an input file ([`read`]).
///
/// # Errors
///
/// The words of [`FileError::Relative`] for a relative path, the error of the open, as for a path with no
/// entry, `a symbolic link` for a link at the last name, and the words of [`FileError::NotRegular`] for an
/// entry of any other type.
pub(crate) fn named(path: &Path) -> io::Result<File> {
    if !path.is_absolute() {
        return Err(io::Error::other(FileError::Relative.to_string()));
    }
    let spelled = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    let pin = opened(None, &spelled, libc::O_NOFOLLOW)?;
    let meta = pin.metadata()?;
    if meta.is_symlink() {
        return Err(io::Error::other("a symbolic link"));
    }
    if !meta.is_file() {
        return Err(io::Error::other(FileError::NotRegular.to_string()));
    }
    Ok(pin)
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
    read_held(path, limit, access).map(|(_, bytes)| bytes)
}

/// `read_passed` returns [`read`]'s bytes and [`passed`]'s walk, from the one walk that opened the file
/// (ONE-WALK).
///
/// # Errors
///
/// [`walked`]'s errors, then [`read`]'s for the file the walk ended at.
pub(crate) fn read_passed(
    path: &Path,
    limit: u64,
    access: Access,
) -> Result<(Vec<u8>, Walked), FileError> {
    let (passed, pin) = walked(path)?;
    let place = checked(&pin, access)?;
    let bytes = bytes(&pin, limit)?;
    let file = Held { place, _held: pin };
    Ok((bytes, Walked { passed, file }))
}

/// `checked` applies [`read`]'s checks to the file that `pin` holds and returns its device and inode numbers.
fn checked(pin: &File, access: Access) -> Result<Place, FileError> {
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
    Ok((meta.dev(), meta.ino()))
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
    if !path.is_absolute() {
        return Err(FileError::Relative);
    }
    let named = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| FileError::Io(io::ErrorKind::InvalidInput.into()))?;
    let pin = opened(None, &named, 0).map_err(FileError::Io)?;
    checked(&pin, access)?;
    held(&pin, limit)
}

/// serde's message prefix for each data error that quotes a value of the file, with the words that stand for it.
/// No kind holds serde's own words `invalid type`, `invalid value` or `unknown variant`: the runbooks read a line
/// that carries one of them as a line that can quote a value.
const QUOTING: [(&str, &str); 2] = [
    ("unknown variant `", "a word its field does not take"),
    ("invalid type: ", "a value of the wrong type"),
];

/// The journal splits lines at line feeds and splits lines that exceed `LineMax` across entries.
const NAMED_MAX: usize = 4096;

/// The text of a parse error of an input file, with no value of the file in it. serde's text for a syntax error
/// quotes nothing, and its text for a missing or repeated field names a field of the schema. Its text for an
/// unknown field quotes the name the file gives the field: `names` keeps that text, and without it the error
/// reads `an unknown field` with its place. Every other data error can quote a value, so it reads as its kind
/// with its line and its column: the kind of [`QUOTING`] whose prefix opens serde's text, and for any other,
/// such as a number outside its field's range, a value its field does not take.
pub(crate) fn shape(error: &serde_json::Error, names: bool) -> String {
    let text = error.to_string();
    let opens = |prefix: &str| text.starts_with(prefix);
    let unknown = opens("unknown field `");
    let schema = opens("missing field `") || opens("duplicate field `");
    let named = unknown && names && text.len() <= NAMED_MAX && !text.chars().any(char::is_control);
    if !error.is_data() || schema || named {
        return text;
    }
    let quoting = QUOTING.iter().find(|(prefix, _)| opens(prefix));
    let kind = match unknown {
        true => "an unknown field",
        false => quoting.map_or("a value its field does not take", |(_, kind)| kind),
    };
    format!("{kind} at line {} column {}", error.line(), error.column())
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
pub(crate) mod tests;
