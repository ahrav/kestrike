//! The module reads the TLC and SANY logs of one run. `outcomes` and `parsed` recognize the ten line
//! breaks of [`text::is_line_break`]; `listed` and the step readers split at line feeds and strip one
//! trailing carriage return when present; `uncovered` and `state_counts` match across lines. The
//! patterns' word and digit classes are [`python::WORD`] and [`python::DIGIT`], those of Python 3.9.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::LazyLock;

use regex::{Captures, Regex};

use super::{Case, Error};
use crate::classes::{self, SPACE};
use crate::json::Integer;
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

/// `outcomes` returns the lines of `log` that start with `Model checking completed.` or `Error: `, in
/// log order, skipping exact matches of [`TRACE_HEADINGS`]. A carriage return ends a line of its own,
/// so `\r\n` leaves an empty line between its two code points.
pub fn outcomes(log: &str) -> Vec<String> {
    log.split(|c: char| text::is_line_break(u32::from(c)))
        .filter(|line| {
            TERMINAL_HEADS.iter().any(|head| line.starts_with(head))
                && !TRACE_HEADINGS.contains(line)
        })
        .map(str::to_owned)
        .collect()
}

/// `parsed` is true where `log` contains neither `*** Errors:` nor `Fatal errors` and one of its lines
/// equals `Semantic processing of module <case.module>`. `case` must have passed [`Case::checked`].
pub fn parsed(case: &Case, log: &str) -> bool {
    let processed = format!("Semantic processing of module {}", case.module);
    !log.contains("*** Errors:")
        && !log.contains("Fatal errors")
        && Text::from(log)
            .splitlines()
            .iter()
            .any(|line| line.to_str() == Some(processed.as_str()))
}

/// `COVERAGE` matches behind a line's opening `<`: the action, ` line`, a location that runs to the
/// first `>`, across line feeds where it reaches one, then `: distinct:generated`, an optional carriage
/// return and the line's end.
static COVERAGE: LazyLock<Regex> = LazyLock::new(|| {
    classes::compiled(&format!(
        r"\A({word}+) line[^>]+>: ({digit}+):({digit}+)\r?(?m:$)",
        word = *python::WORD,
        digit = *python::DIGIT
    ))
});

/// # Errors
///
/// [`Error::Refused`] with the statement of [`python::decimal`] for a run of more than 4,300 digits.
fn count(digits: &str) -> Result<Integer, Error> {
    python::decimal(digits).map_err(refused)
}

/// The actions of `case.coverage`, in its order, whose last coverage line in `log` reports no generated
/// state; a missing coverage line counts as zero. `uncovered` tries every `<` at the start of `log` or
/// behind a line feed, so a coverage line inside another's location counts. `case` must have passed
/// [`Case::checked`].
///
/// # Errors
///
/// [`Error::Refused`] where the generated count of an action of `case.coverage` holds more than 4,300
/// digits.
pub fn uncovered(case: &Case, log: &str) -> Result<Vec<String>, Error> {
    let lines = format!("\n{log}");
    let mut generated: HashMap<&str, &str> = HashMap::new();
    for (at, _) in lines.match_indices("\n<") {
        if let Some(found) = COVERAGE.captures(&lines[at + 2..]) {
            let (_, [action, _, states]) = found.extract();
            generated.insert(action, states);
        }
    }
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

fn location(digit: &str, word: &str) -> String {
    format!(
        r"line (?P<first>{digit}+), col (?P<start>{digit}+) to line (?P<last>{digit}+), col (?P<end>{digit}+) of module (?P<module>{word}+)"
    )
}

/// `\A` and `\z` hold the match to the whole line. A header holds no count, one or two, and `generated`
/// is its second.
static HEADER: LazyLock<Regex> = LazyLock::new(|| {
    let (digit, word) = (&*python::DIGIT, &*python::WORD);
    classes::compiled(&format!(
        r"\A<(?P<operator>{word}+) {}(?: \((?P<located>{digit}+ {digit}+ {digit}+ {digit}+)\))?>(?:: {digit}+(?::(?P<generated>{digit}+))?)?\z",
        location(digit, word)
    ))
});

static SPAN: LazyLock<Regex> = LazyLock::new(|| {
    let (digit, word) = (&*python::DIGIT, &*python::WORD);
    classes::compiled(&format!(
        r"\A  (?P<depth>\|*){}: (?P<count>{digit}+)(?::{digit}+)?\z",
        location(digit, word)
    ))
});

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
    let mut pending: Option<Vec<&str>> = None;
    let mut last = None;
    for line in log.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.starts_with(REPORT_OPENS) {
            pending = Some(Vec::new());
        } else if let Some(lines) = pending.as_mut() {
            if line == "End of statistics." || line.starts_with("End of statistics (") {
                last = pending.take();
            } else {
                lines.push(line);
            }
        }
    }
    let last = last.ok_or_else(|| refused("tlc.log has no complete coverage report".to_owned()))?;
    let zero = Integer::from(0u64);
    let mut report: Vec<Option<Section>> = Vec::new();
    for line in last {
        if let Some(header) = HEADER.captures(line) {
            let operator = &header["operator"];
            let name = match header.name("located") {
                Some(located) => format!("{operator} ({})", located.as_str()),
                None => operator.to_owned(),
            };
            report.push(match header.name("generated") {
                Some(generated) if operator != "Init" => Some(Section {
                    name,
                    ran: count(generated.as_str())? > zero,
                    spans: Vec::new(),
                }),
                _ => None,
            });
        } else if let Some(span) = SPAN.captures(line) {
            let Some(above) = report.last_mut() else {
                return Err(refused(format!(
                    "tlc.log's coverage report holds a span line before its first header: {}",
                    Text::from(line).repr()
                )));
            };
            if let Some(section) = above {
                let location = Location {
                    module: span["module"].to_owned(),
                    first: (count(&span["first"])?, count(&span["start"])?),
                    last: (count(&span["last"])?, count(&span["end"])?),
                };
                let depth = span["depth"].len();
                section
                    .spans
                    .push((depth, location, count(&span["count"])?));
            }
        } else {
            return Err(refused(format!(
                "tlc.log's coverage report holds a line that is neither a header nor a span line: {}",
                Text::from(line).repr()
            )));
        }
    }
    let sections: Vec<Section> = report.into_iter().flatten().collect();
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

/// Transition headers start at `State 2`, since `State 1` is the initial state.
static STEP: LazyLock<Regex> = LazyLock::new(|| {
    let (digit, word) = (&*python::DIGIT, &*python::WORD);
    classes::compiled(&format!(
        r"\AState (?:[2-9]|[1-9]{digit}+): <({word}+)(?:\((?P<arguments>.*)\))? {}>\z",
        location(digit, word)
    ))
});

static STEP_LOCATION: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(&format!("{}>", location(&python::DIGIT, &python::WORD))));

static BACK_TO_STATE: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(&format!(r"\A(?i:back){SPACE}+(?i:to){SPACE}+(?i:state)")));

/// `STATE` recognizes a case-insensitive `state` before optional white space and a digit or `:`, before
/// optional white space and the end of the input, or before white space and a code point outside `\w`,
/// `\s`, `|` and `=`. Capture group 1 ends behind `state`.
static STATE: LazyLock<Regex> = LazyLock::new(|| {
    let (digit, word) = (&*python::DIGIT, &*python::WORD);
    classes::compiled(&format!(
        r"\A((?i:state))(?:{SPACE}*(?:{digit}|:)|{SPACE}*\z|{SPACE}+[^{word}{SPACE}|=])"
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

fn state_header_count(text: &str) -> usize {
    let mut count = 0;
    let mut from = 0;
    while let Some(end) = state_header(text, from) {
        count += 1;
        from = end;
    }
    count
}

const BREAKS: &str = r"\n\r\x0B\x0C\x1C\x1D\x1E\x{85}\x{2028}\x{2029}";

/// `LOG_STRING` captures the closing quote in group 1. The group is empty where a line break or the end
/// of the line cuts the string.
static LOG_STRING: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(&format!(r#""(?:\\[^{BREAKS}]|[^"\\{BREAKS}])*("?)"#)));

/// `line` with each closed string literal replaced by `_`, so a double quote stays only where a string
/// stays open.
fn masked(line: &str) -> Cow<'_, str> {
    if !line.contains('"') {
        return Cow::Borrowed(line);
    }
    LOG_STRING.replace_all(line, |found: &Captures<'_>| {
        if found[1].is_empty() {
            found[0].to_owned()
        } else {
            "_".to_owned()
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

/// The action of the state line `line`, whose masked text is `text`: the line holds no open string, one
/// header candidate and one source location, and `STEP` matches `text` with arguments that nest.
fn step(line: &str, text: &str) -> Option<String> {
    if text.contains('"')
        || state_header_count(text) != 1
        || STEP_LOCATION.find_iter(line).count() != 1
    {
        return None;
    }
    let found = STEP.captures(text)?;
    nested(
        found
            .name("arguments")
            .map_or("", |arguments| arguments.as_str()),
    )
    .then(|| found[1].to_owned())
}

/// TLC's final state-count summary, which closes a safety counterexample's block.
static SUMMARY: LazyLock<Regex> = LazyLock::new(|| {
    let digit = &*python::DIGIT;
    classes::compiled(&format!(
        r"\A{digit}+ states generated, {digit}+ distinct states found, {digit}+ states left on queue\.\z"
    ))
});

/// The lines of the counterexample's block of `log` and the lines behind it, each cut at a line feed with
/// one carriage return taken off its end. The block opens behind the log's last line of
/// [`TRACE_HEADINGS`] and ends ahead of the first [`SUMMARY`] line behind it; a log without a heading has
/// an empty block.
fn counterexample(log: &str) -> (Vec<&str>, Vec<&str>) {
    let lines: Vec<&str> = log
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect();
    let Some(heading) = lines.iter().rposition(|line| TRACE_HEADINGS.contains(line)) else {
        return (Vec::new(), lines);
    };
    let body = &lines[heading + 1..];
    let end = body
        .iter()
        .position(|line| SUMMARY.is_match(line))
        .unwrap_or(body.len());
    (body[..end].to_vec(), body[end..].to_vec())
}

/// The action of each step [`step`] reads in the counterexample's block of `log`, in order.
pub fn steps(log: &str) -> Vec<String> {
    counterexample(log)
        .0
        .into_iter()
        .filter_map(|line| step(line, &masked(line)))
        .collect()
}

/// False where `actions` is empty or `log` holds no step.
pub fn takes_step<S: AsRef<str>>(log: &str, actions: &[S]) -> bool {
    steps(log)
        .iter()
        .any(|step| actions.iter().any(|action| action.as_ref() == step))
}

/// `ends_with` returns true when [`step`] maps the block's last header candidate to an action in
/// `actions`. A header candidate after the block makes the answer false.
pub fn ends_with<S: AsRef<str>>(log: &str, actions: &[S]) -> bool {
    let (trace, behind) = counterexample(log);
    if behind
        .iter()
        .any(|line| state_header(&masked(line), 0).is_some())
    {
        return false;
    }
    trace
        .iter()
        .rev()
        .map(|line| (*line, masked(line)))
        .find(|(_, text)| state_header(text, 0).is_some())
        .and_then(|(line, text)| step(line, &text))
        .is_some_and(|step| actions.iter().any(|action| action.as_ref() == step))
}

#[cfg(test)]
#[path = "log_tests.rs"]
mod tests;
