//! The expected text of a red base, searched in a leg's attempt output outside the lines libtest and the
//! panic hook print around a failure.
//!
//! Lines split at LF alone. A line, less one final CR, is framing when it matches one of [`FRAMING`] as a whole, with `TEST` standing for the test ID as literal text, `.` for any byte and `\s` for
//! [`classes::SPACE`]. A backtrace runs from a line that opens with `stack backtrace:` through each next
//! line that opens with a space. Each framing and backtrace line becomes one NUL, which no argument holds,
//! so a match of the expected text lies within one run of adjacent kept lines.
//!
//! A header, one of [`QUOTED`] and a test ID of one byte or more that runs to the line's end less one
//! final CR, opens a quoted block: each next line that opens with [`QUOTE`] and holds a `QUOTE` behind
//! each line break of [`is_line_break`](crate::text::is_line_break) inside it, one final CR aside. A
//! quoted line is read as its text less each of those `QUOTE`s, with `TEST` standing for the ID its
//! header names, and a backtrace ends at each edge of the block. The header becomes one NUL and one
//! more NUL stands ahead of the first line behind the block, so a match lies inside one block or
//! outside every block. A quoted line whose text is a header opens no block, and a line that opens
//! with `QUOTE` outside a block is read whole. Each header compiles the shapes for its ID, of
//! [`NAMED`] bytes at most.
//!
//! Attempt output decodes as UTF-8 with each byte outside it kept as a lone surrogate, the decoding of
//! option values and paths on a host whose filesystem encoding is UTF-8. While one stream is unframed,
//! its bytes, one decoded text for each of its lines and the joined copy stand in memory together, beside
//! the leg's artifact and its other stream.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;

use regex::bytes::{Regex, RegexBuilder};

use super::evidence::Readings;
use super::options::Options;
use crate::classes;
use crate::text::Text;

/// `unframed` retains libtest's `running N tests (shuffle seed: S)` header under `--shuffle`.
pub const FRAMING: [&str; 13] = [
    r"running \d+ tests?",
    r"test TEST( - should panic)? \.\.\. .*",
    r"FAILED",
    r"test result: .*",
    r"failures:",
    r"successes:",
    r"---- TEST std(out|err) ----",
    r"\s*TEST",
    r"thread '.*' (\(\d+\) )?panicked at .*:\d+:\d+:",
    r"note: (run with .*|Some details .*|panic did not contain expected string|expected panic with string value,)",
    r"\s*panic message: .*",
    r"\s*expected substring: .*",
    r"\s*found non-string value: .*",
];

pub const QUOTE: &str = "| ";

/// A header is one of these and the test ID behind it. Their order is the order of
/// [`STREAMS`](super::evidence::STREAMS).
pub const QUOTED: [&str; 2] = ["quoted stdout of ", "quoted stderr of "];

/// The longest test ID, in bytes of a [`Text`]'s encoding, whose header gives its block the shapes of
/// that ID. Every quoted line of a block with a longer ID becomes a NUL.
pub const NAMED: usize = 4096;

fn literal(text: &[u8]) -> String {
    text.iter().map(|byte| format!(r"\x{byte:02x}")).collect()
}

fn compiled(pattern: &str) -> Regex {
    RegexBuilder::new(&format!("(?s-u)^(?:{pattern})$"))
        .size_limit(usize::MAX)
        .build()
        .unwrap_or_else(|error| panic!("the framing shapes compile: {error}"))
}

/// Every shape runs with `.` as any byte of a [`Text`]'s encoding; `\d` and `\s` keep their Unicode
/// classes. The compiled program grows with the length of `test`. Its size limit is lifted, so a test ID
/// as long as one command-line argument compiles; the count of states the engine can number still bounds
/// the pattern.
fn framing(test: &Text) -> Regex {
    let test = literal(test.as_bytes());
    let shapes: Vec<String> = FRAMING
        .iter()
        .map(|shape| {
            let shape = shape
                .replace(r"\d", r"(?u:\d)")
                .replace(r"\s", &format!("(?u:{})", classes::SPACE));
            format!("(?:{})", shape.replace("TEST", &test))
        })
        .collect();
    compiled(&shapes.join("|"))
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

fn unframed_by(own: &Regex, output: &[u8]) -> Text {
    let nul = Text::from("\0");
    let mut kept = Vec::new();
    let mut backtrace = false;
    let mut block: Option<Regex> = None;
    for line in output.split(|&byte| byte == b'\n') {
        let mut line = Text::from_os(OsStr::from_bytes(line));
        if block.is_some() {
            match unquoted(&line) {
                Some(text) => line = text,
                None => {
                    block = None;
                    backtrace = false;
                    kept.push(nul.clone());
                }
            }
        }
        if block.is_none()
            && let Some(test) = named(&line)
        {
            block = Some(if test.as_bytes().len() > NAMED {
                compiled(".*")
            } else {
                framing(&test)
            });
            backtrace = false;
            kept.push(nul.clone());
            continue;
        }
        let bytes = line.as_bytes();
        let body = bytes.strip_suffix(b"\r").unwrap_or(bytes);
        backtrace = body.starts_with(b"stack backtrace:") || (backtrace && body.starts_with(b" "));
        let shapes = block.as_ref().unwrap_or(own);
        kept.push(if backtrace || shapes.is_match(body) {
            nul.clone()
        } else {
            line
        });
    }
    Text::join("\n", &kept)
}

pub fn unframed(output: &[u8], test: &Text) -> Text {
    unframed_by(&framing(test), output)
}

/// The streams read whose output, unframed for `options.test`, holds `options.expect`, in the order of
/// [`STREAMS`](super::evidence::STREAMS).
pub(super) fn expect_streams(readings: &Readings, options: &Options) -> Vec<&'static str> {
    let framing = framing(&options.test);
    readings
        .read()
        .filter(|(_, data)| unframed_by(&framing, data).contains(&options.expect))
        .map(|(stream, _)| stream)
        .collect()
}

#[cfg(test)]
#[path = "expected_tests.rs"]
mod tests;
