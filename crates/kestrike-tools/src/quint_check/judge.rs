//! A Quint case's judgment: the facts of a run whose log and exit status pass the checks of its
//! command, or the class and sentence of its refusal. The judgment is a function of its arguments: the
//! dispatch, the case, the log, the status and the session model's lists from one text.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::case::property_repr;
use super::session_argv::{SAMPLES, STEPS};
use super::session_cases::reach_action;
use super::traces::differing;
use super::{Case, Command, Dispatch, Expected, Refusal, forms};
use crate::json::{Integer, Object, Value};
use crate::text::{is_line_break, newlines};
use crate::tla_check::outcomes;
use crate::{classes, python};

#[cfg(test)]
#[path = "judge_tests.rs"]
mod tests;

/// The traces the Connect replay runs: 50 of the replay model's `step` and 10 of its reopen recipe.
pub const REPLAY_TRACES: u64 = 60;

/// `LISTED` caps the action and witness counts separately in each [`SessionModel`].
/// A [`SessionModel`] holds an owned copy of each listed name, and the cap limits the count of those copies.
const LISTED: usize = 1 << 12;

/// A refusal quotes at most `QUOTED` characters of a log line.
const QUOTED: usize = 200;

/// The Quint judge reads `Mismatch` and `Incomplete` as an outcome mismatch.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Refused {
    /// The log or the status differs from the case's declared outcome.
    Mismatch(String),
    /// The command stopped before its declared outcome completed.
    Incomplete(String),
    /// A dispatch refusal, a command without a verdict for its family, a log number or pair the
    /// judgment cannot read, or a `BOUND` or a declared depth it cannot read or print.
    Value(String),
    /// A loop or a prefix of the trace names a state that holds no block.
    Key(String),
}

/// The session model's values a judgment reads, taken from one text.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SessionModel {
    actions: Vec<String>,
    witnesses: Vec<String>,
}

impl SessionModel {
    #[cfg(target_os = "linux")]
    pub(crate) fn actions(&self) -> &[String] {
        &self.actions
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn witnesses(&self) -> &[String] {
        &self.witnesses
    }

    #[cfg(any(target_os = "linux", test))]
    pub(super) fn no_session() -> Self {
        Self {
            actions: Vec::new(),
            witnesses: Vec::new(),
        }
    }

    /// `new` takes the actions and witness names from `text`, the session model's text with normalized
    /// line endings. For the runner's judgment of the session replay that is the copy staged in the case's
    /// directory, which the replay's test read. For every other judgment it is the text of the load that
    /// lists the cases, or, where that load fails, of a read of the model file by itself. `path` names that
    /// model in a refusal of a list.
    ///
    /// # Errors
    ///
    /// A refusal from [`model_actions`] takes precedence over a witness-list refusal from `copied`.
    pub fn new(text: &str, path: &Path) -> Result<Self, Refusal> {
        let actions = model_actions(text, path)?;
        let witnesses = copied(path, "witnesses", forms::witnesses(text))?;
        Ok(Self { actions, witnesses })
    }
}

/// `copied` returns an owned copy of each name of `names`, in order, duplicates included.
///
/// # Errors
///
/// `copied` returns `<path>: the model lists more than <LISTED> <what>` when `names` yields more than [`LISTED`] names.
/// `copied` returns `<path>: out of memory for the model's <what>` if reserving capacity for a name or the result vector fails.
fn copied<'t>(
    path: &Path,
    what: &str,
    names: impl Iterator<Item = &'t str>,
) -> Result<Vec<String>, Refusal> {
    let refused = |reason: String| Refusal(format!("{}: {reason}", path.display()));
    let mut held = Vec::new();
    for name in names {
        if held.len() == LISTED {
            let reason = format!("the model lists more than {LISTED} {what}");
            return Err(refused(reason));
        }
        let mut copy = String::new();
        let reserved = copy.try_reserve_exact(name.len());
        let reserved = reserved.and_then(|()| held.try_reserve(1));
        reserved.map_err(|_| refused(format!("out of memory for the model's {what}")))?;
        copy.push_str(name);
        held.push(copy);
    }
    Ok(held)
}

/// `pattern` with `\w`, `\d` and `\s` read as the classes of a `str` pattern of Python 3.9.
fn python_pattern(pattern: &str) -> Regex {
    let pattern = pattern.replace(r"\w", &python::WORD);
    let pattern = pattern.replace(r"\d", &python::DIGIT);
    classes::compiled(&pattern.replace(r"\s", classes::SPACE))
}

const EDGE_OPENS: &str = r"Back\s+to\s+state(?:\p{N}|[^\w]|\z)";
const SUMMARY_OPENS: &str = r#"(?:(?:[^\s"][^\s]*|"[^\s"]*"[^\s]*)\s+)?states\s+generated"#;
const DEPTH_OPENS: &str = r"The\s+depth\s+of\s+the\s+complete\s+state\s+graph\s+search(?:[^\w]|\z)";
const LABEL_OPENS: &str = r"State ([^\s:]+): ";
const RUN_END_OPENS: &str = r"Finished in |\[(?:ok|violation)\]|Trace exploration spec path:";

macro_rules! patterns {
    ($($name:ident = $text:expr;)*) => {
        $(static $name: LazyLock<Regex> = LazyLock::new(|| python_pattern($text));)*
    };
}

patterns! {
    STEP = r"(?ms)^  action step = any \{\n(.*?)^  \}$";
    NONDET = r"(?m)^\s*nondet .*$";
    CALL = r"\([^()]*\)";
    NAME = r"\w+";
    HEADER = r"\AState (\d+): ";
    LAST = r"(?ms)^(?:/\\ )?(?:q1case_)?session_last = (.*?)(?:\n/\\ |\n\n|\z)";
    BACK = r"\ABack to state (\d+)(?:\.|: (<.+>))?\z";
    EDGE = &format!(r"\A(?:\s|\p{{Cc}}|\p{{Cf}})*{EDGE_OPENS}");
    PEER = r#"peer \|-> "(\w+)""#;
    ACT = r#"act \|-> "(\w+)""#;
    FRAME = r"frame\s*\|->\s*";
    SOME = r"\A\[\s*Some\s*\|->\s*";
    ERROR = "(?i)error";
    CORE = r"\Acore replay: traces=(\d+) actions=(\d+) agreement=all\z";
    CONNECT = r"\Aq1 connect replay: traces=(\d+) actions=(\d+) longest=(\d+) per_action=([\w:,]+) agreement=all\z";
    LENGTHS = r"\ATrace length statistics: max=(\d+), min=(\d+), average=([\d.]+)\z";
    WITNESSED = r"\A(\w+) was witnessed in (\d+) trace\(s\) out of (\d+) explored(?: \(\d+\.\d+%\))?\z";
    WITNESS = r"\A[^\s]+ was witnessed in";
    RESULT = r"\Atest result: ok\. 1 passed;(?: 0 failed(?:; \d+ ignored(?:; \d+ measured(?:; \d+ filtered out(?:; finished in [0-9]+\.[0-9]+s)?)?)?)?;?)?\z";
    FAILED = r"\Atest result: FAILED\. 0 passed; 1 failed; \d+ ignored; \d+ measured; \d+ filtered out; finished in [0-9]+\.[0-9]+s\z";
    PANICKED = r"\Athread '(.+)' (?:\(\d+\) )?panicked at [^\s]+:\d+:\d+:\z";
    EVIDENCE = &format!(r"{RESULTED}|{CHANGED}|{THREAD}.*? panicked at ");
    STARTED = r"\Atest ([^\s]+) \.\.\. ";
    SLOW = r"\Atest ([^\s]+) has been running for over \d+ seconds\z";
    RAN = r"\Arunning \d+ tests?(?: \(shuffle seed: \d+\))?\z";
    ROOT = r"\AParsing file (?:.*/)?([^/]+)\.tla(?: \(file:[^\s]*\))?\z";
    STATES = r"\A(\d+) states generated, (\d+) distinct states found, (\d+) states left on queue\.?\z";
    SUMMARY = &format!(r"\A\s*{SUMMARY_OPENS}");
    DEPTH = r"\AThe depth of the complete state graph search is (\d+)\.?\z";
    SEARCHED = &format!(r"\A\s*{DEPTH_OPENS}");
    TRAILER = &format!(r"\A(?:{EDGE_OPENS}|Error:|Finished checking |Progress\(|The coverage statistics at |<[^>\n]+>: \d+:\d+|End of statistics(?:\.| \()|{RUN_END_OPENS}|{DEPTH_OPENS}|{SUMMARY_OPENS}|{LABEL_OPENS})");
    ENDED = &format!(r"\A(?:{RUN_END_OPENS}|{DEPTH_OPENS}|{SUMMARY_OPENS})");
    LABEL = &format!(r"\A{LABEL_OPENS}");
    HEADING = r"\A(?:\s|\p{Cc}|\p{Cf})*State\s+(?:[^\s:]+\s*:.?|:(?:\s|\z)|\d+(?:[^:]|\z))";
}

macro_rules! refuse {
    ($class:ident, $name:expr, $($reason:tt)+) => {
        return Err(Refused::$class(format!("{}: {}", $name, format_args!($($reason)+))))
    };
}

/// `step_block` returns the lines between a line `  action step = any {` and the next line `  }`.
///
/// # Errors
///
/// `step_block` returns a `Refusal` when `text` holds no such block.
pub(super) fn step_block(text: &str) -> Result<&str, Refusal> {
    let refusal = || Refusal("the model has no `step` action".into());
    let block = STEP.captures(text).ok_or_else(refusal)?;
    Ok(block.get(1).map_or("", |lines| lines.as_str()))
}

/// `model_actions` returns `init` followed by the words of the `step` block in order, duplicates
/// included. It removes the block's `nondet` lines, then each innermost parenthesized group in one pass,
/// and skips the word `any`.
///
/// # Errors
///
/// `model_actions` returns a `Refusal` when `text` lacks the block described by [`step_block`].
/// `model_actions` returns the refusal of `copied`, which names `path`, for the list of actions.
pub fn model_actions(text: &str, path: &Path) -> Result<Vec<String>, Refusal> {
    let lines = NONDET.replace_all(step_block(text)?, "");
    let choices = CALL.replace_all(&lines, "");
    let words = NAME.find_iter(&choices).map(|m| m.as_str());
    let words = words.filter(|&name| name != "any");
    copied(path, "actions", std::iter::once("init").chain(words))
}

fn number(digits: &str) -> Result<Integer, Refused> {
    python::decimal(digits).map_err(Refused::Value)
}

fn int(text: &str) -> Result<Integer, Refused> {
    python::int(&Value::String(python::ascii_digits(text).into())).map_err(Refused::Value)
}

fn members<const N: usize>(members: [(&str, Value); N]) -> Object {
    let mut object = Object::new();
    for (key, value) in members {
        object.insert(key, value);
    }
    object
}

fn first<'h>(found: regex::Captures<'h>) -> &'h str {
    found.get(1).map_or("", |group| group.as_str())
}

fn cut(text: &str) -> (&str, usize) {
    let end = text.char_indices().nth(QUOTED);
    let (shown, rest) = text.split_at(end.map_or(text.len(), |(at, _)| at));
    (shown, rest.chars().count())
}

fn quoted(line: &str) -> String {
    let (shown, more) = cut(line);
    let shown = python::repr(&Value::String(shown.into()));
    match more {
        0 => shown,
        more => format!("{shown} and {more} more characters"),
    }
}

fn numbered(digits: &str) -> String {
    match cut(digits) {
        (shown, 0) => shown.to_owned(),
        (shown, more) => format!("{shown} and {more} more digits"),
    }
}

fn counted(number: &Integer) -> String {
    numbered(&number.to_string())
}

static FORMAT: LazyLock<classes::Class> = LazyLock::new(|| classes::Class::new(r"\p{Cf}"));

fn bare(text: &str) -> &str {
    text.trim_matches(|c: char| c.is_whitespace() || c.is_control() || FORMAT.contains(c))
}

/// TLC prints the header `State N: Stuttering` after the last state of a behavior that stutters.
fn stutters(rest: &str) -> bool {
    bare(rest) == "Stuttering"
}

enum Ending<'l> {
    Last,
    Stuttering,
    Back { from: Integer, to: &'l str },
}

struct Trace<'l> {
    states: BTreeMap<Integer, &'l str>,
    ending: Ending<'l>,
    rising: bool,
}

/// `blocks` keeps the last state text for each state number.
/// A state's text ends at the first `TRAILER` line below its header, at the next header, or at the end of `log`.
/// When `invariant` is false, a stuttering marker in the final header sets `Ending::Stuttering` if its number is one greater than the preceding header's number.
/// A header whose line is one action label, as `<Initial predicate>`, needs nonblank text below that line.
/// Other headers, including `<<` tuple headers, require nonblank text after `State N: `.
/// `lines` must be the lines of this `log`.
fn blocks<'l>(
    log: &'l str,
    lines: &[Line<'l>],
    name: &str,
    invariant: bool,
) -> Result<Trace<'l>, Refused> {
    let header = |(at, line): (usize, &Line<'l>)| Some((at, HEADER.captures(line.text)?));
    let headers: Vec<_> = lines.iter().enumerate().filter_map(header).collect();
    let offset = |at: usize| lines.get(at).map_or(log.len(), |line| line.at);
    let mut states = BTreeMap::new();
    let mut printed = BTreeMap::new();
    let mut ending = Ending::Last;
    for (at, (line, header)) in headers.iter().enumerate() {
        let next = headers.get(at + 1);
        let limit = next.map_or(lines.len(), |(line, _)| *line);
        let end = state_end(lines, *line, limit);
        let opened = header.get_match().end();
        let rest = &lines[*line].text[opened..];
        let text = &log[lines[*line].at + opened..offset(end)];
        let below = &log[offset(line + 1)..offset(end)];
        if stutters(rest) {
            if invariant {
                refuse! { Mismatch, name, "the trace of an invariant's violation holds the stuttering marker of state {}", numbered(&header[1]) }
            }
            if let Some((_, next)) = next {
                refuse! { Mismatch, name, "the trace's state {} follows the stuttering marker of state {}", numbered(&next[1]), numbered(&header[1]) }
            }
            let wanted = match at.checked_sub(1) {
                Some(before) => {
                    let before = number(&headers[before].1[1])?;
                    Integer::sum([&before, &Integer::from(1u64)])
                }
                None => None,
            };
            if wanted != Some(number(&header[1])?) {
                refuse! { Mismatch, name, "the trace's stuttering marker is numbered {}, not one past the state before it", numbered(&header[1]) }
            }
            let mut warned = false;
            for under in &lines[line + 1..] {
                let hinted = warned && under.text == STUTTER_HINT;
                warned = under.text == STUTTER_WARNING;
                if hinted || warned || under.text.starts_with("Progress(") {
                    continue;
                }
                if TRAILER.is_match(under.text) {
                    break;
                }
                if !bare(under.text).is_empty() {
                    refuse! { Mismatch, name, "the trace's stuttering marker of state {} holds text below it", numbered(&header[1]) }
                }
            }
            ending = Ending::Stuttering;
            break;
        }
        let label = bare(rest);
        let opens = label.starts_with('<') && !label.starts_with("<<");
        if opens && !one_label(label) {
            refuse! { Mismatch, name, "the trace's state {} is headed {}, not by one action label", numbered(&header[1]), quoted(label) }
        }
        let marker = label.strip_prefix("Stuttering");
        if marker.is_some_and(|more| !more.starts_with(python::is_word)) {
            refuse! { Mismatch, name, "the trace's state {} is headed {}, not by the stuttering marker alone", numbered(&header[1]), quoted(label) }
        }
        let held = if opens { below } else { text };
        if bare(held).is_empty() {
            refuse! { Mismatch, name, "the trace's state {} holds no state under its header", numbered(&header[1]) }
        }
        if let Some((_, next)) = next {
            let ended = |line: &&Line<'l>| {
                let openers = [&ENDED, &SUMMARY, &SEARCHED];
                openers.iter().any(|opener| opener.is_match(line.text))
            };
            if let Some(ended) = lines[line + 1..limit].iter().find(ended) {
                let (above, below) = (numbered(&header[1]), numbered(&next[1]));
                refuse! { Mismatch, name, "the violation's trace holds the line {} between its states {above} and {below}", quoted(ended.text) }
            }
        }
        let state = number(&header[1])?;
        states.insert(state.clone(), text);
        printed.insert(state.clone(), at);
        let closed = lines.get(end).filter(|_| next.is_none());
        if let Some(to) = closed.and_then(|line| back(line.text)) {
            ending = Ending::Back { from: state, to };
        }
    }
    let damaged = |line: &&Line<'l>| EDGE.is_match(line.text) && back(line.text).is_none();
    if let Some(edge) = lines.iter().find(damaged) {
        let edge = quoted(edge.text);
        refuse! { Mismatch, name, "the violation's trace holds the back edge {edge}, not one of the form 'Back to state <state>'" }
    }
    if invariant && lines.iter().any(|line| EDGE.is_match(line.text)) {
        refuse! { Mismatch, name, "the trace of an invariant's violation holds a back edge" }
    }
    let kept = printed.values();
    let rising = kept.clone().zip(kept.skip(1)).all(|(low, high)| low < high);
    Ok(Trace {
        states,
        ending,
        rising,
    })
}

fn one_label(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.first() != Some(&b'<') {
        return false;
    }
    let mut strings = Strings::new(text);
    let (mut tuples, mut at) = (0_usize, 1);
    while at < bytes.len() {
        let quoted = strings.hold(at);
        let pair = bytes.get(at + 1) == Some(&bytes[at]);
        let arrow = bytes[..at].ends_with(b"-") || bytes[..at].ends_with(b":");
        match bytes[at] {
            _ if quoted => at += 1,
            b'<' if pair => (tuples, at) = (tuples + 1, at + 2),
            b'<' => return false,
            b'>' if arrow => at += 1,
            b'>' if pair && tuples > 0 => (tuples, at) = (tuples - 1, at + 2),
            b'>' => return tuples == 0 && at + 1 == bytes.len(),
            _ => at += 1,
        }
    }
    false
}

fn back(line: &str) -> Option<&str> {
    let edge = BACK.captures(line)?;
    let labelled = edge.get(2).is_none_or(|label| one_label(label.as_str()));
    labelled.then(|| edge.get(1).map_or("", |to| to.as_str()))
}

/// `text` spans the line up to its terminating break, and `at` is its starting byte offset in the log.
#[derive(Clone, Copy)]
struct Line<'l> {
    at: usize,
    text: &'l str,
}

/// A line ends at each break recognized by [`is_line_break`] and at the end of `log`.
/// A CRLF pair ends one line.
fn lines(log: &str) -> impl Iterator<Item = Line<'_>> {
    let ends = |c: char| is_line_break(u32::from(c));
    let mut at = 0;
    std::iter::from_fn(move || {
        let rest = &log[at..];
        if rest.is_empty() {
            return None;
        }
        let end = rest.find(ends).unwrap_or(rest.len());
        let ending = &rest[end..];
        let broken = match ending.chars().next() {
            Some(_) if ending.starts_with("\r\n") => 2,
            Some(ended) => ended.len_utf8(),
            None => 0,
        };
        let line = Line {
            at,
            text: &rest[..end],
        };
        at += end + broken;
        Some(line)
    })
}

/// `state_end` returns the first line index strictly between `header` and `limit` whose line matches `TRAILER`, or `limit` otherwise.
fn state_end(lines: &[Line<'_>], header: usize, limit: usize) -> usize {
    let mut below = header + 1..limit;
    let report = below.find(|&at| TRAILER.is_match(lines[at].text));
    report.unwrap_or(limit)
}

/// # Errors
///
/// `held` returns [`Refused::Value`] when the allocation for `count` lines fails.
fn held<'l>(
    name: &str,
    count: usize,
    lines: impl Iterator<Item = Line<'l>>,
) -> Result<Vec<Line<'l>>, Refused> {
    let mut held = Vec::new();
    if held.try_reserve_exact(count).is_err() {
        refuse! { Value, name, "out of memory for the log's {count} lines" }
    }
    held.extend(lines.take(count));
    Ok(held)
}

const PASSED: &str = "[ok] No violation found";
const VIOLATED: &str = "[violation] Found an issue";

fn settled(log: &str, verdict: &str, other: &str) -> bool {
    let mut found = 0_usize;
    for line in lines(log) {
        if line.text.starts_with(other) {
            return false;
        }
        found += usize::from(line.text.starts_with(verdict));
    }
    found == 1
}

/// `summary` returns the search's state counts.
/// `summary` uses the last line of `log` that starts with the summary prefix.
///
/// # Errors
///
/// `summary` returns the last line that opens as a summary where that line is not of the whole form: a
/// count that is no number, an indented line, a line cut short or one with more behind its last word. No
/// earlier summary stands in for it: the counts and the depth behind an earlier summary are not those
/// the log ends on, so reading them would credit a search whose own end does not read.
fn summary<'l>(lines: &[Line<'l>]) -> Result<Option<(usize, regex::Captures<'l>)>, &'l str> {
    let Some(at) = lines.iter().rposition(|line| SUMMARY.is_match(line.text)) else {
        return Ok(None);
    };
    let line = lines[at].text;
    let whole = STATES.captures(line);
    whole.map(|whole| Some((at, whole))).ok_or(line)
}

/// `stray_header` returns the first `HEADING` match on a line that `LABEL` does not match.
/// The match spans the line prefix through the colon and one following character, if present.
/// For a number with no colon, the match spans the line prefix through the number and one following character, if present.
/// A stray header causes `blocks` and the label count in `violated` to understate the trace length.
fn stray_header<'l>(lines: &[Line<'l>]) -> Option<&'l str> {
    let stray = |line: &Line<'l>| {
        HEADING
            .find(line.text)
            .filter(|_| !LABEL.is_match(line.text))
    };
    lines.iter().find_map(stray).map(|heading| heading.as_str())
}

/// `events` collects the event of each consecutive state number from `from` while `within` holds. The
/// walk ends where the next number passes the integer limit, since no block's number exceeds it.
fn events<'l>(
    states: &BTreeMap<Integer, &'l str>,
    from: Integer,
    within: impl Fn(&Integer) -> bool,
) -> Result<Vec<&'l str>, Refused> {
    let (mut found, mut number) = (Vec::new(), Some(from));
    while let Some(at) = number.filter(&within) {
        let block = states.get(&at);
        let block = block
            .ok_or_else(|| Refused::Key(format!("the trace holds no state {}", counted(&at))))?;
        found.push(event(block).unwrap_or(""));
        number = Integer::sum([&at, &Integer::from(1u64)]);
    }
    Ok(found)
}

fn event(block: &str) -> Option<&str> {
    let event = first(LAST.captures(block)?);
    let whole = record(event);
    let alone = event[whole.len()..].trim().is_empty();
    Some(if alone { whole } else { "" })
}

const MISMATCH: [&str; 3] = [
    r#"act |-> "deliverToOwner""#,
    r#"verdict |-> "mismatch""#,
    "pendingForeign |-> TRUE",
];
const CONFIRM: &str = r#"kind |-> "confirm""#;

struct Strings<'t> {
    bytes: &'t [u8],
    at: usize,
    open: bool,
    escaped: bool,
    depth: usize,
    last: u8,
}

impl<'t> Strings<'t> {
    fn new(text: &'t str) -> Self {
        Self {
            bytes: text.as_bytes(),
            at: 0,
            open: false,
            escaped: false,
            depth: 0,
            last: 0,
        }
    }

    fn hold(&mut self, offset: usize) -> bool {
        debug_assert!(self.at <= offset);
        while self.at < offset.min(self.bytes.len()) {
            let byte = self.bytes[self.at];
            match byte {
                _ if self.escaped => self.escaped = false,
                b'\\' if self.open => self.escaped = true,
                b'"' => (self.open, self.last) = (!self.open, byte),
                _ if self.open || byte.is_ascii_whitespace() => {}
                b'[' => (self.depth, self.last) = (self.depth.saturating_add(1), byte),
                b']' => (self.depth, self.last) = (self.depth.saturating_sub(1), byte),
                _ => self.last = byte,
            }
            self.at += 1;
        }
        self.open
    }

    fn field(&mut self, offset: usize) -> Option<usize> {
        let starts = !self.hold(offset) && matches!(self.last, b'[' | b',');
        starts.then_some(self.depth)
    }
}

fn record(value: &str) -> &str {
    let mut strings = Strings::new(value);
    let closes = |at: &usize| {
        strings.hold(at + 1);
        strings.depth == 0
    };
    match (0..value.len()).find(closes) {
        Some(end) if value.starts_with('[') => &value[..=end],
        _ => "",
    }
}

/// `split_string` returns the first LF-delimited line of `log` containing a non-LF line break inside a double-quoted string.
/// The quote state resets at each line feed.
fn split_string(log: &str) -> Option<&str> {
    log.split('\n').find(|line| {
        let mut strings = Strings::new(line);
        let mut breaks = line
            .char_indices()
            .filter(|&(_, c)| is_line_break(u32::from(c)));
        breaks.any(|(at, _)| strings.hold(at))
    })
}

/// `ends` recognizes a field-value boundary when `,` or `]` follows `at` after optional whitespace.
fn ends(event: &str, at: usize) -> bool {
    event[at..].trim_start().starts_with([',', ']'])
}

/// `frame` returns the `Some` record of the top-level `frame` field of `event`, an empty string for a `frame` field of another form, or `Ok(None)` when `event` has no `frame` field.
///
/// # Errors
///
/// `frame` requires the matched `Some` value to contain a record followed by `]` and the field boundary. A malformed value returns `Err` from `frame`.
fn frame(event: &str) -> Result<Option<&str>, ()> {
    let mut strings = Strings::new(event);
    let mut members = FRAME.find_iter(event);
    let Some(member) = members.find(|found| strings.field(found.start()) == Some(1)) else {
        return Ok(None);
    };
    let value = &event[member.end()..];
    let Some(opened) = SOME.find(value) else {
        return Ok(Some(""));
    };
    let some = record(&value[opened.end()..]);
    let behind = value[opened.end() + some.len()..].trim_start();
    let closed = behind.strip_prefix(']').filter(|_| !some.is_empty());
    match closed {
        Some(field) if ends(field, 0) => Ok(Some(some)),
        _ => Err(()),
    }
}

fn named<'e>(event: &'e str, field: &Regex) -> Option<&'e str> {
    let mut strings = Strings::new(event);
    let mut found = field.captures_iter(event);
    let whole = found.find(|held| {
        let held = held.get_match();
        strings.field(held.start()) == Some(1) && ends(event, held.end())
    });
    whole.map(first)
}

fn peers<'e>(events: &[&'e str], own: &[&str], framed: &[&str]) -> BTreeSet<&'e str> {
    let stands = |event: &str, mark: &str| {
        let mut strings = Strings::new(event);
        event
            .match_indices(mark)
            .any(|(at, found)| strings.field(at) == Some(1) && ends(event, at + found.len()))
    };
    let marked = |event: &&&str| {
        let Ok(frame) = frame(event) else {
            return false;
        };
        let own = own.iter().all(|mark| stands(event, mark));
        let kinds = frame.unwrap_or(event);
        own && framed.iter().all(|mark| stands(kinds, mark))
    };
    let events = events.iter().filter(marked);
    events.filter_map(|event| named(event, &PEER)).collect()
}

fn listed(names: &BTreeSet<&str>) -> String {
    let names: Vec<_> = names.iter().map(|&name| quoted(name)).collect();
    format!("[{}]", names.join(", "))
}

/// `lasso` returns the loop's first state, the one `Back to state` number, and its last, the largest
/// block number. It requires one peer whose events show the displaced pending handshake in the prefix or
/// the loop, and a repeated CONFIRM and its mismatch under the foreign pending handshake in the loop.
/// `lasso` requires one `Back to state` line, directly below the last state's text.
fn lasso(lines: &[Line<'_>], trace: &Trace<'_>) -> Result<Value, Refused> {
    let edges = lines.iter().filter(|line| back(line.text).is_some());
    let one = edges.count() == 1;
    let states = &trace.states;
    let end = states.keys().next_back();
    let (Ending::Back { from, to }, true, Some(end)) = (&trace.ending, one && trace.rising, end)
    else {
        return Err(Refused::Mismatch(NO_LASSO.into()));
    };
    if from != end {
        return Err(Refused::Mismatch(NO_LASSO.into()));
    }
    let start = number(to)?;
    let cycle = events(states, start.clone(), |at| at <= end)?;
    let mut reached = events(states, Integer::from(1u64), |at| at < &start)?;
    let mismatch = peers(&cycle, &MISMATCH, &[CONFIRM]);
    let retried = [r#"act |-> "retry""#, r#"verdict |-> "confirm""#];
    let repeat = peers(&cycle, &retried, &[]);
    reached.extend(&cycle);
    let displaced = peers(&reached, &["pendingDisplaced |-> TRUE"], &[]);
    let shown = |peer: &&str| repeat.contains(peer) && displaced.contains(peer);
    if !mismatch.iter().any(shown) {
        let [displaced, repeat, mismatch] = [displaced, repeat, mismatch].map(|set| listed(&set));
        return Err(Refused::Mismatch(format!(
            "no peer's lasso shows the displaced pending handshake ({displaced}), a repeated CONFIRM ({repeat}) and its mismatch under the foreign pending handshake ({mismatch})"
        )));
    }
    let pair = [start, end.clone()].map(Value::Integer);
    Ok(Value::Array(pair.into()))
}

/// `judge` returns the facts of the run of `case` that `log` and `status` record.
/// A core replay returns `traces` and `actions`; the Connect replay adds `longest` and `per_action`.
/// The control of a regeneration, a core replay that declares a violation, returns `model_sha256`, the digest of the model that its log says Quint read, which the caller holds to the case's staged model by [`ran_staged`].
/// A simulation returns `traces`, `lengths` and `witnessed`.
/// A TLC result contains `states` and `depth` and can also contain `trace` (a state count) and `lasso`.
/// A typecheck returns an empty object when `status` is the integer 0 and `log` is free of a `(?i)\berror\b` match.
/// For TLC state counts, `judge` selects the last line of `log` whose prefix matches `SUMMARY` and requires the entire line to match `STATES`.
/// `judge` checks the line immediately after the summary: a `DEPTH` match supplies the captured integer, a `SEARCHED`-only match triggers `Mismatch`, and all other cases yield null for `depth`.
/// `judge` normalizes `\r\n` and lone `\r` to `\n` before checking any lines in `log`.
///
/// # Errors
///
/// `judge` returns [`Refused::Incomplete`] for an integer `status` outside `0..=255` or equal to 124, 130, 137 or 143.
/// `judge` returns [`Refused::Value`] for a family the dispatch refuses only after `status` passes validation.
/// For a TLC case, `judge` returns [`Refused::Mismatch`] when `summary` returns `Err` or `Ok(None)`, or when the summary reports zero distinct states or fewer generated states than distinct states.
/// For a violation trace, `judge` returns the first applicable refusal in this order: [`Refused::Mismatch`] for a `stray_header` match, an error from `blocks`, an error from `violated`, [`Refused::Mismatch`] for an unnumbered state header, or [`Refused::Mismatch`] for a state numbered 0.
/// When `judge` reaches a declared lasso check, it returns [`Refused::Mismatch`] if the case passes or names an invariant. Otherwise, `judge` propagates a `lasso` error or returns `facts` with the value from `lasso` under `"lasso"`.
/// `judge` propagates [`Refused::Key`] when the trace lacks a numbered state in the lasso prefix or loop.
/// For a replay that passes every check of its verdict, `judge` returns [`Refused::Value`] with the sentence of the refusal that [`Dispatch::command`] gives for the case, ahead of the two checks of the log's test name below, and returns no facts.
/// For a replay, `judge` returns [`Refused::Mismatch`] where a line of `log` that counts as a result, a panic or the report of a changed model holds the opening of a second one.
/// For a replay that replaces nothing in its model, `judge` returns [`Refused::Mismatch`] where a line of `log` counts as the report that Quint read a changed model.
/// For the control of a regeneration that passes every other check, `judge` returns [`Refused::Mismatch`] when the one panic of `log` is of a thread other than the test of the case's command.
/// For a replay that passes every other check, `judge` returns [`Refused::Mismatch`] when a line of `log` starts with `test <name> ... ` or is libtest's notice `test <name> has been running for over <n> seconds`, and `<name>` differs from the test of the case's command.
/// For such a replay, `judge` returns [`Refused::Mismatch`] if `log` contains a libtest count line (`running <n> test` or `running <n> tests`, optionally followed by ` (shuffle seed: <seed>)`) but neither of the two test-name formats above occurs.
/// For a TLC case, if `log` contains a line starting with `Parsing file `, the first such line must match `Parsing file <module>.tla` or `Parsing file <directory>/<module>.tla`, with `<module>` equal to the `--main` argument. Either form can end with ` (file:<address>)`, where `<address>` holds no white space. A violation yields [`Refused::Mismatch`] for an otherwise valid case.
/// For a session reach witness in `session_cases::ACTS`, `judge` returns [`Refused::Mismatch`] if the final trace state binds `session_last` but its top-level `act` is missing or differs from the witness action.
pub fn judge(
    dispatch: &Dispatch,
    case: &Case,
    log: &str,
    status: &Value,
    session: &SessionModel,
) -> Result<Object, Refused> {
    let normalized = log.contains('\r').then(|| newlines(log.to_owned()));
    let log = normalized.as_deref().unwrap_or(log);
    let constants = dispatch.constants(case).unwrap_or_default();
    let bound = constants.entries().iter().find(|(name, _)| name == "BOUND");
    let bound = bound.map(|(_, text)| text.as_str());
    let session_family = |_| case.fields().family == "session";
    let family = dispatch.family_checks(case).map(session_family);
    let steps = dispatch.replay_steps(case);
    let (facts, thread) = verdict(case, log, status, family, steps, bound, session)?;
    let test = dispatch.replay_test(case);
    if let Some(test) = test.map_err(|refusal| Refused::Value(refusal.0))? {
        if let Some(other) = thread.filter(|thread| *thread != test) {
            let other = quoted(other);
            refuse! { Mismatch, case.fields().name, "the log holds the panic of the thread {other}, and the case's test is {test}" }
        }
        let mut names = lines(log).filter_map(|line| tested(line.text)).peekable();
        let unnamed = names.peek().is_none();
        if let Some(other) = names.find(|name| *name != test) {
            let other = quoted(other);
            refuse! { Mismatch, case.fields().name, "the log holds the line of the test {other}, and the case's test is {test}" }
        }
        let ran = lines(log).find(|line| RAN.is_match(line.text));
        if let Some(ran) = ran.filter(|_| unnamed) {
            let ran = quoted(ran.text);
            refuse! { Mismatch, case.fields().name, "the log holds libtest's line {ran} and no line that names the case's test {test}" }
        }
    }
    if let Some(main) = dispatch.main_module(case) {
        let parsed = lines(log).find(|line| line.text.starts_with("Parsing file "));
        let foreign = |line: &Line<'_>| ROOT.captures(line.text).map(first) != Some(&main);
        if let Some(parsed) = parsed.filter(foreign) {
            let parsed = quoted(parsed.text);
            refuse! { Mismatch, case.fields().name, "the log's first 'Parsing file' line is {parsed}, and the main module of the case's command is {main}" }
        }
    }
    Ok(facts)
}

/// `nests_past` holds where `value` nests more than [`json::MAX_DEPTH`](crate::json::MAX_DEPTH)
/// levels. Its walk keeps its own stack, so a value of any depth returns.
fn nests_past(value: &Value) -> bool {
    let mut open = vec![(value, 1)];
    while let Some((value, depth)) = open.pop() {
        let members: Vec<&Value> = match value {
            Value::Array(items) => items.iter().collect(),
            Value::Object(object) => object.iter().map(|(_, member)| member).collect(),
            _ => continue,
        };
        if depth > crate::json::MAX_DEPTH {
            return true;
        }
        open.extend(members.into_iter().map(|member| (member, depth + 1)));
    }
    false
}

/// The facts of a run and, for the control of a regeneration, the thread that the header of its one panic names.
type Judged<'l> = Result<(Object, Option<&'l str>), Refused>;

pub(super) fn verdict<'l>(
    case: &Case,
    log: &'l str,
    status: &Value,
    family: Result<bool, Refusal>,
    steps: Result<Option<Vec<Integer>>, Refusal>,
    bound: Option<&str>,
    session: &SessionModel,
) -> Judged<'l> {
    let f = case.fields();
    let Value::Integer(code) = status else {
        if nests_past(status) {
            refuse! { Mismatch, f.name, "exit status nests past {} levels", crate::json::MAX_DEPTH }
        }
        refuse! { Mismatch, f.name, "exit status {} is not an integer", python::repr(status) }
    };
    let small = |n: u64| Integer::from(n);
    if *code < small(0) || *code > small(255) || [124, 130, 137, 143].map(small).contains(code) {
        refuse! { Incomplete, f.name, "interrupted exit {}", counted(code) }
    }
    let passed = *code == small(0);
    let value = |refusal: Refusal| Refused::Value(refusal.0);
    let session_family = family.map_err(value)?;
    if session_family
        && matches!(f.command, Command::Replay | Command::Simulate)
        && session.actions.is_empty()
    {
        refuse! { Value, f.name, "the session model declares no replay actions" }
    }
    if f.command == Command::Typecheck {
        if !passed || error_word(log) {
            refuse! { Mismatch, f.name, "the model does not typecheck" }
        }
        return Ok((Object::new(), None));
    }
    let steps = steps.map_err(value)?;
    if f.command == Command::Replay {
        let two = |line: &Line<'_>| {
            told("", line.text).is_some_and(|text| EVIDENCE.find_iter(text).nth(1).is_some())
        };
        if let Some(line) = lines(log).find(two) {
            let line = quoted(line.text);
            refuse! { Mismatch, f.name, "the log holds two lines of evidence in the one line {line}" }
        }
        let changed = lines(log).any(|line| told(CHANGED, line.text).is_some());
        if changed && differing(case).is_none() {
            refuse! { Mismatch, f.name, "the log says that Quint read a changed model, and the case changes none" }
        }
    }
    if let Some(steps) = steps {
        // The steps of a replay that declares a violation are given for the control of a regeneration alone.
        if f.expected == Expected::Violation {
            return differed(case, log, code);
        }
        return Ok((replayed(&f.name, log, passed, &steps)?, None));
    }
    let facts = match f.command {
        Command::Tlc | Command::Typecheck => checked(case, log, code, bound),
        Command::Replay if session_family => connected(&f.name, log, passed, session),
        Command::Simulate if session_family => simulated(&f.name, log, passed, session),
        Command::Replay => refuse! { Value, f.name, "family {} has no replay verdict", f.family },
        Command::Simulate => {
            refuse! { Value, f.name, "family {} has no simulate verdict", f.family }
        }
    };
    Ok((facts?, None))
}

/// `error_word` tests `log` for `(?i)\berror\b` under the word boundaries of Python 3.9.
fn error_word(log: &str) -> bool {
    let word = |c: Option<char>| c.is_some_and(python::is_word);
    let edges = |at: regex::Match| {
        let (before, after) = (&log[..at.start()], &log[at.end()..]);
        !word(before.chars().next_back()) && !word(after.chars().next())
    };
    ERROR.find_iter(log).any(edges)
}

type Facts = Result<Object, Refused>;

/// `only` returns the captures of `whole` on the one text of `texts` that starts with `opener`.
/// `only` returns `None` otherwise.
fn only<'l>(
    opener: &str,
    whole: &Regex,
    texts: impl Iterator<Item = &'l str>,
) -> Option<regex::Captures<'l>> {
    let mut found = texts.filter(|text| text.starts_with(opener));
    let report = found.next()?;
    let one = found.next().is_none();
    whole.captures(report).filter(|_| one)
}

/// The openings of libtest's result and of a panic's header, which says ` panicked at ` behind the thread's name.
const RESULTED: &str = "test result:";
const THREAD: &str = "thread '";

/// `told` returns the text of `line` where the line counts as the evidence that `opener` opens, which is [`RESULTED`],
/// [`THREAD`] for a panic, [`CHANGED`] or, for any of the three, the empty text. A line counts where the evidence opens
/// it, or stands directly behind the `test <name> ... ` that libtest prints ahead of a test's output. It counts by that
/// opening, ahead of a look at its form. The same words behind any other text are that text's own: such a line gives no
/// credit and takes none.
fn told<'l>(opener: &str, line: &'l str) -> Option<&'l str> {
    let text = Some(printed(line)).filter(|text| text.starts_with(opener))?;
    let first = EVIDENCE.find(text)?;
    (first.start() == 0).then_some(text)
}

/// `resulted` holds where one line of `log` counts as libtest's result and matches `whole` from its start.
fn resulted(whole: &Regex, log: &str) -> bool {
    let mut found = lines(log).filter(|line| told(RESULTED, line.text).is_some());
    let one = found.next().is_some_and(|line| whole.is_match(line.text));
    one && found.next().is_none()
}

/// libtest on one test thread prints `test <name> ... ` at a test's start, and the test's first line follows on that line.
fn printed(line: &str) -> &str {
    let started = STARTED.find(line);
    started.map_or(line, |started| &line[started.end()..])
}

/// The thread that a panic's header in its whole form names.
fn panicked(line: &str) -> Option<&str> {
    PANICKED.captures(told(THREAD, line)?).map(first)
}

fn tested(line: &str) -> Option<&str> {
    let named = STARTED.captures(line);
    named.or_else(|| SLOW.captures(line)).map(first)
}

fn reported<'l>(
    opener: &str,
    report: &Regex,
    log: &'l str,
    passed: bool,
) -> Option<regex::Captures<'l>> {
    let texts = lines(log).map(|line| printed(line.text));
    only(opener, report, texts).filter(|_| passed && resulted(&RESULT, log))
}

fn replayed(name: &str, log: &str, passed: bool, steps: &[Integer]) -> Facts {
    let Some(report) = reported("core replay:", &CORE, log, passed) else {
        refuse! { Mismatch, name, "core replay failed or reported no agreement" }
    };
    let traces = number(&report[1])?;
    if traces != Integer::from(steps.len()) {
        refuse! { Mismatch, name, "core replay failed or reported no agreement" }
    }
    let actions = number(&report[2])?;
    if Integer::sum(steps).as_ref() != Some(&actions) {
        refuse! { Mismatch, name, "core replay failed or reported no agreement" }
    }
    let [traces, actions] = [traces, actions].map(Value::Integer);
    Ok(members([("traces", traces), ("actions", actions)]))
}

/// Cargo's exit status for a test executable that ran and failed, and for a build that failed: the log tells the two
/// apart.
const TEST_FAILED: u64 = 101;

/// The member of a control's facts that holds the digest of the model that Quint read, by its log.
const MODEL_READ: &str = "model_sha256";

/// The opening of the line by which the runner's `quint` reports the changed model that it gives Quint. The model's
/// digest, ` in ` and the name of the trace follow.
pub(super) const CHANGED: &str = "quint-check: Quint reads the changed model ";

/// The verdict of a regeneration's control. Its log holds, line by line and in this order:
///
/// - the report of the runner's `quint` that Quint reads the changed model for the trace that the case names;
/// - the one panic, with the words that the case declares as the whole next line, byte for byte. The thread that its
///   header names is given on beside the facts, and [`judge`] holds it to the case's test. No line ahead of it opens a
///   thread's header: a line break inside a thread's name ends that line ahead of ` panicked at `, so it counts as no
///   panic, and the rest of the name can read as the header of another thread;
/// - libtest's one result in its whole form, one failed test and none passed.
///
/// What counts as a report, a panic or a result is [`told`]'s rule. Each such report of the log, for whatever trace,
/// gives the same digest, and the facts give it on. A writer that fails, as over a model that does not parse or whose
/// invariant a trace breaks, a replay that disagrees at a state and another trace that differs each panic in other
/// words. An ordinary replay that fails in the declared words reports no changed model.
fn differed<'l>(case: &Case, log: &'l str, code: &Integer) -> Judged<'l> {
    let f = case.fields();
    let said = f.invariant.as_deref().unwrap_or_default();
    let mut panics = lines(log).filter(|line| told(THREAD, line.text).is_some());
    let (ahead, behind) = log.split_at(panics.next().map_or(log.len(), |line| line.at));
    let mut below = behind.lines();
    let thread = below.next().and_then(panicked);
    let cut = lines(ahead).any(|line| printed(line.text).starts_with(THREAD));
    let alone = thread.is_some() && below.next() == Some(said) && panics.next().is_none() && !cut;
    let failed = resulted(&FAILED, log) && resulted(&FAILED, behind);
    if *code != Integer::from(TEST_FAILED) || !failed || !alone {
        refuse! { Mismatch, f.name, "expected the one failure '{said}' (exit {code})" }
    }
    let report = |line: Line<'l>| {
        let said = told(CHANGED, line.text)?.strip_prefix(CHANGED)?;
        Some(said.split_once(" in ").unwrap_or((said, "")))
    };
    let named = |(_, trace): &(&str, &str)| differing(case) == Some(trace);
    let Some((ran, _)) = lines(ahead).filter_map(report).find(named) else {
        refuse! { Mismatch, f.name, "the log does not say ahead of '{said}' that Quint read the changed model for that trace" }
    };
    let another = |(digest, _): &(&str, &str)| *digest != ran;
    if let Some((other, _)) = lines(log).filter_map(report).find(another) {
        let [ran, other] = [ran, other].map(quoted);
        refuse! { Mismatch, f.name, "the log says that Quint read the changed models {ran} and {other}" }
    }
    let facts = members([(MODEL_READ, Value::String(ran.into()))]);
    Ok((facts, thread))
}

/// `ran_staged` holds the control of a regeneration to its own staged model: the digest in `facts` that its log gives of
/// the model that Quint read is the one in `inputs`, the digests of the files in the case's directory by their names. It
/// passes every other case. [`judge`] holds no text of the directory, so the runner and the judge of a stored run each
/// call this with the digests that they take of it.
///
/// # Errors
///
/// The sentence of the mismatch, with the case's name.
pub fn ran_staged(case: &Case, facts: &Object, inputs: &Object) -> Result<(), String> {
    let f = case.fields();
    let staged = inputs.get(&format!("{}.qnt", f.family));
    if differing(case).is_none() || staged.is_some() && facts.get(MODEL_READ) == staged {
        return Ok(());
    }
    Err(format!(
        "{}: the log says that Quint read another model than the one staged for the case",
        f.name
    ))
}

/// `on_path` refuses the `directory` of a case whose run searches `bin` below it ahead of every other entry of its
/// `PATH`, where the path of `directory` holds a colon: a search path splits at each colon and quotes none. The runner
/// calls it ahead of the making of `bin`, and the judge of a stored run with the directory that the run's command names.
///
/// # Errors
///
/// The path in its `Debug` form, and the reason behind it.
pub fn on_path(directory: &Path) -> Result<(), String> {
    if directory.as_os_str().as_encoded_bytes().contains(&b':') {
        return Err(format!(
            "{directory:?}: holds a colon, so its bin cannot be one entry of the case's PATH"
        ));
    }
    Ok(())
}

fn connected(name: &str, log: &str, passed: bool, session: &SessionModel) -> Facts {
    let Some(report) = reported("q1 connect replay:", &CONNECT, log, passed) else {
        refuse! { Mismatch, name, "the Connect replay diverged, failed or reported no agreement" }
    };
    let read = |at| number(&report[at]);
    let (traces, actions, longest) = (read(1)?, read(2)?, read(3)?);
    let mut per_action = Object::new();
    let mut over = None;
    for pair in report[4].split(',') {
        let [action, count] = pair.split(':').collect::<Vec<_>>()[..] else {
            let pair = quoted(pair);
            refuse! { Value, name, "per_action holds {pair} in place of an action and its count" }
        };
        if !session.actions.iter().any(|listed| listed == action) {
            let action = quoted(action);
            refuse! { Mismatch, name, "the replay counts the action {action}, which the session model does not list" }
        }
        let count = int(count)?;
        if over.is_none() && count > actions {
            over = Some((action, count.clone()));
        }
        per_action.insert(action, Value::Integer(count));
    }
    let zero = Value::Integer(Integer::from(0u64));
    let reached = |action: &String| per_action.get(action).is_some_and(|count| *count != zero);
    let reached = session.actions.iter().all(reached);
    if traces != Integer::from(REPLAY_TRACES) || actions <= traces || !reached {
        let counts = per_action.iter().map(|(action, count)| {
            let action = python::repr(&Value::String(action.clone()));
            match count {
                Value::Integer(count) => format!("{action}: {}", counted(count)),
                other => format!("{action}: {}", python::repr(other)),
            }
        });
        let reaching = counts.collect::<Vec<_>>().join(", ");
        let (traces, actions) = (counted(&traces), counted(&actions));
        refuse! { Mismatch, name, "the replay ran {traces} traces of {actions} actions reaching {{{reaching}}}" }
    }
    let count = usize::try_from(REPLAY_TRACES).unwrap_or(usize::MAX);
    let most = Integer::sum(std::iter::repeat_n(&longest, count));
    if most.is_some_and(|most| actions > most) {
        let (actions, longest) = (counted(&actions), counted(&longest));
        refuse! { Mismatch, name, "the replay ran {traces} traces of {actions} actions, more than {traces} traces of its longest, {longest} actions, hold" }
    }
    if longest > actions {
        let (actions, longest) = (counted(&actions), counted(&longest));
        refuse! { Mismatch, name, "the replay's longest trace holds {longest} actions, more than the replay's {actions} actions" }
    }
    if let Some((action, count)) = over {
        let (action, count, actions) = (quoted(action), counted(&count), counted(&actions));
        refuse! { Mismatch, name, "the replay ran the action {action} {count} times, more than its {actions} actions" }
    }
    let [traces, actions, longest] = [traces, actions, longest].map(Value::Integer);
    let mut facts = members([("traces", traces), ("actions", actions)]);
    facts.insert("longest", longest);
    facts.insert("per_action", Value::Object(per_action));
    Ok(facts)
}

fn simulated(name: &str, log: &str, passed: bool, session: &SessionModel) -> Facts {
    if !passed || !settled(log, PASSED, VIOLATED) {
        refuse! { Mismatch, name, "the simulation found a violation or failed" }
    }
    let texts = lines(log).map(|line| line.text);
    let lengths = only("Trace length statistics:", &LENGTHS, texts);
    let (mut counts, mut totals) = (BTreeMap::new(), BTreeSet::new());
    let mut over = BTreeMap::new();
    for line in lines(log).filter(|line| WITNESS.is_match(line.text)) {
        let Some(found) = WITNESSED.captures(line.text) else {
            refuse! { Mismatch, name, "the simulation reported no trace lengths or other witnesses" }
        };
        let (_, [witness, hit, total]) = found.extract();
        let (hit, total) = (number(hit)?, number(total)?);
        if hit > total {
            over.insert(witness, hit.clone());
        }
        totals.insert(total.clone());
        counts.insert(witness, (hit, total));
    }
    let mut witnesses: Vec<_> = session.witnesses.iter().map(String::as_str).collect();
    witnesses.sort_unstable();
    let Some(lengths) = lengths.filter(|_| counts.keys().copied().eq(witnesses)) else {
        refuse! { Mismatch, name, "the simulation reported no trace lengths or other witnesses" }
    };
    let [explored] = totals.iter().collect::<Vec<_>>()[..] else {
        refuse! { Mismatch, name, "the witnesses count different trace sets" }
    };
    let shortest = number(&lengths[2])?;
    if *explored != number(SAMPLES)? {
        refuse! { Mismatch, name, "the simulation explored {} traces of {SAMPLES}", counted(explored) }
    }
    if shortest <= number(STEPS)? {
        refuse! { Mismatch, name, "the shortest trace holds {shortest} states, short of {STEPS} steps" }
    }
    let longest = number(&lengths[1])?;
    let Ok(average) = python::ascii_digits(&lengths[3]).parse() else {
        let average = quoted(&lengths[3]);
        refuse! { Value, name, "the average {average} is no float" }
    };
    if longest < shortest {
        let (longest, shortest) = (counted(&longest), counted(&shortest));
        refuse! { Mismatch, name, "the longest trace holds {longest} states, fewer than the shortest, {shortest}" }
    }
    let limit = Integer::sum([&number(STEPS)?, &Integer::from(1u64)]);
    if let Some(limit) = limit.filter(|limit| longest > *limit) {
        let longest = counted(&longest);
        refuse! { Mismatch, name, "the longest trace holds {longest} states, more than the {limit} states of {STEPS} steps" }
    }
    let mean = Value::Float(average);
    let [low, high] = [&shortest, &longest].map(|bound| Value::Integer(bound.clone()));
    let outside =
        python::less(&mean, &low) == Some(true) || python::less(&high, &mean) == Some(true);
    if average.is_finite() && outside {
        let average = python::repr_float(average);
        refuse! { Mismatch, name, "the average trace holds {average} states, outside its shortest, {shortest}, and its longest, {longest}" }
    }
    if let Some((witness, hit)) = over.iter().next() {
        refuse! { Mismatch, name, "{witness} was witnessed in {} traces of {explored} explored", counted(hit) }
    }
    let [max, min] = [longest, shortest].map(Value::Integer);
    let average = ("average", Value::Float(average));
    let lengths = Value::Object(members([("max", max), ("min", min), average]));
    let mut seen = Object::new();
    for (witness, (hit, _)) in &counts {
        seen.insert(*witness, Value::Integer(hit.clone()));
    }
    let mut facts = members([("traces", Value::Integer(explored.clone()))]);
    facts.insert("lengths", lengths);
    facts.insert("witnessed", Value::Object(seen));
    Ok(facts)
}

const INVARIANT: &str = "Error: Invariant q_inv is violated.";
const TEMPORAL: &str = "Error: Temporal property q_temporalProps was violated.";
const RECIPE_END: &str = ", which end at its recipe's last action";
const NO_LASSO: &str = "the counterexample is not one lasso";

/// TLC prints this line below the stuttering marker when its configuration gives `INIT` and `NEXT`.
const STUTTER_WARNING: &str = "Warning: The stuttering counterexample above may be caused by the absence of a behavior specification (SPECIFICATION). Only INIT and NEXT have been provided, so TLC permits infinite stuttering. To rule out such counterexamples, use SPECIFICATION Spec, with Spec asserting a suitable fairness constraint (compare Chapter 8, page 87ff of Specifying Systems at https://lamport.azurewebsites.net/tla/book.html).";

/// Below a stuttering marker, `blocks` treats `STUTTER_HINT` as report output only when it immediately follows `STUTTER_WARNING`.
const STUTTER_HINT: &str = "(Use the -nowarning option to disable this warning.)";

fn checked(case: &Case, log: &str, code: &Integer, bound: Option<&str>) -> Facts {
    let f = case.fields();
    let name = &f.name;
    let passed = *code == Integer::from(0u64);
    let invariant = f.invariant.as_deref().is_some_and(|text| !text.is_empty());
    let ok = f.expected == Expected::Ok;
    if ok {
        let terminal = ["Model checking completed. No error has been found."];
        if !passed || !settled(log, PASSED, VIOLATED) || outcomes(log) != terminal {
            refuse! { Mismatch, name, "expected a completed check without violation (exit {code})" }
        }
    } else {
        let want = if invariant { INVARIANT } else { TEMPORAL };
        if passed || !settled(log, VIOLATED, PASSED) || outcomes(log) != [want] {
            refuse! { Mismatch, name, "expected '{want}' (exit {code})" }
        }
        if let Some(line) = split_string(log) {
            let line = quoted(line);
            refuse! { Mismatch, name, "the violation's log holds the line {line}, whose quoted string holds a line break other than a line feed" }
        }
    }
    let lines = held(name, lines(log).count(), lines(log))?;
    let (at, states) = match summary(&lines) {
        Ok(Some(found)) => found,
        Ok(None) => refuse! { Mismatch, name, "TLC reports no explored state" },
        Err(line) => {
            let line = quoted(line);
            refuse! { Mismatch, name, "the log's last state-count summary is {line}, not one of the form '<count> states generated, <count> distinct states found, <count> states left on queue'" }
        }
    };
    if number(&states[2])? == Integer::from(0u64) {
        refuse! { Mismatch, name, "TLC reports no explored state" }
    }
    let read = |at| number(&states[at]);
    let counts = [read(1)?, read(2)?, read(3)?];
    if counts[0] < counts[1] {
        refuse! { Mismatch, name, "TLC reports {} states generated, below its {} distinct states", counted(&counts[0]), counted(&counts[1]) }
    }
    let below = lines.get(at + 1).map_or("", |line| line.text);
    let depth = DEPTH.captures(below);
    if depth.is_none() && SEARCHED.is_match(below) {
        let line = quoted(below);
        refuse! { Mismatch, name, "the log's depth line is {line}, not one of the form 'The depth of the complete state graph search is <depth>'" }
    }
    let depth = depth.map(|found| number(&found[1])).transpose()?;
    let shown = depth.as_ref().map(Integer::to_string);
    let shown = shown.unwrap_or_else(|| "None".into());
    if ok && counts[2] != Integer::from(0u64) {
        refuse! { Mismatch, name, "the search stopped with {} states left on its queue", counted(&counts[2]) }
    }
    if ok && !f.recipe.is_empty() && depth != Some(Integer::from(f.recipe.len() + 1)) {
        refuse! { Mismatch, name, "recipe stopped before its final action" }
    }
    if let Some(want) = f.depth.as_ref().filter(|want| ok && shown != want.as_str()) {
        refuse! { Mismatch, name, "the search reached depth {}, not {}", numbered(&shown), int(want.as_str())? }
    }
    let counts = Value::Array(counts.into_iter().map(Value::Integer).collect());
    let depth = depth.map_or(Value::Null, Value::Integer);
    let mut facts = members([("states", counts), ("depth", depth)]);
    let trace = if ok {
        None
    } else {
        if let Some(header) = stray_header(&lines) {
            let header = quoted(header);
            refuse! { Mismatch, name, "the violation's trace holds the state header {header}, not one of the form 'State <label>: '" }
        }
        let trace = blocks(log, &lines, name, invariant)?;
        let length = trace.states.len();
        facts.insert("trace", Value::Integer(Integer::from(length)));
        violated(case, &lines, length, bound)?;
        let mut labels = lines.iter().filter(|line| LABEL.is_match(line.text));
        if let Some(line) = labels.find(|line| !HEADER.is_match(line.text)) {
            let header = LABEL.find(line.text).map_or("", |label| label.as_str());
            let header = quoted(header);
            refuse! { Mismatch, name, "the violation's trace holds the state header {header}, whose label is no state number" }
        }
        if trace.states.contains_key(&Integer::from(0u64)) {
            refuse! { Mismatch, name, "the violation's trace holds a state 0, and TLC numbers a trace's states from 1" }
        }
        Some(trace)
    };
    if let (Some(trace), Some((witness, action))) = (&trace, reach_action(case)) {
        let last = trace.states.values().next_back();
        let act = last
            .and_then(|block| event(block))
            .map(|event| named(event, &ACT));
        if let Some(act) = act.filter(|act| *act != Some(action)) {
            let shown = act.map_or_else(
                || "no action".into(),
                |act| format!("the action {}", quoted(act)),
            );
            refuse! { Mismatch, name, "the event of the violation's last state names {shown}, and the case's witness {witness} names the action {action}" }
        }
    }
    if f.lasso {
        let Some(trace) = trace.filter(|_| !invariant) else {
            return Err(Refused::Mismatch(NO_LASSO.into()));
        };
        facts.insert("lasso", lasso(&lines, &trace)?);
    } else if let Some(trace) = &trace {
        let edges = lines.iter().filter(|line| back(line.text).is_some());
        match (&trace.ending, edges.count()) {
            (_, 0) => {}
            (Ending::Back { to, .. }, 1) => {
                let to = number(to)?;
                if !trace.states.contains_key(&to) {
                    let to = counted(&to);
                    refuse! { Mismatch, name, "the violation's trace ends in a back edge to state {to}, and the trace holds no state {to}" }
                }
            }
            _ => {
                refuse! { Mismatch, name, "the violation's trace holds a back edge that does not close its last state" }
            }
        }
    }
    Ok(facts)
}

fn violated(
    case: &Case,
    lines: &[Line<'_>],
    trace: usize,
    bound: Option<&str>,
) -> Result<(), Refused> {
    let f = case.fields();
    let name = &f.name;
    if trace < 2 {
        refuse! { Mismatch, name, "the violation holds in the initial state" }
    }
    let marker = |line: &&Line<'_>| {
        let header = HEADER.find(line.text);
        header.is_some_and(|header| stutters(&line.text[header.end()..]))
    };
    let labels: Vec<_> = lines
        .iter()
        .filter(|line| !marker(line))
        .filter_map(|line| LABEL.captures(line.text))
        .map(first)
        .collect();
    let numbered = |(label, at): (&&str, usize)| *label == at.to_string();
    let ordered = labels.len() == trace && labels.iter().zip(1..).all(numbered);
    let shown = |label: &&str| match cut(label) {
        (label, 0) => property_repr(label),
        (label, more) => format!("{} and {more} more characters", property_repr(label)),
    };
    let shown: Vec<_> = labels.iter().map(shown).collect();
    let labelled = format!(
        "the violation's trace holds {trace} states labelled [{}], not states 1 to N in order",
        shown.join(", ")
    );
    if f.invariant.as_deref().is_some_and(|text| !text.is_empty()) && !ordered {
        refuse! { Mismatch, name, "{labelled}" }
    }
    let states = Integer::from(trace);
    if let Some(after) = &f.after {
        let limit = match bound {
            Some(text) => Integer::sum([&int(text)?, &Integer::from(1u64)]),
            None => Some(states.clone()),
        };
        if !ordered || after >= &states || limit.as_ref().is_some_and(|limit| &states > limit) {
            let Some(limit) = limit else {
                refuse! { Value, name, "BOUND + 1 passes the integer limit" }
            };
            refuse! { Mismatch, name, "{labelled} with {after} < N <= {limit}" }
        }
    }
    let at_recipe_end = f.trace.is_none() && !f.mutations.is_empty() && !f.recipe.is_empty();
    let last = Integer::from(f.recipe.len() + 1);
    let required = at_recipe_end.then_some(last).or(f.trace.clone());
    if let Some(required) = required.filter(|required| &states != required || !ordered) {
        let end = if at_recipe_end { RECIPE_END } else { "" };
        refuse! { Mismatch, name, "the violation's trace holds {trace} states, not states 1 to {required} in order{end}" }
    }
    Ok(())
}
