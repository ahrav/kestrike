//! The expected text of a red base, searched in a leg's attempt output outside the lines libtest and the
//! panic hook print around a failure.
//!
//! Lines split at LF alone, and a line is read for one test ID, `TEST` below: the leg's own outside a
//! quoted block. A line, less one final CR, is framing when it matches one of [`FRAMING`] as a whole,
//! with `.` for any byte and `\s` for [`classes::SPACE`], or when it is `---- TEST stdout ----`,
//! `---- TEST stderr ----`, or `TEST` behind white space of `classes::SPACE` or behind none. A line that
//! opens with `test TEST ... ` or `test TEST - should panic ... ` holds libtest's opening of a result
//! line: it is framing where nothing stands behind the opening or where [`OUTCOME`] matches the rest as
//! a whole. Behind an opening with any other rest, as a test that runs uncaptured on one test thread
//! prints it, the opening becomes one NUL and the rest stays. A backtrace runs from a line that opens
//! with `stack backtrace:` through each next line that opens with a space. Each framing and backtrace
//! line becomes one NUL, which no argument holds, so a match of the expected text lies within one run of
//! adjacent kept lines and behind any opening on its first.
//!
//! The shapes that hold no test ID compile once for the process. The lines that hold `TEST` are compared
//! with the ID by their bytes, in time linear in the line and the ID, so the time one line takes rests on
//! no test ID the output names.
//!
//! A header, one of [`QUOTED`] and a test ID of one byte or more that runs to the line's end less one
//! final CR, opens a quoted block: each next line that opens with [`QUOTE`] and holds a `QUOTE` behind
//! each line break of [`is_line_break`](crate::text::is_line_break) inside it, one final CR aside. A
//! quoted line is read as its text less each of those `QUOTE`s, for the ID its header names, and a
//! backtrace ends at each edge of the block. A quoted line whose text is a header opens a block inside
//! its block, as the report of a test that itself started a test again holds one: a line of the inner
//! block is quoted once for each open block. A line is read for the innermost open block it is quoted
//! for, and each open block it is not quoted for ends ahead of it. A header becomes one NUL, and one
//! more NUL stands for each block that ends, ahead of the first line behind it, so a match lies inside
//! one block and outside each block that block holds, or outside every block. A line that opens with
//! `QUOTE` outside a block is read whole.
//!
//! Every quoted line of two kinds of block becomes a NUL, a header among them, which then opens no
//! block: the block of a header whose ID is longer than [`NAMED`] bytes, and the block of a header that
//! stands inside [`NESTED`] open blocks. A line so costs at most `NESTED + 1` readings of its quotes.
//!
//! Attempt output decodes as UTF-8 with each byte outside it kept as a lone surrogate, the decoding of
//! option values and paths on a host whose filesystem encoding is UTF-8. While one stream is unframed,
//! its bytes, one decoded text for each of its lines and the joined copy stand in memory together, beside
//! the leg's artifact and its other stream.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::sync::LazyLock;

use regex::bytes::Regex;

use super::evidence::Readings;
use super::options::Options;
use crate::classes;
use crate::text::{Text, is_space};

/// The framing lines that hold no test ID. `unframed` retains libtest's
/// `running N tests (shuffle seed: S)` header under `--shuffle`.
pub const FRAMING: [&str; 10] = [
    r"running \d+ tests?",
    r"FAILED",
    r"test result: .*",
    r"failures:",
    r"successes:",
    r"thread '.*' (\(\d+\) )?panicked at .*:\d+:\d+:",
    r"note: (run with .*|Some details .*|panic did not contain expected string|expected panic with string value,)",
    r"\s*panic message: .*",
    r"\s*expected substring: .*",
    r"\s*found non-string value: .*",
];

/// What libtest writes behind the opening of a result line: the outcome, `ignored` with the reason
/// its attribute gives, or a benchmark's samples, and behind any of them the test's time under
/// `--report-time`.
pub const OUTCOME: &str =
    r"(ok|FAILED( \(time limit exceeded\))?|ignored(, .*)?|bench: .*)( <\d+\.\d{3}s>)?";

pub const QUOTE: &str = "| ";

/// A header is one of these and the test ID behind it. Their order is the order of
/// [`STREAMS`](super::evidence::STREAMS).
pub const QUOTED: [&str; 2] = ["quoted stdout of ", "quoted stderr of "];

/// The longest test ID, in bytes of a [`Text`]'s encoding, whose header gives its block the lines of
/// that ID. Every quoted line of a block with a longer ID becomes a NUL.
pub const NAMED: usize = 4096;

/// The most open blocks a header stands inside and still gives its own block the lines of its ID.
/// Every quoted line of a block whose header stands inside this many becomes a NUL.
pub const NESTED: usize = 8;

/// Every shape runs with `.` as any byte of a [`Text`]'s encoding; `\d` and `\s` keep their Unicode
/// classes. A line matches where one of `shapes` matches it as a whole.
fn compiled(shapes: &[&str]) -> Regex {
    let shapes: Vec<String> = shapes
        .iter()
        .map(|shape| {
            let shape = shape
                .replace(r"\d", r"(?u:\d)")
                .replace(r"\s", &format!("(?u:{})", classes::SPACE));
            format!("(?:{shape})")
        })
        .collect();
    Regex::new(&format!("(?s-u)^(?:{})$", shapes.join("|")))
        .unwrap_or_else(|error| panic!("the framing shapes compile: {error}"))
}

static UNNAMED: LazyLock<Regex> = LazyLock::new(|| compiled(&FRAMING));

static RECORDED: LazyLock<Regex> = LazyLock::new(|| compiled(&[OUTCOME]));

/// The length of the opening of `body` where it opens with `test TEST ... ` or
/// `test TEST - should panic ... ` for the ID `test`, which libtest writes ahead of a test's outcome.
fn opening(body: &[u8], test: &[u8]) -> Option<usize> {
    let rest = body.strip_prefix(b"test ")?.strip_prefix(test)?;
    let rest = rest.strip_prefix(b" - should panic").unwrap_or(rest);
    let rest = rest.strip_prefix(b" ... ")?;
    Some(body.len() - rest.len())
}

/// Whether `body` is one of the framing lines that hold the ID `test` whole: the header of a captured
/// stream, or the ID behind white space of [`classes::SPACE`] or behind none, as the list of failed
/// tests holds it. White space is read by code point, so a byte outside UTF-8 ahead of the ID is none.
fn names(body: &[u8], test: &[u8]) -> bool {
    let stream = body
        .strip_prefix(b"---- ")
        .and_then(|rest| rest.strip_prefix(test));
    if stream.is_some_and(|rest| rest == b" stdout ----" || rest == b" stderr ----") {
        return true;
    }
    let indent = body.strip_suffix(test).map(std::str::from_utf8);
    indent.is_some_and(|indent| {
        indent.is_ok_and(|indent| indent.chars().all(|code| is_space(code.into())))
    })
}

/// The test ID that `line` names where it is a header: the text of one byte or more behind one of
/// [`QUOTED`], less one final CR.
fn named(line: &Text) -> Option<Text> {
    let bytes = line.as_bytes();
    let body = bytes.strip_suffix(b"\r").unwrap_or(bytes);
    let open = QUOTED
        .iter()
        .find(|open| body.starts_with(open.as_bytes()))?;
    let mut test = Text::new();
    test.push_range(line, open.len()..body.len());
    (!test.is_empty()).then_some(test)
}

/// The text that `line` quotes: `line` less the [`QUOTE`] at its start and behind each line break
/// inside it, one final CR aside. It is `None` where one of those places holds no `QUOTE`.
fn unquoted(line: &Text) -> Option<Text> {
    let bytes = line.as_bytes();
    let body = bytes.strip_suffix(b"\r").unwrap_or(bytes);
    let mut text = Text::new();
    let mut end = 0;
    for part in line.line_ranges() {
        bytes[part.clone()].strip_prefix(QUOTE.as_bytes())?;
        text.push_range(line, end..part.start);
        text.push_range(line, part.start + QUOTE.len()..part.end);
        end = part.end;
    }
    if end != body.len() || body.is_empty() {
        return None;
    }
    text.push_range(line, end..bytes.len());
    Some(text)
}

/// `unframed` is `output` as an expected text is searched in it for the test `test`: each line as
/// the module's rules read it, joined by LF.
pub fn unframed(output: &[u8], test: &Text) -> Text {
    let nul = Text::from("\0");
    let mut kept = Vec::new();
    let mut backtrace = false;
    // The open blocks, the outermost first: the ID a block's lines are read for, or `None` for a
    // block whose every line becomes a NUL.
    let mut open: Vec<Option<Text>> = Vec::new();
    for line in output.split(|&byte| byte == b'\n') {
        let mut line = Text::from_os(OsStr::from_bytes(line));
        let mut quoted = 0;
        while quoted < open.len()
            && let Some(text) = unquoted(&line)
        {
            line = text;
            quoted += 1;
        }
        if quoted < open.len() {
            kept.extend(open.drain(quoted..).map(|_| nul.clone()));
            backtrace = false;
        }
        if matches!(open.last(), Some(None)) {
            kept.push(nul.clone());
            continue;
        }
        if let Some(inner) = named(&line) {
            let read = inner.as_bytes().len() <= NAMED && open.len() < NESTED;
            open.push(read.then_some(inner));
            backtrace = false;
            kept.push(nul.clone());
            continue;
        }
        let read = open.last().and_then(Option::as_ref).unwrap_or(test);
        let read = read.as_bytes();
        let bytes = line.as_bytes();
        let body = bytes.strip_suffix(b"\r").unwrap_or(bytes);
        backtrace = body.starts_with(b"stack backtrace:") || (backtrace && body.starts_with(b" "));
        let whole = backtrace || UNNAMED.is_match(body) || names(body, read);
        kept.push(match opening(body, read) {
            _ if whole => nul.clone(),
            Some(end) if end == body.len() || RECORDED.is_match(&body[end..]) => nul.clone(),
            Some(end) => {
                let mut rest = nul.clone();
                rest.push_range(&line, end..bytes.len());
                rest
            }
            None => line,
        });
    }
    Text::join("\n", &kept)
}

/// The streams read whose output, unframed for `options.test`, holds `options.expect`, in the order of
/// [`STREAMS`](super::evidence::STREAMS).
pub(super) fn expect_streams(readings: &Readings, options: &Options) -> Vec<&'static str> {
    readings
        .read()
        .filter(|(_, data)| unframed(data, &options.test).contains(&options.expect))
        .map(|(stream, _)| stream)
        .collect()
}

#[cfg(test)]
#[path = "expected_tests.rs"]
mod tests;
