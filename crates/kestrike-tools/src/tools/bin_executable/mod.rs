//! Prints the executable path of one bin target from Cargo's JSON messages on standard input.
//! `-h` or `--help` as the one word prints the help text and reads no input.

use std::ffi::OsString;
use std::io::{self, BufRead, Read};
use std::path::Path;

use crate::json::{self, Value};
use crate::python::type_name;
use crate::text::Text;
use crate::tools::json_field::document::{Stop, finish};

pub const NAME: &str = "bin-executable";

pub const USAGE: &str = "usage: bin-executable NAME";

/// What `-h` or `--help` as the one word prints on standard output.
const HELP: &str = "usage: bin-executable NAME
Reads the JSON messages of a Cargo build on standard input and prints the executable path of
the bin target NAME. Exit 1 unless exactly one message gives that target an absolute path that
needs no escape.
";

const LINE_BYTES: u64 = 1 << 20;

#[cfg(test)]
mod tests;

fn unread(reason: String) -> Stop {
    Stop {
        code: 2,
        stdout: String::new(),
        stderr: reason,
        named: true,
    }
}

fn line(input: &mut impl BufRead, number: u64) -> Result<Option<String>, Stop> {
    let mut bytes = Vec::new();
    let read = input
        .by_ref()
        .take(LINE_BYTES + 1)
        .read_until(b'\n', &mut bytes)
        .map_err(|error| unread(format!("standard input: {error}")))?;
    if read == 0 {
        return Ok(None);
    }
    if bytes.last() != Some(&b'\n') {
        let ending = if read as u64 > LINE_BYTES {
            format!("holds more than {LINE_BYTES} bytes")
        } else {
            "ends with no line feed".to_owned()
        };
        return Err(unread(format!("standard input: line {number} {ending}")));
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| unread(format!("standard input: line {number} is no UTF-8")))
}

fn plain(path: &Text) -> bool {
    let escaped = |code: u32| code < 0x20 || code == u32::from(b'"') || code == u32::from(b'\\');
    path.to_str().is_some_and(|path| path.starts_with('/')) && !path.code_points().any(escaped)
}

fn executable(text: &str, number: u64, name: &Text) -> Result<Option<Text>, Stop> {
    let refused = |reason: String| unread(format!("standard input: line {number}: {reason}"));
    let message = json::parse_unique(text.trim_end_matches('\n'))
        .map_err(|error| refused(error.to_string()))?;
    let Value::Object(message) = message else {
        return Err(refused("the message is no object".to_owned()));
    };
    if !matches!(message.get("reason"), Some(Value::String(reason)) if *reason == "compiler-artifact")
    {
        return Ok(None);
    }
    let target = match message.get("target") {
        Some(Value::Object(target)) => target,
        _ => return Err(refused("the artifact's target is no object".to_owned())),
    };
    let (Some(Value::Array(kinds)), Some(Value::String(named))) =
        (target.get("kind"), target.get("name"))
    else {
        return Err(refused(
            "the artifact's target holds no list of kinds or no name that is a string".to_owned(),
        ));
    };
    let binary = matches!(kinds.as_slice(), [Value::String(kind)] if *kind == "bin");
    if !binary || named != name {
        return Ok(None);
    }
    match message.get("executable") {
        Some(Value::String(path)) => Ok(Some(path.clone())),
        Some(Value::Null) | None => Ok(None),
        Some(other) => Err(refused(format!(
            "the executable of {} is a {}",
            name.repr(),
            type_name(other)
        ))),
    }
}

/// Returns the one executable path in `input` of the bin target that `args` names, with a line feed.
/// A help word, `-h` or `--help`, names no bin target: `answer` returns [`HELP`] for it ahead of the
/// first read of `input`, so a start that asks for help at a terminal does not wait there.
///
/// # Errors
///
/// Returns a `Stop` with code 2 on a usage error or a refused line, and with code 1 unless exactly one
/// path matches.
pub fn answer(args: &[OsString], mut input: impl BufRead) -> Result<String, Stop> {
    let [name] = args else {
        return Err(Stop::exit(2, &format!("{NAME}: {USAGE}")));
    };
    if name == "-h" || name == "--help" {
        return Ok(HELP.to_owned());
    }
    let name = Text::from_os(name);
    let mut found: Option<Text> = None;
    let mut count: u64 = 0;
    let mut number: u64 = 0;
    loop {
        number = number.saturating_add(1);
        let Some(text) = line(&mut input, number)? else {
            break;
        };
        if !text.starts_with('{') {
            continue;
        }
        if let Some(path) = executable(&text, number, &name)?.filter(plain) {
            count = count.saturating_add(1);
            found.get_or_insert(path);
        }
    }
    match (count, found.as_ref().and_then(Text::to_str)) {
        (1, Some(path)) => Ok(format!("{path}\n")),
        _ => Err(Stop::refused(format!(
            "read {count} absolute paths of the bin target {} with no escape, not one",
            name.repr()
        ))),
    }
}

pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    finish(NAME, || answer(args, io::stdin().lock()))
}
