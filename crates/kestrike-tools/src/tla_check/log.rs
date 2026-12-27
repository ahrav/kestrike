//! The module reads the TLC and SANY logs of one run. `outcomes` and `parsed` recognize the ten line
//! breaks of [`text::is_line_break`]; `listed` and the step readers split at line feeds and strip one
//! trailing carriage return when present; `uncovered` lets a coverage line's location run across line
//! feeds, and `state_counts` reads the log as one text. The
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
/// log order, skipping the two whole-line trace headings TLC prints ahead of a trace. A carriage
/// return ends a line of its own,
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

/// `OPENED` matches behind a line's opening `<`: the action, ` line` and the first character of a location.
static OPENED: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(&format!(r"\A({word}+) line[^>]", word = *python::WORD)));

/// `CLOSED` matches at the `>` that ends a location: `: distinct:generated`, an optional carriage return and the line's end.
static CLOSED: LazyLock<Regex> = LazyLock::new(|| {
    classes::compiled(&format!(
        r"\A>: {digit}+:({digit}+)\r?(?m:$)",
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
    let (generated, searched) = generated(log);
    debug_assert!(searched <= log.len());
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

/// `generated` maps each action to the last generated-state count reported for it and returns the number of bytes searched for a closing `>`.
/// Line starts ahead of one `>` share its search, so that number is at most the length of `lines`.
fn generated(lines: &str) -> (HashMap<&str, &str>, usize) {
    let mut generated = HashMap::new();
    let mut searched = 0_usize;
    let mut closer: Option<(usize, Option<&str>)> = None;
    let first = lines.starts_with('<').then_some(1);
    let behind = lines.match_indices("\n<").map(|(at, _)| at + 2);
    for start in first.into_iter().chain(behind) {
        let Some(opened) = OPENED.captures(&lines[start..]) else {
            continue;
        };
        let (_, states) = match closer {
            Some(found) if found.0 >= start => found,
            _ => {
                let Some(offset) = lines[start..].find('>') else {
                    searched = searched.saturating_add(lines.len() - start);
                    break;
                };
                searched = searched.saturating_add(offset + 1);
                let end = start + offset;
                let closed = CLOSED.captures(&lines[end..]);
                let states = closed.and_then(|closed| closed.get(1));
                *closer.insert((end, states.map(|states| states.as_str())))
            }
        };
        if let (Some(action), Some(states)) = (opened.get(1), states) {
            generated.insert(action.as_str(), states);
        }
    }
    (generated, searched)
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

/// Transition headers start at `State 2`, since `State 1` is the initial state. `number` holds the
/// state's digits as written.
static STEP: LazyLock<Regex> = LazyLock::new(|| {
    let (digit, word) = (&*python::DIGIT, &*python::WORD);
    classes::compiled(&format!(
        r"\AState (?P<number>[2-9]|[1-9]{digit}+): <(?P<action>{word}+)(?:\((?P<arguments>.*)\))? {}>\z",
        location(digit, word)
    ))
});

/// TLC opens a trace with this line.
const INITIAL: &str = "State 1: <Initial predicate>";

/// TLC closes a lasso's trace with this line: the state its cycle returns to and the action of the return.
static BACK_EDGE: LazyLock<Regex> = LazyLock::new(|| {
    let (digit, word) = (&*python::DIGIT, &*python::WORD);
    classes::compiled(&format!(
        r"\ABack to state (?P<number>[1-9]{digit}*): <{word}+(?:\(.*\))? {}>\z",
        location(digit, word)
    ))
});

/// The longest line, in code points, that a counterexample's block may hold with a double quote in it.
const QUOTED_LINE_LIMIT: usize = 65536;

/// Inside a counterexample block, every line containing a case-insensitive match for `state` is a
/// header candidate.
static STATE_WORD: LazyLock<Regex> = LazyLock::new(|| classes::compiled("(?i)state"));

static STEP_LOCATION: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(&format!("{}>", location(&python::DIGIT, &python::WORD))));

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

/// `line` with each closed string literal replaced by `|`, so a double quote stays only where a string
/// stays open. `|` stands outside the word class, so a quoted action or module name fails the name
/// slots of [`STEP`].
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

/// The state number, as its digits, and the action of the state line `line`, whose masked text is
/// `text`: `text` holds no open string, `line` as written holds `state` once and one source location,
/// and `STEP` matches `text` with arguments that nest. A header, a location or the word inside a string
/// or a name of `line` counts, so a step with such an argument or name reads as no step.
fn step(line: &str, text: &str) -> Option<(String, String)> {
    if text.contains('"')
        || STATE_WORD.find_iter(line).count() != 1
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
    .then(|| (found["number"].to_owned(), found["action"].to_owned()))
}

/// TLC's final state-count summary. TLC prints its coverage report between a trace and this summary.
static SUMMARY: LazyLock<Regex> = LazyLock::new(|| {
    let digit = &*python::DIGIT;
    classes::compiled(&format!(
        r"\A{digit}+ states generated, {digit}+ distinct states found, {digit}+ states left on queue\.\z"
    ))
});

/// The lines of `log`, each cut at a line feed with one carriage return taken off its end, and the
/// bounds `start` and `end` of the counterexample's block among them. The block opens behind the log's
/// one line of [`TRACE_HEADINGS`] and ends ahead of the first line behind it that opens a coverage
/// report ([`REPORT_OPENS`]) or is a [`SUMMARY`] line. A log with no heading or with more than one has
/// an empty block at its start.
fn counterexample(log: &str) -> (Vec<&str>, usize, usize) {
    let lines: Vec<&str> = log
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect();
    let mut headings = (0..lines.len()).filter(|&at| TRACE_HEADINGS.contains(&lines[at]));
    let (Some(heading), None) = (headings.next(), headings.next()) else {
        return (lines, 0, 0);
    };
    let start = heading + 1;
    let end = (start..lines.len())
        .find(|&at| lines[at].starts_with(REPORT_OPENS) || SUMMARY.is_match(lines[at]))
        .unwrap_or(lines.len());
    (lines, start, end)
}

/// `numbered` returns step actions from `lines[start..end]` in order, or `None` unless the block's
/// first [`STATE_WORD`] line is [`INITIAL`] and every such line behind it is a step [`step`] reads that
/// carries the next number, 2, 3 and so on. A line longer than [`QUOTED_LINE_LIMIT`] code points that
/// holds a double quote gives `None` before [`masked`] reads it.
fn numbered(lines: &[&str], start: usize, end: usize) -> Option<Vec<String>> {
    let mut found = Vec::new();
    let mut opened = false;
    for line in &lines[start..end] {
        if line.len() > QUOTED_LINE_LIMIT
            && line.contains('"')
            && line.chars().count() > QUOTED_LINE_LIMIT
        {
            return None;
        }
        if !STATE_WORD.is_match(line) {
            continue;
        }
        if !opened {
            if *line != INITIAL {
                return None;
            }
            opened = true;
            continue;
        }
        let (number, action) = step(line, &masked(line))?;
        if number != (found.len() + 2).to_string() {
            return None;
        }
        found.push(action);
    }
    opened.then_some(found)
}

pub fn steps(log: &str) -> Vec<String> {
    let (lines, start, end) = counterexample(log);
    numbered(&lines, start, end).unwrap_or_default()
}

/// False where `actions` is empty or `log` holds no step. A counterexample's block gives no step where
/// one of its header candidates is neither the initial state's line nor the next numbered step, or
/// where one of its lines holds a double quote and runs past 65,536 code points.
pub fn takes_step<S: AsRef<str>>(log: &str, actions: &[S]) -> bool {
    steps(log)
        .iter()
        .any(|step| actions.iter().any(|action| action.as_ref() == step))
}

/// `ends_with` is false where a line of the counterexample's block that holds a double quote exceeds
/// 65,536 code points. Otherwise it is true when the block's header candidates are the initial state's
/// line and then steps numbered 2, 3 and so on, and its last step names an action in `actions`.
/// After the block, a line where `state_header` finds a match and which matches neither the coverage
/// report's header pattern nor its span pattern whole makes the answer false.
pub fn ends_with<S: AsRef<str>>(log: &str, actions: &[S]) -> bool {
    let (lines, start, end) = counterexample(log);
    if continued(&lines[end..]) {
        return false;
    }
    numbered(&lines, start, end)
        .and_then(|mut found| found.pop())
        .is_some_and(|step| actions.iter().any(|action| action.as_ref() == step))
}

fn continued(behind: &[&str]) -> bool {
    behind.iter().any(|line| {
        state_header(line, 0).is_some() && !(HEADER.is_match(line) || SPAN.is_match(line))
    })
}

/// `ends_in_lasso` is true when the counterexample's block holds the initial state's line, then steps numbered
/// 2, 3 and so on, and then, as its last header candidate, TLC's back-to-state line with the number of one of
/// those states. A trace that ends in stuttering, or whose back-to-state line TLC never printed, makes the
/// answer false, as does a header candidate behind the block that [`ends_with`] refuses.
pub fn ends_in_lasso(log: &str) -> bool {
    let (lines, start, end) = counterexample(log);
    let Some(last) = (start..end).rfind(|&at| STATE_WORD.is_match(lines[at])) else {
        return false;
    };
    let Some(back) = BACK_EDGE.captures(lines[last]) else {
        return false;
    };
    !continued(&lines[end..])
        && numbered(&lines, start, last).is_some_and(|steps| {
            back["number"]
                .parse::<usize>()
                .is_ok_and(|number| number <= steps.len() + 1)
        })
}

#[cfg(test)]
#[path = "log_tests.rs"]
mod tests;
