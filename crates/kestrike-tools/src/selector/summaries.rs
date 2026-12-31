//! The parser extracts each target's summary counts and case names from a libtest run's text.
//!
//! The parser applies [`Text::strip`] to each line before matching it against the rules. It
//! refuses a line that holds a lone surrogate. Otherwise the first matching rule, in this order, decides
//! the line: a target header, a cancel or timeout marker, a case's outcome on its own line, a lone verdict
//! while a case is started, a case's start, a line that does not start with `test result:`, and a summary
//! line; [`Line::read`] is that reading of one line. The parser refuses a marker, a malformed summary
//! and a summary whose status disagrees with its failed count, passes over a line that does not start
//! with `test result:`, and stops at the first line it refuses.
//!
//! A cancel or timeout marker is a line that starts with `##[error]` and holds `was canceled` or
//! `timed out` behind it, a line that holds `(signal: N, SIGKILL` or `(signal: N, SIGTERM` where `N` is
//! one or more decimal digits of Unicode 13.0, or the line `Killed` or `Terminated`.
//!
//! The last lone verdict after a case starts supplies its verdict. A header, an outcome, a start, a
//! summary line and the end of the text each commit the started case first: the parser records the case
//! with its verdict under the current target, or drops the case if it lacks a verdict.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::LazyLock;

use regex::{Captures, Regex};

use crate::classes::{NONSPACE, SPACE, compiled};
use crate::json::{Integer, MAX_INTEGER_DIGITS};
use crate::python::{self, DIGIT};
use crate::text::{Text, text};
use crate::verify_receipts::{QUOTED, cut, cut_note};

/// The code of every refusal of [`parse_summaries`].
pub const EXECUTION_MISMATCH: i32 = 4;

/// The code of a refusal that blames the run's inputs: a file that the tool cannot read, or a capture whose
/// form shows that its command ended short or printed lines that the tool cannot judge.
pub const TOOL_FAILURE: i32 = 2;

/// The code of a refusal that blames the declared tests: a test name that a listing repeats in one target,
/// or inputs that list tests that disagree with the inventory's declaration.
pub const INVENTORY_MISMATCH: i32 = 1;

/// The target of the lines above the text's first header.
pub(super) const DEFAULT_TARGET: &str = "<listing>";

/// The start of a documentation-test target's name.
pub(super) const DOC_PREFIX: &str = "doc:";

static RUNNING: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"\A{SPACE}*Running (?:unittests )?({NONSPACE}+) \(((?:.*/)?([^/()]+?)(?:-[0-9a-f]+)?(?:\.exe)?)\){SPACE}*\z"
    ))
});

static DOC_TESTS: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"\A{SPACE}*Doc-tests ({NONSPACE}+){SPACE}*\z")));

pub(super) static OUTCOME: LazyLock<Regex> = LazyLock::new(|| {
    compiled(
        r"\Atest (.+?)( - (?:should panic|compile fail|compile))? \.\.\. (ok|FAILED|ignored)(?:, .*)?\z",
    )
});

pub(crate) static STARTED: LazyLock<Regex> = LazyLock::new(|| {
    compiled(r"\Atest (.+?)( - (?:should panic|compile fail|compile))? \.\.\.(?: (.*))?\z")
});

pub(super) static FINISHED: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"\A(ok|FAILED|ignored)(?:, .*)?\z"));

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

/// Every selector function refuses its input with this value. `Display` writes the reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    code: i32,
    reason: Text,
}

impl Refusal {
    pub(super) fn new(code: i32, reason: Text) -> Self {
        Self { code, reason }
    }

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

/// `Refused` carries a refusal: the code its caller exits with and the reason it writes. `Fault` is a
/// failure whose message names a value the rules cannot judge or a buffer the allocator refuses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    Refused(Refusal),
    /// The input holds a value that the function's rules cannot judge, such as a count of more than
    /// [`MAX_INTEGER_DIGITS`] digits, or the allocator refuses a buffer the function asks for; the message
    /// names the value or the buffer and where it stands.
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

/// `Summary` aggregates the counts and case names of one target. The counts are sums over the target's
/// summary lines. The names come from the target's case lines, or from its outcome record after
/// [`Summary::take_record`]. The summary-line counts can differ from the lengths of the name lists.
/// [`Summary::sections`] cuts the counts and the names of the case lines at each summary line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    starts: Vec<Start>,
    cuts: Vec<Cut>,
    passed: Integer,
    failed: Integer,
    ignored: Integer,
    filtered: Integer,
    ok: Vec<String>,
    failed_names: Vec<String>,
    ignored_names: Vec<String>,
    recorded: bool,
}

/// `Start` is what [`Summary`] keeps of one `Running` line of the target: the executable's path, and how
/// many of the target's summary lines, and of the names in each of the three lists, stand ahead of the
/// line.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Start {
    program: String,
    lines: usize,
    names: [usize; 3],
}

/// `Cut` is what [`Summary`] keeps of one summary line.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Cut {
    counts: [Integer; 4],
    /// The length of `ok`, `failed_names` and `ignored_names` at the line.
    ends: [usize; 3],
}

/// `Section` is one summary line of a target with the cases recorded for the target since its previous
/// summary line.
pub(super) struct Section<'a> {
    /// Whether one `Running` line of the target, and no more, stands between the previous summary line and
    /// this one, ahead of each case of the section: the section is then the text of one call.
    pub opened: bool,
    /// The line's passed, failed, ignored and filtered counts.
    pub counts: &'a [Integer; 4],
    /// The names of the cases recorded as `ok`, as `FAILED` and as `ignored`.
    pub names: [&'a [String]; 3],
}

impl Summary {
    /// The count of summary lines under the target.
    pub fn lines(&self) -> usize {
        self.cuts.len()
    }

    /// `programs` returns the program of each [`Start`] of the target, one with no summary line behind it
    /// among them, in the text's order.
    pub(super) fn programs(&self) -> Vec<&str> {
        let programs = self.starts.iter().map(|start| start.program.as_str());
        programs.collect()
    }

    /// `sections` returns the target's summary lines in the text's order. A case recorded behind the last
    /// one stands in no section, and after [`Summary::take_record`] no section holds a name.
    pub(super) fn sections(&self) -> Vec<Section<'_>> {
        let mut from = [0; 3];
        let sections = self.cuts.iter().enumerate().map(|(place, cut)| {
            let mut starts = self.starts.iter().filter(|start| start.lines == place);
            let opened = starts.next().is_some_and(|start| start.names == from);
            let opened = opened && starts.next().is_none();
            let [ok, failed, ignored] = std::mem::replace(&mut from, cut.ends);
            Section {
                opened,
                counts: &cut.counts,
                names: [
                    &self.ok[ok..cut.ends[0]],
                    &self.failed_names[failed..cut.ends[1]],
                    &self.ignored_names[ignored..cut.ends[2]],
                ],
            }
        });
        sections.collect()
    }

    /// `joined` is the summary that one run of the sections' cases prints: every name under one summary
    /// line that holds the sums of the counts and filters out nothing. A name recorded behind the last
    /// summary line stays in its list, where no count holds it.
    pub(super) fn joined(self) -> Self {
        let mut whole = new_summary();
        whole.ok = self.ok;
        whole.failed_names = self.failed_names;
        whole.ignored_names = self.ignored_names;
        let counts = [self.passed, self.failed, self.ignored, Integer::from(0u64)];
        whole.book(counts);
        whole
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

    /// `recorded` is true after [`Summary::take_record`].
    pub fn recorded(&self) -> bool {
        self.recorded
    }

    /// `take_record` replaces the names of the case lines with a record's `ok`, `failed` and `ignored`
    /// names, which no summary line cuts. It returns the count of the record's names that the case lines of
    /// the same verdict lack.
    pub(super) fn take_record(&mut self, [ok, failed, ignored]: [Vec<String>; 3]) -> usize {
        for cut in &mut self.cuts {
            cut.ends = [0; 3];
        }
        let held = [
            &mut self.ok,
            &mut self.failed_names,
            &mut self.ignored_names,
        ];
        let mut unread = 0;
        for (held, record) in held.into_iter().zip([ok, failed, ignored]) {
            let read: HashSet<&str> = held.iter().map(String::as_str).collect();
            unread += record
                .iter()
                .filter(|name| !read.contains(name.as_str()))
                .count();
            *held = record;
        }
        self.recorded = true;
        unread
    }

    fn names(&mut self, verdict: Verdict) -> &mut Vec<String> {
        match verdict {
            Verdict::Ok => &mut self.ok,
            Verdict::Failed => &mut self.failed_names,
            Verdict::Ignored => &mut self.ignored_names,
        }
    }

    /// The length of `ok`, `failed_names` and `ignored_names`.
    fn ends(&self) -> [usize; 3] {
        [&self.ok, &self.failed_names, &self.ignored_names].map(Vec::len)
    }

    /// `book` cuts the target's names at one summary line and adds the line's four counts to the sums. It
    /// returns the name of the first count whose sum would exceed
    /// [`MAX_INTEGER_DIGITS`] digits; each such count retains its previous value.
    fn book(&mut self, counts: [Integer; 4]) -> Option<&'static str> {
        self.cuts.push(Cut {
            counts: counts.clone(),
            ends: self.ends(),
        });
        let [passed, failed, ignored, filtered] = counts;
        let mut overflow = None;
        for (name, held, count) in [
            ("passed", &mut self.passed, passed),
            ("failed", &mut self.failed, failed),
            ("ignored", &mut self.ignored, ignored),
            ("filtered", &mut self.filtered, filtered),
        ] {
            match Integer::sum([&*held, &count]) {
                Some(sum) => *held = sum,
                None => {
                    overflow.get_or_insert(name);
                }
            }
        }
        overflow
    }
}

/// `new_summary` sets each count to zero and each list of case names to empty.
pub fn new_summary() -> Summary {
    let zero = || Integer::from(0u64);
    Summary {
        starts: Vec::new(),
        cuts: Vec::new(),
        passed: zero(),
        failed: zero(),
        ignored: zero(),
        filtered: zero(),
        ok: Vec::new(),
        failed_names: Vec::new(),
        ignored_names: Vec::new(),
        recorded: false,
    }
}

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
            "ignored" => Self::Ignored,
            other => unreachable!("a verdict group matched {other:?}"),
        }
    }
}

/// The target a header line names. For a `Running ` line that [`RUNNING`] matches, it is the last
/// `/`-separated component inside the parentheses, with a lower-case hexadecimal suffix and `.exe`
/// dropped where a nonempty name remains. For a `Doc-tests ` line that [`DOC_TESTS`] matches, it is
/// `doc:` and the crate's name. Any other line gives `None`.
pub fn target_of(stripped: &str) -> Option<String> {
    if stripped.starts_with("Running ") {
        return RUNNING
            .captures(stripped)
            .map(|running| running[3].to_owned());
    }
    if stripped.starts_with("Doc-tests ") {
        return DOC_TESTS
            .captures(stripped)
            .map(|doc| format!("{DOC_PREFIX}{}", &doc[1]));
    }
    None
}

pub fn executable_of(stripped: &str) -> Option<&str> {
    stripped
        .rsplit_once(" (")
        .and_then(|(_, path)| path.strip_suffix(')'))
}

/// `started` returns the path of a line that [`target_of`] reads as a `Running` line, whole: a directory
/// of the path can hold ` (`, where [`executable_of`] cuts it.
fn started(stripped: &str) -> Option<&str> {
    let running = RUNNING.captures(stripped)?;
    running.get(2).map(|path| path.as_str())
}

/// `unnamed_start` returns the first line of `run` that opens as a `Running` line and that [`target_of`]
/// reads no target from, as one whose source holds a blank. [`parse_summaries`] leaves the cases behind
/// such a line to the target above it.
pub(super) fn unnamed_start(run: &Text) -> Option<Text> {
    let mut lines = run.splitlines().into_iter().map(|line| line.strip());
    lines.find(|line| {
        let line = line.to_str().unwrap_or_default();
        line.starts_with("Running ") && target_of(line).is_none()
    })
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
        starts: HashMap::new(),
        started: None,
        verdict: None,
        overflow: None,
    };
    for range in run.line_ranges() {
        let mut line = Text::new();
        line.push_range(run, range);
        parser.read(&line.strip())?;
    }
    parser.commit();
    for (target, summary) in &mut parser.summaries {
        summary.starts = parser.starts.remove(target).unwrap_or_default();
    }
    match parser.overflow {
        Some(sentence) => Err(Error::Fault(sentence)),
        None => Ok(parser.summaries),
    }
}

fn refused(reason: Text) -> Error {
    Error::Refused(Refusal::new(EXECUTION_MISMATCH, reason))
}

pub(super) fn quoted(line: &Text) -> Text {
    match cut(line, QUOTED) {
        Some((first, more)) => text!(first.repr(), cut_note(more)),
        None => Text::from(line.repr()),
    }
}

fn named(words: &str) -> String {
    match words.char_indices().nth(QUOTED) {
        Some((at, _)) => {
            let more = words[at..].chars().count();
            format!("{}{}", &words[..at], cut_note(more))
        }
        None => words.to_owned(),
    }
}

/// What one line of a run is to the parser: the first of its rules that holds for the line, less
/// the white space at its ends, in the order of the variants.
pub(crate) enum Line<'a> {
    /// A target header, with the target it names.
    Header(String),
    /// A cancel or timeout marker.
    Marker,
    /// A case's outcome on its own line: the case's name and the word of its verdict.
    Outcome(&'a str, &'a str),
    /// A lone verdict behind a started case: the word of the verdict.
    Verdict(&'a str),
    /// A case's start: the case's name.
    Start(&'a str),
    /// A line that does not start with `test result:`, which the parser passes over.
    Passed,
    /// A line that starts with `test result:`, which the parser reads as a summary line.
    Summary,
}

impl<'a> Line<'a> {
    /// `read` is what `stripped` is to the parser, where `started` says whether a case is started
    /// ahead of the line: a lone verdict is one only behind a started case. `stripped` is a line of
    /// [`Text::splitlines`] less the white space at its ends, as [`Text::strip`] leaves it.
    /// [`parse_summaries`] reads each line through this function, so a caller that reads a run's
    /// lines through it names a case's lines as the parser does.
    pub(crate) fn read(stripped: &'a str, started: bool) -> Self {
        let group = |found: &Captures<'a>, at: usize| {
            let group = found
                .get(at)
                .expect("the pattern's group takes part in each match");
            group.as_str()
        };
        if let Some(header) = target_of(stripped) {
            return Self::Header(header);
        }
        if INTERRUPTED.is_match(stripped) {
            return Self::Marker;
        }
        if let Some(outcome) = OUTCOME.captures(stripped) {
            return Self::Outcome(group(&outcome, 1), group(&outcome, 3));
        }
        if started && let Some(finished) = FINISHED.captures(stripped) {
            return Self::Verdict(group(&finished, 1));
        }
        if let Some(begun) = STARTED.captures(stripped) {
            return Self::Start(group(&begun, 1));
        }
        match stripped.starts_with("test result:") {
            true => Self::Summary,
            false => Self::Passed,
        }
    }
}

struct Parser {
    summaries: Vec<(String, Summary)>,
    /// The place in `summaries` of each target's entry.
    index: HashMap<String, usize>,
    current: String,
    /// The `Running` lines of each target. A target that holds nothing else gets no entry in `summaries`.
    starts: HashMap<String, Vec<Start>>,
    started: Option<String>,
    verdict: Option<Verdict>,
    /// The sentence of the first sum that exceeds [`MAX_INTEGER_DIGITS`] digits.
    overflow: Option<Text>,
}

impl Parser {
    /// `read` applies to `stripped` the rule that [`Line::read`] names for it.
    fn read(&mut self, stripped: &Text) -> Result<(), Error> {
        let Some(line) = stripped.to_str() else {
            return Err(self.mismatch("lone surrogate", stripped));
        };
        match Line::read(line, self.started.is_some()) {
            Line::Header(header) => {
                self.commit();
                self.current = header;
                if let Some(program) = started(line) {
                    self.start(program);
                }
            }
            Line::Marker => {
                return Err(refused(text!(
                    "cancel or timeout marker: ",
                    quoted(stripped)
                )));
            }
            Line::Outcome(name, verdict) => {
                self.commit();
                self.record(name.to_owned(), Verdict::of(verdict));
            }
            Line::Verdict(verdict) => self.verdict = Some(Verdict::of(verdict)),
            Line::Start(name) => {
                self.commit();
                self.started = Some(name.to_owned());
            }
            Line::Summary => {
                self.commit();
                return self.summary_line(stripped, line);
            }
            Line::Passed => {}
        }
        Ok(())
    }

    /// `summary_line` reads the failed count and checks the status before it reads the other counts.
    fn summary_line(&mut self, stripped: &Text, line: &str) -> Result<(), Error> {
        let Some(summary) = SUMMARY.captures(line) else {
            return Err(self.mismatch("malformed summary", stripped));
        };
        let failed = self.count(&summary, 3, "failed")?;
        if (&summary[1] == "FAILED") == (failed == Integer::from(0u64)) {
            return Err(self.mismatch("summary status disagrees with its failed count", stripped));
        }
        let counts = [
            self.count(&summary, 2, "passed")?,
            failed,
            self.count(&summary, 4, "ignored")?,
            self.count(&summary, 6, "filtered")?,
        ];
        if let Some(name) = self.summary().book(counts)
            && self.overflow.is_none()
        {
            self.overflow = Some(text!(
                "the ",
                name,
                " count in ",
                named(&self.current),
                " sums past ",
                MAX_INTEGER_DIGITS,
                " digits"
            ));
        }
        Ok(())
    }

    fn mismatch(&self, what: &str, stripped: &Text) -> Error {
        refused(text!(
            what,
            " in ",
            named(&self.current),
            ": ",
            quoted(stripped)
        ))
    }

    /// `count` reads group `group` of `summary` as an integer, or faults with a sentence that names
    /// `name` and the current target.
    fn count(&self, summary: &Captures<'_>, group: usize, name: &str) -> Result<Integer, Error> {
        python::decimal(&summary[group]).map_err(|error| {
            Error::Fault(text!(
                "the ",
                name,
                " count in ",
                named(&self.current),
                " reads as no integer: ",
                named(&error)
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

    /// `start` keeps a [`Start`] of `program` for the current target.
    fn start(&mut self, program: &str) {
        let held = self.index.get(&self.current);
        let held = held.map(|&at| &self.summaries[at].1);
        let start = Start {
            program: program.to_owned(),
            lines: held.map_or(0, Summary::lines),
            names: held.map_or([0; 3], Summary::ends),
        };
        let starts = self.starts.entry(self.current.clone());
        starts.or_default().push(start);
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
