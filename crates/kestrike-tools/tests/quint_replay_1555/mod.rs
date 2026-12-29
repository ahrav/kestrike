#![cfg(target_os = "linux")]
//! Each `<family>_run_recorded.json` holds starts of `quint/check.py` on the cases of episode,
//! identity or parked, recorded at the commit its head names: one start for each case, one that
//! names every case, one that names three cases of which the second fails, and one for each probe
//! of [`PROBES`] whose form the family declares, whose report or signal makes the case fail. A case
//! starts `bash scripts/tool.sh quint-check` on the same words in a Git tree of its own, whose
//! launcher execs the test binary, and compares the exit code, standard output, standard error and
//! every entry under the output directory with the row. The cases of `tests/launcher.rs` hold the
//! checkout's own `scripts/tool.sh` to passing its caller's words through.
//!
//! The tree uses the model recorded in the head, so the rows remain valid when the checkout's model
//! changes. [`checked`] refuses a document whose head names another commit, other program texts or
//! other blobs than [`provenance`] holds, whose model text is not the recorded blob, or whose rows
//! are not the rows [`expected`] gives, in that order: each row's cases, `PROBE` word and reports
//! are computed from the family's declared cases, and the row's end is held to its rule's.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::time::Duration;

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::python::hexdigest;
use kestrike_tools::red_green::tree::blob_id;
use regex::Regex;

use crate::pre_push_checks::push::{fresh, top};
use crate::restart::{bounded, executable, launched};
use crate::scratch_support::scratch_root;

const TOOL: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const LIMIT: Duration = Duration::from_secs(120);
/// The blob of `quint/check.py` that every row was recorded from.
const RUNNER: &str = "8747df080ea10438b2836b802fe1524cc37038d0";
const PYTHON: &str = "3.9.25";

/// Each family pairs its recorded runs with the case declarations from `src/quint_check/` that
/// constrain their order.
struct Family {
    name: &'static str,
    runs: &'static str,
    declared: &'static str,
    rows: usize,
}

const FAMILIES: [Family; 3] = [
    Family {
        name: "episode",
        runs: include_str!("episode_run_recorded.json"),
        declared: include_str!("../../src/quint_check/episode_recorded.json"),
        rows: 82,
    },
    Family {
        name: "identity",
        runs: include_str!("identity_run_recorded.json"),
        declared: include_str!("../../src/quint_check/identity_recorded.json"),
        rows: 67,
    },
    Family {
        name: "parked",
        runs: include_str!("parked_run_recorded.json"),
        declared: include_str!("../../src/quint_check/parked_recorded.json"),
        rows: 83,
    },
];

/// The form of a declared case. A probe runs on the case [`Declared`] places for its form.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Typecheck,
    Safety,
    /// A violation expected with no recipe.
    Reach,
    /// A completed search expected under a recipe.
    Run,
    /// A violation expected under a recipe with no mutation.
    Reached,
    /// A mutation whose violation ends its recipe.
    Mutant,
    /// A mutation that declares the length of its violation's trace.
    Killed,
}

const KINDS: usize = 7;
const OK: &str = "expected a completed check without violation";
const VIOLATION: &str = "expected 'Error: Invariant q_inv is violated.'";
const LENGTH: &str = "the violation's trace holds {given} states, not states 1 to {last} in order";
const COMPLETED: &str = "Model checking completed. No error has been found.";
const INVARIANT: &str = "Error: Invariant q_inv is violated.";
const TEMPORAL: &str = "Error: Temporal property q_temporalProps was violated.";
const DEADLOCK: &str = "Error: Deadlock reached.";

/// The search a report describes, as it differs from the completed search of its case.
#[derive(Clone, Copy)]
enum Search {
    Whole,
    /// No line that marks the search as passed.
    Unmarked,
    /// A second terminal line behind the completion.
    SecondTerminal,
    /// Another terminal line in the completion's place.
    WrongTerminal,
    /// No line of state counts.
    Unreported,
    ZeroStates,
    /// Three states left on the queue.
    Queue,
    /// One level less than the recipe's actions give.
    Short,
    /// One level more than the recipe's actions give.
    Long,
}

/// The violation a report describes, as it differs from the violation its case declares.
#[derive(Clone, Copy)]
enum Trace {
    Whole,
    /// The terminal line of a temporal property.
    Temporal,
    /// No line that marks the violation as found.
    Unmarked,
    /// One state.
    Initial,
    /// The states 1 and 3.
    Order,
    /// One state more than the case requires.
    Late,
    /// One state less than the case requires.
    Early,
    /// One state for the initial state and one for each action of the recipe.
    End,
}

/// What a probe gives its case's command.
#[derive(Clone, Copy)]
enum Stimulus {
    /// An empty report and the exit status.
    Exit(i32),
    /// An empty report under the word of `PROBE`, at which the stand-in signals itself or the
    /// runner.
    Signal(&'static str),
    /// A typecheck's report that holds the word `error`.
    ErrorWord,
    /// The report of a search and the exit status, `None` being 0.
    Searched(Search, Option<i32>),
    /// The report of a violation and the exit status, `None` being 0.
    Violated(Trace, Option<i32>),
}

use Stimulus::{ErrorWord, Exit, Searched, Signal, Violated};

/// Each refusing row a family can hold, in the document's order: the rule that refuses, the form of
/// its case, the label's suffix, the refusal's sentence, and what the probe gives the case's
/// command. In a sentence `{case}` is the case's name, `{ok}` is [`OK`], `{violation}` is
/// [`VIOLATION`], and `{length}` is [`LENGTH`], in which `{given}` is the count of states the
/// report holds and `{last}` the count the case requires. A family holds the rows of the forms it
/// declares.
#[rustfmt::skip]
const PROBES: [(&str, Kind, &str, &str, Stimulus); 36] = [
    ("failed run", Kind::Typecheck, "exit-1", "{case}: the model does not typecheck", Exit(1)),
    ("failed run", Kind::Safety, "exit-1", "{case}: {ok} (exit 1)", Searched(Search::Whole, Some(1))),
    ("failed run", Kind::Mutant, "exit-2", "{case}: {violation} (exit 2)", Exit(2)),
    ("mismatch", Kind::Typecheck, "error-word", "{case}: the model does not typecheck", ErrorWord),
    ("mismatch", Kind::Safety, "violated", "{case}: {ok} (exit 1)", Violated(Trace::Whole, Some(1))),
    ("mismatch", Kind::Safety, "no-marker", "{case}: {ok} (exit 0)", Searched(Search::Unmarked, None)),
    ("mismatch", Kind::Safety, "second-terminal", "{case}: {ok} (exit 0)", Searched(Search::SecondTerminal, None)),
    ("mismatch", Kind::Safety, "wrong-terminal", "{case}: {ok} (exit 0)", Searched(Search::WrongTerminal, None)),
    ("mismatch", Kind::Run, "violated", "{case}: {ok} (exit 1)", Violated(Trace::Whole, Some(1))),
    ("mismatch", Kind::Mutant, "survives", "{case}: {violation} (exit 0)", Searched(Search::Whole, None)),
    ("mismatch", Kind::Mutant, "exit-0", "{case}: {violation} (exit 0)", Violated(Trace::Whole, None)),
    ("mismatch", Kind::Mutant, "other-terminal", "{case}: {violation} (exit 1)", Violated(Trace::Temporal, Some(1))),
    ("mismatch", Kind::Mutant, "no-marker", "{case}: {violation} (exit 1)", Violated(Trace::Unmarked, Some(1))),
    ("missing witness", Kind::Reach, "unreached", "{case}: {violation} (exit 0)", Searched(Search::Whole, None)),
    ("missing witness", Kind::Reached, "unreached", "{case}: {violation} (exit 0)", Searched(Search::Whole, None)),
    ("incomplete end", Kind::Typecheck, "exit-124", "{case}: incomplete command exit 124", Exit(124)),
    ("incomplete end", Kind::Safety, "exit-124", "{case}: incomplete command exit 124", Searched(Search::Whole, Some(124))),
    ("incomplete end", Kind::Safety, "exit-130", "{case}: incomplete command exit 130", Searched(Search::Whole, Some(130))),
    ("incomplete end", Kind::Safety, "exit-137", "{case}: incomplete command exit 137", Searched(Search::Whole, Some(137))),
    ("incomplete end", Kind::Safety, "exit-143", "{case}: incomplete command exit 143", Searched(Search::Whole, Some(143))),
    ("incomplete end", Kind::Safety, "killed", "{case}: incomplete command exit -9", Signal("kill")),
    ("incomplete end", Kind::Safety, "terminated", "{case}: incomplete command exit -15", Signal("term")),
    ("incomplete end", Kind::Mutant, "exit-137", "{case}: incomplete command exit 137", Violated(Trace::Whole, Some(137))),
    ("stopped runner", Kind::Safety, "runner-term", "{case}: the runner stopped on a signal (exit 143)", Signal("signal-TERM")),
    ("no explored state", Kind::Safety, "unreported-states", "{case}: TLC reports no explored state", Searched(Search::Unreported, None)),
    ("no explored state", Kind::Safety, "zero-states", "{case}: TLC reports no explored state", Searched(Search::ZeroStates, None)),
    ("states left", Kind::Safety, "queue", "{case}: the search stopped with 3 states left on its queue", Searched(Search::Queue, None)),
    ("recipe end", Kind::Run, "short", "{case}: recipe stopped before its final action", Searched(Search::Short, None)),
    ("recipe end", Kind::Run, "long", "{case}: recipe stopped before its final action", Searched(Search::Long, None)),
    ("initial state", Kind::Reach, "initial", "{case}: the violation holds in the initial state", Violated(Trace::Initial, Some(1))),
    ("state order", Kind::Reach, "order",
     "{case}: the violation's trace holds 2 states labelled ['1', '3'], not states 1 to N in order", Violated(Trace::Order, Some(1))),
    ("trace length", Kind::Mutant, "late", "{case}: {length}, which end at its recipe's last action", Violated(Trace::Late, Some(1))),
    ("trace length", Kind::Mutant, "early", "{case}: {length}, which end at its recipe's last action", Violated(Trace::Early, Some(1))),
    ("trace length", Kind::Killed, "late", "{case}: {length}", Violated(Trace::Late, Some(1))),
    ("trace length", Kind::Killed, "early", "{case}: {length}", Violated(Trace::Early, Some(1))),
    ("trace length", Kind::Killed, "recipe-end", "{case}: {length}", Violated(Trace::End, Some(1))),
];

/// The class of the script's refusal under `rule` and the exit code its run ends with.
fn end_of(rule: &str) -> (&'static str, i32) {
    match rule {
        "incomplete end" => ("Incomplete", 124),
        "stopped runner" => ("SystemExit", 143),
        _ => ("RuntimeError", 1),
    }
}

fn object(value: &Value) -> Result<&Object, String> {
    match value {
        Value::Object(members) => Ok(members),
        other => Err(format!("{other:?} is no object")),
    }
}

fn member<'a>(of: &'a Object, key: &str) -> Result<&'a Value, String> {
    of.get(key).ok_or_else(|| format!("no member {key}"))
}

fn string(value: &Value) -> Result<&str, String> {
    match value {
        Value::String(text) => text.to_str().ok_or_else(|| format!("{text} is no UTF-8")),
        other => Err(format!("{other:?} is no text")),
    }
}

fn text<'a>(of: &'a Object, key: &str) -> Result<&'a str, String> {
    string(member(of, key)?).map_err(|error| format!("{key}: {error}"))
}

fn array<'a>(of: &'a Object, key: &str) -> Result<&'a [Value], String> {
    match member(of, key)? {
        Value::Array(items) => Ok(items),
        other => Err(format!("{key}: {other:?} is no array")),
    }
}

fn status(value: &Value) -> Result<i32, String> {
    match value {
        Value::Integer(code) => code
            .to_string()
            .parse()
            .map_err(|_| format!("{code} is no exit status")),
        other => Err(format!("{other:?} is no exit status")),
    }
}

/// `file_name` passes a case's name that is one component of a path, since a start writes the
/// case's report under that name.
fn file_name(name: &str) -> Result<&str, String> {
    let mut parts = Path::new(name).components();
    match (parts.next(), parts.next()) {
        (Some(Component::Normal(_)), None) if !name.contains('/') => Ok(name),
        _ => Err(format!("{name:?} is no file name")),
    }
}

/// What a row records of one entry under the output directory.
enum Entry<'a> {
    Directory,
    /// The SHA-256 of a model's or an instance's bytes, or of a file's marked text.
    Digest(&'a str),
    Text(&'a str),
}

/// The count of a row's members, each a field of [`Row`].
const MEMBERS: usize = 10;

struct Row<'a> {
    label: &'a str,
    rule: Option<&'a str>,
    cases: Vec<&'a str>,
    probe: &'a str,
    /// Each case's report and the exit status its command ends with, `None` being 0.
    reports: Vec<(&'a str, &'a str, Option<i32>)>,
    exit: i32,
    stdout: &'a str,
    stderr: &'a str,
    /// The class and the sentence of the script's refusal.
    refusal: Option<(&'a str, &'a str)>,
    files: BTreeMap<&'a str, Entry<'a>>,
}

impl<'a> Row<'a> {
    fn read(value: &'a Value) -> Result<Self, String> {
        let row = object(value)?;
        let label = text(row, "label")?;
        Self::members(row, label).map_err(|error| format!("{label}: {error}"))
    }

    fn members(row: &'a Object, label: &'a str) -> Result<Self, String> {
        if row.len() != MEMBERS {
            return Err(format!("the row holds other members than its {MEMBERS}"));
        }
        let rule = match member(row, "rule")? {
            Value::Null => None,
            rule => Some(string(rule)?),
        };
        let cases = array(row, "cases")?
            .iter()
            .map(|case| string(case).and_then(file_name))
            .collect::<Result<_, _>>()?;
        let mut reports = Vec::new();
        for (name, pair) in object(member(row, "reports")?)?.iter() {
            let name = file_name(name.to_str().ok_or("a report's name is no UTF-8")?)?;
            let Value::Array(pair) = pair else {
                return Err(format!("the report of {name} is no pair"));
            };
            let [report, exit] = pair.as_slice() else {
                return Err(format!("the report of {name} is no pair"));
            };
            let exit = match exit {
                Value::Null => None,
                exit => Some(status(exit)?),
            };
            reports.push((name, string(report)?, exit));
        }
        let refusal = match member(row, "refusal")? {
            Value::Null => None,
            Value::Array(pair) => match pair.as_slice() {
                [class, sentence] => Some((string(class)?, string(sentence)?)),
                _ => return Err("the refusal is no pair".into()),
            },
            other => return Err(format!("{other:?} is no refusal")),
        };
        let mut files = BTreeMap::new();
        for (name, entry) in object(member(row, "files")?)?.iter() {
            let name = name.to_str().ok_or("a file's name is no UTF-8")?;
            let entry = match entry {
                Value::Null if name.ends_with('/') => Entry::Directory,
                Value::String(_) => Entry::Text(string(entry)?),
                Value::Object(digest) if digest.len() == 1 => {
                    Entry::Digest(text(digest, "sha256")?)
                }
                other => return Err(format!("{name} records {other:?}")),
            };
            files.insert(name, entry);
        }
        Ok(Row {
            label,
            rule,
            cases,
            probe: text(row, "probe")?,
            reports,
            exit: status(member(row, "exit")?)?,
            stdout: text(row, "stdout")?,
            stderr: text(row, "stderr")?,
            refusal,
            files,
        })
    }

    /// `recorded` refuses a row that holds no record, that lacks the directory, the two input
    /// texts, the log or the settings of a case whose command ran, or that holds any entry of a case
    /// the start never reaches.
    fn recorded(&self, want: &Wanted, family: &str) -> Result<(), String> {
        let mut required = vec!["results.json".to_owned()];
        let ran = want
            .cases
            .iter()
            .filter(|case| !want.unreached.contains(case));
        for case in ran {
            let model = format!("{family}.qnt");
            for entry in ["", "case.qnt", model.as_str(), "quint.log", "tlc.json"] {
                required.push(format!("{case}/{entry}"));
            }
        }
        for entry in required {
            let directory = entry.ends_with('/');
            match self.files.get(entry.as_str()) {
                Some(Entry::Directory) if directory => (),
                Some(Entry::Digest(_) | Entry::Text(_)) if !directory => (),
                _ => return Err(format!("{}: the row records no {entry}", self.label)),
            }
        }
        let inside = |case: &String| {
            let directory = format!("{case}/");
            let entry = self.files.keys().find(|name| name.starts_with(&directory));
            entry.copied()
        };
        match want.unreached.iter().find_map(inside) {
            Some(name) => Err(format!(
                "{}: the row records {name} of a case the start never reaches",
                self.label
            )),
            None => Ok(()),
        }
    }
}

/// A document that [`checked`] passed: the stand-ins and the model of its head, and its rows.
struct Corpus<'a> {
    family: &'static str,
    model: &'a str,
    quint: &'a str,
    java: &'a str,
    launcher: &'a str,
    rows: Vec<Row<'a>>,
}

/// A declared case: its name, its form, the length of its recipe and the length it declares for
/// its violation's trace.
struct Form {
    name: String,
    kind: Kind,
    recipe: usize,
    trace: Option<usize>,
}

impl Form {
    /// The count of states the trace of the case's violation holds: the declared length, else one
    /// for each action of the recipe and the initial state, else three.
    fn last(&self) -> usize {
        let run = if self.recipe > 0 { self.recipe + 1 } else { 3 };
        self.trace.unwrap_or(run)
    }
}

/// The declared cases of a family in order, and the place of the case each [`Kind`]'s probes run
/// on, where the family declares one: the first case of the form, and for [`Kind::Mutant`] the
/// first whose recipe holds two actions or more, so that a trace one state short of its
/// requirement still leaves the initial state.
struct Declared {
    cases: Vec<Form>,
    kinds: [Option<usize>; KINDS],
}

fn declared(family: &Family) -> Result<(Value, Declared), String> {
    let document = json::parse_unique(family.declared).map_err(|error| error.to_string())?;
    let mut cases = Vec::new();
    let mut kinds = [None; KINDS];
    for case in array(object(&document)?, "cases")? {
        let case = object(case)?;
        let name = text(case, "name")?;
        let recipe = array(case, "recipe")?.len();
        let mutated = !array(case, "mutations")?.is_empty();
        let violation = text(case, "expected")? == "violation";
        let trace = match member(case, "trace")? {
            Value::Null => None,
            length => Some(
                usize::try_from(status(length)?)
                    .map_err(|_| format!("{name}: the trace's length is negative"))?,
            ),
        };
        let kind = match (
            text(case, "command")?,
            violation,
            recipe > 0,
            mutated,
            trace,
        ) {
            ("typecheck", ..) => Kind::Typecheck,
            ("tlc", false, false, false, None) => Kind::Safety,
            ("tlc", true, false, false, None) => Kind::Reach,
            ("tlc", false, true, false, None) => Kind::Run,
            ("tlc", true, true, false, None) => Kind::Reached,
            ("tlc", true, true, true, None) => Kind::Mutant,
            ("tlc", true, true, true, Some(_)) => Kind::Killed,
            _ => return Err(format!("{name}: the case has a form no probe names")),
        };
        let probed = kind != Kind::Mutant || recipe > 1;
        let first = &mut kinds[kind as usize];
        if first.is_none() && probed {
            *first = Some(cases.len());
        }
        cases.push(Form {
            name: name.to_owned(),
            kind,
            recipe,
            trace,
        });
    }
    let every = [
        Kind::Typecheck,
        Kind::Safety,
        Kind::Reach,
        Kind::Run,
        Kind::Reached,
        Kind::Mutant,
    ];
    if every.iter().any(|kind| kinds[*kind as usize].is_none()) {
        return Err(format!("{}: a form declares no case", family.name));
    }
    Ok((document, Declared { cases, kinds }))
}

/// `searched` is the report of a search of `form`'s case: the lines TLC writes for a completed
/// search of four levels, or of one level for each action of the recipe and the initial state, as
/// `search` changes them.
fn searched(form: &Form, search: Search) -> String {
    let whole = if form.recipe > 0 { form.recipe + 1 } else { 4 };
    let depth = match search {
        Search::Short => form.recipe,
        Search::Long => form.recipe + 2,
        _ => whole,
    };
    let mut lines = Vec::new();
    if !matches!(search, Search::Unmarked) {
        lines.push("[ok] No violation found (12ms at 1 traces/second).".to_owned());
    }
    if !matches!(search, Search::WrongTerminal) {
        lines.push(COMPLETED.to_owned());
    }
    if matches!(search, Search::SecondTerminal | Search::WrongTerminal) {
        lines.push(DEADLOCK.to_owned());
    }
    let (distinct, left) = match search {
        Search::ZeroStates => (0, 0),
        Search::Queue => (7, 3),
        _ => (7, 0),
    };
    if !matches!(search, Search::Unreported) {
        lines.push(format!(
            "12 states generated, {distinct} distinct states found, {left} states left on queue."
        ));
    }
    lines.push(format!(
        "The depth of the complete state graph search is {depth}."
    ));
    lines.join("\n") + "\n"
}

/// The count of states the report of a violation of `form`'s case holds under `trace`.
fn given(form: &Form, trace: Trace) -> usize {
    match trace {
        Trace::Initial => 1,
        Trace::Order => 2,
        Trace::Late => form.last() + 1,
        Trace::Early => form.last().saturating_sub(1),
        Trace::End => form.recipe + 1,
        Trace::Whole | Trace::Temporal | Trace::Unmarked => form.last(),
    }
}

/// `violated` is the report of a violation of `form`'s case: the lines TLC writes for a violated
/// invariant behind a trace of the states the case requires, as `trace` changes them.
fn violated(form: &Form, trace: Trace) -> String {
    let labels: Vec<usize> = match trace {
        Trace::Initial => vec![1],
        Trace::Order => vec![1, 3],
        _ => (1..=given(form, trace)).collect(),
    };
    let mut lines = Vec::new();
    if !matches!(trace, Trace::Unmarked) {
        lines.push("[violation] Found an issue (12ms at 1 traces/second).".to_owned());
    }
    let terminal = if matches!(trace, Trace::Temporal) {
        TEMPORAL
    } else {
        INVARIANT
    };
    lines.push(terminal.to_owned());
    lines.push("Error: The behavior up to this point is:".to_owned());
    for (at, label) in labels.iter().enumerate() {
        let action = if at == 0 { "Initial predicate" } else { "step" };
        lines.push(format!("State {label}: <{action}>"));
        lines.push(format!("/\\ turn = {at}"));
        lines.push(String::new());
    }
    lines.push("12 states generated, 7 distinct states found, 3 states left on queue.".to_owned());
    lines.join("\n") + "\n"
}

/// What a start gives one case's command: the case's name, the report and the exit status, `None`
/// being 0.
type Report = (String, String, Option<i32>);

/// The report and the exit status with which `form`'s case reaches its declared outcome.
fn passing(form: &Form) -> Report {
    let (report, exit) = match form.kind {
        Kind::Typecheck => (String::new(), None),
        Kind::Safety | Kind::Run => (searched(form, Search::Whole), None),
        Kind::Reach | Kind::Reached | Kind::Mutant | Kind::Killed => {
            (violated(form, Trace::Whole), Some(1))
        }
    };
    (form.name.clone(), report, exit)
}

impl Stimulus {
    /// The report and the exit status the probe gives `form`'s case, and the word of `PROBE`.
    fn given(self, form: &Form) -> (Report, &'static str) {
        let (report, exit, word) = match self {
            Exit(status) => (String::new(), Some(status), ""),
            Signal(word) => (String::new(), None, word),
            ErrorWord => (
                "model.qnt:3:1 - error: [QNT000] a name is undefined\n".to_owned(),
                None,
                "",
            ),
            Searched(search, exit) => (searched(form, search), exit, ""),
            Violated(trace, exit) => (violated(form, trace), exit, ""),
        };
        ((form.name.clone(), report, exit), word)
    }
}

/// What one row of a family's document must record: its label, the cases its start names, the rule
/// and the sentence of its refusal, the cases the start never reaches, the word of `PROBE`, and
/// each named case's report in the order of the cases' names.
struct Wanted {
    label: String,
    cases: Vec<String>,
    refusing: Option<(&'static str, String)>,
    unreached: Vec<String>,
    probe: &'static str,
    reports: Vec<Report>,
}

impl Wanted {
    fn new(label: String, cases: Vec<String>, mut reports: Vec<Report>) -> Self {
        reports.sort();
        Wanted {
            label,
            cases,
            refusing: None,
            unreached: Vec::new(),
            probe: "",
            reports,
        }
    }
}

/// `expected` gives the rows of a family's document in order: a passing start for each declared
/// case, the start of every case in reverse order, the start that stops at its second case, and
/// each probe of [`PROBES`] whose form the family declares.
fn expected(family: &str, declared: &Declared) -> Vec<Wanted> {
    let form = |kind: Kind| declared.kinds[kind as usize].map(|at| &declared.cases[at]);
    let first = |kind: Kind| form(kind).expect("declared holds a case of the form");
    let mut rows: Vec<Wanted> = declared
        .cases
        .iter()
        .map(|case| {
            Wanted::new(
                case.name.clone(),
                vec![case.name.clone()],
                vec![passing(case)],
            )
        })
        .collect();
    let reversed = declared.cases.iter().rev().map(|case| case.name.clone());
    let every = declared.cases.iter().map(passing).collect();
    rows.push(Wanted::new(
        format!("{family}/every-case"),
        reversed.collect(),
        every,
    ));
    let (typecheck, safety, reach) = (
        first(Kind::Typecheck),
        first(Kind::Safety),
        first(Kind::Reach),
    );
    let (failed, _) = Searched(Search::Whole, Some(1)).given(safety);
    let stops = Wanted::new(
        format!("{family}/stops-at-failure"),
        vec![
            reach.name.clone(),
            safety.name.clone(),
            typecheck.name.clone(),
        ],
        vec![passing(typecheck), failed, passing(reach)],
    );
    rows.push(Wanted {
        refusing: Some(("failed run", format!("{}: {OK} (exit 1)", safety.name))),
        unreached: vec![reach.name.clone()],
        ..stops
    });
    for (rule, kind, suffix, sentence, stimulus) in PROBES {
        let Some(form) = form(kind) else { continue };
        let states = match stimulus {
            Violated(trace, _) => given(form, trace),
            _ => form.last(),
        };
        let sentence = sentence
            .replace("{length}", LENGTH)
            .replace("{case}", &form.name)
            .replace("{ok}", OK)
            .replace("{violation}", VIOLATION)
            .replace("{given}", &states.to_string())
            .replace("{last}", &form.last().to_string());
        let (report, probe) = stimulus.given(form);
        let label = format!("{}/{suffix}", form.name);
        rows.push(Wanted {
            refusing: Some((rule, sentence)),
            probe,
            ..Wanted::new(label, vec![form.name.clone()], vec![report])
        });
    }
    rows
}

/// The commit of the frozen checkout that every row was recorded at.
const COMMIT: &str = "f99a81520f4a21b7fad8d97c22ad8e333a482942";

/// The SHA-256 of each program text every head holds: the stand-ins a start runs, the launcher the
/// tree holds as `scripts/tool.sh`, and the recorder.
const PROGRAMS: [(&str, &str); 4] = [
    (
        "quint",
        "6dc65acbd8c5b0cb13ee4cb1405add9ac96fe8863ee1120deb68bc37b0f461ce",
    ),
    (
        "java",
        "ac221f11250943585b9f061696ee1667e5aaad946896aef18c714d113ffd3964",
    ),
    (
        "launcher",
        "0a2492df89ccd869aed24cf4a5ddf62120f13455ca09e6d2c2381d0f34fc0f65",
    ),
    (
        "recorder",
        "e064818e49f1ac3cf499d33e593e3d30cd81d85274c076554b415dfc41054ad5",
    ),
];

/// `provenance` holds the head to the frozen commit, the script's blob, the interpreter, the
/// recorder's command on the family, the program texts of [`PROGRAMS`], the two blobs the family's
/// declared recording names, and a model text of the recorded blob.
fn provenance(family: &Family, head: &Object, declared: &Value) -> Result<(), String> {
    let commit = text(head, "commit")?;
    if commit != COMMIT {
        return Err(format!(
            "the rows were recorded at the commit {commit}, where {COMMIT} stands"
        ));
    }
    let named = object(member(object(declared)?, "recorded")?)?;
    for (document, head) in [
        ("the run recording", head),
        ("the declared recording", named),
    ] {
        let blob = text(head, "blob")?;
        if blob != RUNNER {
            return Err(format!(
                "{document} names the runner's blob {blob}, where {RUNNER} stands"
            ));
        }
    }
    if text(head, "python")? != PYTHON {
        return Err(format!(
            "the rows were recorded under another Python than {PYTHON}"
        ));
    }
    let command = format!(
        "LC_ALL=C.UTF-8 python3 -I -B record.py <frozen checkout> <new directory> {}, in an empty \
         working directory outside every checkout, with record.py the text of recorder",
        family.name
    );
    if text(head, "command")? != command {
        return Err("recorded.command is not the recorder's start on the family".into());
    }
    for (program, digest) in PROGRAMS {
        if hexdigest(text(head, program)?.as_bytes()) != digest {
            return Err(format!(
                "recorded.{program} is another text than the pinned one"
            ));
        }
    }
    let blobs = object(member(head, "blobs")?)?;
    let wanted = object(member(named, "blobs")?)?;
    let model = format!("quint/{}.qnt", family.name);
    for path in [format!("quint/{}_check.py", family.name), model.clone()] {
        let (found, wanted) = (text(blobs, &path)?, text(wanted, &path)?);
        if found != wanted {
            return Err(format!(
                "{path} is recorded as blob {found}, declared as {wanted}"
            ));
        }
    }
    if blobs.len() != 2 {
        return Err("recorded.blobs names other files than the model and the family module".into());
    }
    let held = blob_id::<sha1::Sha1>(text(head, "model")?.as_bytes());
    if held != text(blobs, &model)? {
        return Err(format!(
            "recorded.model is blob {held}, where the head names another"
        ));
    }
    Ok(())
}

/// `held` holds `row` to the cases, the probe, the reports, the end and the outputs `want` names.
fn held(row: &Row<'_>, want: &Wanted, family: &str) -> Result<(), String> {
    let label = row.label;
    if !row.cases.iter().eq(want.cases.iter()) {
        return Err(format!(
            "{label}: the row starts other cases than {:?}",
            want.cases
        ));
    }
    let mut reports = row.reports.clone();
    reports.sort_unstable();
    let wanted = want
        .reports
        .iter()
        .map(|(case, report, exit)| (case.as_str(), report.as_str(), *exit));
    if row.probe != want.probe || !reports.iter().copied().eq(wanted) {
        return Err(format!(
            "{label}: the row gives its cases other reports or another probe than its place names"
        ));
    }
    match &want.refusing {
        None => {
            let passing = row.rule.is_none() && row.refusal.is_none() && row.exit == 0;
            if !passing || !row.stderr.is_empty() {
                return Err(format!("{label}: the row records no passing start"));
            }
        }
        Some((rule, sentence)) => {
            if row.rule != Some(*rule) {
                return Err(format!("{label}: the row names another rule than {rule}"));
            }
            let (class, exit) = end_of(rule);
            if row.refusal != Some((class, sentence.as_str())) || row.exit != exit {
                return Err(format!(
                    "{label}: the row records another end than exit {exit} with {class}: {sentence}"
                ));
            }
            let traced = row
                .stderr
                .starts_with("Traceback (most recent call last):\n")
                && row.stderr.ends_with(&format!("\n{class}: {sentence}\n"));
            let written = if exit == 1 {
                traced
            } else {
                row.stderr.is_empty()
            };
            if !written {
                return Err(format!(
                    "{label}: the row's standard error is not its refusal's"
                ));
            }
        }
    }
    row.recorded(want, family)
}

/// `checked` reads `document` as the family's corpus.
///
/// # Errors
///
/// `checked` returns a sentence for a head [`provenance`] refuses, for a document with no row, and
/// for the first row that is missing, stands out of place, lacks a member or an output, or records
/// another end than [`expected`] gives its place.
fn checked<'a>(family: &Family, document: &'a Value) -> Result<Corpus<'a>, String> {
    let name = family.name;
    let document = object(document)?;
    let head = object(member(document, "recorded")?)?;
    let (cases, declared) = declared(family)?;
    provenance(family, head, &cases)?;
    let entries = array(document, "rows")?;
    if entries.is_empty() {
        return Err(format!("{name}: the document holds no row"));
    }
    let rows = entries
        .iter()
        .map(Row::read)
        .collect::<Result<Vec<_>, _>>()?;
    let wanted = expected(name, &declared);
    for (at, want) in wanted.iter().enumerate() {
        let label = &want.label;
        match rows.get(at) {
            None => return Err(format!("{name}: the row {label} is missing")),
            Some(row) if row.label != label => {
                let found = row.label;
                return Err(format!("{name}: row {at} is {found}, where {label} stands"));
            }
            Some(row) => held(row, want, name)?,
        }
    }
    if let Some(row) = rows.get(wanted.len()) {
        return Err(format!(
            "{name}: the row {} stands behind the last",
            row.label
        ));
    }
    Ok(Corpus {
        family: name,
        model: text(head, "model")?,
        quint: text(head, "quint")?,
        java: text(head, "java")?,
        launcher: text(head, "launcher")?,
        rows,
    })
}

/// The stand-in of `python3`: a start of it leaves `python-started` in the state directory.
const PYTHON3: &str = "#!/bin/sh\n: > \"$HOME/python-started\"\nexit 97\n";
const GIT_ENV: [(&str, &str); 2] = [
    ("GIT_CONFIG_NOSYSTEM", "1"),
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
];

static PORT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"127\.0\.0\.1:[0-9]+").unwrap());
static PASS_SECONDS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^(PASS [^\n]+ \()[0-9]+\.[0-9]+(s\))$").unwrap());
static ERROR_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\berror\b").unwrap());
static ENDPOINT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^arg=127\.0\.0\.1:([0-9]+)$").unwrap());
static DATE: LazyLock<Regex> = LazyLock::new(|| {
    let day = "[0-9]{4}-(0[1-9]|1[0-2])-(0[1-9]|[12][0-9]|3[01])";
    let time = r"([01][0-9]|2[0-3]):[0-5][0-9]:[0-5][0-9](\.[0-9]{1,6})?";
    Regex::new(&format!(r"^{day}T{time}\+00:00$")).unwrap()
});
static SECONDS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#""seconds": ([0-9.e-]+)"#).unwrap());
static PASSED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^PASS ([^\n]+) \(([^\n()]+)s\)$").unwrap());
static REVISION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#""revision": "([0-9a-f]{40})""#).unwrap());
static RECORD: LazyLock<[(Regex, &str); 3]> = LazyLock::new(|| {
    [
        (r#""date": "[^"]+""#, r#""date": "{date}""#),
        (r#""seconds": [0-9.e-]+"#, r#""seconds": "{seconds}""#),
        (r#""port": [0-9]+"#, r#""port": "{port}""#),
    ]
    .map(|(pattern, marker)| (Regex::new(pattern).unwrap(), marker))
});

/// `plain` passes a state path that every comparison can hold: printable ASCII with no quote and
/// no backslash, which `results.json` writes as it stands, and without the word `error`, which the
/// typecheck rule would read where the stand-in logs its own path.
fn plain(path: &str) -> Result<(), String> {
    let written = |byte: u8| matches!(byte, b' '..=b'~') && !matches!(byte, b'"' | b'\\');
    if !path.bytes().all(written) {
        return Err(format!(
            "the state's path {path:?} holds a character that results.json writes in another form"
        ));
    }
    if ERROR_WORD.is_match(path) {
        return Err(format!(
            "the state's path {path:?} holds the word error, which fails a typecheck that logs it"
        ));
    }
    Ok(())
}

fn port(digits: &str) -> Result<u16, String> {
    match digits.parse::<u16>() {
        Ok(port) if port != 0 => Ok(port),
        _ => Err(format!("{digits} is no port above zero")),
    }
}

/// `valid` holds what a comparison writes as markers, read before they are marked. Every endpoint
/// a case's log names is a port above zero. The record's date has the form of a UTC time. Each result's seconds
/// are a finite number at or above zero, and the `PASS` lines of standard output name the results'
/// cases and seconds in order. Each result's port is null, or a port above zero that the result's
/// command names behind `--server-endpoint` and that is the one endpoint the case's log names.
fn valid(run: &Run) -> Result<(), String> {
    let mut endpoints = BTreeMap::new();
    for (name, bytes) in &run.files {
        let (Some(case), Some(bytes)) = (name.strip_suffix("/quint.log"), bytes) else {
            continue;
        };
        let log = std::str::from_utf8(bytes).map_err(|error| format!("{name}: {error}"))?;
        let named: Result<Vec<u16>, String> = ENDPOINT
            .captures_iter(log)
            .map(|found| port(&found[1]))
            .collect();
        endpoints.insert(case, named.map_err(|error| format!("{name}: {error}"))?);
    }
    let Some(Some(record)) = run.files.get("results.json") else {
        return Ok(());
    };
    let refused = |error: String| format!("results.json: {error}");
    let record = std::str::from_utf8(record).map_err(|error| refused(error.to_string()))?;
    let parsed = json::parse_unique(record).map_err(|error| refused(error.to_string()))?;
    let parsed = object(&parsed).map_err(refused)?;
    if !DATE.is_match(text(parsed, "date").map_err(refused)?) {
        return Err(refused("the date is no UTC time".into()));
    }
    let results = array(parsed, "results").map_err(refused)?;
    let written: Vec<&str> = SECONDS
        .captures_iter(record)
        .filter_map(|found| found.get(1))
        .map(|seconds| seconds.as_str())
        .collect();
    if written.len() != results.len() {
        return Err(refused(
            "the results and their seconds differ in count".into(),
        ));
    }
    let mut passed = Vec::new();
    for (result, seconds) in results.iter().zip(written) {
        let result = object(result).map_err(refused)?;
        let case = text(result, "case").map_err(refused)?;
        let timed = member(result, "seconds").map_err(refused)?;
        if !matches!(timed, Value::Float(n) if n.is_finite() && *n >= 0.0) {
            return Err(refused(format!(
                "the seconds of {case} are no finite number at or above zero"
            )));
        }
        passed.push((case, seconds));
        let claimed = match member(result, "port").map_err(refused)? {
            Value::Null => continue,
            Value::Integer(claimed) => port(&claimed.to_string()).map_err(refused)?,
            other => return Err(refused(format!("{other:?} is no port"))),
        };
        let words: Result<Vec<&str>, String> = array(result, "command")
            .map_err(refused)?
            .iter()
            .map(string)
            .collect();
        let endpoint = format!("127.0.0.1:{claimed}");
        let named = words
            .map_err(refused)?
            .windows(2)
            .any(|pair| pair[0] == "--server-endpoint" && pair[1] == endpoint);
        if !named || endpoints.get(case) != Some(&vec![claimed]) {
            return Err(refused(format!(
                "the port of {case} is not the one endpoint its command and its log name"
            )));
        }
    }
    let printed: Vec<(&str, &str)> = PASSED
        .captures_iter(&run.stdout)
        .filter_map(|found| Some((found.get(1)?.as_str(), found.get(2)?.as_str())))
        .collect();
    if printed != passed {
        return Err("standard output's PASS lines are not the results' cases and seconds".into());
    }
    Ok(())
}

/// `regular` opens `path` once, following no link at its last component and waiting for no
/// writer, and reads the opened file where it is a regular file.
fn regular(path: &Path) -> Result<Vec<u8>, String> {
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|error| error.to_string())?;
    let opened = file.metadata().map_err(|error| error.to_string())?;
    if !opened.is_file() {
        return Err("the output is no regular file and no directory".into());
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    Ok(bytes)
}

/// A scratch directory with the corpus's stand-ins and the Git tree `tree`, which holds the
/// launcher, the checkout's models and the corpus's model in one commit. Its drop removes the
/// directory.
struct State {
    dir: PathBuf,
    revision: String,
}

impl Drop for State {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// What one start left: the exit code, both streams, and each entry under the output directory,
/// a directory's name ending in `/` and holding no bytes.
#[derive(Clone)]
struct Run {
    code: Option<i32>,
    stdout: String,
    stderr: String,
    files: BTreeMap<String, Option<Vec<u8>>>,
}

impl State {
    fn new(corpus: &Corpus<'_>) -> Self {
        let root = scratch_root()
            .canonicalize()
            .expect("the scratch root resolves");
        let mut state = State {
            dir: fresh(&root, "quint-replay-"),
            revision: String::new(),
        };
        let dir = state.dir.clone();
        let path = dir.to_str().expect("the state's path is text");
        plain(path).unwrap_or_else(|sentence| panic!("{sentence}"));
        for sub in ["bin", "tmp", "tree/scripts", "tree/quint"] {
            fs::create_dir_all(dir.join(sub)).expect("the state's directories are made");
        }
        executable(&dir.join("quint"), corpus.quint);
        executable(&dir.join("bin/java"), corpus.java);
        executable(&dir.join("bin/python3"), PYTHON3);
        executable(&dir.join("tree/scripts/tool.sh"), corpus.launcher);
        crate::quint_check::pinned(&dir.join("tree"));
        let tree = dir.join("tree");
        let models = tree.join("quint");
        let own = format!("{}.qnt", corpus.family);
        for entry in fs::read_dir(top().join("quint")).expect("the models list") {
            let path = entry.expect("the models list").path();
            let name = path.file_name().expect("a model has a name");
            if path.extension().is_some_and(|extension| extension == "qnt") && name != own.as_str()
            {
                fs::copy(&path, models.join(name)).expect("a model is copied");
            }
        }
        let mut model = File::create_new(models.join(&own)).expect("the recorded model is made");
        model
            .write_all(corpus.model.as_bytes())
            .expect("the recorded model is written");
        drop(model);
        let git = |words: &[&str]| {
            let mut git = launched("git");
            crate::git_support::unmaintained(&mut git)
                .args(["-c", "user.name=t", "-c", "user.email=t@t", "-C"])
                .arg(&tree)
                .args(words)
                .env_clear()
                .env("PATH", "/usr/bin:/bin")
                .envs(GIT_ENV);
            let done = bounded(git, LIMIT);
            let shown = String::from_utf8_lossy(&done.stderr);
            assert!(done.status.success(), "git {words:?}: {shown}");
            String::from_utf8(done.stdout).expect("git writes UTF-8")
        };
        git(&["-c", "init.defaultBranch=main", "init", "-q"]);
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "tree"]);
        state.revision = git(&["rev-parse", "HEAD"]).trim().to_owned();
        state
    }

    /// `start` runs `bash scripts/tool.sh quint-check` on the row's cases in the tree, under the
    /// recorder's environment with `TOOL_UNDER_TEST` set to the test binary, over the row's reports
    /// and a new output directory.
    fn start(&self, row: &Row<'_>) -> Result<Run, String> {
        let at = |sub: &str| self.dir.join(sub);
        for sub in ["out", "reports", "python-started"] {
            let path = at(sub);
            let removed = match fs::symlink_metadata(&path) {
                Ok(entry) if entry.is_dir() => fs::remove_dir_all(&path),
                Ok(_) => fs::remove_file(&path),
                Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
                Err(error) => Err(error),
            };
            removed.map_err(|error| format!("{}: {error}", path.display()))?;
        }
        let reports = at("reports");
        fs::create_dir(&reports).map_err(|error| format!("{}: {error}", reports.display()))?;
        for (case, report, exit) in &row.reports {
            let written = fs::write(reports.join(case), report).and_then(|()| match exit {
                Some(exit) => fs::write(reports.join(format!("{case}.exit")), format!("{exit}\n")),
                None => Ok(()),
            });
            written.map_err(|error| format!("the report of {case}: {error}"))?;
        }
        let state = self.dir.to_str().expect("the state's path is text");
        let mut command = launched("bash");
        command
            .args(["scripts/tool.sh", "quint-check", "--quint"])
            .arg(at("quint"))
            .args(["--workers", "2", "--output"])
            .arg(at("out"))
            .args(row.cases.iter().flat_map(|case| ["--case", *case]))
            .current_dir(at("tree"))
            .env_clear()
            .envs(GIT_ENV)
            .env("LC_ALL", "C.UTF-8")
            .env("PATH", format!("{state}/bin:/usr/bin:/bin"))
            .env("TMPDIR", at("tmp"))
            .env("QUINT_HOME", at("tmp"))
            .env("HOME", &self.dir)
            .env("PROBE", row.probe)
            .env("REPORT", &reports)
            .env("GITHUB_RUN_ID", "7")
            .env("GITHUB_RUN_ATTEMPT", "2")
            .env("QUINT_HOST_RUN", "replay")
            .env("TOOL_UNDER_TEST", TOOL);
        let done = bounded(command, LIMIT);
        let stream = |bytes: Vec<u8>| String::from_utf8(bytes).map_err(|error| error.to_string());
        let mut files = BTreeMap::new();
        let out = at("out");
        let mut directories = match fs::symlink_metadata(&out) {
            Ok(entry) if entry.is_dir() => vec![out.clone()],
            Ok(_) => return Err("the output directory is no directory".into()),
            Err(error) if error.kind() == ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(format!("{}: {error}", out.display())),
        };
        while let Some(directory) = directories.pop() {
            let listed = |error: std::io::Error| format!("{}: {error}", directory.display());
            for entry in fs::read_dir(&directory).map_err(listed)? {
                let entry = entry.map_err(listed)?;
                let path = entry.path();
                let name = path.strip_prefix(&out).expect("the entry stands under out");
                let name = name
                    .to_str()
                    .ok_or("an output's name is no UTF-8")?
                    .to_owned();
                let kind = entry.file_type().map_err(listed)?;
                if kind.is_dir() {
                    files.insert(format!("{name}/"), None);
                    directories.push(path);
                } else {
                    let bytes = regular(&path).map_err(|error| format!("{name}: {error}"))?;
                    files.insert(name, Some(bytes));
                }
            }
        }
        Ok(Run {
            code: done.status.code(),
            stdout: stream(done.stdout)?,
            stderr: stream(done.stderr)?,
            files,
        })
    }

    /// `marked` writes the state's path as `{state}` and a port behind `127.0.0.1:` as `{port}`,
    /// the recorder's markers.
    fn marked(&self, text: &str) -> String {
        let state = self.dir.to_str().expect("the state's path is text");
        PORT.replace_all(&text.replace(state, "{state}"), "127.0.0.1:{port}")
            .into_owned()
    }

    /// `shown` is the marked text of the output `name`. For `results.json` it also writes the
    /// recorder's markers in place of the date, each result's seconds and port, and the revision.
    ///
    /// # Errors
    ///
    /// `shown` refuses bytes that are no UTF-8 and a record whose revision is not the tree's.
    fn shown(&self, name: &str, bytes: &[u8]) -> Result<String, String> {
        let text = std::str::from_utf8(bytes).map_err(|error| format!("{name}: {error}"))?;
        let mut text = self.marked(text);
        if name != "results.json" {
            return Ok(text);
        }
        let revision = REVISION.captures(&text).map(|found| found[1].to_owned());
        if revision.as_deref() != Some(self.revision.as_str()) {
            return Err(format!(
                "{name} names the revision {revision:?}, where the tree stands at {}",
                self.revision
            ));
        }
        text = REVISION
            .replace(&text, regex::NoExpand(r#""revision": "{revision}""#))
            .into_owned();
        for (pattern, marker) in RECORD.iter() {
            text = pattern
                .replace_all(&text, regex::NoExpand(marker))
                .into_owned();
        }
        Ok(text)
    }

    /// `compared` holds `run` to `row`, behind [`valid`]. Where the row's standard error is the
    /// interpreter's traceback, the tool's is the one line `quint-check: ` and the traceback's
    /// sentence.
    fn compared(&self, row: &Row<'_>, run: &Run) -> Result<(), String> {
        let marker = self.dir.join("python-started");
        match marker.try_exists() {
            Ok(false) => (),
            Ok(true) => return Err("the run started python3".into()),
            Err(error) => return Err(format!("{}: {error}", marker.display())),
        }
        valid(run)?;
        if run.code != Some(row.exit) {
            let (code, exit) = (run.code, row.exit);
            return Err(format!("the exit is {code:?}, recorded {exit}"));
        }
        let stdout = self.marked(&run.stdout);
        let stdout = PASS_SECONDS.replace_all(&stdout, "${1}{seconds}${2}");
        if stdout != row.stdout {
            return Err(format!("standard output differs: {stdout:?}"));
        }
        let wanted = match row.refusal {
            Some((_, sentence)) if !row.stderr.is_empty() => format!("quint-check: {sentence}\n"),
            _ => row.stderr.to_owned(),
        };
        let stderr = self.marked(&run.stderr);
        if stderr != wanted {
            return Err(format!("standard error differs: {stderr:?}"));
        }
        for (name, entry) in &row.files {
            let Some(found) = run.files.get(*name) else {
                return Err(format!("the output {name} is missing"));
            };
            let same = match (entry, found) {
                (Entry::Directory, None) => true,
                (Entry::Digest(digest), Some(bytes)) if name.ends_with(".qnt") => {
                    hexdigest(bytes) == *digest
                }
                (Entry::Digest(digest), Some(bytes)) => {
                    hexdigest(self.shown(name, bytes)?.as_bytes()) == *digest
                }
                (Entry::Text(text), Some(bytes)) => {
                    let shown = self.shown(name, bytes)?;
                    if shown != *text {
                        return Err(format!("the output {name} differs: {shown:?}"));
                    }
                    true
                }
                (Entry::Directory, Some(_)) | (_, None) => false,
            };
            if !same {
                return Err(format!("the output {name} differs"));
            }
        }
        match run
            .files
            .keys()
            .find(|name| !row.files.contains_key(name.as_str()))
        {
            Some(name) => Err(format!("the output {name} is not recorded")),
            None => Ok(()),
        }
    }
}

/// `replay` starts each row of `corpus`, or the one row labelled `only`, and returns the count of
/// rows it started and compared.
///
/// # Errors
///
/// `replay` returns the first row's label with what differs, and refuses a replay that starts no
/// row.
fn replay(corpus: &Corpus<'_>, state: &State, only: Option<&str>) -> Result<usize, String> {
    let mut executed = 0;
    for row in &corpus.rows {
        if only.is_some_and(|label| label != row.label) {
            continue;
        }
        let compared = state.start(row).and_then(|run| state.compared(row, &run));
        compared.map_err(|error| format!("{}: {error}", row.label))?;
        executed += 1;
    }
    if executed == 0 {
        return Err("the replay executed no row".into());
    }
    Ok(executed)
}

fn parsed(family: &Family) -> Value {
    json::parse_unique(family.runs).expect("the document is JSON with no repeated member")
}

fn whole(family: &Family) {
    let document = parsed(family);
    let corpus = checked(family, &document).expect("the document is the family's corpus");
    let state = State::new(&corpus);
    assert_eq!(
        replay(&corpus, &state, None),
        Ok(family.rows),
        "{}",
        family.name
    );
}

#[test]
fn the_tool_gives_the_script_s_exit_streams_and_files_on_every_episode_row() {
    whole(&FAMILIES[0]);
}

#[test]
fn the_tool_gives_the_script_s_exit_streams_and_files_on_every_identity_row() {
    whole(&FAMILIES[1]);
}

#[test]
fn the_tool_gives_the_script_s_exit_streams_and_files_on_every_parked_row() {
    whole(&FAMILIES[2]);
}

/// `changed` is `document` with `change` applied to its head and its rows.
fn changed(document: &Value, change: impl FnOnce(&mut Object, &mut Vec<Value>)) -> Value {
    let Value::Object(mut document) = document.clone() else {
        panic!("the document is an object");
    };
    let (Some(Value::Object(mut head)), Some(Value::Array(mut rows))) =
        (document.remove("recorded"), document.remove("rows"))
    else {
        panic!("the document holds a head and rows");
    };
    change(&mut head, &mut rows);
    document.insert("recorded", Value::Object(head));
    document.insert("rows", Value::Array(rows));
    Value::Object(document)
}

fn labelled(rows: &[Value], label: &str) -> usize {
    let found = rows.iter().position(|row| match row {
        Value::Object(row) => text(row, "label") == Ok(label),
        _ => false,
    });
    found.unwrap_or_else(|| panic!("the document holds the row {label}"))
}

/// `edited` applies `edit` to the member `key` of the row labelled `label`.
fn edited(rows: &mut [Value], label: &str, key: &str, edit: impl FnOnce(&mut Value)) {
    let Value::Object(row) = &mut rows[labelled(rows, label)] else {
        panic!("a row is an object");
    };
    edit(row.get_mut(key).expect("the row holds the member"));
}

/// `listed` applies `edit` to the object the member `key` of the row labelled `label` holds.
fn listed(document: &Value, label: &str, key: &str, edit: impl FnOnce(&mut Object)) -> Value {
    changed(document, |_, rows| {
        edited(rows, label, key, |member| {
            let Value::Object(member) = member else {
                panic!("{key} is an object");
            };
            edit(member);
        });
    })
}

fn refusal(family: &Family, document: &Value) -> String {
    match checked(family, document) {
        Ok(_) => panic!("{}: the changed document passes", family.name),
        Err(sentence) => sentence,
    }
}

/// `flipped` is `id` with another first digit.
fn flipped(id: &str) -> String {
    let first = if id.starts_with('0') { "1" } else { "0" };
    format!("{first}{}", &id[1..])
}

#[test]
fn the_runner_refuses_a_missing_row_a_missing_output_wrong_provenance_and_no_row() {
    for family in &FAMILIES {
        let name = family.name;
        let document = parsed(family);
        let corpus = checked(family, &document).expect("the document is the family's corpus");
        assert_eq!(corpus.rows.len(), family.rows, "{name}");
        let labels: Vec<&str> = corpus.rows.iter().map(|row| row.label).collect();
        let (third, fourth, last) = (labels[2], labels[3], labels[family.rows - 1]);
        let rows = |change: fn(&mut Vec<Value>)| changed(&document, |_, rows| change(rows));
        assert_eq!(
            refusal(family, &rows(|rows| drop(rows.remove(2)))),
            format!("{name}: row 2 is {fourth}, where {third} stands")
        );
        assert_eq!(
            refusal(family, &rows(|rows| drop(rows.pop()))),
            format!("{name}: the row {last} is missing")
        );
        assert_eq!(
            refusal(family, &rows(|rows| rows.push(rows[0].clone()))),
            format!("{name}: the row {name}-typecheck stands behind the last")
        );
        assert_eq!(
            refusal(family, &rows(Vec::clear)),
            format!("{name}: the document holds no row")
        );
        let typecheck = format!("{name}-typecheck");
        let required = ["", "case.qnt", "quint.log", "tlc.json"]
            .map(|entry| format!("{typecheck}/{entry}"))
            .into_iter()
            .chain(["results.json".to_owned(), format!("{typecheck}/{name}.qnt")]);
        for file in required {
            let unrecorded = listed(&document, &typecheck, "files", |files| {
                files.remove(&file).expect("the row records the file");
            });
            assert_eq!(
                refusal(family, &unrecorded),
                format!("{typecheck}: the row records no {file}")
            );
        }
        let stops = format!("{name}/stops-at-failure");
        let unreached = corpus.rows[place(&corpus, &stops)].cases[0];
        let reached = listed(&document, &stops, "files", |files| {
            files.insert(format!("{unreached}/").as_str(), Value::Null);
        });
        assert_eq!(
            refusal(family, &reached),
            format!("{stops}: the row records {unreached}/ of a case the start never reaches")
        );
        let extra = changed(&document, |_, rows| {
            let Value::Object(row) = &mut rows[0] else {
                panic!("a row is an object");
            };
            row.insert("note", Value::Null);
        });
        assert_eq!(
            refusal(family, &extra),
            format!("{typecheck}: the row holds other members than its {MEMBERS}")
        );
        let outside = changed(&document, |_, rows| {
            edited(rows, &typecheck, "cases", |cases| {
                *cases = Value::Array(vec![Value::String("../outside".into())]);
            });
        });
        assert_eq!(
            refusal(family, &outside),
            format!("{typecheck}: \"../outside\" is no file name")
        );
        let head = |key: &'static str, value: &str| {
            let value = Value::String(value.into());
            refusal(
                family,
                &changed(&document, |head, _| head.insert(key, value)),
            )
        };
        let recorded = object(member(object(&document).unwrap(), "recorded").unwrap()).unwrap();
        assert_eq!(
            head("blob", &flipped(RUNNER)),
            format!(
                "the run recording names the runner's blob {}, where {RUNNER} stands",
                flipped(RUNNER)
            )
        );
        assert_eq!(
            head("commit", &flipped(COMMIT)),
            format!(
                "the rows were recorded at the commit {}, where {COMMIT} stands",
                flipped(COMMIT)
            )
        );
        assert_eq!(
            head("python", "3.9.24"),
            format!("the rows were recorded under another Python than {PYTHON}")
        );
        assert_eq!(
            head("command", "record.py"),
            "recorded.command is not the recorder's start on the family"
        );
        for (program, _) in PROGRAMS {
            let text = format!("{}# another line\n", text(recorded, program).unwrap());
            assert_eq!(
                head(program, &text),
                format!("recorded.{program} is another text than the pinned one")
            );
        }
        let safety = format!("{name}-safety");
        let (unmarked, second) = (
            format!("{safety}/no-marker"),
            format!("{safety}/second-terminal"),
        );
        let rows = array(object(&document).unwrap(), "rows").unwrap();
        let source = object(&rows[labelled(rows, &unmarked)]).unwrap().clone();
        let copied = changed(&document, |_, rows| {
            for key in ["reports", "files"] {
                let value = source.get(key).expect("the row holds the member").clone();
                edited(rows, &second, key, |member| *member = value);
            }
        });
        const STIMULUS: &str =
            "the row gives its cases other reports or another probe than its place names";
        assert_eq!(refusal(family, &copied), format!("{second}: {STIMULUS}"));
        let killed = format!("{safety}/killed");
        let worded = changed(&document, |_, rows| {
            edited(rows, &killed, "probe", |probe| {
                *probe = Value::String("term".into());
            });
        });
        assert_eq!(refusal(family, &worded), format!("{killed}: {STIMULUS}"));
        let renamed = listed(&document, &safety, "reports", |reports| {
            let report = reports.remove(&safety).expect("the case's report");
            reports.insert(typecheck.as_str(), report);
        });
        assert_eq!(refusal(family, &renamed), format!("{safety}: {STIMULUS}"));
        let model = format!("{} ", text(recorded, "model").unwrap());
        assert!(head("model", &model).starts_with("recorded.model is blob "));
        for path in [
            format!("quint/{name}_check.py"),
            format!("quint/{name}.qnt"),
        ] {
            let other = changed(&document, |head, _| {
                let Some(Value::Object(blobs)) = head.get_mut("blobs") else {
                    panic!("the head holds blobs");
                };
                let id = flipped(string(blobs.get(&path).unwrap()).unwrap());
                blobs.insert(path.as_str(), Value::String(id.as_str().into()));
            });
            let sentence = refusal(family, &other);
            assert!(
                sentence.starts_with(&format!("{path} is recorded as blob ")),
                "{sentence}"
            );
        }
        let unnamed = changed(&document, |head, _| {
            let Some(Value::Object(blobs)) = head.get_mut("blobs") else {
                panic!("the head holds blobs");
            };
            blobs.insert("quint/check.py", Value::String(RUNNER.into()));
        });
        assert_eq!(
            refusal(family, &unnamed),
            "recorded.blobs names other files than the model and the family module"
        );
    }
}

fn place(corpus: &Corpus<'_>, label: &str) -> usize {
    let found = corpus.rows.iter().position(|row| row.label == label);
    found.unwrap_or_else(|| panic!("the corpus holds the row {label}"))
}

/// The control of the replay itself, on the episode rows: each changed document fails where its
/// unchanged row passes on the same state.
#[test]
fn an_altered_verdict_a_removed_refusal_row_and_an_unwritten_output_each_fail_the_replay() {
    let family = &FAMILIES[0];
    let document = parsed(family);
    let corpus = checked(family, &document).expect("the document is the family's corpus");
    let state = State::new(&corpus);
    let one = |corpus: &Corpus<'_>, label: &str| replay(corpus, &state, Some(label));
    let (safety, violated) = ("episode-safety", "episode-safety/violated");
    for label in [safety, violated] {
        assert_eq!(one(&corpus, label), Ok(1), "{label}");
    }
    assert_eq!(
        one(&corpus, "episode-absent"),
        Err("the replay executed no row".into())
    );
    let record = |label: &'static str, from: &'static str, to: &'static str| {
        listed(&document, label, "files", |files| {
            let text = string(files.get("results.json").unwrap()).unwrap();
            let altered = text.replace(from, to);
            assert_ne!(altered, text, "{label}: the record holds {from}");
            files.insert("results.json", Value::String(altered.as_str().into()));
        })
    };
    let dynamic = [
        (
            safety,
            record(safety, r#""returncode": 0"#, r#""returncode": 1"#),
        ),
        (
            safety,
            record(safety, r#""complete": true"#, r#""complete": false"#),
        ),
        (violated, record(violated, "(exit 1)", "(exit 0)")),
    ];
    for (label, altered) in &dynamic {
        let corpus = checked(family, altered).expect("the altered record passes the head's check");
        let error = one(&corpus, label).expect_err("the altered record fails the replay");
        let differs = format!("{label}: the output results.json differs: ");
        assert!(error.starts_with(&differs), "{error}");
    }
    let absent = listed(&document, safety, "files", |files| {
        files.insert("episode-safety/absent.log", Value::String("".into()));
    });
    let stopped = "episode-safety/runner-term";
    let unrecorded = listed(&document, stopped, "files", |files| {
        files.remove("episode-safety/_apalache-out/").unwrap();
    });
    for (label, altered, sentence) in [
        (
            safety,
            absent,
            "the output episode-safety/absent.log is missing",
        ),
        (
            stopped,
            unrecorded,
            "the output episode-safety/_apalache-out/ is not recorded",
        ),
    ] {
        let corpus = checked(family, &altered).expect("the altered files pass the head's check");
        assert_eq!(one(&corpus, label), Err(format!("{label}: {sentence}")));
    }
    let exit = changed(&document, |_, rows| {
        edited(rows, safety, "exit", |exit| {
            *exit = Value::Integer(1u64.into())
        });
    });
    assert_eq!(
        refusal(family, &exit),
        "episode-safety: the row records no passing start"
    );
    let verdict = changed(&document, |_, rows| {
        edited(rows, violated, "refusal", |refusal| {
            let Value::Array(pair) = refusal else {
                panic!("the refusal is a pair");
            };
            pair[1] = Value::String(format!("episode-safety: {OK} (exit 0)").as_str().into());
        });
    });
    assert_eq!(
        refusal(family, &verdict),
        format!(
            "{violated}: the row records another end than exit 1 with RuntimeError: episode-safety: {OK} (exit 1)"
        )
    );
    let unreached = "episode-reach-witnessSent/unreached";
    let at = place(&corpus, unreached);
    let next = corpus.rows[at + 1].label;
    let removed = changed(&document, |_, rows| drop(rows.remove(at)));
    assert_eq!(
        refusal(family, &removed),
        format!("episode: row {at} is {next}, where {unreached} stands")
    );
    one(&corpus, unreached).expect("the unchanged refusal row passes");
}

/// The control of each comparison of `compared`, on one unchanged row and what its start left:
/// each change of the run alone fails with the comparison's own sentence.
#[test]
fn each_changed_exit_stream_file_and_marked_value_of_a_run_fails_its_own_comparison() {
    let family = &FAMILIES[0];
    let document = parsed(family);
    let corpus = checked(family, &document).expect("the document is the family's corpus");
    let state = State::new(&corpus);
    let safety = "episode-safety";
    let row = &corpus.rows[place(&corpus, safety)];
    let run = state.start(row).expect("the row starts");
    assert_eq!(state.compared(row, &run), Ok(()));
    let altered = |change: &dyn Fn(&mut Run)| {
        let mut run = run.clone();
        change(&mut run);
        state
            .compared(row, &run)
            .expect_err("the changed run fails")
    };
    let file = |name: &'static str, from: &'static str, to: &'static str| {
        altered(&|run: &mut Run| {
            let bytes = run.files.get_mut(name).and_then(Option::as_mut);
            let bytes = bytes.expect("the run holds the file");
            let text = String::from_utf8(bytes.clone()).expect("the file is text");
            let changed = Regex::new(from).unwrap().replace(&text, to).into_owned();
            assert_ne!(changed, text, "{name} holds {from}");
            *bytes = changed.into_bytes();
        })
    };
    assert_eq!(
        altered(&|run| run.code = Some(3)),
        "the exit is Some(3), recorded 0"
    );
    assert!(altered(&|run| run.stdout.push_str("more\n")).starts_with("standard output differs: "));
    assert_eq!(
        altered(&|run| run.stderr.push_str("more\n")),
        "standard error differs: \"more\\n\""
    );
    assert_eq!(
        file("episode-safety/case.qnt", "module", "modules"),
        "the output episode-safety/case.qnt differs"
    );
    assert!(
        file("episode-safety/tlc.json", "2", "3")
            .starts_with("the output episode-safety/tlc.json differs: ")
    );
    let record = "results.json";
    let port = "results.json: the port of episode-safety is not the one endpoint its command and its log name";
    assert_eq!(
        file(record, r#""port": [0-9]+"#, r#""port": 0"#),
        "results.json: 0 is no port above zero"
    );
    assert_eq!(file(record, r#""port": [0-9]+"#, r#""port": 1"#), port);
    assert_eq!(
        file(
            "episode-safety/quint.log",
            "arg=127.0.0.1:[0-9]+",
            "arg=127.0.0.1:1"
        ),
        port
    );
    assert_eq!(
        file(
            "episode-safety/quint.log",
            "arg=127.0.0.1:[0-9]+",
            "arg=127.0.0.1:0"
        ),
        "episode-safety/quint.log: 0 is no port above zero"
    );
    for seconds in [r#""seconds": -1.0"#, r#""seconds": 1"#] {
        assert_eq!(
            file(record, r#""seconds": [0-9.e-]+"#, seconds),
            "results.json: the seconds of episode-safety are no finite number at or above zero"
        );
    }
    assert_eq!(
        file(record, r#""seconds": [0-9.e-]+"#, r#""seconds": 77.25"#),
        "standard output's PASS lines are not the results' cases and seconds"
    );
    for date in [
        r#""date": "{date}""#,
        r#""date": "2026-12-09T25:00:00+00:00""#,
        r#""date": "2026-13-09T05:00:00+00:00""#,
        r#""date": "2026-12-09T05:00:00""#,
    ] {
        assert_eq!(
            file(record, r#""date": "[^"]+""#, date),
            "results.json: the date is no UTC time"
        );
    }
    assert_eq!(
        altered(&|run| run.stdout = run.stdout.replace("PASS episode-safety", "PASS another")),
        "standard output's PASS lines are not the results' cases and seconds"
    );
}

#[test]
fn a_state_path_is_printable_ascii_without_a_quote_a_backslash_or_the_word_error() {
    for path in [
        "/scratch/quint-replay-a1",
        "/errors/terror/error_x",
        "/a b/~",
    ] {
        assert_eq!(plain(path), Ok(()), "{path}");
    }
    for path in ["/scratch/error/a", "/scratch/Error-1", "/a/error"] {
        let refused = plain(path).expect_err("the path holds the word");
        assert!(refused.ends_with("holds the word error, which fails a typecheck that logs it"));
    }
    for path in [
        "/scratch/\u{e9}",
        "/scratch/a\"b",
        "/scratch/a\\b",
        "/scratch/a\nb",
    ] {
        let refused = plain(path).expect_err("the path is written in another form");
        assert!(refused.ends_with("that results.json writes in another form"));
    }
}

#[test]
fn a_start_of_the_interpreter_leaves_the_marker_and_fails_the_comparison() {
    let family = &FAMILIES[0];
    let document = parsed(family);
    let corpus = checked(family, &document).expect("the document is the family's corpus");
    let state = State::new(&corpus);
    let marker = state.dir.join("python-started");
    let registered = &corpus.rows[0];
    let run = state.start(registered).expect("the registered case starts");
    assert!(!marker.exists());
    assert_eq!(state.compared(registered, &run), Ok(()));
    let place = state.dir.to_str().expect("the state's path is text");
    let status = Command::new("/bin/sh")
        .args(["-c", "python3"])
        .env_clear()
        .env("PATH", format!("{place}/bin:/usr/bin:/bin"))
        .env("HOME", &state.dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("sh runs");
    assert_eq!(status.code(), Some(97));
    assert!(marker.exists());
    assert_eq!(
        state.compared(registered, &run),
        Err("the run started python3".into())
    );
}
