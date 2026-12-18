//! The module reads the TLC and SANY logs of one run. `outcomes` and `parsed` recognize the ten line
//! breaks of [`text::is_line_break`]; `listed` and the step readers split at line feeds and strip one
//! trailing carriage return when present; `uncovered` lets a coverage line's location run across line
//! feeds, and `state_counts` reads the log as one text. The
//! readers' word and digit classes are [`python::WORD`] and [`python::DIGIT`], those of Python 3.9.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::LazyLock;

use regex::{Captures, Regex};

use super::{Case, Error};
use crate::classes::{self, SPACE};
use crate::json::{Integer, MAX_INTEGER_DIGITS};
use crate::python;
use crate::text::{self, Text};

/// TLC opens its completion report with the first head, and each violation, run failure and trace
/// heading with the second.
const TERMINAL_HEADS: [&str; 2] = ["Model checking completed.", "Error: "];

/// TLC prints one of these whole lines between a violation and the states of its trace.
const TRACE_HEADINGS: [&str; 2] = [
    "Error: The behavior up to this point is:",
    "Error: The following behavior constitutes a counter-example:",
];

/// `occurrences` returns the starting byte offsets of every match of `text` in `log`, overlapping
/// matches included, in ascending order.
///
/// # Panics
///
/// `occurrences` panics when `text` is empty.
fn occurrences<'a>(log: &'a str, text: &'a str) -> impl Iterator<Item = usize> + 'a {
    let first = text
        .chars()
        .next()
        .expect("the searched text holds a code point");
    log.match_indices(first)
        .map(|(at, _)| at)
        .filter(move |&at| log[at..].starts_with(text))
}

/// `merged` yields the offsets of two ascending streams in ascending order.
fn merged(
    left: impl Iterator<Item = usize>,
    right: impl Iterator<Item = usize>,
) -> impl Iterator<Item = usize> {
    let (mut left, mut right) = (left.peekable(), right.peekable());
    std::iter::from_fn(move || match (left.peek(), right.peek()) {
        (Some(first), Some(second)) if second < first => right.next(),
        (Some(_), _) => left.next(),
        (None, _) => right.next(),
    })
}

/// `outcomes` returns the lines of `log` that start with `Model checking completed.` or `Error: `, in
/// log order, skipping the two whole-line trace headings TLC prints ahead of a trace. A carriage
/// return ends a line of its own,
/// so `\r\n` leaves an empty line between its two code points.
pub fn outcomes(log: &str) -> Vec<String> {
    let is_break = |c: char| text::is_line_break(u32::from(c));
    let [completed, error] = TERMINAL_HEADS;
    merged(occurrences(log, completed), occurrences(log, error))
        .filter(|&at| log[..at].chars().next_back().is_none_or(is_break))
        .map(|at| {
            let line = &log[at..];
            &line[..line.find(is_break).unwrap_or(line.len())]
        })
        .filter(|line| !TRACE_HEADINGS.contains(line))
        .map(str::to_owned)
        .collect()
}

/// `parsed` is true where `log` contains neither `*** Errors:` nor `Fatal errors` and one of its lines
/// equals `Semantic processing of module <case.module>`. `case` must have passed [`Case::checked`].
pub fn parsed(case: &Case, log: &str) -> bool {
    let processed = format!("Semantic processing of module {}", case.module);
    let is_break = |c: char| text::is_line_break(u32::from(c));
    !log.contains("*** Errors:")
        && !log.contains("Fatal errors")
        && !processed.contains(is_break)
        && log.match_indices(processed.as_str()).any(|(at, found)| {
            log[..at].chars().next_back().is_none_or(is_break)
                && log[at + found.len()..].chars().next().is_none_or(is_break)
        })
}

/// A run of at most 19 ASCII digits spells a `u64`, the integer [`python::decimal`] reads from it.
/// `count` refuses a run of more than 4,300 decimal digits from its count of code points, ahead of
/// any copy of the run.
///
/// # Errors
///
/// [`Error::Refused`] with the statement of [`python::decimal`] for a run of more than 4,300 digits.
fn count(digits: &str) -> Result<Integer, Error> {
    if digits.len() <= 19 {
        let mut value = 0u64;
        let mut ascii = !digits.is_empty();
        for byte in digits.bytes() {
            ascii &= byte.is_ascii_digit();
            value = value.wrapping_mul(10).wrapping_add(u64::from(byte & 0xf));
        }
        if ascii {
            return Ok(Integer::from(value));
        }
    }
    if digits.len() > MAX_INTEGER_DIGITS
        && digits.chars().all(classes::is_digit)
        && let run = digits.chars().count()
        && run > MAX_INTEGER_DIGITS
    {
        return Err(refused(format!(
            "a string of {run} digits passes the limit of {MAX_INTEGER_DIGITS} for integer conversion"
        )));
    }
    python::decimal(digits).map_err(refused)
}

/// `generated_at` reads `>: distinct:generated`, an optional carriage return and the line's end at the
/// start of `tail`, and returns the generated count as the log writes it.
fn generated_at(tail: &str) -> Option<&str> {
    let mut rest = Cursor(tail);
    rest.literal(">: ")?;
    rest.digits()?;
    rest.literal(":")?;
    let states = rest.digits()?;
    let end = rest.0.strip_prefix('\r').unwrap_or(rest.0);
    (end.is_empty() || end.starts_with('\n')).then_some(states)
}

/// `coverage_lines` passes the action and the generated count of each coverage line of `log` to
/// `each`, in log order. `read` takes the log from a `>` on and returns the generated count of the
/// coverage line that this `>` closes. `read` runs once for each such `>`, even when several line
/// starts share it.
fn coverage_lines<'a>(
    log: &'a str,
    mut read: impl FnMut(&'a str) -> Option<&'a str>,
    mut each: impl FnMut(&'a str, &'a str),
) {
    let mut close = 0;
    let mut states = None;
    for at in line_starts(log, "<") {
        let mut rest = Cursor(&log[at + 1..]);
        let Some(action) = rest.word() else {
            continue;
        };
        if rest.literal(" line").is_none() {
            continue;
        }
        let from = log.len() - rest.0.len();
        if close < from {
            let Some(next) = log[from..].find('>') else {
                break;
            };
            close = from + next;
            states = read(&log[close..]);
        }
        if close > from
            && let Some(states) = states
        {
            each(action, states);
        }
    }
}

/// The actions of `case.coverage`, in its order, whose last coverage line in `log` reports no generated
/// state; a missing coverage line counts as zero. `uncovered` tries every `<` at the start of `log` or
/// behind a line feed, so a coverage line inside another's location counts. A coverage line holds,
/// after `<`, the action, ` line`, a location that can span line feeds and ends at the first `>`,
/// then `: distinct:generated`, an optional carriage return and the line's end. `case` must have
/// passed [`Case::checked`].
///
/// # Errors
///
/// [`Error::Refused`] where the generated count of an action of `case.coverage` holds more than 4,300
/// digits.
pub fn uncovered(case: &Case, log: &str) -> Result<Vec<String>, Error> {
    let mut generated: HashMap<&str, &str> = case
        .coverage
        .iter()
        .map(|action| (action.as_str(), "0"))
        .collect();
    coverage_lines(log, generated_at, |action, states| {
        if let Some(last) = generated.get_mut(action) {
            *last = states;
        }
    });
    let zero = Integer::from(0u64);
    let mut missing = Vec::new();
    for action in &case.coverage {
        let states = generated.get(action.as_str()).copied().unwrap_or("0");
        if count(states)? == zero {
            missing.push(action.clone());
        }
    }
    Ok(missing)
}

const REPORT_OPENS: &str = "The coverage statistics at ";
const REPORT_CLOSES: &str = "End of statistics";

fn is_ascii_word(byte: &u8) -> bool {
    byte.is_ascii_alphanumeric() || *byte == b'_'
}

/// `Cursor` holds the unmatched suffix of a line. Each method matches its part at the start of the
/// suffix and removes it.
struct Cursor<'a>(&'a str);

impl<'a> Cursor<'a> {
    fn literal(&mut self, expected: &str) -> Option<()> {
        if !self.0.as_bytes().starts_with(expected.as_bytes()) {
            return None;
        }
        self.0 = &self.0[expected.len()..];
        Some(())
    }

    /// `run` matches the longest nonempty run of code points for which `member` holds. `ascii` and
    /// `member` agree on every ASCII code point.
    fn run(&mut self, ascii: fn(&u8) -> bool, member: fn(char) -> bool) -> Option<&'a str> {
        let bytes = self.0.as_bytes();
        let mut end = 0;
        while end < bytes.len() && ascii(&bytes[end]) {
            end += 1;
        }
        if bytes.get(end).is_some_and(|byte| !byte.is_ascii()) {
            let rest = &self.0[end..];
            end += rest.find(|c| !member(c)).unwrap_or(rest.len());
        }
        if end == 0 {
            return None;
        }
        let run = &self.0[..end];
        self.0 = &self.0[end..];
        Some(run)
    }

    fn digits(&mut self) -> Option<&'a str> {
        self.run(u8::is_ascii_digit, is_decimal)
    }

    fn word(&mut self) -> Option<&'a str> {
        self.run(is_ascii_word, python::is_word)
    }

    /// `place` matches `line <first>, col <start> to line <last>, col <end> of module <module>`: digit
    /// runs for the coordinates and a word run for the module.
    fn place(&mut self) -> Option<Place<'a>> {
        self.literal("line ")?;
        let first = self.digits()?;
        self.literal(", col ")?;
        let start = self.digits()?;
        self.literal(" to line ")?;
        let last = self.digits()?;
        self.literal(", col ")?;
        let end = self.digits()?;
        self.literal(" of module ")?;
        let module = self.word()?;
        Some(Place {
            first,
            start,
            last,
            end,
            module,
        })
    }
}

/// A source location's coordinates and module as the log writes them.
struct Place<'a> {
    first: &'a str,
    start: &'a str,
    last: &'a str,
    end: &'a str,
    module: &'a str,
}

/// A coverage report's header line. `located` is the text between its parentheses, and `generated` is
/// its second count.
struct Header<'a> {
    operator: &'a str,
    located: Option<&'a str>,
    generated: Option<&'a str>,
}

/// `header` matches a whole line: `<`, a word run, a space and a location, an optional ` (d d d d)`,
/// `>`, and an optional `: d` or `: d:d`, where `d` is a digit run.
fn header(line: &str) -> Option<Header<'_>> {
    let mut rest = Cursor(line);
    rest.literal("<")?;
    let operator = rest.word()?;
    rest.literal(" ")?;
    rest.place()?;
    let mut located = None;
    if rest.literal(" (").is_some() {
        let inside = rest.0;
        rest.digits()?;
        for _ in 0..3 {
            rest.literal(" ")?;
            rest.digits()?;
        }
        located = Some(&inside[..inside.len() - rest.0.len()]);
        rest.literal(")")?;
    }
    rest.literal(">")?;
    let mut generated = None;
    if !rest.0.is_empty() {
        rest.literal(": ")?;
        rest.digits()?;
        if !rest.0.is_empty() {
            rest.literal(":")?;
            generated = Some(rest.digits()?);
        }
    }
    rest.0.is_empty().then_some(Header {
        operator,
        located,
        generated,
    })
}

/// A coverage report's span line. `depth` counts the `|` that nest the span, and `count` is the line's
/// first count.
struct Span<'a> {
    depth: usize,
    place: Place<'a>,
    count: &'a str,
}

/// `span` matches a whole line: two spaces, any number of `|`, a location, `: `, a digit run, and an
/// optional `:` with a digit run.
fn span(line: &str) -> Option<Span<'_>> {
    let nested = line.strip_prefix("  ")?;
    let mut depth = 0;
    while nested.as_bytes().get(depth) == Some(&b'|') {
        depth += 1;
    }
    let mut rest = Cursor(&nested[depth..]);
    let place = rest.place()?;
    rest.literal(": ")?;
    let count = rest.digits()?;
    if !rest.0.is_empty() {
        rest.literal(":")?;
        rest.digits()?;
    }
    rest.0.is_empty().then_some(Span {
        depth,
        place,
        count,
    })
}

/// A span's module, then its first line and column, then its last line and column; the derived order
/// compares the parts in that order.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Location {
    pub module: String,
    pub first: (Integer, Integer),
    pub last: (Integer, Integer),
}

/// One section of a coverage report: a header with two counts whose operator is not `Init`, and the
/// span lines under it.
///
/// `name` is the operator, followed by a space and the header's parenthesized location where it
/// carries one. `ran` is whether the header's second count, the states generated, is positive. Each
/// span is its depth, the count of `|` that nest it, its location and its first count, in log order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    pub name: String,
    pub ran: bool,
    pub spans: Vec<(usize, Location, Integer)>,
}

fn refused(sentence: String) -> Error {
    Error::Refused(Text::from(sentence))
}

/// `Above` determines how `listed` handles a span line of a coverage report.
enum Above {
    /// `listed` refuses a span line before the first header.
    Opening,
    /// `listed` skips a span line when its header has operator `Init` or `header.generated` is `None`.
    Ignored,
    /// `listed` adds a span line to the section its header opened.
    Kept,
}

/// `line_starts` returns, in ascending order, the byte offsets where `text` stands at the start of
/// `log` or directly behind a line feed.
fn line_starts<'a>(log: &'a str, text: &'a str) -> impl Iterator<Item = usize> + 'a {
    occurrences(log, text).filter(move |&at| at == 0 || log.as_bytes()[at - 1] == b'\n')
}

/// `line_at` reads `log` from `at` up to the next line feed or the end of `log` and strips one
/// trailing carriage return.
fn line_at(log: &str, at: usize) -> &str {
    let line = &log[at..];
    let line = &line[..line.find('\n').unwrap_or(line.len())];
    line.strip_suffix('\r').unwrap_or(line)
}

/// `last_report` returns the lines between the opening and closing lines of the last complete
/// coverage report of `log`. Each opening line starts a report and replaces any unfinished report.
fn last_report(log: &str) -> Option<&str> {
    let mut opens = line_starts(log, REPORT_OPENS).peekable();
    let closes = line_starts(log, REPORT_CLOSES).filter(|&at| {
        let line = line_at(log, at);
        line == "End of statistics." || line.starts_with("End of statistics (")
    });
    let mut last = None;
    for close in closes {
        let mut open = None;
        while let Some(at) = opens.next_if(|&at| at < close) {
            open = Some(at);
        }
        if let Some(open) = open {
            last = Some((open, close));
        }
    }
    let (open, close) = last?;
    let report = &log[open..close];
    let opening = report.find('\n')?;
    Some(&report[opening + 1..])
}

/// The sections of the last complete coverage report of `log`, in log order, with lines cut at a line
/// feed. `listed` strips one trailing carriage return if present. A line that starts with
/// `The coverage statistics at ` opens a report, and a line
/// `End of statistics.` or one that starts with `End of statistics (` completes it; the next opening
/// line or the log's end discards an unfinished report.
///
/// # Errors
///
/// [`Error::Refused`] for a log without a complete report, a span line ahead of the report's first
/// header, a line that is neither a header nor a span line, a report without a section, and a count it
/// reads of more than 4,300 digits.
pub fn listed(log: &str) -> Result<Vec<Section>, Error> {
    let last = last_report(log)
        .ok_or_else(|| refused("tlc.log has no complete coverage report".to_owned()))?;
    let zero = Integer::from(0u64);
    let mut sections: Vec<Section> = Vec::new();
    let mut above = Above::Opening;
    for line in last.split_terminator('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if let Some(header) = header(line) {
            let operator = header.operator;
            let Some(generated) = header.generated.filter(|_| operator != "Init") else {
                above = Above::Ignored;
                continue;
            };
            let name = match header.located {
                Some(located) => format!("{operator} ({located})"),
                None => operator.to_owned(),
            };
            sections.push(Section {
                name,
                ran: count(generated)? > zero,
                spans: Vec::new(),
            });
            above = Above::Kept;
        } else if let Some(span) = span(line) {
            let section = match above {
                Above::Opening => {
                    return Err(refused(format!(
                        "tlc.log's coverage report holds a span line before its first header: {}",
                        Text::from(line).repr()
                    )));
                }
                Above::Ignored => None,
                Above::Kept => sections.last_mut(),
            };
            if let Some(section) = section {
                let place = span.place;
                let location = Location {
                    module: place.module.to_owned(),
                    first: (count(place.first)?, count(place.start)?),
                    last: (count(place.last)?, count(place.end)?),
                };
                section
                    .spans
                    .push((span.depth, location, count(span.count)?));
            }
        } else {
            return Err(refused(format!(
                "tlc.log's coverage report holds a line that is neither a header nor a span line: {}",
                Text::from(line).repr()
            )));
        }
    }
    if sections.is_empty() {
        return Err(refused(
            "tlc.log's last complete coverage report has no section".to_owned(),
        ));
    }
    Ok(sections)
}

const GENERATED: &str = " states generated, ";

static DISTINCT: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(&format!(r"\A({}+) distinct states found", *python::DIGIT)));

/// `str.isdecimal` of Python 3.9, whose tables are those of Unicode 13.0.
fn is_decimal(c: char) -> bool {
    classes::is_digit(c) && !python::is_later_digit(u32::from(c))
}

/// The generated and distinct counts of the last report in `log`, digits as written, or `None`.
/// `state_counts` scans `log` backward for the delimiter ` states generated, `: decimal digits
/// immediately precede the delimiter, and digits followed by ` distinct states found` immediately
/// follow it.
pub fn state_counts(log: &str) -> Option<[String; 2]> {
    let mut end = log.len();
    while let Some(at) = log[..end].rfind(GENERATED) {
        let start = log[..at].trim_end_matches(is_decimal).len();
        if start < at
            && let Some(distinct) = DISTINCT.captures(&log[at + GENERATED.len()..])
        {
            return Some([log[start..at].to_owned(), distinct[1].to_owned()]);
        }
        end = at + GENERATED.len() - 1;
    }
    None
}

/// TLC opens a trace with this line.
const INITIAL: &str = "State 1: <Initial predicate>";

/// The longest line, in code points, that a counterexample's block may hold with a double quote in it.
const QUOTED_LINE_LIMIT: usize = 65536;

/// Under simple case folding `s` also matches U+017F, and `t`, `a` and `e` match their two ASCII
/// cases.
fn state_words(text: &str) -> impl Iterator<Item = usize> + '_ {
    let bytes = text.as_bytes();
    let folds =
        move |at: usize, letter: u8| bytes.get(at).is_some_and(|byte| byte | 0x20 == letter);
    let lower = text.match_indices('a').map(|(at, _)| at);
    let upper = text.match_indices('A').map(|(at, _)| at);
    merged(lower, upper).filter_map(move |at| {
        if at < 2 || !folds(at - 1, b't') || !folds(at + 1, b't') || !folds(at + 2, b'e') {
            None
        } else if folds(at - 2, b's') {
            Some(at - 2)
        } else if bytes[..at - 1].ends_with("\u{17f}".as_bytes()) {
            Some(at - 3)
        } else {
            None
        }
    })
}

/// `lines_at` yields the start offset and the text of each line of `text` that holds one of
/// `offsets`, once. A line holds the offsets from its start through its line feed, or through the
/// end of `text` for a last line without one. `offsets` must be in ascending order, each on a code
/// point boundary of `text`.
fn lines_at<'a>(
    text: &'a str,
    offsets: impl Iterator<Item = usize> + 'a,
) -> impl Iterator<Item = (usize, &'a str)> + 'a {
    let mut read = 0;
    offsets.filter_map(move |at| {
        if at < read {
            return None;
        }
        let start = text[..at].rfind('\n').map_or(0, |feed| feed + 1);
        let end = text[start..]
            .find('\n')
            .map_or(text.len(), |feed| start + feed);
        read = end + 1;
        let line = &text[start..end];
        Some((start, line.strip_suffix('\r').unwrap_or(line)))
    })
}

fn closed_places(line: &str) -> usize {
    occurrences(line, "line ")
        .filter(|&at| {
            let mut rest = Cursor(&line[at..]);
            rest.place().is_some() && rest.literal(">").is_some()
        })
        .count()
}

static BACK_TO_STATE: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(&format!(r"\A(?i:back){SPACE}+(?i:to){SPACE}+(?i:state)")));

/// `STATE` recognizes, behind a counterexample's block, a case-insensitive `state` before optional white
/// space and a digit or `:`, before
/// optional white space and the end of the input, before white space and a code point outside `\w`,
/// `\s`, `|` and `=`, before white space, a word, optional white space and `:`, or directly before a
/// code point outside `\w`, `\s` and `(`. Capture group 1 ends behind `state`.
static STATE: LazyLock<Regex> = LazyLock::new(|| {
    let (digit, word) = (&*python::DIGIT, &*python::WORD);
    classes::compiled(&format!(
        r"\A((?i:state))(?:{SPACE}*(?:{digit}|:)|{SPACE}*\z|{SPACE}+[^{word}{SPACE}|=]|{SPACE}+{word}+{SPACE}*:|[^{word}{SPACE}(])"
    ))
});

/// `state_header` returns the end of the first header candidate of `text` that starts at or behind
/// `from`: behind `back to state` where that phrase opens the candidate, else behind `state`. Under case
/// folding the phrase opens only at `b` or `B`, and `state` only at `s`, `S` or U+017F, so those code
/// points are the starts it tries.
fn state_header(text: &str, from: usize) -> Option<usize> {
    text[from..]
        .char_indices()
        .filter(|&(_, c)| matches!(c, 'b' | 'B' | 's' | 'S' | '\u{17f}'))
        .find_map(|(at, _)| {
            let rest = &text[from + at..];
            BACK_TO_STATE
                .find(rest)
                .map(|found| found.end())
                .or_else(|| {
                    STATE
                        .captures(rest)
                        .and_then(|found| found.get(1))
                        .map(|found| found.end())
                })
                .map(|end| from + at + end)
        })
}

const BREAKS: &str = r"\n\r\x0B\x0C\x1C\x1D\x1E\x{85}\x{2028}\x{2029}";

/// `LOG_STRING` captures the closing quote in group 1. The group is empty where a line break or the end
/// of the line cuts the string.
static LOG_STRING: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(&format!(r#""(?:\\[^{BREAKS}]|[^"\\{BREAKS}])*("?)"#)));

/// `masked` returns `line` with each closed string literal replaced by `|`, so a double quote stays
/// only where a string stays open. `|` stands outside the word class, so [`step`] refuses a quoted
/// action or module name.
fn masked(line: &str) -> Cow<'_, str> {
    if !line.contains('"') {
        return Cow::Borrowed(line);
    }
    LOG_STRING.replace_all(line, |found: &Captures<'_>| {
        if found[1].is_empty() {
            found[0].to_owned()
        } else {
            "|".to_owned()
        }
    })
}

fn nested(arguments: &str) -> bool {
    let mut depth: usize = 0;
    for c in arguments.chars() {
        match c {
            '(' => depth += 1,
            ')' => match depth.checked_sub(1) {
                Some(less) => depth = less,
                None => return false,
            },
            _ => {}
        }
    }
    depth == 0
}

/// Returns the action of state `number` when `line` is that step of a TLC trace, by the rules
/// `takes_step` states.
fn step<'a>(line: &'a str, text: &str, number: usize) -> Option<&'a str> {
    if text.contains('"') || state_words(line).count() != 1 || closed_places(line) != 1 {
        return None;
    }
    let mut head = Cursor(line);
    head.literal("State ")?;
    let written = head.digits()?;
    if written.starts_with('0') || written.parse() != Ok(number) {
        return None;
    }
    head.literal(": <")?;
    let action = head.word()?;
    let read = line.len() - head.0.len();
    let mut rest = Cursor(text.strip_prefix(&line[..read])?);
    let mut arguments = "";
    if rest.0.starts_with('(') {
        let close = rest.0.rfind(')')?;
        arguments = &rest.0[1..close];
        rest.0 = &rest.0[close + 1..];
    }
    rest.literal(" ")?;
    rest.place()?;
    rest.literal(">")?;
    (rest.0.is_empty() && nested(arguments)).then_some(action)
}

/// `summary` matches TLC's final state-count summary as a whole line.
fn summary(line: &str) -> Option<()> {
    let mut rest = Cursor(line);
    rest.digits()?;
    rest.literal(" states generated, ")?;
    rest.digits()?;
    rest.literal(" distinct states found, ")?;
    rest.digits()?;
    rest.literal(" states left on queue.")?;
    rest.0.is_empty().then_some(())
}

/// `trace_block` returns the trace block of `log` and the log behind the block, in that order.
fn trace_block(log: &str) -> Option<(&str, &str)> {
    let mut headings = TRACE_HEADINGS.iter().flat_map(|heading| {
        line_starts(log, heading).filter(move |&at| line_at(log, at) == *heading)
    });
    let (Some(heading), None) = (headings.next(), headings.next()) else {
        return None;
    };
    let behind = log[heading..].split_once('\n').map_or("", |(_, rest)| rest);
    let opens = line_starts(behind, REPORT_OPENS)
        .next()
        .unwrap_or(behind.len());
    let block = &behind[..opens];
    let closes = lines_at(block, occurrences(block, "queue."))
        .find_map(|(start, line)| summary(line).map(|()| start));
    let (block, rest) = behind.split_at(closes.unwrap_or(opens));
    if block.len() > QUOTED_LINE_LIMIT
        && block.split('\n').any(|line| {
            let line = line.strip_suffix('\r').unwrap_or(line);
            line.len() > QUOTED_LINE_LIMIT
                && line.contains('"')
                && line.chars().count() > QUOTED_LINE_LIMIT
        })
    {
        return None;
    }
    Some((block, rest))
}

/// `walk_steps` calls `each` with the trace block's step actions in log order.
fn walk_steps<'a>(block: &'a str, mut each: impl FnMut(&'a str)) -> Option<()> {
    let mut number = 1;
    for (_, line) in lines_at(block, state_words(block)) {
        if number == 1 {
            if line != INITIAL {
                return None;
            }
        } else {
            each(step(line, &masked(line), number)?);
        }
        number += 1;
    }
    (number > 1).then_some(())
}

/// `steps` returns the actions of the counterexample's steps in log order. The list is empty when
/// the counterexample's trace block contains zero recognized steps.
pub fn steps(log: &str) -> Vec<String> {
    let mut found = Vec::new();
    let walked = trace_block(log)
        .and_then(|(block, _)| walk_steps(block, |action| found.push(action.to_owned())));
    match walked {
        Some(()) => found,
        None => Vec::new(),
    }
}

/// False where `actions` is empty or `log` holds no step. A counterexample's block gives no step where
/// one of its header candidates is neither the initial state's line nor the next numbered step, or
/// where one of its lines holds a double quote and runs past 65,536 code points.
pub fn takes_step<S: AsRef<str>>(log: &str, actions: &[S]) -> bool {
    let mut taken = false;
    trace_block(log)
        .and_then(|(block, _)| {
            walk_steps(block, |step| {
                taken = taken || actions.iter().any(|action| action.as_ref() == step);
            })
        })
        .is_some()
        && taken
}

/// `ends_with` is false where a line of the counterexample's block that holds a double quote exceeds
/// 65,536 code points. Otherwise it is true when the block's header candidates are the initial state's
/// line and then steps numbered 2, 3 and so on, and its last step names an action in `actions`.
/// After the block, a line where `state_header` finds a match and which matches neither the coverage
/// report's header pattern nor its span pattern whole makes the answer false.
pub fn ends_with<S: AsRef<str>>(log: &str, actions: &[S]) -> bool {
    let Some((block, behind)) = trace_block(log) else {
        return false;
    };
    if lines_at(behind, state_words(behind)).any(|(_, line)| {
        state_header(line, 0).is_some() && header(line).is_none() && span(line).is_none()
    }) {
        return false;
    }
    let mut last = None;
    walk_steps(block, |action| last = Some(action)).is_some()
        && last.is_some_and(|step| actions.iter().any(|action| action.as_ref() == step))
}

#[cfg(test)]
#[path = "log_tests.rs"]
mod tests;
