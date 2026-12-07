//! The Quint judge reads a file below a directory once and takes its SHA-256 from the same bytes it
//! parses as a JSON object. Each failure is a [`genmc::refusal::Error`](crate::genmc::refusal::Error);
//! a judge's refusal carries
//! [`Code::ToolFailure`](crate::genmc::refusal::Code::ToolFailure) (exit status 2).

use std::collections::BTreeMap;
use std::ffi::{CString, OsStr};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read as _};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use crate::chaos_replay::opened_at;
use crate::genmc::refusal::{Error, tool_failure};
use crate::hit_gate::{Kind, READ_LIMIT, write_receipt};
use crate::json::{self, Integer, Object, UniqueError, Value};
use crate::paths::{pure_bytes, resolve};
use crate::python::{hexdigest, repr};
use crate::text::Text;

const NUL: &str = "embedded null byte";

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
/// their digest. It follows links when opening `directory`. It opens each component of `below`
/// relative to its parent descriptor with `O_NOFOLLOW`, adding `O_NONBLOCK` for the last component, and
/// takes the file's type and size from that open descriptor before the read.
///
/// # Errors
///
/// `read_below` returns [`Error::Value`] `embedded null byte` where `directory` or `below` holds a
/// NUL, and [`Error::Value`] `<below> is no relative path of plain names` where `below` is absolute,
/// empty or holds an empty, `.` or `..` component. It returns the tool failures `<below> is a symbolic
/// link` where a component of `below` is a link, `<below> is no regular file` where the last component
/// opens as a FIFO, a directory or a device, and `<below> is larger than <bound> bytes` for a file
/// above [`READ_LIMIT`]; these three leave the file unread. Any other open error, and any status or
/// read error, is [`Error::Os`].
pub fn read_below(directory: &Path, below: &Path) -> Result<Read, Error> {
    read_bounded(directory, below, READ_LIMIT)
}

/// `read_bounded` is [`read_below`] with `bound` in place of [`READ_LIMIT`].
pub(super) fn read_bounded(directory: &Path, below: &Path, bound: u64) -> Result<Read, Error> {
    let spelled = Text::from_os(below.as_os_str());
    let names = plain_names(directory, below, &spelled)?;
    let directory = if directory.as_os_str().is_empty() {
        Path::new(".")
    } else {
        directory
    };
    let refused = |words: &str| tool_failure(format!("{spelled} {words}"));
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
        let entered =
            opened_at(held.as_fd(), name, libc::O_PATH | libc::O_NOFOLLOW).map_err(Error::Os)?;
        let kind = File::from(entered.try_clone().map_err(Error::Os)?)
            .metadata()
            .map_err(Error::Os)?
            .file_type();
        if kind.is_symlink() {
            return Err(refused("is a symbolic link"));
        }
        if !kind.is_dir() {
            return Err(Error::Os(io::Error::from_raw_os_error(libc::ENOTDIR)));
        }
        held = entered;
    }
    let flags = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK;
    let mut file = match opened_at(held.as_fd(), last, flags) {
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
    if status.len() > bound {
        return Err(larger());
    }
    let mut bytes = Vec::with_capacity(usize::try_from(status.len()).unwrap_or(0));
    (&mut file)
        .take(bound.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(Error::Os)?;
    if u64::try_from(bytes.len()).map_or(true, |read| read > bound) {
        return Err(larger());
    }
    let digest = hexdigest(&bytes);
    Ok(Read { bytes, digest })
}

/// `plain_names` returns the components of `below` as C strings for `openat`. It rejects empty, `.`
/// and `..` components and NUL bytes in either path.
fn plain_names(directory: &Path, below: &Path, spelled: &Text) -> Result<Vec<CString>, Error> {
    let bytes = below.as_os_str().as_bytes();
    if bytes.contains(&0) || directory.as_os_str().as_bytes().contains(&0) {
        return Err(Error::Value(NUL.to_owned()));
    }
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

/// `read_json` parses the bytes [`read_below`] reads at `directory/below` as UTF-8 text holding one
/// JSON object, through [`json::parse_unique`], and returns the object with the digest of those bytes.
///
/// # Errors
///
/// Every failure is the tool failure `unreadable <path>: <words>`, with `<path>` the pure form of
/// `directory/below`. `<words>` is `the object repeats [<names>]` for the first object to close that
/// holds a name twice, its repeated names sorted by code point and written as a list of Python
/// strings; `the JSON root is not an object` for another root; and the error's own text for a refusal
/// of [`read_below`], bytes that are no UTF-8 and text that is no JSON, nesting past
/// [`json::MAX_DEPTH`] included.
pub fn read_json(directory: &Path, below: &Path) -> Result<(Object, String), Error> {
    let mut joined = directory.as_os_str().as_bytes().to_vec();
    if !joined.is_empty() {
        joined.push(b'/');
    }
    joined.extend_from_slice(below.as_os_str().as_bytes());
    let path = Text::from_os(OsStr::from_bytes(&pure_bytes(&joined)));
    let unreadable = |words: &dyn fmt::Display| tool_failure(format!("unreadable {path}: {words}"));
    let read = read_below(directory, below).map_err(|error| unreadable(&error))?;
    let text = std::str::from_utf8(read.bytes()).map_err(|error| unreadable(&error))?;
    let value = match json::parse_unique(text) {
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
/// follows links finds an entry or finds none.
///
/// # Errors
///
/// `resolved` returns [`Error::Value`] `embedded null byte` for a path that holds a NUL, and
/// [`Error::Os`] where the working directory of a relative path is missing. Every other failure of
/// the walk or the lookup, a link loop and a path through a regular file among them, is the tool
/// failure `<path> cannot be resolved: <words>`, with `<path>` the pure form of `path`.
pub fn resolved(path: &Path) -> Result<PathBuf, Error> {
    let bytes = path.as_os_str().as_bytes();
    if bytes.contains(&0) {
        return Err(Error::Value(NUL.to_owned()));
    }
    let spelled = Text::from_os(OsStr::from_bytes(&pure_bytes(bytes)));
    let unresolved =
        |error: io::Error| tool_failure(format!("{spelled} cannot be resolved: {error}"));
    let target = match resolve(path) {
        Ok(target) => target,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Err(Error::Os(error)),
        Err(error) => return Err(unresolved(error)),
    };
    match fs::metadata(&target) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(unresolved(error)),
        _ => Ok(target),
    }
}

static FINITE: LazyLock<(Integer, Integer)> = LazyLock::new(|| {
    let integer = |digits: &str| Integer::from_digits(false, digits).expect("309 digits or fewer");
    (integer("0"), integer(&format!("{:.0}", f64::MAX)))
});

/// `finite` returns `true` exactly for an integer or a float in the inclusive range from zero through
/// [`f64::MAX`]. It compares an integer with that bound exactly.
pub fn finite(value: &Value) -> bool {
    match value {
        Value::Integer(integer) => (&FINITE.0..=&FINITE.1).contains(&integer),
        Value::Float(number) => (0.0..=f64::MAX).contains(number),
        _ => false,
    }
}

/// # Errors
///
/// `write_output` returns [`Error::Value`] `embedded null byte` for a path that holds a NUL, before
/// it calls [`write_receipt`] on the pure form of `path`. A refusal of [`Kind::Refused`] is the tool
/// failure that holds the writer's sentence, and a [`Kind::Fault`] is [`Error::Os`] that holds it.
pub fn write_output(path: &Path, text: &str) -> Result<(), Error> {
    let bytes = path.as_os_str().as_bytes();
    if bytes.contains(&0) {
        return Err(Error::Value(NUL.to_owned()));
    }
    let pure = PathBuf::from(OsStr::from_bytes(&pure_bytes(bytes)));
    write_receipt(&pure, text).map_err(|refusal| {
        let sentence = refusal.sentence().to_string();
        match refusal.kind() {
            Kind::Refused => tool_failure(sentence),
            Kind::Fault => Error::Os(io::Error::other(sentence)),
        }
    })
}
