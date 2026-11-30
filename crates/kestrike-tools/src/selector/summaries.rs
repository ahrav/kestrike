//! The parser extracts each target's summary counts and case names from a libtest run's text.
//!
//! The parser splits the text with [`Text::splitlines`] and trims each line with [`Text::strip`]. It
//! refuses a line that holds a lone surrogate. Otherwise the first matching rule, in this order, decides
//! the line: a target header, a cancel or timeout marker, a case's outcome on its own line, a lone verdict
//! while a case is started, a case's start, a line that does not start with `test result:`, and a summary
//! line. The parser refuses a marker, a malformed summary and a summary whose status disagrees with its
//! failed count, passes over a line that does not start with `test result:`, and stops at the first line
//! it refuses.
//!
//! The last lone verdict after a case starts supplies its verdict. A header, an outcome, a start, a
//! summary line and the end of the text each commit the started case first: the parser records the case
//! with its verdict under the current target, or drops the case if it lacks a verdict.

use std::collections::HashMap;
use std::fmt;
use std::sync::LazyLock;

use regex::{Captures, Regex};

use crate::classes::{SPACE, compiled};
use crate::json::{Integer, MAX_INTEGER_DIGITS};
use crate::python::{self, DIGIT};
use crate::text::{Text, text};

/// The code of every refusal of [`parse_summaries`].
pub const EXECUTION_MISMATCH: i32 = 4;

/// The target of the lines above the text's first header.
const DEFAULT_TARGET: &str = "<listing>";

/// The start of a documentation-test target's name.
const DOC_PREFIX: &str = "doc:";

const NONSPACE: &str = r"[^\s\x1c-\x1f]";

static RUNNING: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"\A{SPACE}*Running (?:unittests )?({NONSPACE}+) \((?:.*/)?([^/()]+?)(?:-[0-9a-f]+)?(?:\.exe)?\){SPACE}*\z"
    ))
});

static DOC_TESTS: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"\A{SPACE}*Doc-tests ({NONSPACE}+){SPACE}*\z")));

static OUTCOME: LazyLock<Regex> = LazyLock::new(|| {
    compiled(
        r"\Atest (.+?)( - (?:should panic|compile fail|compile))? \.\.\. (ok|FAILED|ignored)(?:, .*)?\z",
    )
});

static STARTED: LazyLock<Regex> = LazyLock::new(|| {
    compiled(r"\Atest (.+?)( - (?:should panic|compile fail|compile))? \.\.\.(?: (.*))?\z")
});

static FINISHED: LazyLock<Regex> = LazyLock::new(|| compiled(r"\A(ok|FAILED|ignored)(?:, .*)?\z"));

static SUMMARY: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"\Atest result: (ok|FAILED)\. ({d}+) passed; ({d}+) failed; ({d}+) ignored; ({d}+) measured; ({d}+) filtered out; finished in [0-9.]+s\z",
        d = *DIGIT
    ))
});

static INTERRUPTED: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"\A(?:##\[error\].*(?:was canceled|timed out)|.*\(signal: {d}+, SIG(?:KILL|TERM)|(?:Killed|Terminated)\z)",
        d = *DIGIT
    ))
});

/// [`parse_summaries`] returns this refusal when it refuses a run's text. `Display` writes the reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    code: i32,
    reason: Text,
}

impl Refusal {
    pub fn code(&self) -> i32 {
        self.code
    }

    pub fn reason(&self) -> &Text {
        &self.reason
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.reason.fmt(f)
    }
}

impl std::error::Error for Refusal {}

/// [`parse_summaries`] returns `Error` when it refuses the text or faults.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    Refused(Refusal),
    /// The library's sentence, which names the target and the count that holds more digits than
    /// [`MAX_INTEGER_DIGITS`].
    Fault(Text),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(refusal) => refusal.fmt(f),
            Self::Fault(sentence) => sentence.fmt(f),
        }
    }
}

impl std::error::Error for Error {}

/// `Summary` aggregates the counts and case names of one target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    lines: usize,
    passed: Integer,
    failed: Integer,
    ignored: Integer,
    filtered: Integer,
    ok: Vec<String>,
    failed_names: Vec<String>,
    ignored_names: Vec<String>,
}

impl Summary {
    /// The count of summary lines under the target.
    pub fn lines(&self) -> usize {
        self.lines
    }

    pub fn passed(&self) -> &Integer {
        &self.passed
    }

    pub fn failed(&self) -> &Integer {
        &self.failed
    }

    pub fn ignored(&self) -> &Integer {
        &self.ignored
    }

    pub fn filtered(&self) -> &Integer {
        &self.filtered
    }

    /// The names of the cases recorded as `ok`, in arrival order, each repeat kept.
    pub fn ok(&self) -> &[String] {
        &self.ok
    }

    /// The names of the cases recorded as `FAILED`, in arrival order, each repeat kept.
    pub fn failed_names(&self) -> &[String] {
        &self.failed_names
    }

    /// The names of the cases recorded as `ignored`, in arrival order, each repeat kept.
    pub fn ignored_names(&self) -> &[String] {
        &self.ignored_names
    }

    fn names(&mut self, verdict: Verdict) -> &mut Vec<String> {
        match verdict {
            Verdict::Ok => &mut self.ok,
            Verdict::Failed => &mut self.failed_names,
            Verdict::Ignored => &mut self.ignored_names,
        }
    }

    /// `book` counts one summary line and adds its four counts. It returns the name of the first count
    /// whose sum would exceed [`MAX_INTEGER_DIGITS`] digits; each such count retains its previous value.
    fn book(&mut self, [passed, failed, ignored, filtered]: [Integer; 4]) -> Option<&'static str> {
        self.lines += 1;
        let mut passing = None;
        for (name, held, count) in [
            ("passed", &mut self.passed, passed),
            ("failed", &mut self.failed, failed),
            ("ignored", &mut self.ignored, ignored),
            ("filtered", &mut self.filtered, filtered),
        ] {
            match Integer::sum([&*held, &count]) {
                Some(sum) => *held = sum,
                None => {
                    passing.get_or_insert(name);
                }
            }
        }
        passing
    }
}

/// `new_summary` sets each count to zero and each list of case names to empty.
pub fn new_summary() -> Summary {
    let zero = || Integer::from(0u64);
    Summary {
        lines: 0,
        passed: zero(),
        failed: zero(),
        ignored: zero(),
        filtered: zero(),
        ok: Vec::new(),
        failed_names: Vec::new(),
        ignored_names: Vec::new(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    Ok,
    Failed,
    Ignored,
}

impl Verdict {
    /// `word` is a verdict group of [`OUTCOME`] or [`FINISHED`], which matches `ok`, `FAILED` or
    /// `ignored` alone.
    fn of(word: &str) -> Self {
        match word {
            "ok" => Self::Ok,
            "FAILED" => Self::Failed,
            _ => Self::Ignored,
        }
    }
}

/// The target a header line names: the binary's name without its hexadecimal suffix and `.exe` for
/// a line that starts with `Running `, and `doc:` and the crate's name for one that starts with
/// `Doc-tests `.
pub fn target_of(stripped: &str) -> Option<String> {
    if stripped.starts_with("Running ") {
        return RUNNING
            .captures(stripped)
            .map(|running| running[2].to_owned());
    }
    if stripped.starts_with("Doc-tests ") {
        return DOC_TESTS
            .captures(stripped)
            .map(|doc| format!("{DOC_PREFIX}{}", &doc[1]));
    }
    None
}

/// `parse_summaries` returns each target that holds a summary line or a recorded case, in the order of
/// its first record, with its [`Summary`].
///
/// # Errors
///
/// [`Error::Refused`] with [`EXECUTION_MISMATCH`] at the first line that holds a lone surrogate, a
/// cancel or timeout marker, a malformed summary or a summary whose status disagrees with its failed
/// count. [`Error::Fault`] at the first count of more than [`MAX_INTEGER_DIGITS`] digits, and, where
/// every line is read, for the first sum of more digits than that.
pub fn parse_summaries(run: &Text) -> Result<Vec<(String, Summary)>, Error> {
    let mut parser = Parser {
        summaries: Vec::new(),
        index: HashMap::new(),
        current: DEFAULT_TARGET.to_owned(),
        started: None,
        verdict: None,
        passing: None,
    };
    for line in run.splitlines() {
        let stripped = line.strip();
        let Some(read) = stripped.to_str() else {
            return Err(refused(text!(
                "lone surrogate in ",
                parser.current,
                ": ",
                stripped.repr()
            )));
        };
        parser.read(read)?;
    }
    parser.commit();
    match parser.passing {
        Some(sentence) => Err(Error::Fault(sentence)),
        None => Ok(parser.summaries),
    }
}

fn refused(reason: Text) -> Error {
    Error::Refused(Refusal {
        code: EXECUTION_MISMATCH,
        reason,
    })
}

fn repr(stripped: &str) -> String {
    Text::from(stripped).repr()
}

struct Parser {
    summaries: Vec<(String, Summary)>,
    /// The place in `summaries` of each target's entry.
    index: HashMap<String, usize>,
    current: String,
    started: Option<String>,
    verdict: Option<Verdict>,
    /// The sentence of the first sum that exceeds [`MAX_INTEGER_DIGITS`] digits.
    passing: Option<Text>,
}

impl Parser {
    /// `read` applies the first rule that holds for `stripped`, a line with no lone surrogate.
    fn read(&mut self, stripped: &str) -> Result<(), Error> {
        if let Some(header) = target_of(stripped) {
            self.commit();
            self.current = header;
            return Ok(());
        }
        if INTERRUPTED.is_match(stripped) {
            return Err(refused(text!("cancel or timeout marker: ", repr(stripped))));
        }
        if let Some(outcome) = OUTCOME.captures(stripped) {
            self.commit();
            self.record(outcome[1].to_owned(), Verdict::of(&outcome[3]));
            return Ok(());
        }
        if self.started.is_some()
            && let Some(finished) = FINISHED.captures(stripped)
        {
            self.verdict = Some(Verdict::of(&finished[1]));
            return Ok(());
        }
        if let Some(begun) = STARTED.captures(stripped) {
            self.commit();
            self.started = Some(begun[1].to_owned());
            return Ok(());
        }
        if !stripped.starts_with("test result:") {
            return Ok(());
        }
        self.commit();
        let Some(summary) = SUMMARY.captures(stripped) else {
            return Err(refused(text!(
                "malformed summary in ",
                self.current,
                ": ",
                repr(stripped)
            )));
        };
        let failed = self.count(&summary, 3, "failed")?;
        if (&summary[1] == "FAILED") == (failed == Integer::from(0u64)) {
            return Err(refused(text!(
                "summary status disagrees with its failed count in ",
                self.current,
                ": ",
                repr(stripped)
            )));
        }
        let counts = [
            self.count(&summary, 2, "passed")?,
            failed,
            self.count(&summary, 4, "ignored")?,
            self.count(&summary, 6, "filtered")?,
        ];
        if let Some(name) = self.summary().book(counts)
            && self.passing.is_none()
        {
            self.passing = Some(text!(
                "the ",
                name,
                " count in ",
                self.current,
                " sums past ",
                MAX_INTEGER_DIGITS,
                " digits"
            ));
        }
        Ok(())
    }

    /// `count` reads group `group` of `summary` as an integer, or faults with a sentence that names
    /// `name` and the current target.
    fn count(&self, summary: &Captures<'_>, group: usize, name: &str) -> Result<Integer, Error> {
        python::decimal(&summary[group]).map_err(|error| {
            Error::Fault(text!(
                "the ",
                name,
                " count in ",
                self.current,
                " reads as no integer: ",
                error
            ))
        })
    }

    /// `summary` returns the current target's entry, created at the end of `summaries` on its first use.
    fn summary(&mut self) -> &mut Summary {
        let at = match self.index.get(&self.current).copied() {
            Some(at) => at,
            None => {
                self.index
                    .insert(self.current.clone(), self.summaries.len());
                self.summaries.push((self.current.clone(), new_summary()));
                self.summaries.len() - 1
            }
        };
        &mut self.summaries[at].1
    }

    fn record(&mut self, name: String, verdict: Verdict) {
        self.summary().names(verdict).push(name);
    }

    fn commit(&mut self) {
        if let (Some(name), Some(verdict)) = (self.started.take(), self.verdict.take()) {
            self.record(name, verdict);
        }
    }
}

#[cfg(test)]
#[path = "summaries_tests.rs"]
mod tests;
