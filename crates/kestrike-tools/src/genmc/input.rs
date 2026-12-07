//! This module reads input files for the GenMC judge and provides access to JSON values.

use std::borrow::{Borrow, Cow};
use std::fs::File;
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use super::refusal::Error;
use crate::genmc::read_text;
use crate::json::{self, Text, Value};
use crate::ownership::{Opened, PathError, open_regular};
use crate::python::{Unordered, repr, same};
use crate::text::newlines;

/// `read_error` maps invalid UTF-8 to [`Error::Value`] and other read failures to [`Error::Os`].
pub fn read_error(error: io::Error) -> Error {
    if error.kind() == io::ErrorKind::InvalidData {
        Error::Value(error.to_string())
    } else {
        Error::Os(error)
    }
}

/// # Errors
///
/// `read_strict` distinguishes invalid UTF-8 ([`Error::Value`]) from I/O failures ([`Error::Os`]).
pub fn read_strict(path: &Path) -> Result<String, Error> {
    read_text(path).map_err(read_error)
}

/// The file at `path` decoded as UTF-8 with each ill-formed sequence as U+FFFD, and with `\r\n` and a
/// lone `\r` read as `\n`.
///
/// # Errors
///
/// `read_replaced` returns the error of opening or reading the file.
pub fn read_replaced(path: &Path) -> io::Result<String> {
    let bytes = std::fs::read(path)?;
    Ok(newlines(String::from_utf8_lossy(&bytes).into_owned()))
}

/// # Errors
///
/// `parse_json` returns [`Error::Runtime`] for nesting deeper than [`json::MAX_DEPTH`] and
/// [`Error::Value`] for any other text [`json::parse`] refuses.
pub fn parse_json(text: &str) -> Result<Value, Error> {
    json::parse(text).map_err(|error| {
        if error.reason() == json::DEPTH_REASON {
            Error::Runtime(error.to_string())
        } else {
            Error::Value(error.to_string())
        }
    })
}

/// Python's `value[key]`.
///
/// # Errors
///
/// `member` returns [`Error::Key`] for an object without `key` and [`Error::Type`] for non-object
/// values.
pub fn member<'v>(value: &'v Value, key: &str) -> Result<&'v Value, Error> {
    lookup(value, key)?.ok_or_else(|| Error::Key(Text::from(key).repr()))
}

/// Python's `value.get(key)`.
///
/// # Errors
///
/// `lookup` returns [`Error::Type`] for non-object values.
pub fn lookup<'v>(value: &'v Value, key: &str) -> Result<Option<&'v Value>, Error> {
    match value {
        Value::Object(object) => Ok(object.get(key)),
        _ => Err(Error::Type(format!(
            "the member {key} of a value that is no object"
        ))),
    }
}

/// The text of the string `value`, with every lone surrogate it holds; `what` names it in an error.
///
/// # Errors
///
/// `text` returns [`Error::Type`] for non-string values.
pub(crate) fn text<'v>(value: &'v Value, what: &str) -> Result<&'v Text, Error> {
    match value {
        Value::String(text) => Ok(text),
        _ => Err(Error::Type(format!("{what} is no string"))),
    }
}

/// The text of the string `value`, which `what` names in an error.
///
/// # Errors
///
/// `string` returns [`Error::Type`] for non-string values and for a string with a lone surrogate.
pub fn string<'v>(value: &'v Value, what: &str) -> Result<&'v str, Error> {
    text(value, what)?
        .to_str()
        .ok_or_else(|| Error::Type(format!("{what} holds a lone surrogate")))
}

/// A path that holds a NUL byte names no file, and a read of one is [`Error::Value`] with the text
/// `embedded null byte`.
///
/// # Errors
///
/// `openable` returns that error for such a path.
pub(crate) fn openable(path: &Path) -> Result<&Path, Error> {
    if path.as_os_str().as_bytes().contains(&0) {
        Err(Error::Value("embedded null byte".to_owned()))
    } else {
        Ok(path)
    }
}

/// The members a Python iteration over the JSON value `value` gives, as [`crate::python::iterated`] says;
/// `what` names `value` in an error.
///
/// # Errors
///
/// `listed` returns [`Error::Type`] for a number, a boolean or null, which Python cannot iterate.
pub(crate) fn listed<'v>(value: &'v Value, what: &str) -> Result<Cow<'v, [Value]>, Error> {
    crate::python::iterated(value).ok_or_else(|| Error::Type(format!("{what} is not iterable")))
}

/// `contains` is Python's `needle in container` for JSON values: an array's member by [`same`], an
/// object's key, or a substring of a text.
///
/// # Errors
///
/// [`Error::Type`] `{container_what} are not iterable` for a number, a boolean or null as the
/// container, `{needle_what} is unhashable` for an array or an object as the needle of an object, and
/// `'in <string>' requires string as left operand` for a non-string needle in a string.
pub(crate) fn contains(
    container: &Value,
    container_what: &str,
    needle: &Value,
    needle_what: &str,
) -> Result<bool, Error> {
    match (container, needle) {
        (Value::Array(items), _) => Ok(items.iter().any(|item| same(item, needle))),
        (Value::Object(_), Value::Array(_) | Value::Object(_)) => {
            Err(Error::Type(format!("{needle_what} is unhashable")))
        }
        (Value::Object(object), Value::String(key)) => Ok(object.get_text(key).is_some()),
        (Value::Object(_), _) => Ok(false),
        (Value::String(text), Value::String(part)) => Ok(text.contains(part)),
        (Value::String(_), _) => Err(Error::Type(
            "'in <string>' requires string as left operand".into(),
        )),
        _ => Err(Error::Type(format!("{container_what} are not iterable"))),
    }
}

/// The texts of the members [`listed`] gives for `value`, which `what` names in an error: an array's
/// elements, an object's keys or a text's code points, each with every lone surrogate it holds.
///
/// # Errors
///
/// `texts` returns [`Error::Type`] for a number, a boolean or null, and for a member that is no string.
pub(crate) fn texts(value: &Value, what: &str) -> Result<Vec<Text>, Error> {
    listed(value, what)?
        .iter()
        .map(|item| text(item, what).cloned())
        .collect()
}

pub(crate) fn unordered<T: Borrow<Value>>(what: &str, pair: &Unordered<T>) -> Error {
    Error::Type(format!(
        "{what} cannot be sorted: {} and {} have no order",
        repr(pair.later.borrow()),
        repr(pair.earlier.borrow())
    ))
}

pub(crate) fn lines(text: &str) -> Vec<String> {
    Text::from(text)
        .splitlines()
        .iter()
        .map(ToString::to_string)
        .collect()
}

pub(crate) fn strings(items: &[String]) -> Value {
    Value::Array(
        items
            .iter()
            .map(|item| Value::String(item.as_str().into()))
            .collect(),
    )
}

/// The regular file at `path`, open for reading, as [`open_regular`] opens it, or `None` for a path that
/// names no regular file with links followed: an absent path or a directory, a FIFO, a socket or a
/// device, none of which is opened.
///
/// # Errors
///
/// `open_file` returns the error of the lookup, of the open of a regular file and of the opened
/// descriptor's type check.
pub(crate) fn open_file(path: &Path) -> io::Result<Option<File>> {
    match open_regular(path).map_err(PathError::into_error)? {
        Opened::File(file) => Ok(Some(file)),
        Opened::Absent | Opened::Other => Ok(None),
    }
}

pub(crate) fn replaced(mut file: File) -> io::Result<String> {
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(newlines(String::from_utf8_lossy(&bytes).into_owned()))
}

pub(crate) fn strict(mut file: File) -> Result<String, Error> {
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(Error::Os)?;
    let text = String::from_utf8(bytes).map_err(|error| Error::Value(error.to_string()))?;
    Ok(newlines(text))
}
