//! The expected text of a red base, searched in a leg's attempt output outside the lines libtest and the
//! panic hook print around a failure.
//!
//! Lines split at LF alone, and a line is read for one test ID, `TEST` below: the leg's own outside a
//! quoted block. A line, less one final CR, is framing when it matches one of [`FRAMING`] as a whole,
//! with `.` for any byte and `\s` for [`classes::SPACE`], or when it is `---- TEST stdout ----`,
//! `---- TEST stderr ----`, or `TEST` behind white space of `classes::SPACE` or behind none. A line that
//! opens with `test TEST ... ` or `test TEST - should panic ... ` holds libtest's opening of a result
//! line. `unframed` treats the whole line as framing when the text behind the opening is empty,
//! matches `RECORDED`, is itself a framing line, or is `stack backtrace:` whole. For other suffixes,
//! `unframed` replaces the opening with one NUL and an outcome that `APPENDED` finds at the suffix's
//! end with a second. A kept line without an opening retains an outcome at its end. A backtrace
//! starts when a line begins with `stack backtrace:`, or when the text behind an opening is
//! `stack backtrace:` whole, and continues through consecutive lines with
//! no libtest opening and a leading space. Each framing and backtrace
//! line becomes one NUL, which no argument holds, so a match of the expected text lies within one run of
//! adjacent kept lines and behind any opening on its first.
//!
//! A line that matches `FAILING` as a whole, a failing outcome on its own line, is framing on
//! standard output up to the header of `TEST`'s captured output. Behind that header it is framing
//! only once the text behind an opening of `TEST` differs from `RECORDED`. On standard error the
//! line is the test's text. The
//! stream argument to `unframed` identifies the attempt's stream; each block's header identifies
//! its stream.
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
//! After an opening, a [`QUOTED`] prefix can precede an outcome that `APPENDED` matches, as in
//! `test TEST ... quoted stdout of FAILED`. Those bytes are a header of the ID `FAILED` and also a
//! print of `quoted stdout of ` with libtest's outcome behind it. `unframed` keeps the print behind
//! one NUL, replaces the outcome with a second NUL, and opens the block of that ID.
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

use super::evidence::{Readings, STREAMS};
use super::options::Options;
use crate::classes;
use crate::text::{Text, is_line_break, is_space, no_memory};

/// `FRAMING` identifies run-level framing lines on either stream. `unframed` retains libtest's
/// `running N tests (shuffle seed: S)` header under `--shuffle`.
pub const FRAMING: [&str; 9] = [
    r"running \d+ tests?",
    r"test result: .*",
    r"failures( \(time limit exceeded\))?:",
    r"successes:",
    PANICKED,
    r"note: (run with .*|Some details .*|panic did not contain expected string|expected panic with string value,)",
    r"\s*panic message: .*",
    r"\s*expected substring: .*",
    r"\s*found non-string value: .*",
];

/// The line by which the standard panic hook opens a panic: the thread's name, its number from some
/// releases on, and the place.
const PANICKED: &str = r"thread '.*' (\(\d+\) )?panicked at .*:\d+:\d+:";

/// libtest uses `MEDIAN` as the minimum field width of the right-aligned median.
const MEDIAN: usize = 14;

/// `numbers` pairs each benchmark number pattern with its match length in bytes, or with `None`
/// when the leading group matches one or more digits with no upper bound. The last group is
/// `1000.00` when rounding to two decimals carries out of it.
fn numbers() -> Vec<(String, Option<usize>)> {
    let mut numbers = vec![
        (r"[0-9]\.[0-9]{2}".to_owned(), Some(4)),
        (r"[1-9][0-9]\.[0-9]{2}".to_owned(), Some(5)),
        (r"[1-9][0-9]{2}\.[0-9]{2}".to_owned(), Some(6)),
        (r"1000\.00".to_owned(), Some(7)),
    ];
    for (last, length) in [(r"[0-9]{3}\.[0-9]{2}", 6), (r"1000\.00", 7)] {
        for first in 1..=3 {
            let lead = format!("[1-9][0-9]{{{}}}", first - 1);
            numbers.push((format!("{lead},{last}"), Some(first + 1 + length)));
            numbers.push((
                format!("{lead},[0-9]{{3}},{last}"),
                Some(first + 5 + length),
            ));
        }
        numbers.push((format!("[1-9][0-9]*(,[0-9]{{3}}){{2}},{last}"), None));
    }
    numbers
}

/// `sampled` returns the pattern behind the word `bench`: a colon, one space, the median in a
/// field of at least [`MEDIAN`] columns, the spread, and an optional positive integer throughput
/// in MB/s.
fn sampled() -> String {
    let numbers = numbers();
    let medians: Vec<String> = numbers
        .iter()
        .map(|(number, length)| {
            let pad = length.map_or(0, |length| MEDIAN.saturating_sub(length));
            format!("{}{number}", " ".repeat(pad))
        })
        .collect();
    let spreads: Vec<&str> = numbers.iter().map(|(number, _)| number.as_str()).collect();
    format!(
        r": ({}) ns/iter \(\+/- ({})\)( = [1-9][0-9]* MB/s)?",
        medians.join("|"),
        spreads.join("|")
    )
}

/// libtest wraps a colored word in a color selection and a reset, so [`COLOR`] counts only with
/// one [`SEQUENCE`] behind `word`. A sequence ahead of a word with none behind it is the test's
/// text.
fn colored(word: &str) -> String {
    format!("(?:{COLOR}(?:{word}){SEQUENCE}|(?:{word}))")
}

/// `ran` is the pattern of libtest's outcomes for executed tests and benchmarks. libtest colors the
/// word `bench` alone, so [`RESET`] stands between that word and its colon.
/// Under `--report-time`, libtest writes the elapsed time after `ok` and `FAILED`.
fn ran() -> String {
    let word = reported(&colored(&format!("ok|{FAILED}")));
    format!(
        "{word}|(?:({COLOR})?bench{RESET}|bench){}({SEQUENCE})*",
        sampled()
    )
}

/// Under `--report-time`, libtest appends the elapsed time to `outcome`. [`SEQUENCE`]s can precede
/// or follow the time.
fn reported(outcome: &str) -> String {
    format!("(?:{outcome})({SEQUENCE})*{TIMED}({SEQUENCE})*")
}

/// libtest writes the note for a test that ran past its time limit under `--ensure-time`.
const FAILED: &str = r"FAILED( \(time limit exceeded\))?";

/// `IGNORED` matches libtest's ignored-test outcome, including any reason from `#[ignore]`.
const IGNORED: &str = r"ignored(, (?u:.*))?";

/// `TIMED` matches the time libtest writes behind an outcome under `--report-time`.
const TIMED: &str = r"( <(0|[1-9][0-9]*)\.[0-9]{3}s>)?";

/// libtest writes one color selection ahead of a colored word. `COLOR` takes a sequence with a
/// nonzero parameter as that selection.
const COLOR: &str = concat!(
    r"(?:\x1b\[|\xed\xb2\x9b)(?:[0-9]*;)*",
    r"0*(?:[1-9]|1[1-9]|2[0-9]|3[0-8]|4[0-8]|[5-9][0-9]|[1-9][0-9]{2,})(?:;[0-9]*)*m",
);

/// `SEQUENCE` matches one terminal sequence after an outcome or around its reported time,
/// including a trailing Shift In byte (`\x0f`) on a reset.
const SEQUENCE: &str = r"(?:\x1b(\[0?m(\x0f(\$<2>)?)?|\[[0-9;]*m|\(B)|\xed\xb2\x9b[0-9;]*m)";

/// `RESET` matches a terminal's `sgr0` sequence, which libtest emits after a colored word.
const RESET: &str = concat!(
    r"(\x1b\(B\x1b\[m|\x1b\[0?m\x1b\(B|\x1b\[0?m(\x0f(\$<2>)?)?|\x1b\[0;10m",
    r"|\xed\xb2\x9b0m(\x1b\(B)?)",
);

pub const QUOTE: &str = "| ";

/// A header is one of these and the test ID behind it. Their order is the order of
/// [`STREAMS`](super::evidence::STREAMS).
pub const QUOTED: [&str; 2] = ["quoted stdout of ", "quoted stderr of "];

/// The longest test ID, in bytes of a [`Text`]'s encoding, whose header gives its block the lines of
/// that ID. Every quoted line of a block with a longer ID becomes a NUL.
pub const NAMED: usize = 4096;

/// When a header appears inside `NESTED` open blocks, each quoted line in the new block becomes a
/// NUL.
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
    classes::compiled_bytes(&format!("(?s-u)^(?:{})$", shapes.join("|")))
}

/// `UNNAMED` matches a line when a [`FRAMING`] entry spans the entire line.
static UNNAMED: LazyLock<Regex> = LazyLock::new(|| compiled(&FRAMING));

static PANICKING: LazyLock<Regex> = LazyLock::new(|| compiled(&[PANICKED]));

/// `FAILING` matches a failing outcome on its own line, including any `--report-time` suffix. With
/// one test thread, libtest prints the outcome on its own line when test output behind the result
/// line's opening ends in a line break.
static FAILING: LazyLock<Regex> = LazyLock::new(|| compiled(&[&reported(&colored(FAILED))]));

/// `RECORDED` matches a complete libtest outcome: one of [`ran`], or an ignored test's.
static RECORDED: LazyLock<Regex> =
    LazyLock::new(|| compiled(&[&format!("{}|{}({SEQUENCE})*", ran(), colored(IGNORED))]));

/// `APPENDED` finds an outcome of [`ran`] at the end of a text.
static APPENDED: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled_bytes(&format!("(?s-u)(?:{})$", ran())));

/// `body` returns `line` less one final CR.
fn body(line: &Text) -> &[u8] {
    let bytes = line.as_bytes();
    bytes.strip_suffix(b"\r").unwrap_or(bytes)
}

/// The length of the opening of `body` where it opens with `test TEST ... ` or
/// `test TEST - should panic ... ` for the ID `test`, which libtest writes ahead of a test's outcome.
pub(crate) fn opening(body: &[u8], test: &[u8]) -> Option<usize> {
    let rest = body.strip_prefix(b"test ")?.strip_prefix(test)?;
    let rest = rest.strip_prefix(b" - should panic").unwrap_or(rest);
    let rest = rest.strip_prefix(b" ... ")?;
    Some(body.len() - rest.len())
}

/// Whether `body` is the header libtest writes ahead of the captured output of the ID `test`.
pub(crate) fn heads(body: &[u8], test: &[u8]) -> bool {
    let stream = body
        .strip_prefix(b"---- ")
        .and_then(|rest| rest.strip_prefix(test));
    stream.is_some_and(|rest| rest == b" stdout ----" || rest == b" stderr ----")
}

/// Whether `body` is the line by which the standard panic hook opens a panic's message.
pub(crate) fn panics(body: &[u8]) -> bool {
    PANICKING.is_match(body)
}

/// `names` matches `body` against two libtest formats for the exact ID `test`: a captured stdout or
/// stderr header, or a failed-test list entry with optional UTF-8 indentation from
/// [`classes::SPACE`].
fn names(body: &[u8], test: &[u8]) -> bool {
    if heads(body, test) {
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
    let one_line = test.code_points().all(|code| !is_line_break(code));
    (!test.is_empty() && one_line).then_some(test)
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

/// The reading state at one depth: the output outside every block, or one open block.
struct Level {
    /// `Some(id)` selects the test ID for this level; `None` maps each line to a NUL.
    test: Option<Text>,
    /// This level's lines are standard output, the stream libtest writes its outcomes to.
    stdout: bool,
    /// The reader has seen a captured-output header for this level's test ID.
    captured: bool,
    /// The reader has seen an opening for this level's test ID with text that differs from
    /// libtest's whole record.
    uncaptured: bool,
}

impl Level {
    fn new(test: Option<Text>, stdout: bool) -> Self {
        Self {
            test,
            stdout,
            captured: false,
            uncaptured: false,
        }
    }

    /// On stdout, the reader classifies a [`FAILING`] match after a captured-output header as
    /// outcome framing only when `uncaptured` is set.
    fn fails(&self) -> bool {
        self.stdout && (self.uncaptured || !self.captured)
    }
}

/// Returns LF-joined searchable text for `test` on `stream`.
pub fn unframed(output: &[u8], test: &Text, stream: &str) -> Text {
    let nul = Text::from("\0");
    let mut kept = Vec::new();
    let mut backtrace = false;
    let mut printed_header = None;
    // The output outside every block, then the open blocks, the outermost first.
    let mut open = vec![Level::new(Some(test.clone()), stream == STREAMS[0])];
    for line in output.split(|&byte| byte == b'\n') {
        let mut line = Text::from_os(OsStr::from_bytes(line));
        let mut quoted = 1;
        while quoted < open.len()
            && let Some(text) = unquoted(&line)
        {
            line = text;
            quoted += 1;
        }
        if let Some(header) = printed_header.take()
            && quoted == open.len()
        {
            kept[header] = nul.clone();
        }
        if quoted < open.len() {
            kept.extend(open.drain(quoted..).map(|_| nul.clone()));
            backtrace = false;
        }
        let level = &open[quoted - 1];
        let Some(read) = level.test.as_ref().map(Text::as_bytes) else {
            kept.push(nul.clone());
            continue;
        };
        let opened = opening(body(&line), read);
        if let Some(end) = opened {
            let mut rest = Text::new();
            rest.push_range(&line, end..line.as_bytes().len());
            line = rest;
        }
        let header = named(&line);
        let text = body(&line);
        let traced = match opened {
            Some(_) => text == b"stack backtrace:",
            None => text.starts_with(b"stack backtrace:") || (backtrace && text.starts_with(b" ")),
        };
        backtrace = header.is_none() && traced;
        let outcome = opened
            .and_then(|_| APPENDED.find(text))
            .map(|record| record.start());
        let prefixed = header.is_some()
            && QUOTED
                .iter()
                .any(|open| text.starts_with(open.as_bytes()) && outcome == Some(open.len()));
        let whole = opened.is_some() && (outcome == Some(0) || RECORDED.is_match(text));
        let recorded = whole || (opened.is_some() && text.is_empty());
        let printed = opened.is_some() && !whole;
        let headed = heads(text, read);
        let framing = (header.is_some() && !prefixed)
            || backtrace
            || recorded
            || UNNAMED.is_match(text)
            || (level.fails() && FAILING.is_match(text))
            || names(text, read);
        let block = header.map(|inner| (inner, text.starts_with(QUOTED[0].as_bytes())));
        let appended = outcome.unwrap_or(text.len());
        kept.push(if framing {
            nul.clone()
        } else if opened.is_some() {
            let ended = appended < text.len();
            let end = line.as_bytes().len() - text.len();
            let mut rest = Text::new();
            rest.try_reserve(1 + appended + usize::from(ended) + end)
                .unwrap_or_else(no_memory);
            rest.push_text(&nul);
            rest.push_range(&line, 0..appended);
            if ended {
                rest.push_text(&nul);
            }
            rest.push_range(&line, text.len()..line.as_bytes().len());
            rest
        } else {
            line
        });
        if prefixed && !framing {
            printed_header = Some(kept.len() - 1);
        }
        let level = &mut open[quoted - 1];
        level.captured |= headed;
        level.uncaptured |= printed;
        if let Some((inner, stdout)) = block {
            let read = inner.as_bytes().len() <= NAMED && open.len() <= NESTED;
            open.push(Level::new(read.then_some(inner), stdout));
        }
    }
    Text::join("\n", &kept)
}

/// The streams read whose output, unframed for `options.test`, holds `options.expect`, in the order of
/// [`STREAMS`](super::evidence::STREAMS).
pub(super) fn expect_streams(readings: &Readings, options: &Options) -> Vec<&'static str> {
    readings
        .read()
        .filter(|(stream, data)| unframed(data, &options.test, stream).contains(&options.expect))
        .map(|(stream, _)| stream)
        .collect()
}

#[cfg(test)]
#[path = "expected_tests.rs"]
mod tests;
