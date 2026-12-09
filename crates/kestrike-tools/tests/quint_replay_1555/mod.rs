#![cfg(target_os = "linux")]
//! Each `<family>_run_recorded.json` holds starts of `quint/check.py` on the cases of episode,
//! identity or parked, recorded at the commit its head names: one start for each case, one that
//! names every case, one that names three cases of which the second fails, and one for each probe
//! of [`PROBES`] whose form the family declares, whose report or signal makes the case fail. A case
//! starts `bash scripts/tool.sh quint-check` on the same words in a Git tree of its own, whose
//! launcher execs the test binary, and compares the exit code, standard output, standard error and
//! every entry under the output directory with the row.
//!
//! The tree uses the model recorded in the head, so the rows remain valid when the checkout's model
//! changes. [`checked`] refuses a document whose head names other blobs than the family's declared
//! recording, whose model text is not the recorded blob, or whose rows are not the rows
//! [`expected`] gives, in that order.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::time::Duration;

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::python::hexdigest;
use kestrike_tools::red_green::tree::blob_id;
use regex::Regex;

use crate::pre_push_checks::push::{fresh, top};
use crate::restart::{bounded, executable};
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
        rows: 78,
    },
    Family {
        name: "identity",
        runs: include_str!("identity_run_recorded.json"),
        declared: include_str!("../../src/quint_check/identity_recorded.json"),
        rows: 63,
    },
    Family {
        name: "parked",
        runs: include_str!("parked_run_recorded.json"),
        declared: include_str!("../../src/quint_check/parked_recorded.json"),
        rows: 78,
    },
];

/// The case of a family that a probe runs on: the first declared case of each form.
#[derive(Clone, Copy)]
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
const LENGTH: &str = "the violation's trace holds {late} states, not states 1 to {last} in order";

/// Each refusing row a family can hold, in the document's order: the rule that refuses, the form of
/// its case, the label's suffix, and the refusal's sentence. In a sentence `{case}` is the case's
/// name, `{ok}` is [`OK`], `{violation}` is [`VIOLATION`], `{length}` is [`LENGTH`], `{last}` is
/// the count of states the case's violation must hold and `{late}` one more, and `{end}` is the
/// recipe's length plus one. A family holds the rows of the forms it declares.
#[rustfmt::skip]
const PROBES: [(&str, Kind, &str, &str); 31] = [
    ("failed run", Kind::Typecheck, "exit-1", "{case}: the model does not typecheck"),
    ("failed run", Kind::Safety, "exit-1", "{case}: {ok} (exit 1)"),
    ("failed run", Kind::Mutant, "exit-2", "{case}: {violation} (exit 2)"),
    ("mismatch", Kind::Typecheck, "error-word", "{case}: the model does not typecheck"),
    ("mismatch", Kind::Safety, "violated", "{case}: {ok} (exit 1)"),
    ("mismatch", Kind::Safety, "no-marker", "{case}: {ok} (exit 0)"),
    ("mismatch", Kind::Safety, "second-terminal", "{case}: {ok} (exit 0)"),
    ("mismatch", Kind::Run, "violated", "{case}: {ok} (exit 1)"),
    ("mismatch", Kind::Mutant, "survives", "{case}: {violation} (exit 0)"),
    ("mismatch", Kind::Mutant, "other-terminal", "{case}: {violation} (exit 1)"),
    ("mismatch", Kind::Mutant, "no-marker", "{case}: {violation} (exit 1)"),
    ("missing witness", Kind::Reach, "unreached", "{case}: {violation} (exit 0)"),
    ("missing witness", Kind::Reached, "unreached", "{case}: {violation} (exit 0)"),
    ("incomplete end", Kind::Typecheck, "exit-124", "{case}: incomplete command exit 124"),
    ("incomplete end", Kind::Safety, "exit-124", "{case}: incomplete command exit 124"),
    ("incomplete end", Kind::Safety, "exit-130", "{case}: incomplete command exit 130"),
    ("incomplete end", Kind::Safety, "exit-137", "{case}: incomplete command exit 137"),
    ("incomplete end", Kind::Safety, "exit-143", "{case}: incomplete command exit 143"),
    ("incomplete end", Kind::Safety, "killed", "{case}: incomplete command exit -9"),
    ("incomplete end", Kind::Safety, "terminated", "{case}: incomplete command exit -15"),
    ("incomplete end", Kind::Mutant, "exit-137", "{case}: incomplete command exit 137"),
    ("stopped runner", Kind::Safety, "runner-term", "{case}: the runner stopped on a signal (exit 143)"),
    ("no explored state", Kind::Safety, "unreported-states", "{case}: TLC reports no explored state"),
    ("no explored state", Kind::Safety, "zero-states", "{case}: TLC reports no explored state"),
    ("states left", Kind::Safety, "queue", "{case}: the search stopped with 3 states left on its queue"),
    ("recipe end", Kind::Run, "short", "{case}: recipe stopped before its final action"),
    ("initial state", Kind::Reach, "initial", "{case}: the violation holds in the initial state"),
    ("state order", Kind::Reach, "order",
     "{case}: the violation's trace holds 2 states labelled ['1', '3'], not states 1 to N in order"),
    ("trace length", Kind::Mutant, "late", "{case}: {length}, which end at its recipe's last action"),
    ("trace length", Kind::Killed, "late", "{case}: {length}"),
    ("trace length", Kind::Killed, "recipe-end", "{case}: the violation's trace holds {end} states, not states 1 to {last} in order"),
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

fn object_id(id: &str) -> bool {
    id.len() == 40 && id.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

/// What a row records of one entry under the output directory.
#[derive(Debug, PartialEq)]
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

    /// `recorded` refuses a row that holds no record, no log of a case whose command ran, or any
    /// entry of a case the start never reaches.
    fn recorded(&self, want: &Wanted) -> Result<(), String> {
        let logs = want.ran.iter().map(|case| format!("{case}/quint.log"));
        for file in std::iter::once("results.json".to_owned()).chain(logs) {
            if !self.files.contains_key(file.as_str()) {
                return Err(format!("{}: the row records no {file}", self.label));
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

/// The first declared case of one form: its name, the length of its recipe and the length it
/// declares for its violation's trace.
#[derive(Clone)]
struct Form {
    name: String,
    recipe: usize,
    trace: Option<usize>,
}

/// The declared cases of a family: each name, and the first case of each [`Kind`] the family
/// declares.
struct Declared {
    names: Vec<String>,
    kinds: [Option<Form>; KINDS],
}

fn declared(family: &Family) -> Result<(Value, Declared), String> {
    let document = json::parse_unique(family.declared).map_err(|error| error.to_string())?;
    let cases = array(object(&document)?, "cases")?;
    let mut names = Vec::new();
    let mut kinds: [Option<Form>; KINDS] = Default::default();
    for case in cases {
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
        let first = &mut kinds[kind as usize];
        if first.is_none() {
            *first = Some(Form {
                name: name.to_owned(),
                recipe,
                trace,
            });
        }
        names.push(name.to_owned());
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
    Ok((document, Declared { names, kinds }))
}

/// What one row of a family's document must record: its label, the cases its start names, the rule
/// and the sentence of its refusal, the cases whose command ran and the cases it never reached.
struct Wanted {
    label: String,
    cases: Vec<String>,
    refusing: Option<(&'static str, String)>,
    ran: Vec<String>,
    unreached: Vec<String>,
}

impl Wanted {
    fn passing(label: String, cases: Vec<String>) -> Self {
        Wanted {
            label,
            ran: cases.clone(),
            cases,
            refusing: None,
            unreached: Vec::new(),
        }
    }
}

/// `expected` gives the rows of a family's document in order: a passing start for each declared
/// case, the start of every case in reverse order, the start that stops at its second case, and
/// each probe of [`PROBES`] whose form the family declares.
fn expected(family: &str, declared: &Declared) -> Vec<Wanted> {
    let form = |kind: Kind| declared.kinds[kind as usize].as_ref();
    let name = |kind: Kind| form(kind).expect("checked by declared").name.clone();
    let mut rows: Vec<Wanted> = declared
        .names
        .iter()
        .map(|case| Wanted::passing(case.clone(), vec![case.clone()]))
        .collect();
    let reversed = declared.names.iter().rev().cloned().collect();
    rows.push(Wanted::passing(format!("{family}/every-case"), reversed));
    let (typecheck, safety, reach) = (name(Kind::Typecheck), name(Kind::Safety), name(Kind::Reach));
    rows.push(Wanted {
        label: format!("{family}/stops-at-failure"),
        cases: vec![reach.clone(), safety.clone(), typecheck.clone()],
        refusing: Some(("failed run", format!("{safety}: {OK} (exit 1)"))),
        ran: vec![typecheck, safety],
        unreached: vec![reach],
    });
    for (rule, kind, suffix, sentence) in PROBES {
        let Some(form) = form(kind) else { continue };
        let last = form.trace.unwrap_or(form.recipe + 1);
        let sentence = sentence
            .replace("{length}", LENGTH)
            .replace("{case}", &form.name)
            .replace("{ok}", OK)
            .replace("{violation}", VIOLATION)
            .replace("{last}", &last.to_string())
            .replace("{late}", &(last + 1).to_string())
            .replace("{end}", &(form.recipe + 1).to_string());
        let case = vec![form.name.clone()];
        rows.push(Wanted {
            label: format!("{}/{suffix}", form.name),
            cases: case.clone(),
            refusing: Some((rule, sentence)),
            ran: case,
            unreached: Vec::new(),
        });
    }
    rows
}

/// `provenance` holds the head to the script's blob, the interpreter, the two blobs the family's
/// declared recording names, and a model text of the recorded blob.
fn provenance(family: &Family, head: &Object, declared: &Value) -> Result<(), String> {
    if !object_id(text(head, "commit")?) {
        return Err("recorded.commit is no Git object id".into());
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
    for key in ["command", "recorder"] {
        if text(head, key)?.trim().is_empty() {
            return Err(format!("recorded.{key} is empty"));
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

/// `held` holds `row` to the cases, the end and the outputs `want` names.
fn held(row: &Row<'_>, want: &Wanted) -> Result<(), String> {
    let label = row.label;
    if !row.cases.iter().eq(want.cases.iter()) {
        return Err(format!(
            "{label}: the row starts other cases than {:?}",
            want.cases
        ));
    }
    match &want.refusing {
        None => {
            if !row.probe.is_empty() {
                return Err(format!("{label}: the row starts a probe"));
            }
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
            if if exit == 1 {
                !traced
            } else {
                !row.stderr.is_empty()
            } {
                return Err(format!(
                    "{label}: the row's standard error is not its refusal's"
                ));
            }
        }
    }
    row.recorded(want)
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
            Some(row) => held(row, want)?,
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
        let dir = fresh(&root, "quint-replay-");
        for sub in ["bin", "tmp", "tree/scripts", "tree/quint"] {
            fs::create_dir_all(dir.join(sub)).expect("the state's directories are made");
        }
        executable(&dir.join("quint"), corpus.quint);
        executable(&dir.join("bin/java"), corpus.java);
        executable(&dir.join("bin/python3"), PYTHON3);
        executable(&dir.join("tree/scripts/tool.sh"), corpus.launcher);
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
            let mut git = Command::new("git");
            git.args(["-c", "user.name=t", "-c", "user.email=t@t", "-C"])
                .arg(&tree)
                .args(words)
                .env_clear()
                .env("PATH", "/usr/bin:/bin")
                .envs(GIT_ENV)
                .stdin(Stdio::null());
            let done = bounded(git, LIMIT);
            let shown = String::from_utf8_lossy(&done.stderr);
            assert!(done.status.success(), "git {words:?}: {shown}");
            String::from_utf8(done.stdout).expect("git writes UTF-8")
        };
        git(&["-c", "init.defaultBranch=main", "init", "-q"]);
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "tree"]);
        let revision = git(&["rev-parse", "HEAD"]).trim().to_owned();
        State { dir, revision }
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
        let mut command = Command::new("bash");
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
            .env("HOME", &self.dir)
            .env("PROBE", row.probe)
            .env("REPORT", &reports)
            .env("GITHUB_RUN_ID", "7")
            .env("GITHUB_RUN_ATTEMPT", "2")
            .env("QUINT_HOST_RUN", "replay")
            .env("TOOL_UNDER_TEST", TOOL)
            .stdin(Stdio::null());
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
                } else if kind.is_file() {
                    let bytes = fs::read(&path).map_err(|error| format!("{name}: {error}"))?;
                    files.insert(name, Some(bytes));
                } else {
                    return Err(format!("the output {name} is no file and no directory"));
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

    /// `compared` holds `run` to `row`. Where the row's standard error is the interpreter's
    /// traceback, the tool's is the one line `quint-check: ` and the traceback's sentence.
    fn compared(&self, row: &Row<'_>, run: &Run) -> Result<(), String> {
        let marker = self.dir.join("python-started");
        match marker.try_exists() {
            Ok(false) => (),
            Ok(true) => return Err("the run started python3".into()),
            Err(error) => return Err(format!("{}: {error}", marker.display())),
        }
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
        for file in ["results.json".to_owned(), format!("{typecheck}/quint.log")] {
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
            head("commit", "f99a81520f4a"),
            "recorded.commit is no Git object id"
        );
        assert_eq!(
            head("python", "3.9.24"),
            format!("the rows were recorded under another Python than {PYTHON}")
        );
        assert_eq!(head("recorder", " "), "recorded.recorder is empty");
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
    let unrecorded = listed(&document, safety, "files", |files| {
        files.remove("episode-safety/tlc.json").unwrap();
    });
    for (altered, sentence) in [
        (absent, "the output episode-safety/absent.log is missing"),
        (
            unrecorded,
            "the output episode-safety/tlc.json is not recorded",
        ),
    ] {
        let corpus = checked(family, &altered).expect("the altered files pass the head's check");
        assert_eq!(one(&corpus, safety), Err(format!("{safety}: {sentence}")));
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

/// The control of the interpreter's marker: a start that names a case outside the run table
/// reaches the stand-in of `python3`, and the comparison refuses its run by the marker.
#[test]
fn a_start_that_reaches_the_interpreter_leaves_the_marker_and_fails_the_comparison() {
    let family = &FAMILIES[0];
    let document = parsed(family);
    let corpus = checked(family, &document).expect("the document is the family's corpus");
    let state = State::new(&corpus);
    let marker = state.dir.join("python-started");
    let registered = &corpus.rows[0];
    let run = state.start(registered).expect("the registered case starts");
    assert!(!marker.exists());
    assert_eq!(state.compared(registered, &run), Ok(()));
    let session = Row {
        label: "typecheck",
        rule: None,
        cases: vec!["typecheck"],
        probe: "",
        reports: Vec::new(),
        exit: 0,
        stdout: "",
        stderr: "",
        refusal: None,
        files: BTreeMap::new(),
    };
    let run = state.start(&session).expect("the session case starts");
    assert!(marker.exists());
    assert_eq!(
        state.compared(&session, &run),
        Err("the run started python3".into())
    );
}
