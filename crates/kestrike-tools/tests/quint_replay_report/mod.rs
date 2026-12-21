#![cfg(target_os = "linux")]
//! Each `<family>_run_recorded.json` holds starts of `quint/check.py` on the cases of one of the
//! families report, saturation, watermark and window: one
//! start for each case, one that names every case, and one for each probe that
//! [`probes::Declared::probes`] selects for the family. A probe's report or signal makes its case
//! fail. A test case starts `bash scripts/tool.sh quint-check` on the same words in a Git tree of
//! its own, whose launcher execs the test binary, and compares the exit code, standard output,
//! standard error and every entry under the output directory with the row. Where a family's model
//! changed behind its recording, the document's `note` names the rows written from the runner's own
//! output over the changed model: such a row holds the runner's output as it stood and compares it
//! with no second implementation.
//!
//! The tree uses the model recorded in the head, so the rows remain valid when the checkout's model
//! changes. [`checked`] refuses a document whose head names another commit, other blobs than the
//! family's declared recording or other stand-ins than this module's, whose model text is not the
//! recorded blob, or whose rows are not the family's cases, the start of every case and the
//! family's probes, in that order, each with the reports and the selector [`probes`] gives it.

mod controls;
mod probes;
mod state;

use std::collections::BTreeMap;
use std::path::{Component, Path};
use std::sync::LazyLock;
use std::time::Duration;

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::python::hexdigest;
use kestrike_tools::red_green::tree::blob_id;

use state::State;

const TOOL: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const LIMIT: Duration = Duration::from_secs(120);
/// `RUNNER` identifies the `quint/check.py` blob used to record every row.
const RUNNER: &str = "8747df080ea10438b2836b802fe1524cc37038d0";
const RECORDED: &str = "57a616d90502a5e3190b1b9ce86f0e464dc7a792";
const FROZEN: &str = "89124748728a9a149164b043544583082d89f2f3";
const OVER: &str = "0bfaba22bc25f1423b80b7ae1a0d2228402707c0";
const PYTHON: &str = "3.9.25";
const RECORDER: &str = "e488fa5f19571f5b12a2fad06a333a9815b9264384c79fd831033272c932d99d";
const OVER_RECORDER: &str = "4a4b8011480cdd1e2c6ab918199bbb0ba10beb7ac0e39204a6a7b4425964c3b5";
/// [`overlay`] requires `over.step` to be `STEP`.
const STEP: &str = "step 6 of command";
/// [`overlay`] requires the recorder's text to hold `CLEAN`, its check of a clean checkout.
const CLEAN: &str = r#"if git("status", "--porcelain"):"#;
/// [`overlay`] requires a head's `over` to name the blobs of the sweep recording `SWEEP`.
const SWEEP: &str = include_str!("../../src/quint_check/sweep_recorded.json");

/// The `quint` stand-in logs its working directory, `PATH`, `TMPDIR`, `LC_ALL`, `PROBE`, `REPORT`,
/// executable path and arguments, and writes `$report` to standard error on normal completion. It
/// exits with the status in `$report.exit` if that file exists, or 0 otherwise. `PROBE` can make
/// the stand-in signal itself (`term`, `kill`) or the runner (`signal-<name>`).
const QUINT: &str = r#"#!/bin/sh
[ "$1" != --version ] || exec echo 0.33.0
printf '%s\n' "cwd=$PWD" "path=$PATH" "tmp=${TMPDIR-unset}" "locale=$LC_ALL" "probe=$PROBE" "report=$REPORT" "exec=$0"
printf 'arg=%s\n' "$@"
report=$REPORT/${PWD##*/}
if [ "$1" = verify ]; then mkdir _apalache-out; fi
case "$PROBE" in
  term) kill -s TERM "$$" ;;
  kill) kill -s KILL "$$" ;;
  signal-*)
    echo signal-ready
    kill -s "${PROBE#signal-}" "$SIGNAL_PID"
    exec sleep 30 ;;
esac
cat "$report" >&2
[ ! -e "$report.exit" ] || exit "$(cat "$report.exit")"
"#;
const JAVA: &str = "#!/bin/sh\necho stub\n";
/// The tree's `scripts/tool.sh`: it execs the test binary with the tree as its top, and
/// `SIGNAL_PID` names that process to the stand-in of `quint`.
const LAUNCHER: &str = "#!/bin/sh\nSIGNAL_PID=$$ exec \"$TOOL_UNDER_TEST\" \"${0%/*}/..\" \"$@\"\n";

/// Each family pairs its recorded runs with the case declarations from `src/quint_check/` that
/// constrain their order.
struct Family {
    name: &'static str,
    runs: &'static str,
    declared: &'static str,
    rows: usize,
    recorded: &'static str,
    over: Option<&'static str>,
    recorder: &'static str,
}

const FAMILIES: [Family; 4] = [
    Family {
        name: "report",
        runs: include_str!("report_run_recorded.json"),
        declared: include_str!("../../src/quint_check/report_recorded.json"),
        rows: 89,
        recorded: RECORDED,
        over: None,
        recorder: RECORDER,
    },
    Family {
        name: "saturation",
        runs: include_str!("saturation_run_recorded.json"),
        declared: include_str!("../../src/quint_check/saturation_recorded.json"),
        rows: 54,
        recorded: RECORDED,
        over: None,
        recorder: RECORDER,
    },
    Family {
        name: "watermark",
        runs: include_str!("watermark_run_recorded.json"),
        declared: include_str!("../../src/quint_check/watermark_recorded.json"),
        rows: 191,
        recorded: FROZEN,
        over: Some(OVER),
        recorder: OVER_RECORDER,
    },
    Family {
        name: "window",
        runs: include_str!("window_run_recorded.json"),
        declared: include_str!("../../src/quint_check/window_recorded.json"),
        rows: 96,
        recorded: RECORDED,
        over: None,
        recorder: RECORDER,
    },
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
    let mut parts = Path::new(name).components();
    match (parts.next(), parts.next()) {
        (Some(Component::Normal(_)), None) if !name.contains('/') => Ok(name),
        _ => Err(format!("{name:?} is no file name")),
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
    /// [`checked`] sets `native` to [`probes::Probe::native`] for each row of a probe.
    native: Option<String>,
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
            native: None,
            files,
        })
    }

    /// `recorded` holds the row's entries to what a start of its cases writes: the record, each
    /// case's directory with its model copy, its instance, its `tlc.json` and its log, and behind
    /// a stopped runner the directory `_apalache-out` that the stopped command left. A row of one
    /// case holds the log and `tlc.json` as text, and a row of several cases as digests.
    ///
    /// # Errors
    ///
    /// `recorded` names the first entry that is missing or of another kind, or that such a start
    /// does not write.
    fn recorded(&self, family: &str, stopped: bool) -> Result<(), String> {
        let label = self.label;
        type Kind = fn(&Entry<'_>) -> bool;
        let text: Kind = |entry| matches!(entry, Entry::Text(_));
        let digest: Kind = |entry| matches!(entry, Entry::Digest(_));
        let directory: Kind = |entry| matches!(entry, Entry::Directory);
        let written = if self.cases.len() > 1 { digest } else { text };
        let mut wanted: Vec<(String, Kind)> = vec![("results.json".into(), text)];
        for case in &self.cases {
            wanted.push((format!("{case}/"), directory));
            wanted.push((format!("{case}/case.qnt"), digest));
            wanted.push((format!("{case}/{family}.qnt"), digest));
            wanted.push((format!("{case}/quint.log"), written));
            wanted.push((format!("{case}/tlc.json"), written));
            if stopped {
                wanted.push((format!("{case}/_apalache-out/"), directory));
            }
        }
        for (file, kind) in &wanted {
            match self.files.get(file.as_str()) {
                None => return Err(format!("{label}: the row records no {file}")),
                Some(entry) if !kind(entry) => {
                    return Err(format!("{label}: the row records {file} as another kind"));
                }
                Some(_) => (),
            }
        }
        let named = |file: &&str| wanted.iter().any(|(name, _)| name == *file);
        match self.files.keys().find(|file| !named(file)) {
            Some(file) => Err(format!(
                "{label}: the row records {file}, which its start does not write"
            )),
            None => Ok(()),
        }
    }
}

/// A document that [`checked`] passed: the model of its head, and its rows.
struct Corpus<'a> {
    family: &'static str,
    model: &'a str,
    rows: Vec<Row<'a>>,
}

/// `provenance` holds the head to the recorded commit, the script's blob, the interpreter, the two
/// blobs the family's declared recording names, a model text of the recorded blob, and this
/// module's stand-ins.
fn provenance(family: &Family, head: &Object, declared: &Value) -> Result<(), String> {
    let commit = text(head, "commit")?;
    if commit != family.recorded {
        return Err(format!(
            "the rows were recorded at {commit}, where {} stands",
            family.recorded
        ));
    }
    let over = match head.get("over") {
        Some(over) => Some(text(object(over)?, "commit")?),
        None => None,
    };
    if over != family.over {
        return Err(format!(
            "the rows name the second commit {over:?}, where {:?} stands",
            family.over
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
    for key in ["command", "recorder"] {
        if text(head, key)?.trim().is_empty() {
            return Err(format!("recorded.{key} is empty"));
        }
    }
    for (key, body) in [("quint", QUINT), ("java", JAVA), ("launcher", LAUNCHER)] {
        if text(head, key)? != body {
            return Err(format!("recorded.{key} is not the replay's stand-in"));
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
    if family.over.is_some() {
        overlay(family, head, swept()?)?;
    }
    if hexdigest(text(head, "recorder")?.as_bytes()) != family.recorder {
        return Err("recorded.recorder is another text than the family's recorder".into());
    }
    Ok(())
}

/// `invocation` returns the exact text [`overlay`] requires for a head's `command`.
fn invocation(family: &str, base: &str, over: &str, blobs: &[(&str, &str)]) -> String {
    let paths: Vec<&str> = blobs.iter().map(|(path, _)| *path).collect();
    let pinned: Vec<String> = blobs
        .iter()
        .map(|(path, blob)| format!("{path} {blob}"))
        .collect();
    format!(
        "1. A new checkout TREE at the base {base}. \
         2. In TREE, `git restore --source {over} --worktree -- {paths}`, then, for each path of \
         over.changed, the text of its blob of over.blobs written at that path: the model's text \
         is the head's model, and the check program's is the lines of \
         crates/kestrike-tools/src/quint_check/{family}_check_recorded.json, each with a line \
         feed behind it. \
         3. In TREE, `git hash-object PATH` gives the blob over.blobs names for each path: \
         {pinned}. \
         4. In TREE, `git add -A` and `git commit` make the overlay tree's commit, at which \
         `git status --porcelain` prints nothing: the recorder's check of a clean checkout \
         passes on the tree its rows come from. \
         5. `LC_ALL=C.UTF-8 python3 -I -B record.py TREE <new directory> {family}`, in an empty \
         working directory outside every checkout, with record.py the text of recorder. \
         6. The head the recorder prints names the overlay tree's commit under commit and holds \
         no over: this step sets commit to the base, lays over behind it and sets command to \
         this text.",
        paths = paths.join(" "),
        pinned = pinned.join(", "),
    )
}

/// `overlay` validates the `over` and the `command` of `head` against the head's commit, blobs
/// and recorder, and against `sweep`, the `over` of the sweep recording.
fn overlay(family: &Family, head: &Object, sweep: &Object) -> Result<(), String> {
    let over = object(member(head, "over")?)?;
    let paths = array(over, "paths")?
        .iter()
        .map(string)
        .collect::<Result<Vec<_>, _>>()?;
    let mut blobs = Vec::new();
    for (path, blob) in object(member(over, "blobs")?)?.iter() {
        let path = path
            .to_str()
            .ok_or("over.blobs names a path that is no UTF-8")?;
        blobs.push((path, string(blob)?));
    }
    if !blobs.iter().map(|(path, _)| path).eq(&paths) {
        return Err("over.blobs names other paths than over.paths".into());
    }
    for path in array(over, "changed")? {
        let path = string(path)?;
        if !paths.contains(&path) {
            return Err(format!(
                "over.changed names {path}, which over.paths does not list"
            ));
        }
    }
    if over.len() != 5 {
        return Err("recorded.over holds other members than its five".into());
    }
    for (path, own) in object(member(head, "blobs")?)?.iter() {
        let own = string(own)?;
        match blobs.iter().find(|(named, _)| *path == *named) {
            Some((_, blob)) if *blob == own => (),
            Some((_, blob)) => {
                return Err(format!(
                    "over.blobs names {path} as blob {blob}, where the head's blobs name {own}"
                ));
            }
            None => return Err(format!("over.blobs names no blob of {path}")),
        }
    }
    let step = text(over, "step")?;
    if step != STEP {
        return Err(format!(
            "over.step reads {step:?}, where {STEP:?} writes the member"
        ));
    }
    let recorder = text(head, "recorder")?;
    if !recorder.contains(CLEAN) {
        return Err("recorded.recorder holds no check of a clean checkout".into());
    }
    if recorder.contains("\"over\"") {
        return Err("recorded.recorder writes a member over".into());
    }
    let stated = invocation(
        family.name,
        text(head, "commit")?,
        text(over, "commit")?,
        &blobs,
    );
    if text(head, "command")? != stated {
        return Err(
            "recorded.command is not the invocation that the head's commit and over give".into(),
        );
    }
    for key in ["commit", "paths", "blobs", "changed"] {
        if member(over, key)? != member(sweep, key)? {
            return Err(format!("over.{key} is not the sweep recording's"));
        }
    }
    Ok(())
}

fn over_of(recording: &str) -> Result<Object, String> {
    let Ok(Value::Object(mut whole)) = json::parse_unique(recording) else {
        return Err("the sweep recording is no JSON object".into());
    };
    let Some(Value::Object(mut head)) = whole.remove("recorded") else {
        return Err("the sweep recording holds no head".into());
    };
    match head.remove("over") {
        Some(Value::Object(over)) => Ok(over),
        _ => Err("the sweep recording's head holds no over".into()),
    }
}

pub(crate) fn swept() -> Result<&'static Object, String> {
    static OVER: LazyLock<Result<Object, String>> = LazyLock::new(|| over_of(SWEEP));
    OVER.as_ref().map_err(String::clone)
}

/// `checked` reads `document` as the family's corpus.
///
/// # Errors
///
/// `checked` returns a sentence for a head [`provenance`] refuses, for a document with no row, and
/// for the first row that is missing, stands out of place, lacks a member or an output, or records
/// another start or another end than its place gives: for each declared case and for the start of
/// every case the reports of [`probes::Declared::passing`] and a passing end, and for each probe
/// of the family its report, status and selector, its rule and the refusal of its sentence.
fn checked<'a>(family: &Family, document: &'a Value) -> Result<Corpus<'a>, String> {
    let name = family.name;
    let document = object(document)?;
    let head = object(member(document, "recorded")?)?;
    let (cases, declared) = probes::declared(name, family.declared)?;
    provenance(family, head, &cases)?;
    let entries = array(document, "rows")?;
    if entries.is_empty() {
        return Err(format!("{name}: the document holds no row"));
    }
    let mut rows = entries
        .iter()
        .map(Row::read)
        .collect::<Result<Vec<_>, _>>()?;
    let every = format!("{name}/every-case");
    let probes = declared.probes();
    let passing = declared.passing();
    let starts = declared.names().map(str::to_owned).chain([every.clone()]);
    let labels: Vec<String> = starts
        .chain(probes.iter().map(|probe| probe.label.clone()))
        .collect();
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
        return Err(format!(
            "{name}: the row {} stands behind the last",
            row.label
        ));
    }
    let (starts, refusing) = rows.split_at(passing.len() + 1);
    for row in starts {
        let label = row.label;
        let together = label == every;
        let reversed: Vec<&str> = declared.names().rev().collect();
        let named = if together {
            row.cases == reversed
        } else {
            row.cases == [label]
        };
        let reports: Vec<_> = passing
            .iter()
            .filter(|(case, ..)| together || *case == label)
            .map(|(case, report, status)| (*case, report.as_str(), *status))
            .collect();
        if !named || !row.probe.is_empty() || row.reports != reports {
            return Err(format!(
                "{label}: the row starts other cases, other reports or a probe"
            ));
        }
        if row.rule.is_some() || row.refusal.is_some() || row.exit != 0 || !row.stderr.is_empty() {
            return Err(format!("{label}: the row records no passing start"));
        }
        row.recorded(name, false)?;
    }
    for (row, probe) in refusing.iter().zip(&probes) {
        let label = row.label;
        let (case, rule, sentence) = (probe.case, probe.rule, probe.sentence.as_str());
        if row.cases != [case] {
            return Err(format!("{label}: the row starts other cases than {case}"));
        }
        if row.rule != Some(rule) {
            return Err(format!("{label}: the row names another rule than {rule}"));
        }
        if row.probe != probe.selector
            || row.reports != [(case, probe.report.as_str(), probe.status)]
        {
            return Err(format!(
                "{label}: the row's report, status or selector is not its probe's"
            ));
        }
        let (class, exit) = match rule {
            "incomplete end" => ("Incomplete", 124),
            "stopped runner" => ("SystemExit", 143),
            _ => ("RuntimeError", 1),
        };
        if row.refusal != Some((class, sentence)) || row.exit != exit {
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
        row.recorded(name, rule == "stopped runner")?;
    }
    let probed = rows.iter_mut().skip(passing.len() + 1);
    for (row, probe) in probed.zip(&probes) {
        row.native = Some(probe.native.clone());
    }
    Ok(Corpus {
        family: name,
        model: text(head, "model")?,
        rows,
    })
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
fn the_tool_gives_the_script_s_exit_streams_and_files_on_every_report_row() {
    whole(&FAMILIES[0]);
}

#[test]
fn the_tool_gives_the_script_s_exit_streams_and_files_on_every_saturation_row() {
    whole(&FAMILIES[1]);
}

#[test]
fn the_tool_gives_the_script_s_exit_streams_and_files_on_every_watermark_row() {
    whole(&FAMILIES[2]);
}

#[test]
fn the_tool_s_sentence_departs_from_the_script_s_on_the_two_trace_length_rows_of_a_watermark_twin()
{
    let mut departed = Vec::new();
    for family in &FAMILIES {
        let document = parsed(family);
        let corpus = checked(family, &document).expect("the document is the family's corpus");
        for row in &corpus.rows {
            match (row.native.as_deref(), row.refusal) {
                (Some(native), Some((_, sentence))) if native != sentence => {
                    departed.push((row.label.to_owned(), native.to_owned(), sentence.to_owned()));
                }
                (None, Some(_)) => panic!("{}: a refusing row holds no native sentence", row.label),
                _ => (),
            }
        }
    }
    let twin = "watermark-run-older-behind-the-clear-reached";
    let wanted = [("late", 11), ("early", 9)].map(|(probe, states)| {
        let native = format!(
            "{twin}: the violation's trace holds {states} states, not states 1 to 10 in order"
        );
        let script = format!("{native}, which end at its recipe's last action");
        (format!("{twin}/{probe}"), native, script)
    });
    assert_eq!(departed, wanted);
}

#[test]
fn the_tool_gives_the_script_s_exit_streams_and_files_on_every_window_row() {
    whole(&FAMILIES[3]);
}
