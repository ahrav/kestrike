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

/// A console line longer than `LINE_CHARS` characters reads as several lines.
pub const LINE_CHARS: usize = 64 << 10;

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
    let mut lines = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let (piece, tail) = rest.split_at(piece_end(rest));
        lines.push(piece.strip_suffix('\n').unwrap_or(piece));
        rest = tail;
    }
    lines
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
    let mut ready = false;
    lines
        .iter()
        .filter_map(|line| {
            let report = line_report(line)?;
            let found = kind(report, ready);
            ready |= found == Kind::Ready;
            Some((found, report))
        })
        .collect()
}

pub fn line_report(line: &str) -> Option<&str> {
    line.split_once(PREFIX).map(|(_, report)| report)
}

/// `report` is a handshake, whose first word is `ready`.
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
    console_entries(lines)
        .into_iter()
        .filter_map(|(found, report)| (found == Kind::Report).then_some(report))
        .collect()
}

pub fn console_ready<'a>(lines: &[&'a str]) -> Option<&'a str> {
    let (_, report) = console_entries(lines)
        .into_iter()
        .find(|&(found, _)| found == Kind::Ready)?;
    Some(ready_facts(report))
}

/// The code of the one exit report, where [`exit_value`] reads it; `None` for no exit report, two or
/// more, or a code of another form.
pub fn console_exit(lines: &[&str]) -> Option<i32> {
    let entries = console_entries(lines);
    let mut codes = entries
        .iter()
        .filter(|&&(found, _)| found == Kind::Exit)
        .map(|&(_, report)| exit_code(report));
    match (codes.next(), codes.next()) {
        (Some(code), None) => exit_value(code),
        _ => None,
    }
}

pub fn console_summary<'a>(lines: &[&'a str]) -> Vec<&'a str> {
    lines
        .iter()
        .copied()
        .filter(|line| summary_line(line))
        .take(4)
        .collect()
}

pub fn overflowed(lines: &[&str]) -> bool {
    console_reports(lines).len() > REPORT_BOUND
}
