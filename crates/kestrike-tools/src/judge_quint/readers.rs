//! The Quint judge reads a file below a directory once and takes its SHA-256 from the same bytes it
//! parses as a JSON object; it also resolves a path with its links followed, tests a finite count and
//! writes an output file. Each failure is a [`genmc::refusal::Error`](crate::genmc::refusal::Error);
//! a judge's refusal carries
//! [`Code::ToolFailure`](crate::genmc::refusal::Code::ToolFailure) (exit status 2). Every function
//! acts with its caller's authority and trusts the directory its caller names and each directory
//! above it.

use std::collections::BTreeMap;
use std::ffi::{CString, OsStr};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use crate::chaos_replay::opened_at;
use crate::fixtures::close;
use crate::genmc::refusal::{Error, openable, tool_failure};
use crate::hit_gate::{Kind, READ_LIMIT, write_receipt};
use crate::json::{self, Integer, Object, UniqueError, Value};
use crate::paths::{join, pure_bytes, resolve, walks_whole};
use crate::python::{hexdigest, repr};
use crate::text::Text;

/// The length at which Linux refuses a path with `ENAMETOOLONG`: `PATH_MAX` counts the terminating
/// NUL.
const PATH_MAX: usize = 4096;

/// The bytes of one read and the SHA-256 of those bytes as 64 lowercase hexadecimal digits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Read {
    bytes: Vec<u8>,
    digest: String,
}

impl Read {
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn digest(&self) -> &str {
        &self.digest
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }
}

/// `read_below` returns the bytes of the regular file `directory/below`, read once to its end, with
/// their digest. It opens the [`pure_bytes`] form of `directory` with links followed, so an empty
/// `directory` is the working directory. It opens each component of `below` relative to its parent
/// descriptor with `O_NOFOLLOW`, adding `O_NONBLOCK` and `O_NOCTTY` for the last component, and
/// takes the file's type and size from that open descriptor before the read.
///
/// # Errors
///
/// `read_below` returns [`Error::Value`] `embedded null byte` where `directory` or `below` holds a
/// NUL, and [`Error::Value`] `<below> is no relative path of plain names` where `below` is absolute,
/// empty or holds an empty, `.` or `..` component. It returns the tool failures `<below> is a symbolic
/// link` where a component of `below` is a link, `<below> is no regular file` where the last component
/// opens as a FIFO, a directory or a device, and `<below> is larger than <bound> bytes` for a file
/// whose status reports a size above [`READ_LIMIT`]; these three leave the file unread. A file whose
/// bytes pass the bound during the read takes the same size refusal once it has read one byte past
/// the bound. A join that pathlib spells in [`PATH_MAX`] bytes or more is [`Error::Os`] `ENAMETOOLONG`.
/// A failed reservation of the read's buffer is [`Error::Os`] of kind
/// [`io::ErrorKind::OutOfMemory`] with no system error code. Any other open error, a socket's `ENXIO`
/// and a leased file's `EWOULDBLOCK` among them, and any status, read or close error, is
/// [`Error::Os`]. A close error overrides a read error only when the read returns [`Error::Os`].
pub fn read_below(directory: &Path, below: &Path) -> Result<Read, Error> {
    read_bounded(directory, below, READ_LIMIT, close)
}

/// `read_bounded` is [`read_below`] with `bound` in place of [`READ_LIMIT`] and `close` in place of
/// the opened file's close.
pub(crate) fn read_bounded(
    directory: &Path,
    below: &Path,
    bound: u64,
    close: impl FnOnce(File) -> io::Result<()>,
) -> Result<Read, Error> {
    let spelled = Text::from_os(below.as_os_str());
    let names = plain_names(directory, below, &spelled)?;
    let pure = PathBuf::from(OsStr::from_bytes(&pure_bytes(
        directory.as_os_str().as_bytes(),
    )));
    let directory = pure.as_path();
    let refused = |words: &str| tool_failure(format!("{spelled} {words}"));
    if pathlib_joined(directory, below).len() >= PATH_MAX {
        return Err(Error::Os(io::Error::from_raw_os_error(libc::ENAMETOOLONG)));
    }
    let mut held: OwnedFd = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_DIRECTORY)
        .open(directory)
        .map_err(Error::Os)?
        .into();
    let (last, above) = names
        .split_last()
        .expect("plain_names returns one name or more");
    for name in above {
        let entered = File::from(
            retried(|| opened_at(held.as_fd(), name, libc::O_PATH | libc::O_NOFOLLOW))
                .map_err(Error::Os)?,
        );
        let kind = entered.metadata().map_err(Error::Os)?.file_type();
        if kind.is_symlink() {
            return Err(refused("is a symbolic link"));
        }
        if !kind.is_dir() {
            return Err(Error::Os(io::Error::from_raw_os_error(libc::ENOTDIR)));
        }
        held = entered.into();
    }
    let flags = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY;
    let mut file = match retried(|| opened_at(held.as_fd(), last, flags)) {
        Ok(opened) => File::from(opened),
        Err(error) if error.raw_os_error() == Some(libc::ELOOP) => {
            return Err(refused("is a symbolic link"));
        }
        Err(error) => return Err(Error::Os(error)),
    };
    let status = file.metadata().map_err(Error::Os)?;
    if !status.file_type().is_file() {
        return Err(refused("is no regular file"));
    }
    let larger = || refused(&format!("is larger than {bound} bytes"));
    let read = read_sized(&mut file, status.len(), bound, larger);
    let bytes = finished(read, close(file))?;
    let digest = hexdigest(&bytes);
    Ok(Read { bytes, digest })
}

/// `finished` returns `read`'s bytes once `closed` succeeds. A close error overrides a read error only
/// when the read returns [`Error::Os`], as a failed close ends a `with` block.
pub(super) fn finished(
    read: Result<Vec<u8>, Error>,
    closed: io::Result<()>,
) -> Result<Vec<u8>, Error> {
    match (read, closed) {
        (Err(Error::Os(_)), Err(error)) => Err(Error::Os(error)),
        (read, closed) => {
            let bytes = read?;
            closed.map_err(Error::Os)?;
            Ok(bytes)
        }
    }
}

pub(crate) fn read_opened(file: &mut File, name: &Path, bound: u64) -> Result<Vec<u8>, Error> {
    let name = Text::from_os(name.as_os_str());
    let status = file.metadata().map_err(Error::Os)?;
    if !status.is_file() {
        return Err(tool_failure(format!("{name} is no regular file")));
    }
    io::Seek::rewind(file).map_err(Error::Os)?;
    read_sized(file, status.len(), bound, || {
        tool_failure(format!("{name} is larger than {bound} bytes"))
    })
}

/// `read_sized` returns `larger()` for a `size` above `bound` before it reads a byte. It reserves
/// `size` bytes, reads up to `size` bytes into the buffer, and then reads any bytes past `size` in
/// chunks of at most 8,192 bytes, each asking for no more than one byte past `bound`, until EOF. It
/// returns `larger()` once the bytes read pass `bound`, and grows the buffer geometrically up to
/// `bound`.
///
/// # Errors
///
/// A failed reservation is [`Error::Os`] of kind [`io::ErrorKind::OutOfMemory`] with no system error
/// code, and a failed read other than `EINTR` is [`Error::Os`].
pub(super) fn read_sized(
    reader: &mut impl io::Read,
    size: u64,
    bound: u64,
    larger: impl Fn() -> Error,
) -> Result<Vec<u8>, Error> {
    if size > bound {
        return Err(larger());
    }
    let unfit = |_| Error::Os(io::ErrorKind::OutOfMemory.into());
    let reported = usize::try_from(size).unwrap_or(usize::MAX);
    let limit = usize::try_from(bound).unwrap_or(usize::MAX);
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(reported).map_err(unfit)?;
    // The reservation gives `read_to_end` room for all bytes that `take(size)` can yield.
    io::Read::read_to_end(&mut io::Read::take(&mut *reader, size), &mut bytes)
        .map_err(Error::Os)?;
    if bytes.len() < reported {
        return Ok(bytes);
    }
    let mut chunk = [0u8; 8192];
    loop {
        let ask = chunk
            .len()
            .min(limit.saturating_sub(bytes.len()).saturating_add(1));
        let count = match reader.read(&mut chunk[..ask]) {
            Ok(0) => return Ok(bytes),
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(Error::Os(error)),
        };
        let total = bytes.len().saturating_add(count);
        if total > limit {
            return Err(larger());
        }
        if bytes.capacity() < total {
            let target = bytes.capacity().saturating_mul(2).clamp(total, limit);
            bytes
                .try_reserve_exact(target - bytes.len())
                .map_err(unfit)?;
        }
        bytes.extend_from_slice(&chunk[..count]);
    }
}

/// `pathlib_joined` applies [`pure_bytes`] to the [`join`] of `directory` and `below`, which
/// replaces `directory` where `below` is absolute.
fn pathlib_joined(directory: &Path, below: &Path) -> Vec<u8> {
    pure_bytes(&join(
        directory.as_os_str().as_bytes(),
        below.as_os_str().as_bytes(),
    ))
}

/// `retried` runs `open` again while it fails with `EINTR`, as the interpreter retries an
/// interrupted open.
pub(super) fn retried(open: impl Fn() -> io::Result<OwnedFd>) -> io::Result<OwnedFd> {
    loop {
        match open() {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            outcome => return outcome,
        }
    }
}

/// `plain_names` returns the components of `below` as C strings for `openat`. It rejects empty, `.`
/// and `..` components and NUL bytes in either path.
fn plain_names(directory: &Path, below: &Path, spelled: &Text) -> Result<Vec<CString>, Error> {
    openable(directory)?;
    let bytes = openable(below)?.as_os_str().as_bytes();
    let names: Vec<&[u8]> = bytes.split(|&byte| byte == b'/').collect();
    if names.iter().any(|name| matches!(*name, b"" | b"." | b"..")) {
        return Err(Error::Value(format!(
            "{spelled} is no relative path of plain names"
        )));
    }
    Ok(names
        .into_iter()
        .map(|name| CString::new(name).expect("a name checked to hold no NUL"))
        .collect())
}

/// `joined` is the text of `directory / below` as pathlib spells the join, the path that
/// [`read_json`] names in its refusals.
pub fn joined(directory: &Path, below: &Path) -> Text {
    Text::from_os(OsStr::from_bytes(&pathlib_joined(directory, below)))
}

/// `read_json` parses the bytes [`read_below`] reads at `directory/below` as UTF-8 text holding one
/// JSON object, through [`json::try_parse_unique`], and returns the object with the digest of those
/// bytes.
///
/// # Errors
///
/// Every failure but a failed reservation is the tool failure `unreadable <path>: <words>`, with
/// `<path>` the text [`joined`] returns for `directory` and `below`. `<words>` is `the object repeats
/// [<names>]` for the first object to close that holds a name twice, its repeated names sorted by
/// code point and written as [`repr`] writes a list of strings, which writes a code point that
/// Unicode 13.0 leaves unassigned as it stands where Python 3.9 writes its escape; `the JSON root is not an
/// object` for another root; and the error's own text for a refusal of [`read_below`], bytes that are
/// no UTF-8 and text that is no JSON, nesting past [`json::MAX_DEPTH`] included. A failed reservation
/// of the read or the parse is [`Error::Os`] of kind [`io::ErrorKind::OutOfMemory`] with no system
/// error code; a system's `ENOMEM` is a tool failure. Every other allocation, the sentence of the
/// refusal among them, is infallible and ends the process where the allocator has no room.
pub fn read_json(directory: &Path, below: &Path) -> Result<(Object, String), Error> {
    let path = joined(directory, below);
    let unreadable = |words: &dyn fmt::Display| tool_failure(format!("unreadable {path}: {words}"));
    let read = read_below(directory, below).map_err(|error| unread(&path, error))?;
    let text = std::str::from_utf8(read.bytes()).map_err(|error| unreadable(&error))?;
    let parsed =
        json::try_parse_unique(text).map_err(|_| Error::Os(io::ErrorKind::OutOfMemory.into()))?;
    let value = match parsed {
        Ok(value) => value,
        Err(UniqueError::Syntax(error)) => return Err(unreadable(&error)),
        Err(UniqueError::Repeated(_, keys)) => {
            return Err(unreadable(&format!(
                "the object repeats {}",
                repeated(&keys)
            )));
        }
    };
    let Value::Object(object) = value else {
        return Err(unreadable(&"the JSON root is not an object"));
    };
    Ok((object, read.digest))
}

/// `unread` maps a failure of [`read_below`] to the refusal of [`read_json`] at `path`: a failed
/// reservation, an [`Error::Os`] of kind [`io::ErrorKind::OutOfMemory`] with no system error code,
/// stays as it is, and every other error, a system's `ENOMEM` among them, is the tool failure
/// `unreadable <path>: <error>`.
pub(super) fn unread(path: &Text, error: Error) -> Error {
    match error {
        Error::Os(error)
            if error.kind() == io::ErrorKind::OutOfMemory && error.raw_os_error().is_none() =>
        {
            Error::Os(error)
        }
        error => tool_failure(format!("unreadable {path}: {error}")),
    }
}

fn repeated(keys: &[(Text, usize)]) -> String {
    let mut counts: BTreeMap<&Text, usize> = BTreeMap::new();
    for (key, count) in keys {
        let total = counts.entry(key).or_default();
        *total = total.saturating_add(*count);
    }
    let names = counts
        .into_iter()
        .filter(|(_, count)| *count > 1)
        .map(|(key, _)| Value::String(key.clone()))
        .collect();
    repr(&Value::Array(names))
}

/// `resolved` returns `path` with its links resolved by [`resolve`], once a lookup of the result that
/// follows links finds an entry or finds none. [`resolve`] walks the links on the caller's stack, so
/// a chain of [`DEPTH`](crate::paths::DEPTH) nested links needs a thread whose stack is the size of
/// the main thread's: in an unoptimized build it overflows a 2 MiB stack, a spawned thread's
/// default, and the overflow ends the process.
///
/// # Errors
///
/// `resolved` returns [`Error::Value`] `embedded null byte` for a path that holds a NUL where the
/// walk reads every component ahead of the first that holds one, or where the first walk's result
/// holds one; a NUL in a component behind a link loop is refused only where it reaches that result.
/// Where a walk of the components ahead of the NUL, the first walk or the lookup finds no entry, it
/// returns the result of walking `path`, whose link loop or nesting
/// past `DEPTH` is [`Error::Runtime`] and whose every other failure is [`Error::Os`]. Every other
/// failure of those walks or the lookup, a link loop and a path through a regular file among them, is
/// the tool failure `<path> cannot be resolved: <words>`, with `<path>` spelled as `path` is; a
/// caller that holds a path as pathlib does passes its pure form.
pub fn resolved(path: &Path) -> Result<PathBuf, Error> {
    resolved_by(path, resolve)
}

/// `resolved_by` is [`resolved`] with `walk` in place of [`resolve`]. Where the first walk or the
/// lookup of its result finds no entry, it returns a second walk of `path`.
pub(super) fn resolved_by(
    path: &Path,
    walk: impl Fn(&Path) -> io::Result<PathBuf>,
) -> Result<PathBuf, Error> {
    let spelled = Text::from_os(path.as_os_str());
    let first = |error: io::Error| match error.kind() {
        io::ErrorKind::NotFound => walk(path).map_err(|error| {
            if error.kind() == io::ErrorKind::Other && error.raw_os_error().is_none() {
                Error::Runtime(error.to_string())
            } else {
                Error::Os(error)
            }
        }),
        _ => Err(tool_failure(format!(
            "{spelled} cannot be resolved: {error}"
        ))),
    };
    let raw = path.as_os_str().as_bytes();
    if let Some(nul) = raw.iter().position(|&byte| byte == 0) {
        let before = raw[..nul]
            .iter()
            .rposition(|&byte| byte == b'/')
            .map_or(0, |slash| slash + 1);
        match walks_whole(&raw[..before]) {
            Ok(true) => return Err(openable(path).expect_err("the path holds a NUL")),
            Ok(false) => {}
            Err(error) => return first(error),
        }
    }
    let target = match walk(path) {
        Ok(target) => openable(&target)?.to_path_buf(),
        Err(error) => return first(error),
    };
    match fs::metadata(&target) {
        Ok(_) => Ok(target),
        Err(error) => first(error),
    }
}

/// [`write_output`] matches this prefix to tell a fault at the entry's status of `path` from the
/// writer's other faults, whatever text `path` holds.
fn status_fault(path: &Path) -> String {
    let spelled = Text::from_os(path.as_os_str()).repr();
    format!("--output {spelled} is not written: the entry's status: ")
}

static ZERO: LazyLock<Integer> =
    LazyLock::new(|| Integer::from_digits(false, "0").expect("one digit"));

static LARGEST_FLOAT: LazyLock<Integer> =
    LazyLock::new(|| Integer::from_digits(false, &format!("{:.0}", f64::MAX)).expect("309 digits"));

/// `finite` returns `true` exactly for an integer or a float in the inclusive range from zero through
/// [`f64::MAX`]. It compares an integer with that bound exactly.
pub fn finite(value: &Value) -> bool {
    match value {
        Value::Integer(integer) => (&*ZERO..=&*LARGEST_FLOAT).contains(&integer),
        Value::Float(number) => (0.0..=f64::MAX).contains(number),
        _ => false,
    }
}

/// `write_output` replaces or creates the file at the pure form of `path` with `text` through
/// [`write_receipt`], which trusts `path`'s directory and each directory above it.
///
/// # Errors
///
/// A refusal of [`Kind::Refused`] is the tool failure that holds the writer's sentence. A
/// [`Kind::Fault`] at the entry's status of a path that holds a NUL, which passes the writer's `..`
/// and link checks, is [`Error::Value`] `embedded null byte`; every other fault is [`Error::Os`] that
/// holds the writer's sentence.
pub fn write_output(path: &Path, text: &str) -> Result<(), Error> {
    let bytes = path.as_os_str().as_bytes();
    let pure = PathBuf::from(OsStr::from_bytes(&pure_bytes(bytes)));
    write_receipt(&pure, text).map_err(|refusal| {
        let sentence = refusal.sentence().to_string();
        match refusal.kind() {
            Kind::Refused => tool_failure(sentence),
            Kind::Fault => match openable(path) {
                Err(error) if sentence.starts_with(&status_fault(&pure)) => error,
                _ => Error::Os(io::Error::other(sentence)),
            },
        }
    })
}
