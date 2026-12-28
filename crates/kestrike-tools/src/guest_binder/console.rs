use std::sync::LazyLock;

use regex::Regex;

use crate::classes;
use crate::text;

/// A line's report is the text behind the first occurrence of `PREFIX`.
pub const PREFIX: &str = "guest-binder: ";

/// The start of the second summary line of one passing test.
pub const PASSING: &str = "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured;";

/// The most counted reports a run's record keeps.
pub const REPORT_BOUND: usize = 256;

/// The most characters of console a run logs.
pub const CONSOLE_BYTES: usize = 64 << 20;

/// A read of one console line takes at most `LINE_CHARS` characters, its line feed counted among them.
pub const LINE_CHARS: usize = 64 << 10;

/// [`over_lines`] holds for a text of more than `CONSOLE_LINES` lines.
pub const CONSOLE_LINES: usize = 1 << 20;

pub static EXIT_CODE: LazyLock<Regex> = LazyLock::new(|| classes::compiled(r"\A-?[0-9]{1,3}\z"));

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The handshake: the first report whose first word is `ready`.
    Ready,
    /// A report whose first word is `exit`.
    Exit,
    /// A report that counts toward [`REPORT_BOUND`], a later `ready` and a report of no word among them.
    Report,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Ready => "ready",
            Kind::Exit => "exit",
            Kind::Report => "report",
        }
    }
}

/// `ready` holds once a handshake came before `report`.
pub fn kind(report: &str, ready: bool) -> Kind {
    match text::words(report).next() {
        Some("ready") if !ready => Kind::Ready,
        Some("exit") => Kind::Exit,
        _ => Kind::Report,
    }
}

/// A line ends behind a line feed or after [`LINE_CHARS`] characters, whichever comes first, and is
/// returned without its line feed; a line feed right behind a cut is an empty line of its own.
pub fn console_lines(text: &str) -> Vec<&str> {
    pieces(text).collect()
}

/// `over_lines` returns true when `text` holds more than [`CONSOLE_LINES`] lines of
/// [`console_lines`]. The scan stops at the first line beyond the limit.
pub fn over_lines(text: &str) -> bool {
    pieces(text).nth(CONSOLE_LINES).is_some()
}

fn pieces(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let (piece, tail) = rest.split_at(piece_end(rest));
        rest = tail;
        Some(piece.strip_suffix('\n').unwrap_or(piece))
    })
}

/// The byte length of the first line of `text`, its line feed included.
fn piece_end(text: &str) -> usize {
    for (count, (at, character)) in text.char_indices().enumerate() {
        if count == LINE_CHARS {
            return at;
        }
        if character == '\n' {
            return at + 1;
        }
    }
    text.len()
}

/// One `(kind, report)` pair for each line that holds [`PREFIX`], in the lines' order.
pub fn console_entries<'a>(lines: &[&'a str]) -> Vec<(Kind, &'a str)> {
    entries(lines.iter().copied()).collect()
}

/// The pairs of [`console_entries`], classified as they are drawn, so a caller that reads a prefix of
/// them classifies no line behind it.
fn entries<'a>(lines: impl IntoIterator<Item = &'a str>) -> impl Iterator<Item = (Kind, &'a str)> {
    let mut ready = false;
    lines.into_iter().filter_map(move |line| {
        let report = line_report(line)?;
        let found = kind(report, ready);
        ready |= found == Kind::Ready;
        Some((found, report))
    })
}

fn counted<'a>(lines: impl IntoIterator<Item = &'a str>) -> impl Iterator<Item = &'a str> {
    entries(lines).filter_map(|(found, report)| (found == Kind::Report).then_some(report))
}

pub fn line_report(line: &str) -> Option<&str> {
    line.split_once(PREFIX).map(|(_, report)| report)
}

/// `report` is a handshake, whose first word is `ready`. The facts are `report` behind its first five
/// code points, stripped of white space. White space ahead of `ready` counts among the five: one to
/// four such code points leave the end of `ready` in the facts, and five or more leave the whole word.
pub fn ready_facts(report: &str) -> &str {
    let facts = report
        .char_indices()
        .nth("ready".chars().count())
        .map_or("", |(at, _)| &report[at..]);
    text::strip_str(facts)
}

/// The exit status a well-formed `code` states. A code that [`EXIT_CODE`] matches lies within -999
/// to 999, so it parses as an `i32`.
pub fn exit_value(code: &str) -> Option<i32> {
    if EXIT_CODE.is_match(code) {
        code.parse().ok()
    } else {
        None
    }
}

pub fn exit_code(report: &str) -> &str {
    let mut words = text::words(report);
    match (words.next(), words.next(), words.next()) {
        (Some(_), Some(code), None) => code,
        _ => "",
    }
}

pub fn summary_line(line: &str) -> bool {
    line.starts_with("test result: ") || line == "running 1 test"
}

pub fn passing_summary<S: AsRef<str>>(summary: &[S]) -> bool {
    match summary {
        [first, result] => {
            first.as_ref() == "running 1 test" && result.as_ref().starts_with(PASSING)
        }
        _ => false,
    }
}

/// The reports of [`Kind::Report`], in order; a record keeps the first [`REPORT_BOUND`] of them.
pub fn console_reports<'a>(lines: &[&'a str]) -> Vec<&'a str> {
    counted(lines.iter().copied()).collect()
}

/// The first handshake's facts: `Some("")` for a handshake whose facts are empty, `None` where no
/// report is a handshake.
pub fn console_ready<'a>(lines: &[&'a str]) -> Option<&'a str> {
    first_ready(lines.iter().copied())
}

pub(super) fn first_ready<'a>(lines: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let (_, report) = entries(lines).find(|&(found, _)| found == Kind::Ready)?;
    Some(ready_facts(report))
}

/// The code of the one exit report, where [`exit_value`] reads it; `None` for no exit report, two or
/// more, or a code of another form.
pub fn console_exit(lines: &[&str]) -> Option<i32> {
    one_exit(lines.iter().copied())
}

/// A malformed first exit report decides `None` with no line behind it drawn; a well-formed one holds
/// only once every later line is drawn and none is an exit report.
pub(super) fn one_exit<'a>(lines: impl IntoIterator<Item = &'a str>) -> Option<i32> {
    let mut exits =
        entries(lines).filter_map(|(found, report)| (found == Kind::Exit).then_some(report));
    let value = exit_value(exit_code(exits.next()?))?;
    exits.next().is_none().then_some(value)
}

/// The first four lines that [`summary_line`] admits, in their order. [`passing_summary`] holds for
/// the result only where it is two lines, `running 1 test` and a line that starts with [`PASSING`].
pub fn console_summary<'a>(lines: &[&'a str]) -> Vec<&'a str> {
    lines
        .iter()
        .copied()
        .filter(|line| summary_line(line))
        .take(4)
        .collect()
}

/// Whether `lines` hold more than [`REPORT_BOUND`] reports of [`Kind::Report`].
pub fn overflowed(lines: &[&str]) -> bool {
    over_bound(lines.iter().copied())
}

pub(super) fn over_bound<'a>(lines: impl IntoIterator<Item = &'a str>) -> bool {
    counted(lines).nth(REPORT_BOUND).is_some()
}
