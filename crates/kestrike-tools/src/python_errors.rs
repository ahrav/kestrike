//! The texts Python 3.9 gives three of its exceptions, for a tool that prints what a script printed: an
//! `OSError` of an error number and a file name, a `json.JSONDecodeError` of `json.loads` over a `str`,
//! and the `UnicodeDecodeError` of a strict UTF-8 decode.

use std::io;

use crate::json::{self, Value};
use crate::python::repr_3_9;
use crate::text::Text;

/// `os_error_class` is the name of the class Python 3 raises for an `OSError` of the error number
/// `code`: the subclass its table maps the number to, else `OSError`.
pub fn os_error_class(code: i32) -> &'static str {
    match code {
        libc::EAGAIN | libc::EALREADY | libc::EINPROGRESS => "BlockingIOError",
        libc::ECHILD => "ChildProcessError",
        libc::EPIPE | libc::ESHUTDOWN => "BrokenPipeError",
        libc::ECONNABORTED => "ConnectionAbortedError",
        libc::ECONNREFUSED => "ConnectionRefusedError",
        libc::ECONNRESET => "ConnectionResetError",
        libc::EEXIST => "FileExistsError",
        libc::ENOENT => "FileNotFoundError",
        libc::EISDIR => "IsADirectoryError",
        libc::ENOTDIR => "NotADirectoryError",
        libc::EINTR => "InterruptedError",
        libc::EACCES | libc::EPERM => "PermissionError",
        libc::ESRCH => "ProcessLookupError",
        libc::ETIMEDOUT => "TimeoutError",
        _ => "OSError",
    }
}

/// `strerror` is the system's text for the error number `code`, as `os.strerror` gives it.
pub fn strerror(code: i32) -> String {
    let shown = io::Error::from_raw_os_error(code).to_string();
    match shown.strip_suffix(&format!(" (os error {code})")) {
        Some(text) => text.to_owned(),
        None => shown,
    }
}

/// `os_error_text` is `str(error)` of the `OSError` that a failed system call on one file raises:
/// `[Errno <code>] <strerror>`, followed for a file name by `: ` and the name's `repr`.
pub fn os_error_text(code: i32, filename: Option<&Text>) -> String {
    let mut text = format!("[Errno {code}] {}", strerror(code));
    if let Some(name) = filename {
        text.push_str(": ");
        text.push_str(&repr_3_9(&Value::String(name.clone())));
    }
    text
}

/// `json_decode_text` is `str(error)` of the `json.JSONDecodeError` that `json.loads(text)` raises
/// where [`json::parse`] and its siblings refuse `text` with `error`: the message, then
/// `: line <l> column <c> (char <p>)` with the position counted in code points. It gives `None` for an
/// error with no decode message in Python: nesting or an integer past the reader's bounds, and the
/// refusal of [`json::member_spans`].
pub fn json_decode_text(text: &str, error: &json::Error) -> Option<String> {
    let at = error.offset();
    let (message, byte) = match error.reason() {
        "expected a value" if at == 0 && text.starts_with('\u{feff}') => {
            ("Unexpected UTF-8 BOM (decode using utf-8-sig)", 0)
        }
        "expected a value" => ("Expecting value", at),
        "expected a digit" => ("Expecting value", at.checked_sub(1)?),
        "expected a key" => ("Expecting property name enclosed in double quotes", at),
        "expected ':'" => ("Expecting ':' delimiter", at),
        "expected ',' or ']'" | "expected ',' or '}'" => ("Expecting ',' delimiter", at),
        "text after the value" => ("Extra data", at),
        "a control character in a string" => ("Invalid control character at", at),
        "an invalid escape" => ("Invalid \\escape", at.checked_sub(1)?),
        "an invalid \\u escape" => ("Invalid \\uXXXX escape", at),
        "an unterminated string" => unterminated(text.as_bytes()),
        _ => return None,
    };
    let before = text.as_bytes().get(..byte)?;
    let points = |bytes: &[u8]| bytes.iter().filter(|&&byte| byte & 0xc0 != 0x80).count();
    let position = points(before);
    let (line, column) = match before.iter().rposition(|&byte| byte == b'\n') {
        Some(feed) => (
            before.iter().filter(|&&byte| byte == b'\n').count() + 1,
            position - points(&before[..feed]),
        ),
        None => (1, position + 1),
    };
    Some(format!(
        "{message}: line {line} column {column} (char {position})"
    ))
}

/// `unterminated` gives Python's message and byte position for a document whose last string runs to
/// the end of `text`. Python names the string's opening quote, except where the string ends with a
/// whole `\uXXXX` escape: its scanner requires a character behind the four digits and names the
/// escape's `u`.
fn unterminated(text: &[u8]) -> (&'static str, usize) {
    let (mut at, mut opened, mut last) = (0, None, None);
    while at < text.len() {
        match (opened, text[at]) {
            (None, b'"') => (opened, last) = (Some(at), None),
            (Some(_), b'"') => opened = None,
            (Some(_), b'\\') => {
                last = Some(at);
                at += 1;
            }
            _ => {}
        }
        at += 1;
    }
    match last {
        Some(escape) if text.get(escape + 1) == Some(&b'u') && escape + 6 == text.len() => {
            ("Invalid \\uXXXX escape", escape + 1)
        }
        _ => ("Unterminated string starting at", opened.unwrap_or(0)),
    }
}

/// `unicode_decode_text` is `str(error)` of the `UnicodeDecodeError` that `bytes.decode('utf-8')`
/// raises on `bytes`, or `None` for UTF-8: `'utf-8' codec can't decode byte 0x<xx> in position <p>:
/// <reason>`, or `bytes in position <p>-<q>` where the refused sequence holds more than one byte.
pub fn unicode_decode_text(bytes: &[u8]) -> Option<String> {
    let error = std::str::from_utf8(bytes).err()?;
    let start = error.valid_up_to();
    let (length, reason) = match error.error_len() {
        None => (bytes.len() - start, "unexpected end of data"),
        Some(1) if matches!(bytes[start], 0x80..=0xc1 | 0xf5..=0xff) => (1, "invalid start byte"),
        Some(length) => (length, "invalid continuation byte"),
    };
    let place = if length == 1 {
        format!("byte 0x{:02x} in position {start}", bytes[start])
    } else {
        format!("bytes in position {start}-{}", start + length - 1)
    };
    Some(format!("'utf-8' codec can't decode {place}: {reason}"))
}

#[cfg(test)]
#[path = "python_errors_tests.rs"]
mod tests;
