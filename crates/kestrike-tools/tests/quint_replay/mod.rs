#![cfg(target_os = "linux")]
//! Each `<family>_run_recorded.json` holds starts of `quint/check.py` on one family's cases, recorded
//! at the commit its head names: one start for each case, one that names every case, and one for each
//! probe of [`PROBES`], whose report or signal makes the case fail. A case starts
//! `bash scripts/tool.sh quint-check` on the same words in a Git tree of its own, whose launcher
//! execs the tools binary Cargo built for the test, and compares the exit code, standard output,
//! standard error and every entry under the output directory with the row.
//!
//! The tree uses the model recorded in the head, so the rows remain valid when the checkout's model
//! changes. [`checked`] refuses a document whose head names other blobs than the family's declared
//! recording, whose model text is not the recorded blob, or whose rows are not the family's cases,
//! the start of every case and the probes, in that order.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::time::Duration;

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::paths;
use kestrike_tools::python::hexdigest;
use kestrike_tools::quint_check::RUN_TABLE;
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
/// The commit of `main` the rows were recorded at.
const COMMIT: &str = "f48383063d62b5e18399bfdfe7aeea051acaaad4";
/// The members of a document's head.
const HEAD: [&str; 10] = [
    "commit", "blob", "python", "command", "blobs", "model", "quint", "java", "launcher",
    "recorder",
];
/// The SHA-256 of each program a head holds and the replay starts: the stand-ins of `quint` and
/// `java`, and the launcher.
const PROGRAMS: [(&str, &str); 3] = [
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
];

/// Each family pairs its recorded runs with the case declarations from `src/quint_check/` that
/// constrain their order.
struct Family {
    name: &'static str,
    runs: &'static str,
    declared: &'static str,
    rows: usize,
}

const FAMILIES: [Family; 4] = [
    Family {
        name: "burst",
        runs: include_str!("burst_run_recorded.json"),
        declared: include_str!("../../src/quint_check/burst_recorded.json"),
        rows: 63,
    },
    Family {
        name: "gate",
        runs: include_str!("gate_run_recorded.json"),
        declared: include_str!("../../src/quint_check/gate_recorded.json"),
        rows: 69,
    },
    Family {
        name: "grace",
        runs: include_str!("grace_run_recorded.json"),
        declared: include_str!("../../src/quint_check/grace_recorded.json"),
        rows: 66,
    },
    Family {
        name: "lookup",
        runs: include_str!("lookup_run_recorded.json"),
        declared: include_str!("../../src/quint_check/lookup_recorded.json"),
        rows: 65,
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
    Mutant,
}

const OK: &str = "expected a completed check without violation";
const VIOLATION: &str = "expected 'Error: Invariant q_inv is violated.'";

/// A refusing row of a family: the rule that refuses, the case, the label's suffix, the value of
/// `PROBE` that the stand-in of `quint` acts on, and the refusal's words behind `<case>: `, where
/// `{ok}` is [`OK`], `{violation}` is [`VIOLATION`], `{last}` is the mutant's recipe length plus
/// one and `{late}` one more.
type Probe = (&'static str, Kind, &'static str, &'static str, &'static str);

/// Each refusing row of a family, in the document's order.
#[rustfmt::skip]
const PROBES: [Probe; 29] = [
    ("failed run", Kind::Typecheck, "exit-1", "", "the model does not typecheck"),
    ("failed run", Kind::Safety, "exit-1", "", "{ok} (exit 1)"),
    ("failed run", Kind::Mutant, "exit-2", "", "{violation} (exit 2)"),
    ("mismatch", Kind::Typecheck, "error-word", "", "the model does not typecheck"),
    ("mismatch", Kind::Safety, "violated", "", "{ok} (exit 1)"),
    ("mismatch", Kind::Safety, "no-marker", "", "{ok} (exit 0)"),
    ("mismatch", Kind::Safety, "second-terminal", "", "{ok} (exit 0)"),
    ("mismatch", Kind::Run, "violated", "", "{ok} (exit 1)"),
    ("mismatch", Kind::Mutant, "survives", "", "{violation} (exit 0)"),
    ("mismatch", Kind::Mutant, "other-terminal", "", "{violation} (exit 1)"),
    ("mismatch", Kind::Mutant, "no-marker", "", "{violation} (exit 1)"),
    ("missing witness", Kind::Reach, "unreached", "", "{violation} (exit 0)"),
    ("missing witness", Kind::Reached, "unreached", "", "{violation} (exit 0)"),
    ("incomplete end", Kind::Typecheck, "exit-124", "", "incomplete command exit 124"),
    ("incomplete end", Kind::Safety, "exit-124", "", "incomplete command exit 124"),
    ("incomplete end", Kind::Safety, "exit-130", "", "incomplete command exit 130"),
    ("incomplete end", Kind::Safety, "exit-137", "", "incomplete command exit 137"),
    ("incomplete end", Kind::Safety, "exit-143", "", "incomplete command exit 143"),
    ("incomplete end", Kind::Safety, "killed", "kill", "incomplete command exit -9"),
    ("incomplete end", Kind::Safety, "terminated", "term", "incomplete command exit -15"),
    ("incomplete end", Kind::Mutant, "exit-137", "", "incomplete command exit 137"),
    ("stopped runner", Kind::Safety, "runner-term", "signal-TERM", "the runner stopped on a signal (exit 143)"),
    ("no explored state", Kind::Safety, "unreported-states", "", "TLC reports no explored state"),
    ("no explored state", Kind::Safety, "zero-states", "", "TLC reports no explored state"),
    ("states left", Kind::Safety, "queue", "", "the search stopped with 3 states left on its queue"),
    ("recipe end", Kind::Run, "short", "", "recipe stopped before its final action"),
    ("initial state", Kind::Reach, "initial", "", "the violation holds in the initial state"),
    ("state order", Kind::Reach, "order", "",
     "the violation's trace holds 2 states labelled ['1', '3'], not states 1 to N in order"),
    ("trace length", Kind::Mutant, "late", "",
     "the violation's trace holds {late} states, not states 1 to {last} in order, which end at its recipe's last action"),
];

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
    if paths::single(OsStr::new(name)) {
        Ok(name)
    } else {
        Err(format!("{name:?} is no file name"))
    }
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

    /// `recorded` refuses a row whose reports name other cases than the row starts, and a row that
    /// holds no record or no log of a case it names.
    fn recorded(&self) -> Result<(), String> {
        let mut reported: Vec<&str> = self.reports.iter().map(|(case, ..)| *case).collect();
        let mut started = self.cases.clone();
        reported.sort_unstable();
        started.sort_unstable();
        if reported != started {
            let label = self.label;
            return Err(format!(
                "{label}: the row's reports name other cases than it starts"
            ));
        }
        let logs = self.cases.iter().map(|case| format!("{case}/quint.log"));
        for file in std::iter::once("results.json".to_owned()).chain(logs) {
            if !self.files.contains_key(file.as_str()) {
                return Err(format!("{}: the row records no {file}", self.label));
            }
        }
        Ok(())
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

/// The declared cases of a family: each name, and the case of each [`Kind`] with the mutant's recipe
/// length.
struct Declared {
    names: Vec<String>,
    kinds: [String; 6],
    recipe: usize,
}

fn declared(family: &Family) -> Result<(Value, Declared), String> {
    let document = json::parse_unique(family.declared).map_err(|error| error.to_string())?;
    let cases = array(object(&document)?, "cases")?;
    let mut names = Vec::new();
    let mut kinds: [Option<String>; 6] = Default::default();
    let mut recipe = 0;
    for case in cases {
        let case = object(case)?;
        let name = text(case, "name")?;
        let steps = array(case, "recipe")?.len();
        let mutated = !array(case, "mutations")?.is_empty();
        let violation = match text(case, "expected")? {
            "ok" => false,
            "violation" => true,
            other => return Err(format!("{name}: {other} is no declared outcome")),
        };
        let kind = match (text(case, "command")?, violation, steps > 0, mutated) {
            ("typecheck", false, false, false) => Kind::Typecheck,
            ("tlc", false, false, false) => Kind::Safety,
            ("tlc", true, false, false) => Kind::Reach,
            ("tlc", false, true, false) => Kind::Run,
            ("tlc", true, true, false) => Kind::Reached,
            ("tlc", true, true, true) => Kind::Mutant,
            _ => return Err(format!("{name}: the case has a form no probe names")),
        };
        if kinds[kind as usize].is_none() {
            kinds[kind as usize] = Some(name.to_owned());
            if matches!(kind, Kind::Mutant) {
                recipe = steps;
            }
        }
        names.push(name.to_owned());
    }
    let mut first = Vec::new();
    for kind in kinds {
        first.push(kind.ok_or_else(|| format!("{}: a form declares no case", family.name))?);
    }
    let kinds = first.try_into().expect("six forms give six cases");
    Ok((
        document,
        Declared {
            names,
            kinds,
            recipe,
        },
    ))
}

/// `provenance` holds the head to its ten members, the commit and the script's blob the rows were
/// recorded at, the interpreter, the two blobs the family's declared recording names, a model
/// text of the recorded blob, and the three programs of [`PROGRAMS`], which the replay starts.
fn provenance(family: &Family, head: &Object, declared: &Value) -> Result<(), String> {
    if head.len() != HEAD.len() || HEAD.iter().any(|key| head.get(key).is_none()) {
        return Err("the head holds other members than its ten".into());
    }
    let commit = text(head, "commit")?;
    if commit != COMMIT {
        return Err(format!(
            "the head names the commit {commit}, where {COMMIT} stands"
        ));
    }
    for (program, digest) in PROGRAMS {
        let found = hexdigest(text(head, program)?.as_bytes());
        if found != digest {
            return Err(format!(
                "recorded.{program} has the digest {found}, where {digest} stands"
            ));
        }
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

/// The labels a family's document holds, in order: each declared case, the start of every case,
/// and each probe of [`PROBES`] on its case.
fn labels(family: &str, declared: &Declared) -> Vec<String> {
    let passing = declared.names.iter().cloned();
    let probes = PROBES.iter().map(|(_, kind, suffix, ..)| {
        let case = &declared.kinds[*kind as usize];
        format!("{case}/{suffix}")
    });
    passing
        .chain([format!("{family}/every-case")])
        .chain(probes)
        .collect()
}

/// `passing` holds a row to a start that ends 0 on `cases` with no probe and no refusal.
fn passing(row: &Row<'_>, cases: &[&str]) -> Result<(), String> {
    let label = row.label;
    if row.cases != cases || !row.probe.is_empty() {
        return Err(format!("{label}: the row starts other cases or a probe"));
    }
    if row.rule.is_some() || row.refusal.is_some() || row.exit != 0 || !row.stderr.is_empty() {
        return Err(format!("{label}: the row records no passing start"));
    }
    Ok(())
}

/// The class of the script's refusal and the exit of a start that a probe of `rule` makes fail.
fn end_of(rule: &str) -> Result<(&'static str, i32), String> {
    match rule {
        "incomplete end" => Ok(("Incomplete", 124)),
        "stopped runner" => Ok(("SystemExit", 143)),
        "failed run" | "mismatch" | "missing witness" | "no explored state" | "states left"
        | "recipe end" | "initial state" | "state order" | "trace length" => {
            Ok(("RuntimeError", 1))
        }
        other => Err(format!("the rule {other} names no end")),
    }
}

/// `refusing` holds a row to its probe: the case, the rule, the probe's word, and the refusal with
/// the probe's words. A refusal that the interpreter raised stands in a traceback on standard
/// error; an incomplete end and a stopped runner write nothing there.
fn refusing(row: &Row<'_>, probe: &Probe, declared: &Declared) -> Result<(), String> {
    let (rule, kind, _, word, words) = *probe;
    let label = row.label;
    let case = declared.kinds[kind as usize].as_str();
    if row.cases != [case] {
        return Err(format!("{label}: the row starts other cases than {case}"));
    }
    if row.rule != Some(rule) {
        return Err(format!("{label}: the row names another rule than {rule}"));
    }
    if row.probe != word {
        return Err(format!("{label}: the row runs another probe than {word:?}"));
    }
    let last = declared.recipe + 1;
    let words = words
        .replace("{ok}", OK)
        .replace("{violation}", VIOLATION)
        .replace("{last}", &last.to_string())
        .replace("{late}", &(last + 1).to_string());
    let sentence = format!("{case}: {words}");
    let (class, exit) = end_of(rule)?;
    if row.refusal != Some((class, sentence.as_str())) || row.exit != exit {
        return Err(format!(
            "{label}: the row records another end than exit {exit} with {class}: {sentence}"
        ));
    }
    let raised = class == "RuntimeError";
    let traced = row
        .stderr
        .starts_with("Traceback (most recent call last):\n")
        && row.stderr.ends_with(&format!("\n{class}: {sentence}\n"));
    if raised != traced || (!raised && !row.stderr.is_empty()) {
        return Err(format!(
            "{label}: the row's standard error is not its refusal's"
        ));
    }
    Ok(())
}

/// `checked` reads `document` as the family's corpus.
///
/// # Errors
///
/// `checked` returns a sentence for a document or a head with other members than its own, for a
/// head [`provenance`] refuses, for a document with no row, and for the first row that is missing,
/// stands out of place, holds other members than its ten, names a case that is no file name,
/// holds reports of other cases than its own, lacks its record or a log, or records another end
/// than its place gives: [`passing`] for each declared case and for the start of every case, and
/// [`refusing`] for each probe. Two refusing rows with one case, probe and report are refused,
/// since the second would run the first's start under another label.
fn checked<'a>(family: &Family, document: &'a Value) -> Result<Corpus<'a>, String> {
    let name = family.name;
    let document = object(document)?;
    if document.len() != 2 {
        return Err("the document holds other members than recorded and rows".into());
    }
    let head = object(member(document, "recorded")?)?;
    let (recording, declared) = declared(family)?;
    provenance(family, head, &recording)?;
    let entries = array(document, "rows")?;
    if entries.is_empty() {
        return Err(format!("{name}: the document holds no row"));
    }
    let rows = entries
        .iter()
        .map(Row::read)
        .collect::<Result<Vec<_>, _>>()?;
    let labels = labels(name, &declared);
    for (at, label) in labels.iter().enumerate() {
        match rows.get(at) {
            None => return Err(format!("{name}: the row {label} is missing")),
            Some(row) if row.label != label => {
                let found = row.label;
                return Err(format!("{name}: row {at} is {found}, where {label} stands"));
            }
            Some(_) => (),
        }
    }
    if let Some(row) = rows.get(labels.len()) {
        let label = row.label;
        return Err(format!("{name}: the row {label} stands behind the last"));
    }
    let (starts, probed) = rows.split_at(declared.names.len() + 1);
    let (every, alone) = starts
        .split_last()
        .expect("the starts hold the start of every case");
    for row in alone {
        passing(row, &[row.label])?;
    }
    // The start of every case names the cases in reverse, so its record shows that the tool orders
    // the results by the roster and not by the request.
    let reversed: Vec<&str> = declared.names.iter().rev().map(String::as_str).collect();
    passing(every, &reversed)?;
    let mut stimuli = Vec::new();
    for (row, probe) in probed.iter().zip(&PROBES) {
        refusing(row, probe, &declared)?;
        let stimulus = (&row.cases, row.probe, &row.reports);
        if stimuli.contains(&stimulus) {
            let label = row.label;
            return Err(format!(
                "{label}: the row repeats another row's case, probe and report"
            ));
        }
        stimuli.push(stimulus);
    }
    for row in &rows {
        row.recorded()?;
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
static DATE: LazyLock<Regex> = LazyLock::new(|| {
    let date = r"^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\.[0-9]{6})?\+00:00$";
    Regex::new(date).unwrap()
});
static ERROR_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\berror\b").unwrap());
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
        let mut state = State {
            dir: fresh(&root, "quint-replay-"),
            revision: String::new(),
        };
        usable(state.path()).expect("the rows run under the scratch path");
        let dir = state.dir.clone();
        for sub in ["bin", "tmp", "tree/scripts", "tree/quint"] {
            fs::create_dir_all(dir.join(sub)).expect("the state's directories are made");
        }
        executable(&dir.join("quint"), corpus.quint);
        executable(&dir.join("bin/java"), corpus.java);
        executable(&dir.join("bin/python3"), PYTHON3);
        executable(&dir.join("tree/scripts/tool.sh"), corpus.launcher);
        let models = dir.join("tree/quint");
        let own = format!("{}.qnt", corpus.family);
        for entry in fs::read_dir(top().join("quint")).expect("the models list") {
            let entry = entry.expect("the models list");
            let path = entry.path();
            let name = entry.file_name();
            if path.extension().is_none_or(|extension| extension != "qnt") || name == own.as_str() {
                continue;
            }
            let kind = entry.file_type().expect("a model's type reads");
            assert!(kind.is_file(), "{} is no regular file", path.display());
            fs::copy(&path, models.join(name)).expect("a model is copied");
        }
        let mut model = File::create_new(models.join(&own)).expect("the recorded model is made");
        model
            .write_all(corpus.model.as_bytes())
            .expect("the recorded model is written");
        drop(model);
        let tree = dir.join("tree");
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
        state.revision = git(&["rev-parse", "HEAD"]).trim().to_owned();
        state
    }

    /// `start` runs `bash scripts/tool.sh quint-check` on the row's cases in the tree, under the
    /// recorder's environment with `TOOL_UNDER_TEST` set to the tools binary, over the row's
    /// reports and a new output directory.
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
        let created = |name: String, text: &str| {
            let made = File::create_new(reports.join(&name));
            let written = made.and_then(|mut file| file.write_all(text.as_bytes()));
            written.map_err(|error| format!("the report {name}: {error}"))
        };
        for (case, report, exit) in &row.reports {
            created((*case).to_owned(), report)?;
            if let Some(exit) = exit {
                created(format!("{case}.exit"), &format!("{exit}\n"))?;
            }
        }
        let state = self.path();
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
}

/// `marked` writes `state` as `{state}` and a port behind `127.0.0.1:` as `{port}`, the recorder's
/// markers.
fn marked(state: &str, text: &str) -> String {
    PORT.replace_all(&text.replace(state, "{state}"), "127.0.0.1:{port}")
        .into_owned()
}

/// `sound` reads a record as the tool wrote it, ahead of every marker, and refuses a date that is
/// no UTC reading, seconds that are no finite duration, and a port that is outside 1 to 65535 or
/// is not the port of the result's `127.0.0.1:<port>` command word. A typecheck's port is null.
fn sound(record: &str) -> Result<(), String> {
    let record = json::parse_unique(record).map_err(|error| error.to_string())?;
    let record = object(&record)?;
    let date = text(record, "date")?;
    if !DATE.is_match(date) {
        return Err(format!("the date {date:?} is no UTC reading"));
    }
    for result in array(record, "results")? {
        let result = object(result)?;
        let case = text(result, "case")?;
        match member(result, "seconds")? {
            Value::Float(seconds) if seconds.is_finite() && *seconds >= 0.0 => (),
            other => return Err(format!("{case}: the seconds {other:?} are no duration")),
        }
        let port = match member(result, "port")? {
            Value::Null => continue,
            Value::Integer(port) => port.to_string(),
            other => return Err(format!("{case}: {other:?} is no port")),
        };
        let endpoint = format!("127.0.0.1:{port}");
        let words = array(result, "command")?;
        let named = words
            .iter()
            .any(|word| string(word) == Ok(endpoint.as_str()));
        if !port.parse::<u16>().is_ok_and(|port| port != 0) || !named {
            return Err(format!(
                "{case}: the port {port} is no port of the command's endpoint"
            ));
        }
    }
    Ok(())
}

/// `record_marked` is `record`, the bytes of a `results.json`, with the recorder's markers in place
/// of the state's path, each port, the date, each result's seconds and the revision. The state's
/// path is marked in the spelling of a JSON string too, which differs from the path where the path
/// holds a quote, a backslash or a character outside ASCII.
///
/// # Errors
///
/// `record_marked` returns the refusal of [`sound`], and refuses a record whose revision is not
/// `revision`.
fn record_marked(state: &str, revision: &str, record: &str) -> Result<String, String> {
    sound(record)?;
    let quoted = json::text(&Value::String(state.into()));
    let escaped = quoted
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .ok_or("the state's path writes as no JSON string")?;
    let mut text = marked(state, &record.replace(escaped, "{state}"));
    let found = REVISION.captures(&text).map(|found| found[1].to_owned());
    if found.as_deref() != Some(revision) {
        return Err(format!(
            "the record names the revision {found:?}, where the tree stands at {revision}"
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

/// `usable` refuses a state path that the rows cannot run under. The stand-in of `quint` writes the
/// path into each log, where the judge reads the word `error` as a failed typecheck, and the path
/// stands in `PATH`, which a colon splits.
fn usable(state: &str) -> Result<(), String> {
    if ERROR_WORD.is_match(state) || state.contains(':') {
        return Err(format!(
            "the scratch path {state} holds the word error or a colon, which the rows' logs and PATH cannot hold"
        ));
    }
    Ok(())
}

impl State {
    fn path(&self) -> &str {
        self.dir.to_str().expect("the state's path is text")
    }

    /// `shown` is the marked text of the output `name`: [`record_marked`] for `results.json` and
    /// [`marked`] for every other file.
    fn shown(&self, name: &str, bytes: &[u8]) -> Result<String, String> {
        let text = std::str::from_utf8(bytes).map_err(|error| format!("{name}: {error}"))?;
        if name == "results.json" {
            return record_marked(self.path(), &self.revision, text)
                .map_err(|error| format!("{name}: {error}"));
        }
        Ok(marked(self.path(), text))
    }

    /// `compared` holds `run` to `row`. Where the row's standard error is the interpreter's
    /// traceback, the tool's is the one line `quint-check: ` and the traceback's sentence. An entry
    /// of any kind at the marker's name refuses the row, since a start of `python3` leaves one.
    fn compared(&self, row: &Row<'_>, run: &Run) -> Result<(), String> {
        if run.code != Some(row.exit) {
            let (code, exit) = (run.code, row.exit);
            return Err(format!("the exit is {code:?}, recorded {exit}"));
        }
        let stdout = marked(self.path(), &run.stdout);
        let stdout = PASS_SECONDS.replace_all(&stdout, "${1}{seconds}${2}");
        if stdout != row.stdout {
            return Err(format!("standard output differs: {stdout:?}"));
        }
        let wanted = match row.refusal {
            Some((_, sentence)) if !row.stderr.is_empty() => format!("quint-check: {sentence}\n"),
            _ => row.stderr.to_owned(),
        };
        let stderr = marked(self.path(), &run.stderr);
        if stderr != wanted {
            return Err(format!("standard error differs: {stderr:?}"));
        }
        let marker = self.dir.join("python-started");
        match fs::symlink_metadata(&marker) {
            Err(error) if error.kind() == ErrorKind::NotFound => (),
            Ok(_) => return Err("an entry stands at the marker of a python3 start".into()),
            Err(error) => return Err(format!("{}: {error}", marker.display())),
        }
        for (name, entry) in &row.files {
            let Some(found) = run.files.get(*name) else {
                return Err(format!("the output {name} is missing"));
            };
            match (entry, found) {
                (Entry::Directory, None) => (),
                (Entry::Digest(digest), Some(bytes)) => {
                    let found = if name.ends_with(".qnt") {
                        hexdigest(bytes)
                    } else {
                        hexdigest(self.shown(name, bytes)?.as_bytes())
                    };
                    if found != *digest {
                        return Err(format!("the output {name} differs: its digest is {found}"));
                    }
                }
                (Entry::Text(text), Some(bytes)) => {
                    let found = self.shown(name, bytes)?;
                    if found != *text {
                        return Err(format!("the output {name} differs: {found:?}"));
                    }
                }
                (Entry::Directory, Some(_)) | (_, None) => {
                    return Err(format!("the output {name} differs: it is of another kind"));
                }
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
    assert!(RUN_TABLE.contains(&family.name), "{}", family.name);
    let state = State::new(&corpus);
    assert_eq!(
        replay(&corpus, &state, None),
        Ok(family.rows),
        "{}",
        family.name
    );
}

#[test]
fn the_tool_gives_the_script_s_exit_streams_and_files_on_every_burst_row() {
    whole(&FAMILIES[0]);
}

#[test]
fn the_tool_gives_the_script_s_exit_streams_and_files_on_every_gate_row() {
    whole(&FAMILIES[1]);
}

#[test]
fn the_tool_gives_the_script_s_exit_streams_and_files_on_every_grace_row() {
    whole(&FAMILIES[2]);
}

#[test]
fn the_tool_gives_the_script_s_exit_streams_and_files_on_every_lookup_row() {
    whole(&FAMILIES[3]);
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

/// `files_edited` is `document` with `edit` applied to the files of the row labelled `label`.
fn files_edited(document: &Value, label: &str, edit: impl FnOnce(&mut Object)) -> Value {
    changed(document, |_, rows| {
        edited(rows, label, "files", |files| {
            let Value::Object(files) = files else {
                panic!("files is an object");
            };
            edit(files);
        });
    })
}

/// `reports_edited` is `document` with `edit` applied to the reports of the row labelled `label`.
fn reports_edited(document: &Value, label: &str, edit: impl FnOnce(&mut Object)) -> Value {
    changed(document, |_, rows| {
        edited(rows, label, "reports", |reports| {
            let Value::Object(reports) = reports else {
                panic!("reports is an object");
            };
            edit(reports);
        });
    })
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
            let unrecorded = files_edited(&document, &typecheck, |files| {
                files.remove(&file).expect("the row records the file");
            });
            assert_eq!(
                refusal(family, &unrecorded),
                format!("{typecheck}: the row records no {file}")
            );
        }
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
        let nul = format!("{typecheck}\0x");
        let keyed = reports_edited(&document, &typecheck, |reports| {
            let report = reports
                .remove(&typecheck)
                .expect("the row holds its report");
            reports.insert(nul.as_str(), report);
        });
        assert_eq!(
            refusal(family, &keyed),
            format!("{typecheck}: {nul:?} is no file name")
        );
    }
}

#[test]
fn the_runner_refuses_a_row_whose_reports_or_probe_are_not_its_own() {
    for family in &FAMILIES {
        let name = family.name;
        let document = parsed(family);
        let safety = format!("{name}-safety");
        let other = reports_edited(&document, &safety, |reports| {
            reports.insert("unused", reports.get(&safety).unwrap().clone());
        });
        assert_eq!(
            refusal(family, &other),
            format!("{safety}: the row's reports name other cases than it starts")
        );
        let stopped = format!("{safety}/runner-term");
        let unreported = reports_edited(&document, &stopped, |reports| {
            reports.remove(&safety).expect("the row holds its report");
        });
        assert_eq!(
            refusal(family, &unreported),
            format!("{stopped}: the row's reports name other cases than it starts")
        );
        let probed = changed(&document, |_, rows| {
            edited(rows, &stopped, "probe", |probe| {
                *probe = Value::String("signal-HUP".into());
            });
        });
        assert_eq!(
            refusal(family, &probed),
            format!("{stopped}: the row runs another probe than \"signal-TERM\"")
        );
        let (first, twin) = (
            format!("{safety}/unreported-states"),
            format!("{safety}/zero-states"),
        );
        let copied = changed(&document, |_, rows| {
            let Value::Object(source) = rows[labelled(rows, &first)].clone() else {
                panic!("a row is an object");
            };
            let at = labelled(rows, &twin);
            let Value::Object(row) = &mut rows[at] else {
                panic!("a row is an object");
            };
            for key in ["reports", "files", "stdout", "stderr"] {
                row.insert(key, source.get(key).unwrap().clone());
            }
        });
        assert_eq!(
            refusal(family, &copied),
            format!("{twin}: the row repeats another row's case, probe and report")
        );
    }
}

#[test]
fn the_runner_refuses_a_head_of_another_provenance_or_another_program() {
    for family in &FAMILIES {
        let name = family.name;
        let document = parsed(family);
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
                "the head names the commit {}, where {COMMIT} stands",
                flipped(COMMIT)
            )
        );
        assert_eq!(
            head("python", "3.9.24"),
            format!("the rows were recorded under another Python than {PYTHON}")
        );
        assert_eq!(head("recorder", " "), "recorded.recorder is empty");
        assert_eq!(
            head("note", ""),
            "the head holds other members than its ten"
        );
        let model = format!("{} ", text(recorded, "model").unwrap());
        assert!(head("model", &model).starts_with("recorded.model is blob "));
        for (program, digest) in PROGRAMS {
            let other = format!("{}true\n", text(recorded, program).unwrap());
            let sentence = head(program, &other);
            let wanted = format!("recorded.{program} has the digest ");
            assert!(sentence.starts_with(&wanted), "{sentence}");
            assert!(
                sentence.ends_with(&format!(", where {digest} stands")),
                "{sentence}"
            );
        }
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
        let Value::Object(mut noted) = document.clone() else {
            panic!("the document is an object");
        };
        noted.insert("note", Value::Null);
        assert_eq!(
            refusal(family, &Value::Object(noted)),
            "the document holds other members than recorded and rows"
        );
    }
}

/// The control of the replay itself, on the burst rows: each changed document fails where its
/// unchanged row passes on the same state.
#[test]
fn an_altered_verdict_a_removed_refusal_row_and_an_unwritten_output_each_fail_the_replay() {
    let family = &FAMILIES[0];
    let document = parsed(family);
    let corpus = checked(family, &document).expect("the document is the family's corpus");
    let state = State::new(&corpus);
    let (safety, violated) = ("burst-safety", "burst-safety/violated");
    for label in [safety, violated] {
        assert_eq!(replay(&corpus, &state, Some(label)), Ok(1), "{label}");
    }
    assert_eq!(
        replay(&corpus, &state, Some("burst-absent")),
        Err("the replay executed no row".into())
    );
    let record = |label: &'static str, from: &'static str, to: &'static str| {
        files_edited(&document, label, |files| {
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
        let refused = replay(&corpus, &state, Some(label)).unwrap_err();
        let wanted = format!("{label}: the output results.json differs: ");
        assert!(refused.starts_with(&wanted), "{refused}");
    }
    let absent = files_edited(&document, safety, |files| {
        files.insert("burst-safety/absent.log", Value::String("".into()));
    });
    let unrecorded = files_edited(&document, safety, |files| {
        files.remove("burst-safety/tlc.json").unwrap();
    });
    for (altered, sentence) in [
        (absent, "the output burst-safety/absent.log is missing"),
        (
            unrecorded,
            "the output burst-safety/tlc.json is not recorded",
        ),
    ] {
        let corpus = checked(family, &altered).expect("the altered files pass the head's check");
        assert_eq!(
            replay(&corpus, &state, Some(safety)),
            Err(format!("{safety}: {sentence}"))
        );
    }
    let exit = changed(&document, |_, rows| {
        edited(rows, safety, "exit", |exit| {
            *exit = Value::Integer(1u64.into())
        });
    });
    assert_eq!(
        refusal(family, &exit),
        "burst-safety: the row records no passing start"
    );
    let verdict = changed(&document, |_, rows| {
        edited(rows, violated, "refusal", |refusal| {
            let Value::Array(pair) = refusal else {
                panic!("the refusal is a pair");
            };
            pair[1] = Value::String(format!("burst-safety: {OK} (exit 0)").as_str().into());
        });
    });
    assert_eq!(
        refusal(family, &verdict),
        format!(
            "{violated}: the row records another end than exit 1 with RuntimeError: burst-safety: {OK} (exit 1)"
        )
    );
    let unreached = "burst-reach-witnessSent/unreached";
    let at = labelled(
        array(object(&document).unwrap(), "rows").unwrap(),
        unreached,
    );
    let next = corpus.rows[at + 1].label;
    let removed = changed(&document, |_, rows| drop(rows.remove(at)));
    assert_eq!(
        refusal(family, &removed),
        format!("burst: row {at} is {next}, where {unreached} stands")
    );
    replay(&corpus, &state, Some(unreached)).expect("the unchanged refusal row passes");
}

/// One run of the burst safety row, compared as it stands and with one part changed: the exit
/// code, each stream, the record's unmarked values, and an entry at the interpreter's marker.
#[test]
fn a_run_with_another_exit_stream_record_value_or_a_marker_entry_fails_its_row() {
    let family = &FAMILIES[0];
    let document = parsed(family);
    let corpus = checked(family, &document).expect("the document is the family's corpus");
    let state = State::new(&corpus);
    let row = &corpus.rows[1];
    assert_eq!(row.label, "burst-safety");
    let run = state.start(row).expect("the row starts");
    assert_eq!(state.compared(row, &run), Ok(()));
    let with = |change: fn(&mut Run)| {
        let mut other = Run {
            code: run.code,
            stdout: run.stdout.clone(),
            stderr: run.stderr.clone(),
            files: run.files.clone(),
        };
        change(&mut other);
        state.compared(row, &other).unwrap_err()
    };
    assert_eq!(
        with(|run| run.code = Some(1)),
        "the exit is Some(1), recorded 0"
    );
    assert!(with(|run| run.stdout.push_str("PASS\n")).starts_with("standard output differs: "));
    assert_eq!(
        with(|run| run.stderr.push_str("quint-check: a line\n")),
        "standard error differs: \"quint-check: a line\\n\""
    );
    let record = |from: &str, to: &str| {
        let bytes = run.files["results.json"]
            .as_ref()
            .expect("the record is a file");
        let text = std::str::from_utf8(bytes).unwrap();
        let found = Regex::new(from).unwrap();
        assert!(found.is_match(text), "{from}");
        let altered = found.replace(text, regex::NoExpand(to)).into_owned();
        state.shown("results.json", altered.as_bytes()).unwrap_err()
    };
    assert_eq!(
        record(r#""port": [0-9]+"#, r#""port": 0"#),
        "results.json: burst-safety: the port 0 is no port of the command's endpoint"
    );
    assert_eq!(
        record(r#""port": [0-9]+"#, r#""port": 70000"#),
        "results.json: burst-safety: the port 70000 is no port of the command's endpoint"
    );
    assert_eq!(
        record(r#""127\.0\.0\.1:[0-9]+""#, r#""127.0.0.1:1""#),
        format!(
            "results.json: burst-safety: the port {} is no port of the command's endpoint",
            port_of(&run)
        )
    );
    assert_eq!(
        record(r#""seconds": [0-9.e-]+"#, r#""seconds": -1.0"#),
        "results.json: burst-safety: the seconds Float(-1.0) are no duration"
    );
    assert_eq!(
        record(r#""date": "[^"]+""#, r#""date": "2026-12-08 21:46:40""#),
        "results.json: the date \"2026-12-08 21:46:40\" is no UTC reading"
    );
    assert!(
        record(
            r#""revision": "[0-9a-f]{40}""#,
            &format!(r#""revision": "{COMMIT}""#)
        )
        .starts_with("results.json: the record names the revision ")
    );
    std::os::unix::fs::symlink("absent", state.dir.join("python-started")).unwrap();
    assert_eq!(
        state.compared(row, &run),
        Err("an entry stands at the marker of a python3 start".into())
    );
}

/// The port a run's record names for its one result.
fn port_of(run: &Run) -> String {
    let bytes = run.files["results.json"]
        .as_ref()
        .expect("the record is a file");
    let text = std::str::from_utf8(bytes).unwrap();
    let found = Regex::new(r#""port": ([0-9]+)"#).unwrap();
    found.captures(text).expect("the record names a port")[1].to_owned()
}

#[test]
fn a_record_s_state_path_is_marked_in_its_json_spelling_and_an_unusable_path_is_refused() {
    let state = "/scratch/caf\u{e9} \"q\"\\x";
    let revision = COMMIT;
    let spelled = json::text(&Value::String(state.into()));
    let spelled = &spelled[1..spelled.len() - 1];
    assert_ne!(spelled, state);
    let record = format!(
        "{{\n  \"date\": \"2026-12-08T21:46:40.045270+00:00\",\n  \"revision\": \"{revision}\",\n  \
         \"results\": [\n    {{\n      \"case\": \"c\",\n      \"command\": [\n        \
         \"{spelled}/out/c/tlc.json\",\n        \"127.0.0.1:4242\"\n      ],\n      \
         \"seconds\": 0.25,\n      \"port\": 4242\n    }}\n  ]\n}}\n"
    );
    let marked = record_marked(state, revision, &record).unwrap();
    assert!(marked.contains("\"{state}/out/c/tlc.json\""), "{marked}");
    assert!(marked.contains("\"127.0.0.1:{port}\""), "{marked}");
    assert!(marked.contains("\"seconds\": \"{seconds}\""), "{marked}");
    assert!(marked.contains("\"port\": \"{port}\""), "{marked}");
    assert!(marked.contains("\"date\": \"{date}\""), "{marked}");
    assert!(marked.contains("\"revision\": \"{revision}\""), "{marked}");
    assert!(!marked.contains("caf"), "{marked}");
    for path in [
        "/scratch/fix-error-x/s",
        "/scratch/Error/s",
        "/scratch/a:b/s",
    ] {
        assert!(usable(path).is_err(), "{path}");
    }
    for path in ["/scratch/errors/s", "/scratch/terror/quint-replay-abcdefgh"] {
        assert_eq!(usable(path), Ok(()), "{path}");
    }
}

/// The stand-in of `quint` of the mixed selections: it answers `--version`, and a case's command
/// ends 1 in the case directory `FAILING` names and 0 in every other.
const SELECTED: &str = "#!/bin/sh\n[ \"$1\" != --version ] || exec echo 0.33.0\n[ \"${PWD##*/}\" != \"$FAILING\" ] || exit 1\n";
/// The `python3` of the mixed selections: it appends `roster` to `starts` for a start of five
/// words, which lists the script's cases, and the case's name for a longer start, which runs one
/// case, then runs the host's interpreter on the same words.
const LOGGED: &str = "#!/bin/sh\nif [ \"$#\" -gt 5 ]; then echo \"$9\" >> \"$HOME/starts\"; else echo roster >> \"$HOME/starts\"; fi\nPATH=/usr/bin:/bin exec python3 \"$@\"\n";

/// A scratch directory that its drop removes.
struct Removed(PathBuf);

impl Drop for Removed {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// What a mixed selection left: the exit code, both streams with the scratch path marked and each
/// `PASS` line's seconds dropped, the interpreter starts, and the record.
struct Mixed {
    code: Option<i32>,
    stdout: String,
    stderr: String,
    starts: String,
    record: Value,
}

/// `mixed` starts the tool on the checkout with `cases` over [`SELECTED`] and [`LOGGED`], so a case
/// outside the run table runs through `quint/check.py`.
fn mixed(cases: &[&str], failing: &str) -> Mixed {
    let root = scratch_root()
        .canonicalize()
        .expect("the scratch root resolves");
    let scratch = Removed(fresh(&root, "quint-mixed-"));
    let dir = &scratch.0;
    for sub in ["bin", "tmp"] {
        fs::create_dir(dir.join(sub)).expect("the scratch directories are made");
    }
    executable(&dir.join("quint"), SELECTED);
    executable(&dir.join("bin/java"), "#!/bin/sh\necho stub\n");
    executable(&dir.join("bin/python3"), LOGGED);
    let place = dir.to_str().expect("the scratch path is text");
    let mut command = Command::new(TOOL);
    command
        .arg(top())
        .args(["quint-check", "--quint"])
        .arg(dir.join("quint"))
        .args(["--workers", "1", "--output"])
        .arg(dir.join("out"))
        .args(cases.iter().flat_map(|case| ["--case", *case]))
        .current_dir(dir)
        .env_clear()
        .envs(GIT_ENV)
        .env("LC_ALL", "C.UTF-8")
        .env("PATH", format!("{place}/bin:/usr/bin:/bin"))
        .env("TMPDIR", dir.join("tmp"))
        .env("HOME", dir)
        .env("FAILING", failing)
        .stdin(Stdio::null());
    let done = bounded(command, LIMIT);
    let stream = |bytes: &[u8]| String::from_utf8_lossy(bytes).replace(place, "{dir}");
    let stdout = stream(&done.stdout);
    let record = fs::read_to_string(dir.join("out/results.json")).expect("the record reads");
    Mixed {
        code: done.status.code(),
        stdout: PASS_SECONDS
            .replace_all(&stdout, "${1}{seconds}${2}")
            .into_owned(),
        stderr: stream(&done.stderr),
        starts: fs::read_to_string(dir.join("starts")).expect("the interpreter starts read"),
        record: json::parse_unique(&record).expect("the record is JSON"),
    }
}

fn results(record: &Value) -> Vec<&str> {
    let results = array(object(record).unwrap(), "results").unwrap();
    let case = |result| text(object(result).unwrap(), "case").unwrap();
    results.iter().map(case).collect()
}

/// The run table's own selection through the tool: `burst-typecheck` stands in the table and
/// `typecheck` and `escrow-typecheck` outside it. These cases start the host's `python3` on the
/// checkout's `quint/check.py` and leave with the script.
#[test]
fn a_mixed_selection_runs_the_table_s_case_in_the_tool_and_the_other_in_an_interpreter_child() {
    assert!(RUN_TABLE.contains(&"burst"));
    assert!(!RUN_TABLE.contains(&"session") && !RUN_TABLE.contains(&"escrow"));
    let passed = mixed(&["burst-typecheck", "typecheck"], "");
    assert_eq!(passed.code, Some(0), "{}{}", passed.stdout, passed.stderr);
    assert_eq!(passed.stderr, "");
    assert_eq!(
        passed.stdout,
        "Evidence: {dir}/out\nRUN  typecheck\nPASS typecheck ({seconds}s)\nRUN  burst-typecheck\n\
         PASS burst-typecheck ({seconds}s)\nAll 2 expected outcomes verified.\n"
    );
    assert_eq!(passed.starts, "roster\ntypecheck\n");
    assert_eq!(results(&passed.record), ["typecheck", "burst-typecheck"]);
    assert_eq!(
        object(&passed.record).unwrap().get("complete"),
        Some(&Value::Bool(true))
    );

    let refused = mixed(&["escrow-typecheck", "burst-typecheck"], "escrow-typecheck");
    assert_eq!(
        refused.code,
        Some(1),
        "{}{}",
        refused.stdout,
        refused.stderr
    );
    assert_eq!(
        refused.stderr,
        "quint-check: escrow-typecheck: the model does not typecheck\n"
    );
    assert_eq!(
        refused.stdout,
        "Evidence: {dir}/out\nRUN  burst-typecheck\nPASS burst-typecheck ({seconds}s)\n\
         RUN  escrow-typecheck\n"
    );
    assert_eq!(refused.starts, "roster\nescrow-typecheck\n");
    assert_eq!(results(&refused.record), ["burst-typecheck"]);
    let record = object(&refused.record).unwrap();
    assert_eq!(record.get("complete"), Some(&Value::Bool(false)));
    let failure = object(member(record, "failure").unwrap()).unwrap();
    assert_eq!(text(failure, "case"), Ok("escrow-typecheck"));
    assert_eq!(
        text(failure, "reason"),
        Ok("escrow-typecheck: the model does not typecheck")
    );
}
