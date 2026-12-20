//! A Quint case's judgment: the facts of a run whose log and exit status pass the checks of its
//! command, or the class and sentence of its refusal. The judgment is a function of its arguments: the
//! dispatch, the case, the log, the status and the session model of one load.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::case::property_repr;
use super::session_argv::{SAMPLES, STEPS};
use super::{Case, Command, Dispatch, Expected, Refusal, forms};
use crate::json::{Integer, Object, Value};
use crate::text::newlines;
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

/// The session model's values a judgment reads, taken from the text of one load.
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
    /// line endings, from the same load that lists the cases. `path` names that model in a refusal of a list.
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
    HEADER = r"(?m)^State (\d+): ";
    LAST = r"(?s)session_last = (.*?)(?:\n/\\ |\n\n|\z)";
    BACK = r"Back to state (\d+)";
    PEER = r#"peer \|-> "(\w+)""#;
    ERROR = "(?i)error";
    CORE = r"(?m)^core replay: traces=(\d+) actions=(\d+) agreement=all$";
    CONNECT = r"(?m)^q1 connect replay: traces=(\d+) actions=(\d+) longest=(\d+) per_action=([\w:,]+) agreement=all$";
    LENGTHS = r"Trace length statistics: max=(\d+), min=(\d+), average=([\d.]+)";
    WITNESSED = r"(?m)^(\w+) was witnessed in (\d+) trace\(s\) out of (\d+) explored";
    STATES = r"(?m)^(\d+) states generated, (\d+) distinct states found, (\d+) states left on queue\.?$";
    SUMMARY = r"(?m)^[ \t]*[^\s]* states generated";
    DEPTH = r"\A\nThe depth of the complete state graph search is (\d+)\.?(?:\n|\z)";
    LABEL = r"(?m)^State ([^\s:]+): ";
    HEADING = r"(?m)^[ \t]*State[ \t]+(?:[^\s:]+[ \t]*:.?|:(?:[ \t]|$)|\d+(?:[^\n:]|$))";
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

/// TLC prints the header `State N: Stuttering` after the last state of a behavior that stutters.
fn stutters(line: &str) -> bool {
    line.trim() == "Stuttering"
}

/// `blocks` maps each `State <digits>: ` header's number to the text that follows the header, up to the
/// next header or the end of the log; a repeated number maps to its last text. A header line that
/// holds only an action label, as `<Initial predicate>`, needs a nonblank line below it, and any other
/// header, including one with a `<<` tuple, needs nonblank text after `State N: `. The stuttering
/// header ends the trace and must be numbered one higher than the preceding header.
///
/// # Errors
///
/// `blocks` returns [`Refused::Mismatch`] for a non-stuttering header with a blank state body, for a
/// header after the stuttering header, or when the stuttering header's number differs from the
/// preceding header's number plus one. `blocks` propagates the refusal of [`number`] for a header
/// number it cannot read.
fn blocks<'l>(log: &'l str, name: &str) -> Result<BTreeMap<Integer, &'l str>, Refused> {
    let headers: Vec<_> = HEADER.captures_iter(log).collect();
    let mut states = BTreeMap::new();
    for (at, header) in headers.iter().enumerate() {
        let next = headers.get(at + 1);
        let start = header.get_match().end();
        let end = next.map_or_else(|| last_end(log, start), |next| next.get_match().start());
        let text = &log[start..end];
        let (line, below) = text.split_once('\n').unwrap_or((text, ""));
        if stutters(line) {
            if let Some(next) = next {
                refuse! { Mismatch, name, "the trace's state {} follows the stuttering marker of state {}", &next[1], &header[1] }
            }
            let before = at.checked_sub(1).map(|before| number(&headers[before][1]));
            let wanted = before
                .transpose()?
                .and_then(|before| Integer::sum([&before, &Integer::from(1u64)]));
            if wanted != Some(number(&header[1])?) {
                refuse! { Mismatch, name, "the trace's stuttering marker is numbered {}, not one past the state before it", &header[1] }
            }
            break;
        }
        let label = line.trim();
        let held = if label.starts_with('<') && !label.starts_with("<<") && label.ends_with('>') {
            below
        } else {
            text
        };
        if held.trim().is_empty() {
            refuse! { Mismatch, name, "the trace's state {} holds no state under its header", &header[1] }
        }
        states.insert(number(&header[1])?, text);
    }
    Ok(states)
}

/// `last_end` returns the byte offset of the first line below `start`'s line that is a whole state-count
/// summary, or the length of `log` where no such line follows.
fn last_end(log: &str, start: usize) -> usize {
    let below = log[start..]
        .find('\n')
        .map_or(log.len(), |at| start + at + 1);
    let summary = STATES.find(&log[below..]);
    summary.map_or(log.len(), |line| below + line.start())
}

/// `summary` returns the counts of the search's state-count summary. The summary is the last line of `log`
/// that opens as one: spaces or tabs or none, characters other than white space or none, and
/// ` states generated`. Its counts read where the whole line is `<count> states generated, <count>
/// distinct states found, <count> states left on queue`, with or without a final period. A line that
/// holds those words behind other words, as `note: 9 states generated` does, opens as no summary: it
/// names no counts, and the line behind it names no depth. `summary` returns `Ok(None)` where no line
/// opens as a summary.
///
/// # Errors
///
/// `summary` returns the last line that opens as a summary where that line is not of the whole form: a
/// count that is no number, an indented line, a line cut short or one with more behind its last word. No
/// earlier summary stands in for it: the counts and the depth behind an earlier summary are not those
/// the log ends on, so reading them would credit a search whose own end does not read.
fn summary(log: &str) -> Result<Option<regex::Captures<'_>>, &str> {
    let Some(opening) = SUMMARY.find_iter(log).last() else {
        return Ok(None);
    };
    let at = opening.start();
    let whole = STATES.captures_at(log, at);
    let whole = whole.filter(|whole| whole.get_match().start() == at);
    whole
        .map(Some)
        .ok_or_else(|| log[at..].split('\n').next().unwrap_or_default())
}

/// `stray_header` returns the first line of `log` that opens as a state header does in another form than
/// `State <label>: ` at the line's start. A line opens as one where, behind spaces or tabs or none,
/// `State` and spaces or tabs stand ahead of one of three: a label and a colon, with spaces or tabs
/// between them or none; a colon with no label, where a space, a tab or the line's end follows it; or a
/// number with no colon behind it. So the strays are an indented header, a header with no label, a
/// header that lost its colon, a header whose colon no space follows, and a header whose label stands
/// behind a tab or a second space or ahead of either. A line that opens with `State = ` or `State :>`
/// opens as no header. `stray_header` returns the line through the character behind the colon, or behind
/// the number where no colon follows the number. Neither [`blocks`] nor the labels of [`violated`] count
/// such a line, so a trace that holds one would be read as shorter than it is.
fn stray_header(log: &str) -> Option<&str> {
    let label = |at: usize| LABEL.find_at(log, at);
    let canonical = |at: usize| label(at).is_some_and(|label| label.start() == at);
    let mut headings = HEADING.find_iter(log);
    let stray = headings.find(|heading| !canonical(heading.start()));
    stray.map(|heading| heading.as_str())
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
        let block = block.ok_or_else(|| Refused::Key(format!("the trace holds no state {at}")))?;
        found.push(LAST.captures(block).map_or("", first));
        number = Integer::sum([&at, &Integer::from(1u64)]);
    }
    Ok(found)
}

const MISMATCH: [&str; 4] = [
    r#"act |-> "deliverToOwner""#,
    r#"kind |-> "confirm""#,
    r#"verdict |-> "mismatch""#,
    "pendingForeign |-> TRUE",
];

fn peers<'e>(events: &[&'e str], marks: &[&str]) -> BTreeSet<&'e str> {
    let marked = |event: &&&str| marks.iter().all(|mark| event.contains(mark));
    let peer = |event: &&'e str| PEER.captures(event).map(first);
    events.iter().filter(marked).filter_map(peer).collect()
}

fn listed(names: &BTreeSet<&str>) -> String {
    let names = names.iter().map(|&name| Value::String(name.into()));
    python::repr(&Value::Array(names.collect()))
}

/// `lasso` returns the loop's first state, the one `Back to state` number, and its last, the largest
/// block number. It requires one peer whose events show the displaced pending handshake in the prefix or
/// the loop, and a repeated CONFIRM and its mismatch under the foreign pending handshake in the loop.
fn lasso(log: &str, name: &str) -> Result<Value, Refused> {
    let back: Vec<_> = BACK.captures_iter(log).map(first).collect();
    let states = blocks(log, name)?;
    let (&[back], Some(end)) = (back.as_slice(), states.keys().next_back()) else {
        let refused = "the counterexample is not one lasso";
        return Err(Refused::Mismatch(refused.into()));
    };
    let start = number(back)?;
    let cycle = events(&states, start.clone(), |at| at <= end)?;
    let mut reached = events(&states, Integer::from(1u64), |at| at < &start)?;
    let mismatch = peers(&cycle, &MISMATCH);
    let repeat = peers(&cycle, &[r#"act |-> "retry""#, r#"verdict |-> "confirm""#]);
    reached.extend(&cycle);
    let displaced = peers(&reached, &["pendingDisplaced |-> TRUE"]);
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

/// `judge` returns the facts of `case`'s run, which `log` and `status` record, as [`Value`] members in
/// their order: the counts of a replay, the traces, lengths and witnesses of a simulation, and for a TLC
/// case its state counts, its depth, a violation's trace length and the broken variant's loop. The
/// counts are those of the log's last line that opens as a state-count summary, read as a whole line: a
/// line that quotes a summary behind other words is none. The depth is the one the line directly behind
/// that summary states as a whole line, null where that line states none: a depth sentence behind an
/// earlier summary, inside another line or with more than a number names no depth of the search. A
/// passing typecheck returns an empty object. Only the TLC arm reads the case's `expected`; a typecheck,
/// a replay or a simulation passes on status 0 and its log checks. `session` comes from the load that
/// lists `case`. `log` ends its lines with a line feed, with a carriage return and a line feed or with a
/// carriage return alone, in any mix: `judge` reads the three forms alike, each as [`newlines`] gives
/// it, so every check of a line reads line feeds alone.
///
/// # Errors
///
/// `judge` first returns [`Refused::Mismatch`] for a status that is no integer, then
/// [`Refused::Incomplete`] for an integer outside `0..=255` or equal to 124, 130, 137 or 143, then
/// [`Refused::Value`] for a family the dispatch refuses, all ahead of its checks of `log`. The command's
/// checks follow. Among them, a TLC log is refused as a mismatch where its last line that opens as a
/// state-count summary is no whole summary, with no earlier summary read in its place, and a violation's
/// log is refused as a mismatch where a line opens as a state header in another form than
/// `State <label>: `, ahead of the count of the trace's states. Only the lasso's walk over the trace's
/// states returns [`Refused::Key`].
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
    verdict(case, log, status, family, steps, bound, session)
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

pub(super) fn verdict(
    case: &Case,
    log: &str,
    status: &Value,
    family: Result<bool, Refusal>,
    steps: Result<Option<Vec<Integer>>, Refusal>,
    bound: Option<&str>,
    session: &SessionModel,
) -> Facts {
    let f = case.fields();
    let Value::Integer(code) = status else {
        if nests_past(status) {
            refuse! { Mismatch, f.name, "exit status nests past {} levels", crate::json::MAX_DEPTH }
        }
        refuse! { Mismatch, f.name, "exit status {} is not an integer", python::repr(status) }
    };
    let small = |n: u64| Integer::from(n);
    if *code < small(0) || *code > small(255) || [124, 130, 137, 143].map(small).contains(code) {
        refuse! { Incomplete, f.name, "interrupted exit {code}" }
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
        return Ok(Object::new());
    }
    if let Some(steps) = steps.map_err(value)? {
        return replayed(&f.name, log, passed, &steps);
    }
    match f.command {
        Command::Tlc | Command::Typecheck => checked(case, log, code, bound),
        Command::Replay if session_family => connected(&f.name, log, passed, session),
        Command::Simulate if session_family => simulated(&f.name, log, passed, session),
        Command::Replay => refuse! { Value, f.name, "family {} has no replay verdict", f.family },
        Command::Simulate => {
            refuse! { Value, f.name, "family {} has no simulate verdict", f.family }
        }
    }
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

fn reported<'l>(pattern: &Regex, log: &'l str, passed: bool) -> Option<regex::Captures<'l>> {
    let report = pattern.captures(log);
    report.filter(|_| passed && log.contains("test result: ok. 1 passed;"))
}

fn replayed(name: &str, log: &str, passed: bool, steps: &[Integer]) -> Facts {
    let Some(report) = reported(&CORE, log, passed) else {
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

fn connected(name: &str, log: &str, passed: bool, session: &SessionModel) -> Facts {
    let Some(report) = reported(&CONNECT, log, passed) else {
        refuse! { Mismatch, name, "the Connect replay diverged, failed or reported no agreement" }
    };
    let read = |at| number(&report[at]);
    let (traces, actions, longest) = (read(1)?, read(2)?, read(3)?);
    let mut per_action = Object::new();
    for pair in report[4].split(',') {
        let [action, count] = pair.split(':').collect::<Vec<_>>()[..] else {
            let pair = python::repr(&Value::String(pair.into()));
            refuse! { Value, name, "per_action holds {pair} in place of an action and its count" }
        };
        per_action.insert(action, Value::Integer(int(count)?));
    }
    let zero = Value::Integer(Integer::from(0u64));
    let reached = |action: &String| per_action.get(action).is_some_and(|count| *count != zero);
    let reached = session.actions.iter().all(reached);
    if traces != Integer::from(REPLAY_TRACES) || actions <= traces || !reached {
        let reaching = python::repr(&Value::Object(per_action));
        refuse! { Mismatch, name, "the replay ran {traces} traces of {actions} actions reaching {reaching}" }
    }
    let [traces, actions, longest] = [traces, actions, longest].map(Value::Integer);
    let mut facts = members([("traces", traces), ("actions", actions)]);
    facts.insert("longest", longest);
    facts.insert("per_action", Value::Object(per_action));
    Ok(facts)
}

fn simulated(name: &str, log: &str, passed: bool, session: &SessionModel) -> Facts {
    if !passed || !log.contains("[ok] No violation found") {
        refuse! { Mismatch, name, "the simulation found a violation or failed" }
    }
    let lengths = LENGTHS.captures(log);
    let mut counts = BTreeMap::new();
    for found in WITNESSED.captures_iter(log) {
        let (_, [witness, hit, total]) = found.extract();
        counts.insert(witness, (number(hit)?, number(total)?));
    }
    let mut witnesses: Vec<_> = session.witnesses.iter().map(String::as_str).collect();
    witnesses.sort_unstable();
    let Some(lengths) = lengths.filter(|_| counts.keys().copied().eq(witnesses)) else {
        refuse! { Mismatch, name, "the simulation reported no trace lengths or other witnesses" }
    };
    let totals: BTreeSet<_> = counts.values().map(|(_, total)| total).collect();
    let [explored] = totals.into_iter().collect::<Vec<_>>()[..] else {
        refuse! { Mismatch, name, "the witnesses count different trace sets" }
    };
    let shortest = number(&lengths[2])?;
    if *explored != number(SAMPLES)? {
        refuse! { Mismatch, name, "the simulation explored {explored} traces of {SAMPLES}" }
    }
    if shortest <= number(STEPS)? {
        refuse! { Mismatch, name, "the shortest trace holds {shortest} states, short of {STEPS} steps" }
    }
    let longest = number(&lengths[1])?;
    let Ok(average) = python::ascii_digits(&lengths[3]).parse() else {
        let average = python::repr(&Value::String(lengths[3].into()));
        refuse! { Value, name, "the average {average} is no float" }
    };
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

fn checked(case: &Case, log: &str, code: &Integer, bound: Option<&str>) -> Facts {
    let f = case.fields();
    let name = &f.name;
    let passed = *code == Integer::from(0u64);
    let invariant = f.invariant.as_deref().is_some_and(|text| !text.is_empty());
    let ok = f.expected == Expected::Ok;
    if ok {
        let terminal = ["Model checking completed. No error has been found."];
        if !passed || !log.contains("[ok] No violation found") || outcomes(log) != terminal {
            refuse! { Mismatch, name, "expected a completed check without violation (exit {code})" }
        }
    } else {
        let want = if invariant { INVARIANT } else { TEMPORAL };
        if passed || !log.contains("[violation] Found an issue") || outcomes(log) != [want] {
            refuse! { Mismatch, name, "expected '{want}' (exit {code})" }
        }
    }
    let states = match summary(log) {
        Ok(Some(states)) => states,
        Ok(None) => refuse! { Mismatch, name, "TLC reports no explored state" },
        Err(line) => {
            let line = python::repr(&Value::String(line.into()));
            refuse! { Mismatch, name, "the log's last state-count summary is {line}, not one of the form '<count> states generated, <count> distinct states found, <count> states left on queue'" }
        }
    };
    if number(&states[2])? == Integer::from(0u64) {
        refuse! { Mismatch, name, "TLC reports no explored state" }
    }
    let read = |at| number(&states[at]);
    let counts = [read(1)?, read(2)?, read(3)?];
    if counts[0] < counts[1] {
        refuse! { Mismatch, name, "TLC reports {} states generated, below its {} distinct states", counts[0], counts[1] }
    }
    let depth = DEPTH.captures(&log[states.get_match().end()..]);
    let depth = depth.map(|found| number(&found[1])).transpose()?;
    let shown = depth.as_ref().map(Integer::to_string);
    let shown = shown.unwrap_or_else(|| "None".into());
    if ok && counts[2] != Integer::from(0u64) {
        refuse! { Mismatch, name, "the search stopped with {} states left on its queue", counts[2] }
    }
    if ok && !f.recipe.is_empty() && depth != Some(Integer::from(f.recipe.len() + 1)) {
        refuse! { Mismatch, name, "recipe stopped before its final action" }
    }
    if let Some(want) = f.depth.as_ref().filter(|want| ok && shown != want.as_str()) {
        refuse! { Mismatch, name, "the search reached depth {shown}, not {}", int(want.as_str())? }
    }
    let counts = Value::Array(counts.into_iter().map(Value::Integer).collect());
    let depth = depth.map_or(Value::Null, Value::Integer);
    let mut facts = members([("states", counts), ("depth", depth)]);
    if !ok {
        if let Some(header) = stray_header(log) {
            let header = python::repr(&Value::String(header.into()));
            refuse! { Mismatch, name, "the violation's trace holds the state header {header}, not one of the form 'State <label>: '" }
        }
        let trace = blocks(log, name)?.len();
        facts.insert("trace", Value::Integer(Integer::from(trace)));
        violated(case, log, trace, bound)?;
    }
    if f.lasso {
        facts.insert("lasso", lasso(log, name)?);
    }
    Ok(facts)
}

fn violated(case: &Case, log: &str, trace: usize, bound: Option<&str>) -> Result<(), Refused> {
    let f = case.fields();
    let name = &f.name;
    if trace < 2 {
        refuse! { Mismatch, name, "the violation holds in the initial state" }
    }
    let labels: Vec<_> = LABEL
        .captures_iter(log)
        .filter(|found| {
            let rest = &log[found.get_match().end()..];
            let line = rest.split_once('\n').map_or(rest, |(line, _)| line);
            !(HEADER.is_match(found.get_match().as_str()) && stutters(line))
        })
        .map(first)
        .collect();
    let numbered = |(label, at): (&&str, usize)| *label == at.to_string();
    let ordered = labels.len() == trace && labels.iter().zip(1..).all(numbered);
    let shown: Vec<_> = labels.iter().map(|label| property_repr(label)).collect();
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
