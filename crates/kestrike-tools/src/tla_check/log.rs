use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

use super::{Case, Error};
use crate::classes;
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

/// A carriage return ends a line of its own, so `\r\n` leaves an empty line between its two code points.
pub fn outcomes(log: &str) -> Vec<String> {
    log.split(|c: char| text::is_line_break(u32::from(c)))
        .filter(|line| {
            TERMINAL_HEADS.iter().any(|head| line.starts_with(head))
                && !TRACE_HEADINGS.contains(line)
        })
        .map(str::to_owned)
        .collect()
}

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
/// first `>`, across line feeds where it reaches one, then `: distinct:generated` and the line's end.
static COVERAGE: LazyLock<Regex> = LazyLock::new(|| {
    classes::compiled(&format!(
        r"\A({word}+) line[^>]+>: ({digit}+):({digit}+)(?m:$)",
        word = *python::WORD,
        digit = *python::DIGIT
    ))
});

/// # Errors
///
/// [`Error::Refused`] with the statement of [`python::decimal`] for a run of more than 4,300 digits.
fn count(digits: &str) -> Result<Integer, Error> {
    python::decimal(digits).map_err(|statement| Error::Refused(Text::from(statement)))
}

/// The actions of `case.coverage`, in its order, whose last coverage line in `log` reports no generated
/// state; a missing coverage line counts as zero. `uncovered` tries every `<` at the start of `log` or
/// behind a line feed, so a coverage line inside another's location counts.
///
/// # Errors
///
/// [`Error::Refused`] where the generated count of an action of `case.coverage` holds more than 4,300
/// digits.
pub fn uncovered(case: &Case, log: &str) -> Result<Vec<String>, Error> {
    let lines = format!("\n{log}");
    let mut generated: HashMap<&str, &str> = HashMap::new();
    for (at, _) in lines.match_indices("\n<") {
        if let Some(found) = COVERAGE.captures(&lines[at + 2..])
            && let (Some(action), Some(states)) = (found.get(1), found.get(3))
        {
            generated.insert(action.as_str(), states.as_str());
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
/// feed alone. A line that starts with `The coverage statistics at ` opens a report, and a line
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
        if line.starts_with(REPORT_OPENS) {
            pending = Some(Vec::new());
        } else if line == "End of statistics." || line.starts_with("End of statistics (") {
            if pending.is_some() {
                last = pending.take();
            }
        } else if let Some(lines) = pending.as_mut() {
            lines.push(line);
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
        let start = log[..at]
            .char_indices()
            .rev()
            .take_while(|&(_, c)| is_decimal(c))
            .last()
            .map_or(at, |(start, _)| start);
        if start < at
            && let Some(distinct) = DISTINCT.captures(&log[at + GENERATED.len()..])
        {
            return Some([log[start..at].to_owned(), distinct[1].to_owned()]);
        }
        end = at + GENERATED.len() - 1;
    }
    None
}

/// `STEP` matches a whole state line that names the action of its step.
static STEP: LazyLock<Regex> = LazyLock::new(|| {
    let (digit, word) = (&*python::DIGIT, &*python::WORD);
    classes::compiled(&format!(
        r"\AState {digit}+: <({word}+)(?:\(.*\))? line {digit}+, col {digit}+ to line {digit}+, col {digit}+ of module {word}+>\z"
    ))
});

/// The action of each counterexample step in `log`, in order, with lines cut at a line feed alone.
pub fn steps(log: &str) -> Vec<String> {
    log.split('\n')
        .filter_map(|line| STEP.captures(line).map(|found| found[1].to_owned()))
        .collect()
}

pub fn takes_step<S: AsRef<str>>(log: &str, actions: &[S]) -> bool {
    steps(log)
        .iter()
        .any(|step| actions.iter().any(|action| action.as_ref() == step))
}

pub fn ends_with<S: AsRef<str>>(log: &str, actions: &[S]) -> bool {
    steps(log)
        .last()
        .is_some_and(|step| actions.iter().any(|action| action.as_ref() == step))
}

#[cfg(test)]
#[path = "log_tests.rs"]
mod tests;
