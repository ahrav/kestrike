//! What the lane tools share of a Python program's reads and endings. A JSON value stands for the
//! Python value `json.load` gives for it, as [`crate::python`] states, and each read refuses what
//! the Python expression of its doc comment raises on. A refusal is a [`Stop`] of exit 1 whose
//! reason [`finish`] writes as one line on standard error behind the tool's name.

use std::borrow::Cow;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use crate::json::{self, Object, Value};
use crate::python::{iterated, str_3_9, type_name};
use crate::python_errors::{json_decode_text, strerror, unicode_decode_text};
use crate::stream::{catch_file_size_signal, emit};
use crate::text::{Text, push_backslashed};

/// How a program ends other than by returning its standard output.
#[derive(Debug, PartialEq, Eq)]
pub struct Stop {
    pub code: u8,
    /// The text written to standard output ahead of the end.
    pub stdout: String,
    /// The text for standard error: whole lines where `named` is false, and a reason without
    /// its line feed where `named` is true.
    pub stderr: String,
    /// Whether [`finish`] writes `stderr` as `<tool>: <stderr>` and a line feed.
    pub named: bool,
}

impl Stop {
    /// A refused read or value: exit 1 with `reason` behind the tool's name on standard error.
    pub fn refused(reason: impl Into<String>) -> Self {
        Self {
            code: 1,
            stdout: String::new(),
            stderr: reason.into(),
            named: true,
        }
    }

    /// An ending the program states itself: `code`, with `line` and a line feed on standard
    /// error as they stand, or with nothing there for an empty `line`.
    pub fn exit(code: u8, line: &str) -> Self {
        let stderr = if line.is_empty() {
            String::new()
        } else {
            format!("{line}\n")
        };
        Self {
            code,
            stdout: String::new(),
            stderr,
            named: false,
        }
    }

    /// The same ending behind `stdout` on standard output.
    #[must_use]
    pub fn after(mut self, stdout: String) -> Self {
        self.stdout = stdout;
        self
    }
}

/// Python's `json.load(open(path))` under a UTF-8 locale.
///
/// # Errors
///
/// `load` refuses a path that holds a NUL byte, a file that cannot be opened or read, bytes that
/// are no UTF-8 and a text [`json::parse`] refuses, each with the path in its reason.
pub fn load(path: &OsStr) -> Result<Value, Stop> {
    parse(&read(path)?, &Path::new(path).display().to_string())
}

/// Python's `open(path).read()` under a UTF-8 locale, with each line end left as the file holds it.
///
/// # Errors
///
/// `read` refuses what [`load`] refuses of the path and the bytes.
pub fn read(path: &OsStr) -> Result<String, Stop> {
    let shown = Path::new(path).display();
    if path.as_bytes().contains(&0) {
        return Err(Stop::refused(format!("{shown}: embedded null byte")));
    }
    decoded(path, fs::read(path))
}

/// # Errors
///
/// `decoded` returns a `Stop` on a read error or invalid UTF-8.
pub fn decoded(path: &OsStr, bytes: io::Result<Vec<u8>>) -> Result<String, Stop> {
    let shown = Path::new(path).display();
    let bytes = bytes.map_err(|error| Stop::refused(read_error(&shown, &error)))?;
    String::from_utf8(bytes).map_err(|error| {
        let reason = unicode_decode_text(error.as_bytes()).unwrap_or_else(|| error.to_string());
        Stop::refused(format!("{shown}: {reason}"))
    })
}

pub fn read_error(shown: &impl std::fmt::Display, error: &io::Error) -> String {
    match error.raw_os_error() {
        Some(code) => format!("{shown}: [Errno {code}] {}", strerror(code)),
        None => format!("{shown}: {error}"),
    }
}

/// Python's `json.loads(text)`; `what` names the text in a refusal.
///
/// # Errors
///
/// `parse` refuses a text [`json::parse`] refuses, with the decode message Python gives for it
/// where it has one.
pub fn parse(text: &str, what: &str) -> Result<Value, Stop> {
    json::parse(text).map_err(|error| {
        let reason = json_decode_text(text, &error).unwrap_or_else(|| error.to_string());
        Stop::refused(format!("{what}: {reason}"))
    })
}

/// Python's `value[key]` for a text key.
///
/// # Errors
///
/// `member` refuses an object without `key`, and every value that is no object: a list and a
/// string take no text index, and a number, a boolean and null take none at all.
pub fn member<'v>(value: &'v Value, key: &Text) -> Result<&'v Value, Stop> {
    match value {
        Value::Object(object) => object
            .get_text(key)
            .ok_or_else(|| Stop::refused(format!("no member {}", key.repr()))),
        other => Err(Stop::refused(format!(
            "the member {} of a {}",
            key.repr(),
            type_name(other)
        ))),
    }
}

/// Python's `value[a][b]` for `keys` of `a` and `b`.
///
/// # Errors
///
/// `members` returns the first refusal of [`member`].
pub fn members<'v>(value: &'v Value, keys: &[&str]) -> Result<&'v Value, Stop> {
    keys.iter()
        .try_fold(value, |value, key| member(value, &Text::from(*key)))
}

/// Python's `value.get(key)`.
///
/// # Errors
///
/// `get` refuses a value that is no object, which has no such method.
pub fn get<'v>(value: &'v Value, key: &str) -> Result<Option<&'v Value>, Stop> {
    Ok(object(value, &format!("the member {key:?}"))?.get(key))
}

/// The object `value` is; `of` names what the caller reads of it.
///
/// # Errors
///
/// `object` refuses a value that is no object.
pub fn object<'v>(value: &'v Value, of: &str) -> Result<&'v Object, Stop> {
    match value {
        Value::Object(object) => Ok(object),
        other => Err(Stop::refused(format!("{of} of a {}", type_name(other)))),
    }
}

/// The items a Python iteration of `value` gives: a list's items, an object's keys and a
/// string's characters; `what` names the value in a refusal.
///
/// # Errors
///
/// `iterate` refuses a number, a boolean and null, which Python cannot iterate.
pub fn iterate<'v>(value: &'v Value, what: &str) -> Result<Cow<'v, [Value]>, Stop> {
    iterated(value).ok_or_else(|| {
        Stop::refused(format!(
            "{what} is a {}, which holds no items",
            type_name(value)
        ))
    })
}

/// The text of the string `value`; `what` names the value in a refusal.
///
/// # Errors
///
/// `string` refuses a value that is no string.
pub fn string<'v>(value: &'v Value, what: &str) -> Result<&'v Text, Stop> {
    match value {
        Value::String(text) => Ok(text),
        other => Err(Stop::refused(format!(
            "{what} is a {}, not a string",
            type_name(other)
        ))),
    }
}

/// Python's `separator.join(value)`: the items [`iterate`] gives, each a string, with
/// `separator` between each two; `what` names the value in a refusal.
///
/// # Errors
///
/// `join` refuses what [`iterate`] refuses, and an item that is no string.
pub fn join(separator: &str, value: &Value, what: &str) -> Result<Text, Stop> {
    let items = iterate(value, what)?;
    let mut texts = Vec::with_capacity(items.len());
    for (at, item) in items.iter().enumerate() {
        texts.push(string(item, &format!("item {at} of {what}"))?);
    }
    Ok(Text::join(separator, texts))
}

/// Python's `print(*values, sep=separator)` onto `out`, each value as [`str_3_9`] gives it.
///
/// # Errors
///
/// `print` refuses a value whose text holds a lone surrogate, which UTF-8 cannot encode, and
/// leaves on `out` the values ahead of it with their separators, as a stream that takes each
/// value in a write of its own does.
pub fn print(out: &mut String, values: &[&Value], separator: &str) -> Result<(), Stop> {
    for (at, value) in values.iter().enumerate() {
        if at > 0 {
            out.push_str(separator);
        }
        out.push_str(&shown(value)?);
    }
    out.push('\n');
    Ok(())
}

/// The standard output of a program whose `body` appends each line it prints to its argument.
///
/// # Errors
///
/// `printing` returns the body's [`Stop`] behind the text the body appended ahead of it.
pub fn printing(body: impl FnOnce(&mut String) -> Result<(), Stop>) -> Result<String, Stop> {
    let mut out = String::new();
    match body(&mut out) {
        Ok(()) => Ok(out),
        Err(stop) => Err(stop.after(out)),
    }
}

/// The text `print(value)` writes ahead of its line feed on a UTF-8 stream: a string as it
/// stands and every other value as Python 3.9's `str` gives it.
///
/// # Errors
///
/// `shown` refuses a text that holds a lone surrogate, which UTF-8 cannot encode.
pub fn shown(value: &Value) -> Result<String, Stop> {
    utf8(&str_3_9(value))
}

/// `text` as Python writes it to standard error: each lone surrogate as its `\udXXX` escape.
pub fn backslashed(text: &Text) -> String {
    let mut out = String::new();
    for code in text.code_points() {
        push_backslashed(code, &mut out);
    }
    out
}

/// # Errors
///
/// `utf8` refuses a text that holds a lone surrogate, which UTF-8 cannot encode.
pub fn utf8(text: &Text) -> Result<String, Stop> {
    text.to_str().map(str::to_owned).ok_or_else(|| {
        Stop::refused(format!(
            "{} holds a surrogate that UTF-8 cannot encode",
            text.repr()
        ))
    })
}

/// `finish` returns the exit code of the program `name` that ends as `program` does: 0 behind an
/// `Ok` text on standard output, and a [`Stop`]'s code behind its two texts. A write that fails
/// on either stream turns the code into 120, the code Python gives a failed flush of standard
/// output at its exit. `finish` catches SIGXFSZ ahead of the program, so a write past the soft
/// file size limit fails as a write, and returns 2 behind one line on standard error where the
/// signal cannot be caught.
pub fn finish(name: &str, program: impl FnOnce() -> Result<String, Stop>) -> u8 {
    let stderr = io::stderr();
    if let Err(error) = catch_file_size_signal() {
        let line = format!("{name}: SIGXFSZ cannot be caught: {error}\n");
        return emit(stderr.as_fd(), &line).map_or(120, |()| 2);
    }
    let stop = match program() {
        Ok(stdout) => Stop::exit(0, "").after(stdout),
        Err(stop) => stop,
    };
    let words = if stop.named {
        format!("{name}: {}\n", stop.stderr)
    } else {
        stop.stderr
    };
    let written =
        emit(io::stdout().as_fd(), &stop.stdout).and_then(|()| emit(stderr.as_fd(), &words));
    written.map_or(120, |()| stop.code)
}
