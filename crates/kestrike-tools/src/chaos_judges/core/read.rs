use std::ffi::{CStr, CString, OsStr, OsString};
use std::fs::File;
use std::io::{self, Read as _};
use std::os::fd::{AsRawFd as _, BorrowedFd, FromRawFd as _};
use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::Path;

use crate::chaos_contract::locale;
use crate::fixtures::close;
use crate::json::Text;
use crate::python_errors::{os_error_class, os_error_text};
use crate::text::text;
use crate::tools::chaos_validate_contract::fallible;

#[derive(Debug)]
pub enum ReadError {
    /// `read_regular` returns `Irregular` for an opened entry that is neither a regular file nor a
    /// directory.
    Irregular(Text),
    Directory(Text),
    /// The file holds more bytes than the bound, which the error carries.
    Large(Text, u64),
    /// The open failed. It refuses a symbolic link in the final path component with `ELOOP` and
    /// a socket with `ENXIO`.
    System(io::Error),
    /// A status call, a read or the close of the opened file failed.
    Opened(io::Error),
    /// A reservation for the bytes read failed; `sentence` writes an empty string.
    Memory,
}

/// `class_of` names the class Python 3.9 gives an `OSError` of the error's number. For an error
/// without a number it names the class of the error's kind.
pub(super) fn class_of(error: &io::Error) -> &'static str {
    let code = error.raw_os_error().or(match error.kind() {
        io::ErrorKind::AlreadyExists => Some(libc::EEXIST),
        io::ErrorKind::NotFound => Some(libc::ENOENT),
        io::ErrorKind::PermissionDenied => Some(libc::EACCES),
        io::ErrorKind::BrokenPipe => Some(libc::EPIPE),
        _ => None,
    });
    code.map_or("OSError", os_error_class)
}

/// Without a raw OS error code, `words_of` preserves the Rust error message. With a code,
/// `words_of` formats a Python `OSError` message, appending `: ` and the file name's `repr` when
/// `named` is `Some`.
pub(super) fn words_of(error: &io::Error, named: Option<&Text>) -> Text {
    match error.raw_os_error() {
        Some(code) => Text::from(os_error_text(code, named)),
        None => Text::from(error.to_string()),
    }
}

impl ReadError {
    /// For `Irregular`, `Directory` and `Large`, `sentence` preserves every path code point,
    /// including a lone surrogate, which `Display` writes as `\udXXX`.
    pub fn sentence(&self) -> Text {
        match self {
            Self::Irregular(path) | Self::Directory(path) => text!(path, " is no regular file"),
            Self::Large(path, bound) => {
                text!(path, " holds more than ", bound.to_string(), " bytes")
            }
            Self::System(error) | Self::Opened(error) => Text::from(error.to_string()),
            Self::Memory => Text::from(""),
        }
    }

    /// `raised` gives the class and the `str` of the exception the script's `read_regular` raises
    /// for a read that named the file `named`. For `System` with a raw OS error code, `raised`
    /// appends the `repr` of `named` to the OS error text; for `Opened` with a code, `raised`
    /// gives the OS error text alone. For a directory the
    /// script's exception names `descriptor`, the number of the descriptor its interpreter opened.
    pub fn raised(&self, named: &Text, descriptor: usize) -> (&'static str, Text) {
        match self {
            Self::Irregular(_) | Self::Large(..) => ("OSError", self.sentence()),
            Self::Directory(_) => {
                let words = format!("{}: {descriptor}", os_error_text(libc::EISDIR, None));
                ("IsADirectoryError", Text::from(words))
            }
            Self::System(error) => (class_of(error), words_of(error, Some(named))),
            Self::Opened(error) => (class_of(error), words_of(error, None)),
            Self::Memory => ("MemoryError", Text::from("")),
        }
    }
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.sentence().fmt(f)
    }
}

impl std::error::Error for ReadError {}

/// The kind of a listed entry, read without following a link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Regular,
    Link,
    Other,
}

impl Kind {
    fn of(mode: libc::mode_t) -> Self {
        match mode & libc::S_IFMT {
            libc::S_IFREG => Self::Regular,
            libc::S_IFLNK => Self::Link,
            _ => Self::Other,
        }
    }
}

/// `kind` is an entry's kind from the mode a status call read, and `None` for an entry that left
/// the directory before the call.
pub(super) fn kind(read: io::Result<libc::mode_t>) -> io::Result<Option<Kind>> {
    match read {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        read => read.map(|mode| Some(Kind::of(mode))),
    }
}

/// `clear_errno` sets the calling thread's `errno` to zero and returns `true`, so that a null
/// answer of `readdir` with `errno` still zero is the end of the directory. On a target other than
/// Linux, macOS, iOS and FreeBSD, `clear_errno` leaves `errno` as it is and returns `false`.
fn clear_errno() -> bool {
    // SAFETY: `__errno_location` returns a writable pointer to the calling thread's `errno`.
    #[cfg(target_os = "linux")]
    unsafe {
        *libc::__errno_location() = 0;
    }
    // SAFETY: `__error` returns a writable pointer to the calling thread's `errno`.
    #[cfg(any(target_os = "macos", target_os = "ios", target_os = "freebsd"))]
    unsafe {
        *libc::__error() = 0;
    }
    cfg!(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd"
    ))
}

/// `listed_under` lists the directory that `directory` holds open through a copy of the
/// descriptor, and gives each entry's name with its kind, `.` and `..` left out. The kind is the
/// type the directory's record names, or, where the record names none, the mode `fstatat` reads
/// for the name without following a link.
///
/// # Errors
///
/// `listed_under` returns the error of the copy, of `fdopendir`, of `readdir` or of a status call
/// other than `ENOENT`. When [`clear_errno`] returns `false`, `listed_under` reads no entry and
/// returns an error of kind `Unsupported`, since it could not tell a failed `readdir` from the
/// end of the directory.
pub(super) fn listed_under(directory: BorrowedFd<'_>) -> io::Result<Vec<(OsString, Option<Kind>)>> {
    if !clear_errno() {
        return Err(io::ErrorKind::Unsupported.into());
    }
    // SAFETY: `directory` is an open descriptor, and `F_DUPFD_CLOEXEC` takes an integer minimum
    // descriptor as its third argument.
    let copy = unsafe { libc::fcntl(directory.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 0) };
    if copy < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `copy` is an open descriptor that `fdopendir` takes over on success.
    let stream = unsafe { libc::fdopendir(copy) };
    if stream.is_null() {
        let error = io::Error::last_os_error();
        // SAFETY: `fdopendir` failed, so `copy` is still this call's to close, once.
        unsafe { libc::close(copy) };
        return Err(error);
    }
    let mut entries = Vec::new();
    let listed = loop {
        clear_errno();
        // SAFETY: `stream` is an open directory stream that this loop alone reads.
        let entry = unsafe { libc::readdir(stream) };
        if entry.is_null() {
            let error = io::Error::last_os_error();
            break match error.raw_os_error() {
                Some(code) if code != 0 => Err(error),
                _ => Ok(()),
            };
        }
        // SAFETY: `readdir` returned a live entry whose `d_name` is NUL-terminated. The raw place
        // projection addresses the first byte of `d_name` even when the record holds fewer than
        // 256 bytes for the field.
        let name = unsafe { CStr::from_ptr((&raw const (*entry).d_name).cast::<libc::c_char>()) };
        if name == c"." || name == c".." {
            continue;
        }
        // SAFETY: `entry` is live until the next call on `stream`.
        let named = match unsafe { (*entry).d_type } {
            libc::DT_REG => Ok(Some(Kind::Regular)),
            libc::DT_LNK => Ok(Some(Kind::Link)),
            libc::DT_UNKNOWN => kind(mode_under(directory, name)),
            _ => Ok(Some(Kind::Other)),
        };
        let unreserved = |_| io::Error::from(io::ErrorKind::OutOfMemory);
        let copied = named.and_then(|named| {
            let bytes = name.to_bytes();
            let mut copy = Vec::new();
            fallible(|| copy.try_reserve_exact(bytes.len())).map_err(unreserved)?;
            copy.extend_from_slice(bytes);
            fallible(|| entries.try_reserve(1)).map_err(unreserved)?;
            Ok((OsString::from_vec(copy), named))
        });
        match copied {
            Ok(entry) => entries.push(entry),
            Err(error) => break Err(error),
        }
    };
    // SAFETY: `stream` is open; `rewinddir` puts the shared offset of `directory` back at the
    // start, and `closedir` closes the stream here once, which closes `copy`.
    unsafe {
        libc::rewinddir(stream);
        libc::closedir(stream);
    }
    listed.map(|()| entries)
}

/// `mode_under` reads the mode of `name` in `directory` without following a link.
fn mode_under(directory: BorrowedFd<'_>, name: &CStr) -> io::Result<libc::mode_t> {
    let mut status = std::mem::MaybeUninit::<libc::stat>::uninit();
    let flags = libc::AT_SYMLINK_NOFOLLOW;
    // SAFETY: `directory` is open, `name` is NUL-terminated and `status` has room for one `stat`,
    // all live for the call.
    let read = unsafe {
        libc::fstatat(
            directory.as_raw_fd(),
            name.as_ptr(),
            status.as_mut_ptr(),
            flags,
        )
    };
    if read != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fstatat` returned 0, so it filled `status`.
    Ok(unsafe { status.assume_init() }.st_mode)
}

/// `opened_under` opens `name` for reading with `flags` through `openat` on `directory`, and starts
/// the call again where a signal interrupts it. A relative `name` resolves from the directory the
/// descriptor holds; an absolute `name` resolves from the root.
///
/// # Errors
///
/// `opened_under` returns `ENOENT` for an empty `name`, `EINVAL` for a `name` that holds a NUL byte,
/// and the open's error.
pub(super) fn opened_under(
    directory: BorrowedFd<'_>,
    name: &Path,
    flags: libc::c_int,
) -> io::Result<File> {
    open_at(directory, name.as_os_str(), libc::O_RDONLY | flags, 0)
}

/// `created_under` opens a new file for writing. A relative `name` resolves from `directory`; an
/// absolute `name` resolves from the root. The process umask can restrict the requested permissions
/// of `0o644`.
///
/// # Errors
///
/// `created_under` returns `ENOENT` for an empty `name`, `EINVAL` for an embedded NUL byte, and the
/// `openat` error on failure, including `EEXIST` if the final entry already exists.
pub(super) fn created_under(directory: BorrowedFd<'_>, name: &OsStr) -> io::Result<File> {
    let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW;
    open_at(directory, name, flags, 0o644)
}

/// `removed_under` resolves a relative `name` from `directory` and an absolute `name` from the root.
/// If the final entry is a symlink, the function unlinks the symlink itself.
///
/// # Errors
///
/// `removed_under` returns `EINVAL` if `name` contains a NUL byte; otherwise, it propagates any
/// `unlinkat` error.
pub(super) fn removed_under(directory: BorrowedFd<'_>, name: &OsStr) -> io::Result<()> {
    let name =
        CString::new(name.as_bytes()).map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))?;
    // SAFETY: `directory` is an open descriptor and `name` a NUL-terminated string, both live for
    // the call.
    match unsafe { libc::unlinkat(directory.as_raw_fd(), name.as_ptr(), 0) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

fn open_at(
    directory: BorrowedFd<'_>,
    name: &OsStr,
    flags: libc::c_int,
    mode: libc::c_uint,
) -> io::Result<File> {
    if name.is_empty() {
        return Err(io::Error::from_raw_os_error(libc::ENOENT));
    }
    let name =
        CString::new(name.as_bytes()).map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))?;
    let flags = libc::O_CLOEXEC | flags;
    loop {
        // SAFETY: `directory` is an open descriptor and `name` a NUL-terminated string, both live for
        // the call.
        let opened = unsafe { libc::openat(directory.as_raw_fd(), name.as_ptr(), flags, mode) };
        if opened >= 0 {
            // SAFETY: `opened` is a new open descriptor that this call alone owns.
            return Ok(unsafe { File::from_raw_fd(opened) });
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

/// `read_regular` opens `path` once with `O_RDONLY | O_NOFOLLOW | O_NONBLOCK`, tests the kind on the
/// open descriptor and reads at most `bound + 1` bytes, so the returned data holds at most `bound`
/// bytes regardless of the reported file size. Before the first read, `read_regular` requests
/// capacity for `bound.saturating_add(1)` bytes, as the script's `file.read(bound + 1)` does, and
/// after the last read it requests a capacity reduction to the bytes read.
///
/// With `directory` and a nonempty relative `path`, the open is an `openat` on the descriptor. A
/// relative `path` can leave the directory through `..` or an intermediate
/// symlink; an absolute `path` resolves from the root.
///
/// # Errors
///
/// [`ReadError::Directory`] for an opened directory, [`ReadError::Irregular`] for another opened entry
/// that is no regular file, [`ReadError::Large`] for more
/// bytes than `bound`, [`ReadError::System`] for a failed open, [`ReadError::Opened`] for a failed
/// status call or read, and [`ReadError::Memory`] if `bound.saturating_add(1)` exceeds `usize::MAX`
/// or the allocator refuses the initial reservation or the final shrink. With
/// `directory`, an empty `path` yields `ENOENT`. A failed close of the opened descriptor is a
/// [`ReadError::Opened`] that takes the place of the status call's, the kind's or the read's error.
pub fn read_regular(
    directory: Option<BorrowedFd<'_>>,
    path: &Path,
    bound: u64,
) -> Result<Vec<u8>, ReadError> {
    let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK;
    let opened = match directory {
        Some(directory) => opened_under(directory, path, flags),
        None => File::options().read(true).custom_flags(flags).open(path),
    };
    let file = opened.map_err(ReadError::System)?;
    let named = || locale::decode(path.as_os_str());
    let read = (|| {
        let kind = file.metadata().map_err(ReadError::Opened)?.file_type();
        if kind.is_dir() {
            return Err(ReadError::Directory(named()));
        }
        if !kind.is_file() {
            return Err(ReadError::Irregular(named()));
        }
        let mut data = Vec::new();
        let most = bound.saturating_add(1);
        let reserved = usize::try_from(most).map_err(|_| ReadError::Memory)?;
        fallible(|| data.try_reserve_exact(reserved)).map_err(|_| ReadError::Memory)?;
        let mut bounded = (&file).take(most);
        let mut block = [0u8; 1 << 16];
        loop {
            let got = match bounded.read(&mut block) {
                Ok(0) => break,
                Ok(got) => got,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(ReadError::Opened(error)),
            };
            data.extend_from_slice(&block[..got]);
        }
        fit(data).map_err(|_| ReadError::Memory)
    })();
    close(file).map_err(ReadError::Opened)?;
    let data = read?;
    if u64::try_from(data.len()).map_or(true, |read| read > bound) {
        return Err(ReadError::Large(named(), bound));
    }
    Ok(data)
}

/// On a refused shrink, the caller owns the original allocation and its bytes.
fn fit(data: Vec<u8>) -> Result<Vec<u8>, Vec<u8>> {
    let len = data.len();
    if len == 0 {
        return Ok(Vec::new());
    }
    if len == data.capacity() {
        return Ok(data);
    }
    let layout = std::alloc::Layout::array::<u8>(data.capacity()).expect("a live Vec layout");
    fallible(|| {
        let mut old = std::mem::ManuallyDrop::new(data);
        // SAFETY: old owns this pointer under the layout of its capacity. The new size is
        // its nonzero initialized length. A null return preserves old; only a successful
        // reallocation transfers the bytes to the Vec rebuilt with the new capacity.
        unsafe {
            let resized = std::alloc::realloc(old.as_mut_ptr(), layout, len);
            if resized.is_null() {
                Err(std::mem::ManuallyDrop::into_inner(old))
            } else {
                Ok(Vec::from_raw_parts(resized, len, len))
            }
        }
    })
}

#[cfg(test)]
#[path = "read_tests.rs"]
mod tests;
