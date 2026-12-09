#![cfg(target_os = "linux")]
//! The replay of the custody, escrow, marklog and mempool families, in the row format of
//! `tests/quint_replay/`.
//!
//! Each `<family>_run_recorded.json` holds starts of `quint/check.py` on one family's cases, recorded
//! at the commit its head names: one start for each case, one that names every case, and one for each
//! probe of [`PROBES`], whose report or signal makes the case fail. A family that declares a mutated
//! case with no recipe, as marklog does, holds one more start for each probe of [`BARE_PROBES`]. A
//! case of this module starts `bash scripts/tool.sh quint-check` on the same words in a Git tree of
//! its own, whose launcher execs the `kestrike-tools` binary Cargo built for this test, and compares
//! the exit code, standard output, standard error and every entry under the output directory with
//! the row. The recorder writes a marker in place of the state's path, each port, each count of
//! seconds, the date and the revision. [`State::measured`] checks the evidence path, ports, timings
//! and date; [`State::shown`] checks the revision before [`State::compared`] writes the same
//! markers.
//!
//! The tree uses the model recorded in the head, so the rows remain valid when the checkout's model
//! changes. [`checked`] requires the head to match [`COMMIT`], the blobs in the family's declared
//! recording, the recorded model text and the stand-ins [`QUINT`], [`JAVA`] and [`LAUNCHER`], which
//! the replay installs. It requires rows for the family's cases, the every-case run and the probes,
//! in that order. Each probe row must match its probe's `PROBE` word and report status. The digest
//! of the rows' labels, probes and reports must match the family's `inputs`.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::PathBuf;
use std::process::Command;
use std::sync::LazyLock;
use std::time::Duration;

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::paths::single;
use kestrike_tools::python::hexdigest;
use kestrike_tools::quint_check::RUN_TABLE;
use kestrike_tools::red_green::tree::blob_id;
use regex::Regex;

use crate::pre_push_checks::push::{fresh, top};
use crate::restart::{bounded, executable};
use crate::scratch_support::scratch_root;

const TOOL: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const LIMIT: Duration = Duration::from_secs(120);
/// The commit of `main` at which every row was recorded.
const COMMIT: &str = "f99a81520f4a21b7fad8d97c22ad8e333a482942";
/// The blob of `quint/check.py` that every row was recorded from.
const RUNNER: &str = "8747df080ea10438b2836b802fe1524cc37038d0";
const PYTHON: &str = "3.9.25";

/// The recorder used this `quint` stand-in with `quint/check.py`. For `--version`, it prints
/// `0.33.0` and exits. For other invocations, it prints its working directory, selected environment
/// values, executable path, and arguments to standard output. For `PROBE=term` or `PROBE=kill`, it
/// sends itself `TERM` or `KILL`, respectively. For `PROBE=signal-*`, it prints `signal-ready`,
/// sends the signal named by the suffix to `SIGNAL_PID`, and execs `sleep 30`. When execution
/// reaches the report step, it copies the case report to standard error. It exits with the value in
/// `<report>.exit` if that file exists, or with status 0 otherwise.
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
/// The recorder used this `java` stand-in, which prints `stub`.
const JAVA: &str = "#!/bin/sh\necho stub\n";
/// The tree's `scripts/tool.sh`. It execs the program `TOOL_UNDER_TEST` names with the tree as its
/// first argument and sets `SIGNAL_PID` to its own process ID.
const LAUNCHER: &str = "#!/bin/sh\nSIGNAL_PID=$$ exec \"$TOOL_UNDER_TEST\" \"${0%/*}/..\" \"$@\"\n";

/// Each family pairs its recorded runs with the case declarations from `src/quint_check/` that
/// constrain their order. `inputs` is the digest [`inputs`] gives for the recorded rows.
struct Family {
    name: &'static str,
    runs: &'static str,
    declared: &'static str,
    rows: usize,
    inputs: &'static str,
}

const FAMILIES: [Family; 4] = [
    Family {
        name: "custody",
        runs: include_str!("custody_run_recorded.json"),
        declared: include_str!("../../src/quint_check/custody_recorded.json"),
        rows: 73,
        inputs: "8222a3a89f3227a73813cf7e307ab34a15aec5bf41a91e4fed1cc1e56ba2b1f4",
    },
    Family {
        name: "escrow",
        runs: include_str!("escrow_run_recorded.json"),
        declared: include_str!("../../src/quint_check/escrow_recorded.json"),
        rows: 76,
        inputs: "c106aa7f1c4858a3637a3bd8f19788912a1d02add13eee8b8fc554560ca19d07",
    },
    Family {
        name: "marklog",
        runs: include_str!("marklog_run_recorded.json"),
        declared: include_str!("../../src/quint_check/marklog_recorded.json"),
        rows: 68,
        inputs: "0a1ada67787cb0a78b3523aa3054299d0491c6e46cb791b9eea82fd591cade02",
    },
    Family {
        name: "mempool",
        runs: include_str!("mempool_run_recorded.json"),
        declared: include_str!("../../src/quint_check/mempool_recorded.json"),
        rows: 59,
        inputs: "af02f9d3243450f7a7ba407aae9dc5b86f0150ac8f8e313ebfa93452b47a49f1",
    },
];

/// The case of a family that a probe runs on: the first declared case of each form. A family
/// declares a case of every form.
#[derive(Clone, Copy)]
enum Kind {
    Typecheck,
    Safety,
    /// A violation expected with no recipe and no mutation.
    Reach,
    /// A completed search expected under a recipe.
    Run,
    /// A violation expected under a recipe with no mutation.
    Reached,
    /// A violation expected of a mutated model under a recipe.
    Mutant,
    /// A violation expected of a mutated model under a recipe of two actions or more.
    Early,
}

const KINDS: usize = 7;

const OK: &str = "expected a completed check without violation";
const VIOLATION: &str = "expected 'Error: Invariant q_inv is violated.'";

/// One refusing start: the rule that refuses, the label's suffix, the `PROBE` word of the start,
/// the exit status the row gives the stand-in of `quint` in `<case>.exit` (`None` for no such
/// file), and the refusal's words behind `<case>: `. In the words `{ok}` is [`OK`], `{violation}`
/// is [`VIOLATION`], `{last}` is the recipe length of the [`Kind::Mutant`] case plus one, `{late}`
/// one more, `{short}` the recipe length of the [`Kind::Early`] case and `{whole}` one more.
struct Probe {
    rule: &'static str,
    suffix: &'static str,
    probe: &'static str,
    status: Option<u8>,
    words: &'static str,
}

const fn probe(
    rule: &'static str,
    suffix: &'static str,
    probe: &'static str,
    status: Option<u8>,
    words: &'static str,
) -> Probe {
    Probe {
        rule,
        suffix,
        probe,
        status,
        words,
    }
}

const INCOMPLETE: &str = "incomplete end";
const MISMATCH: &str = "mismatch";
const LENGTH: &str = "trace length";
const UNEXPLORED: &str = "TLC reports no explored state";

/// Each entry pairs the case's [`Kind`] with its refusing [`Probe`], in document order.
#[rustfmt::skip]
const PROBES: [(Kind, Probe); 32] = [
    (Kind::Typecheck, probe("failed run", "exit-1", "", Some(1), "the model does not typecheck")),
    (Kind::Safety, probe("failed run", "exit-1", "", Some(1), "{ok} (exit 1)")),
    (Kind::Mutant, probe("failed run", "exit-2", "", Some(2), "{violation} (exit 2)")),
    (Kind::Typecheck, probe(MISMATCH, "error-word", "", None, "the model does not typecheck")),
    (Kind::Safety, probe(MISMATCH, "violated", "", Some(1), "{ok} (exit 1)")),
    (Kind::Safety, probe(MISMATCH, "no-marker", "", None, "{ok} (exit 0)")),
    (Kind::Safety, probe(MISMATCH, "second-terminal", "", None, "{ok} (exit 0)")),
    (Kind::Run, probe(MISMATCH, "violated", "", Some(1), "{ok} (exit 1)")),
    (Kind::Mutant, probe(MISMATCH, "survives", "", None, "{violation} (exit 0)")),
    (Kind::Mutant, probe(MISMATCH, "exit-0", "", None, "{violation} (exit 0)")),
    (Kind::Mutant, probe(MISMATCH, "second-terminal", "", Some(1), "{violation} (exit 1)")),
    (Kind::Mutant, probe(MISMATCH, "other-terminal", "", Some(1), "{violation} (exit 1)")),
    (Kind::Mutant, probe(MISMATCH, "no-marker", "", Some(1), "{violation} (exit 1)")),
    (Kind::Reach, probe("missing witness", "unreached", "", None, "{violation} (exit 0)")),
    (Kind::Reached, probe("missing witness", "unreached", "", None, "{violation} (exit 0)")),
    (Kind::Typecheck, probe(INCOMPLETE, "exit-124", "", Some(124), "incomplete command exit 124")),
    (Kind::Safety, probe(INCOMPLETE, "exit-124", "", Some(124), "incomplete command exit 124")),
    (Kind::Safety, probe(INCOMPLETE, "exit-130", "", Some(130), "incomplete command exit 130")),
    (Kind::Safety, probe(INCOMPLETE, "exit-137", "", Some(137), "incomplete command exit 137")),
    (Kind::Safety, probe(INCOMPLETE, "exit-143", "", Some(143), "incomplete command exit 143")),
    (Kind::Safety, probe(INCOMPLETE, "killed", "kill", None, "incomplete command exit -9")),
    (Kind::Safety, probe(INCOMPLETE, "terminated", "term", None, "incomplete command exit -15")),
    (Kind::Mutant, probe(INCOMPLETE, "exit-137", "", Some(137), "incomplete command exit 137")),
    (Kind::Safety, probe("stopped runner", "runner-term", "signal-TERM", None,
        "the runner stopped on a signal (exit 143)")),
    (Kind::Safety, probe("no explored state", "unreported-states", "", None, UNEXPLORED)),
    (Kind::Safety, probe("no explored state", "zero-states", "", None, UNEXPLORED)),
    (Kind::Safety, probe("states left", "queue", "", None,
        "the search stopped with 3 states left on its queue")),
    (Kind::Run, probe("recipe end", "short", "", None, "recipe stopped before its final action")),
    (Kind::Reach, probe("initial state", "initial", "", Some(1),
        "the violation holds in the initial state")),
    (Kind::Reach, probe("state order", "order", "", Some(1),
        "the violation's trace holds 2 states labelled ['1', '3'], not states 1 to N in order")),
    (Kind::Mutant, probe(LENGTH, "late", "", Some(1),
        "the violation's trace holds {late} states, not states 1 to {last} in order, which end at its recipe's last action")),
    (Kind::Early, probe(LENGTH, "early", "", Some(1),
        "the violation's trace holds {short} states, not states 1 to {whole} in order, which end at its recipe's last action")),
];

/// Each refusing row that a family with a mutated case without a recipe holds on the first such
/// case, behind the rows of [`PROBES`].
#[rustfmt::skip]
const BARE_PROBES: [Probe; 2] = [
    probe(MISMATCH, "survives", "", None, "{violation} (exit 0)"),
    probe("initial state", "initial", "", Some(1), "the violation holds in the initial state"),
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

/// `status` reads an exit status that a shell's `exit` takes: an integer of 0 to 255.
fn status(value: &Value) -> Result<u8, String> {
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
    if single(OsStr::new(name)) {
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
    /// Each tuple holds the case name, the report that the `quint` stand-in copies to standard
    /// error, and the status that [`State::start`] writes into `<case>.exit`, `None` for no such
    /// file.
    reports: Vec<(&'a str, &'a str, Option<u8>)>,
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
        let cases: Vec<&str> = array(row, "cases")?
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
        let mut reported: Vec<&str> = reports.iter().map(|(name, ..)| *name).collect();
        let mut named = cases.clone();
        reported.sort_unstable();
        named.sort_unstable();
        if reported != named {
            return Err("the row holds other reports than one for each of its cases".into());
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
        let exit = match member(row, "exit")? {
            Value::Integer(code) => code.to_string().parse::<i32>().ok(),
            _ => None,
        };
        Ok(Row {
            label,
            rule,
            cases,
            probe: text(row, "probe")?,
            reports,
            exit: exit.ok_or("the row's exit is no exit code")?,
            stdout: text(row, "stdout")?,
            stderr: text(row, "stderr")?,
            refusal,
            files,
        })
    }

    /// `recorded` rejects a row if `files` lacks `results.json` or, for any named case, an entry
    /// that every start of the script writes: the case's directory, the model's copy, the
    /// instance, the log or the TLC configuration.
    fn recorded(&self, family: &str) -> Result<(), String> {
        let model = format!("{family}.qnt");
        let of_case = ["", model.as_str(), "case.qnt", "quint.log", "tlc.json"];
        let written = self.cases.iter().flat_map(|case| {
            let entry = move |name: &str| format!("{case}/{name}");
            of_case.map(entry)
        });
        for file in std::iter::once("results.json".to_owned()).chain(written) {
            if !self.files.contains_key(file.as_str()) {
                return Err(format!("{}: the row records no {file}", self.label));
            }
        }
        Ok(())
    }
}

/// A document that [`checked`] passed: the model of its head and its rows.
struct Corpus<'a> {
    family: &'static str,
    model: &'a str,
    rows: Vec<Row<'a>>,
}

/// The declared cases of a family: each name, the first case of each [`Kind`], the first mutated
/// case without a recipe where the family declares one, and the recipe lengths of the
/// [`Kind::Mutant`] and the [`Kind::Early`] case.
struct Declared {
    names: Vec<String>,
    kinds: [String; KINDS],
    bare: Option<String>,
    recipe: usize,
    early: usize,
}

impl Declared {
    /// The family's refusing rows in the document's order, each with its case: those of
    /// [`PROBES`], then those of [`BARE_PROBES`] where the family declares a mutated case without
    /// a recipe.
    fn probes(&self) -> impl Iterator<Item = (&str, &'static Probe)> {
        let required = PROBES
            .iter()
            .map(|(kind, probe)| (self.kinds[*kind as usize].as_str(), probe));
        let bare = self.bare.iter().flat_map(|case| {
            let on_case = move |probe: &'static Probe| (case.as_str(), probe);
            BARE_PROBES.iter().map(on_case)
        });
        required.chain(bare)
    }

    /// `words` expands `{ok}` and `{violation}` to [`OK`] and [`VIOLATION`]. It replaces `{last}`
    /// with `recipe + 1`, `{late}` with `recipe + 2`, `{short}` with `early`, and `{whole}` with
    /// `early + 1`.
    fn words(&self, probe: &Probe) -> String {
        let count = |n: usize| n.to_string();
        probe
            .words
            .replace("{ok}", OK)
            .replace("{violation}", VIOLATION)
            .replace("{last}", &count(self.recipe + 1))
            .replace("{late}", &count(self.recipe + 2))
            .replace("{short}", &count(self.early))
            .replace("{whole}", &count(self.early + 1))
    }
}

/// `declared` parses `text_of` as the contents of the `<family>_recorded.json` of the family
/// `name`.
///
/// # Errors
///
/// `declared` returns `Err` for malformed JSON, duplicate keys, missing required fields, or
/// invalid field types. Each case must specify `typecheck` or `tlc` as its command and `ok` or
/// `violation` as its expectation. `declared` requires each recipe step to be a string and each
/// mutation to be a two-element array. It returns `Err` if a mutated `tlc` case expects `ok`. It
/// requires at least one case of each [`Kind`].
fn declared(name: &str, text_of: &str) -> Result<(Value, Declared), String> {
    let document = json::parse_unique(text_of).map_err(|error| error.to_string())?;
    let cases = array(object(&document)?, "cases")?;
    let mut names = Vec::new();
    let mut kinds: [Option<String>; KINDS] = Default::default();
    let (mut bare, mut recipe, mut early) = (None, 0, 0);
    for case in cases {
        let case = object(case)?;
        let case_name = text(case, "name")?;
        let recipe_of = array(case, "recipe")?;
        let mutations = array(case, "mutations")?;
        if recipe_of.iter().any(|step| string(step).is_err()) {
            return Err(format!("{case_name}: a step of the recipe is no text"));
        }
        let paired = |pair: &Value| matches!(pair, Value::Array(pair) if pair.len() == 2);
        if !mutations.iter().all(paired) {
            return Err(format!("{case_name}: a mutation is no pair"));
        }
        let (steps, mutated) = (recipe_of.len(), !mutations.is_empty());
        let violation = match text(case, "expected")? {
            "ok" => false,
            "violation" => true,
            other => return Err(format!("{case_name}: {other} is no expectation")),
        };
        let kind = match (text(case, "command")?, violation, steps > 0, mutated) {
            ("typecheck", ..) => Some(Kind::Typecheck),
            ("tlc", false, false, false) => Some(Kind::Safety),
            ("tlc", true, false, false) => Some(Kind::Reach),
            ("tlc", false, true, false) => Some(Kind::Run),
            ("tlc", true, true, false) => Some(Kind::Reached),
            ("tlc", true, true, true) => Some(Kind::Mutant),
            ("tlc", true, false, true) => None,
            ("tlc", ..) => return Err(format!("{case_name}: the case has a form no probe names")),
            (other, ..) => return Err(format!("{case_name}: {other} is no command of a row")),
        };
        match kind {
            Some(kind) if kinds[kind as usize].is_none() => {
                kinds[kind as usize] = Some(case_name.to_owned());
                if matches!(kind, Kind::Mutant) {
                    recipe = steps;
                }
            }
            None if bare.is_none() => bare = Some(case_name.to_owned()),
            _ => (),
        }
        if mutated && steps >= 2 && kinds[Kind::Early as usize].is_none() {
            kinds[Kind::Early as usize] = Some(case_name.to_owned());
            early = steps;
        }
        names.push(case_name.to_owned());
    }
    let mut first = Vec::new();
    for kind in kinds {
        first.push(kind.ok_or_else(|| format!("{name}: a form declares no case"))?);
    }
    let kinds = first.try_into().expect("each form gives one case");
    Ok((
        document,
        Declared {
            names,
            kinds,
            bare,
            recipe,
            early,
        },
    ))
}

/// `provenance` requires `head.commit`, `head.blob`, and `head.python` to match [`COMMIT`],
/// [`RUNNER`], and [`PYTHON`], respectively. It also requires `declared.recorded.blob` to match
/// [`RUNNER`]. `head.quint`, `head.java`, and `head.launcher` must match [`QUINT`], [`JAVA`], and
/// [`LAUNCHER`], respectively. `head.blobs` must contain exactly `quint/{name}_check.py` and
/// `quint/{name}.qnt`, with both IDs matching `declared.recorded.blobs`. The SHA-1 blob ID of
/// `head.model` must match the `quint/{name}.qnt` entry in `head.blobs`.
fn provenance(name: &str, head: &Object, declared: &Value) -> Result<(), String> {
    let commit = text(head, "commit")?;
    if commit != COMMIT {
        return Err(format!(
            "the rows were recorded at {commit}, where {COMMIT} stands"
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
    for (key, held) in [("quint", QUINT), ("java", JAVA), ("launcher", LAUNCHER)] {
        if text(head, key)? != held {
            return Err(format!(
                "recorded.{key} is another text than the replay installs"
            ));
        }
    }
    let blobs = object(member(head, "blobs")?)?;
    let wanted = object(member(named, "blobs")?)?;
    let model = format!("quint/{name}.qnt");
    for path in [format!("quint/{name}_check.py"), model.clone()] {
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

/// `inputs` returns the SHA-256 digest of these fields in row order: each row's label, its `PROBE`
/// word and, for each of its reports, the case, the status and the report's text. Each field
/// stands behind its length in bytes and a colon.
fn inputs(rows: &[Row<'_>]) -> String {
    let mut given = String::new();
    let mut item = |text: &str| given.push_str(&format!("{}:{text}", text.len()));
    for row in rows {
        item(row.label);
        item(row.probe);
        for (case, report, status) in &row.reports {
            item(case);
            item(&status.map_or_else(String::new, |status| status.to_string()));
            item(report);
        }
    }
    hexdigest(given.as_bytes())
}

/// # Errors
///
/// `checked` returns `Err` for a head [`provenance`] refuses and for a document with an empty
/// `rows`. The rows must be, in order, one passing start for each declared case, one passing start
/// labeled `{name}/every-case`, and the family's [`Declared::probes`]. `checked` applies
/// [`Row::read`] to every row before checking labels. After all reads succeed, it checks labels in
/// order and returns `Err` for a missing, mislabeled, or extra row. It then returns `Err` for a
/// row that [`Row::recorded`] refuses or whose cases, `PROBE` word, report status, rule, exit or
/// refusal differ from the expected values for that row's label. `checked` also returns `Err`
/// when [`inputs`] of the rows differs from `family.inputs`.
fn checked<'a>(family: &Family, document: &'a Value) -> Result<Corpus<'a>, String> {
    let name = family.name;
    let document = object(document)?;
    let head = object(member(document, "recorded")?)?;
    let (cases, declared) = declared(name, family.declared)?;
    provenance(name, head, &cases)?;
    let entries = array(document, "rows")?;
    if entries.is_empty() {
        return Err(format!("{name}: the document holds no row"));
    }
    let rows = entries
        .iter()
        .map(Row::read)
        .collect::<Result<Vec<_>, _>>()?;
    let every = format!("{name}/every-case");
    let passing = declared.names.iter().cloned().chain([every.clone()]);
    let probes = declared
        .probes()
        .map(|(case, probe)| format!("{case}/{}", probe.suffix));
    let labels: Vec<String> = passing.chain(probes).collect();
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
    let (starts, refusing) = rows.split_at(declared.names.len() + 1);
    for row in starts {
        let label = row.label;
        let named = if label == every {
            let reversed = declared.names.iter().rev();
            row.cases.iter().copied().eq(reversed.map(String::as_str))
        } else {
            row.cases == [label]
        };
        if !named || !row.probe.is_empty() {
            return Err(format!("{label}: the row starts other cases or a probe"));
        }
        if row.rule.is_some() || row.refusal.is_some() || row.exit != 0 || !row.stderr.is_empty() {
            return Err(format!("{label}: the row records no passing start"));
        }
        row.recorded(name)?;
    }
    for (row, (case, probe)) in refusing.iter().zip(declared.probes()) {
        let label = row.label;
        if row.cases != [case] {
            return Err(format!("{label}: the row starts other cases than {case}"));
        }
        let given = row.reports.first().and_then(|(.., status)| *status);
        if row.probe != probe.probe || given != probe.status {
            return Err(format!(
                "{label}: the row starts another probe or status than {:?} and {:?}",
                probe.probe, probe.status
            ));
        }
        let rule = probe.rule;
        if row.rule != Some(rule) {
            return Err(format!("{label}: the row names another rule than {rule}"));
        }
        let sentence = format!("{case}: {}", declared.words(probe));
        let (class, exit) = match rule {
            INCOMPLETE => ("Incomplete", 124),
            "stopped runner" => ("SystemExit", 143),
            _ => ("RuntimeError", 1),
        };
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
        row.recorded(name)?;
        let kept = format!("{case}/_apalache-out/");
        if row.files.contains_key(kept.as_str()) != (rule == "stopped runner") {
            return Err(format!(
                "{label}: the row records {kept} for another end than a stopped runner's"
            ));
        }
    }
    let given = inputs(&rows);
    if given != family.inputs {
        return Err(format!(
            "{name}: the rows' labels, probes and reports have the digest {given}, where {} stands",
            family.inputs
        ));
    }
    Ok(Corpus {
        family: name,
        model: text(head, "model")?,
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

/// A scratch directory with the stand-ins and the Git tree `tree`, which holds the launcher, the
/// checkout's models and the corpus's model in one commit. Its drop removes the directory.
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
        Self::named(corpus, "quint-replay-custody-")
    }

    /// `named` makes the state in a new directory under the scratch root whose name opens with
    /// `prefix`. The state owns the directory from its creation, so a setup step that panics
    /// leaves the removal to the drop.
    fn named(corpus: &Corpus<'_>, prefix: &str) -> Self {
        let root = scratch_root()
            .canonicalize()
            .expect("the scratch root resolves");
        let mut state = State {
            dir: fresh(&root, prefix),
            revision: String::new(),
        };
        let dir = &state.dir;
        for sub in ["bin", "tmp", "tree/scripts", "tree/quint"] {
            fs::create_dir_all(dir.join(sub)).expect("the state's directories are made");
        }
        executable(&dir.join("quint"), QUINT);
        executable(&dir.join("bin/java"), JAVA);
        executable(&dir.join("bin/python3"), PYTHON3);
        executable(&dir.join("tree/scripts/tool.sh"), LAUNCHER);
        let models = dir.join("tree/quint");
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
        let tree = dir.join("tree");
        let git = |words: &[&str]| {
            let mut git = Command::new("git");
            git.args(["-c", "user.name=t", "-c", "user.email=t@t", "-C"])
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
        let revision = git(&["rev-parse", "HEAD"]).trim().to_owned();
        state.revision = revision;
        state
    }

    /// `start` runs `bash scripts/tool.sh quint-check` on the row's cases in the tree, under the
    /// recorder's environment with `TOOL_UNDER_TEST` set to the `kestrike-tools` binary Cargo built
    /// for this test, over the row's reports and a new output directory.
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

static DATE: LazyLock<Regex> = LazyLock::new(|| {
    let date = r"^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\.[0-9]{6})?\+00:00$";
    Regex::new(date).unwrap()
});
static PASSED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^PASS ([^\n]+) \(([0-9]+\.[0-9]+)s\)$").unwrap());
static ENDPOINT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^arg=127\.0\.0\.1:(.*)$").unwrap());

/// The recorder's marker of the state's path.
const STATE: &str = "{state}";

/// `port` passes the decimal text of a TCP port from 1 to 65535.
fn port(digits: &str) -> Result<&str, String> {
    match digits.parse::<u16>() {
        Ok(port) if port != 0 && port.to_string() == digits => Ok(digits),
        _ => Err(format!("{digits:?} is no port")),
    }
}

impl State {
    /// `measured` checks the values of `run` that [`State::marked`] and [`State::shown`] replace
    /// with markers.
    ///
    /// # Errors
    ///
    /// `measured` returns `Err` unless standard output opens with `Evidence: ` and the state's
    /// `out`, no stream and no output other than a `.qnt` file holds [`STATE`] where the state's
    /// path holds none, each `arg=127.0.0.1:` line of a `quint.log` ends in a port, and `results.json`,
    /// where the run wrote one, holds a `date` of UTC in ISO form and for each result finite
    /// `seconds` of zero or more that the result's `PASS` line of standard output prints. A
    /// result's `port` must be null where its command holds no `--server-endpoint`. Otherwise the
    /// word behind `--server-endpoint` and an `arg=` line of the case's `quint.log` must name the
    /// port at `127.0.0.1`.
    fn measured(&self, run: &Run) -> Result<(), String> {
        let state = self.dir.to_str().expect("the state's path is text");
        if !run.stdout.starts_with(&format!("Evidence: {state}/out\n")) {
            return Err("standard output opens with another line than the evidence's".into());
        }
        let text_of = |name: &str| match run.files.get(name) {
            Some(Some(bytes)) => std::str::from_utf8(bytes)
                .map(Some)
                .map_err(|error| format!("{name}: {error}")),
            _ => Ok(None),
        };
        let streams = [
            ("standard output", &run.stdout),
            ("standard error", &run.stderr),
        ];
        let streams = streams.map(|(name, text)| (name, Some(text.as_str())));
        let texts = run.files.keys().filter(|name| !name.ends_with(".qnt"));
        let texts = texts.map(|name| text_of(name).map(|text| (name.as_str(), text)));
        for named in streams.into_iter().map(Ok).chain(texts) {
            let (name, text) = named?;
            if text.is_some_and(|text| text.contains(STATE)) && !state.contains(STATE) {
                return Err(format!("{name} holds the marker {STATE} itself"));
            }
        }
        for name in run.files.keys().filter(|name| name.ends_with("/quint.log")) {
            let log = text_of(name)?.unwrap_or_default();
            for found in ENDPOINT.captures_iter(log) {
                port(&found[1]).map_err(|error| format!("{name}: {error}"))?;
            }
        }
        let Some(record) = text_of("results.json")? else {
            return Ok(());
        };
        let record =
            json::parse_unique(record).map_err(|error| format!("results.json: {error}"))?;
        let record = object(&record)?;
        let date = text(record, "date")?;
        if !DATE.is_match(date) {
            return Err(format!("results.json: {date:?} is no UTC date"));
        }
        let mut passed = PASSED.captures_iter(&run.stdout);
        for result in array(record, "results")? {
            let result = object(result)?;
            let case = text(result, "case")?;
            let within = |error: String| format!("results.json: {case}: {error}");
            let seconds = match member(result, "seconds")? {
                Value::Float(seconds) if seconds.is_finite() && *seconds >= 0.0 => *seconds,
                other => return Err(within(format!("{other:?} is no count of seconds"))),
            };
            let printed = passed.next().ok_or_else(|| within("no PASS line".into()))?;
            if &printed[1] != case || printed[2].parse() != Ok(seconds) {
                return Err(within(format!("the PASS line is {:?}", &printed[0])));
            }
            let command = array(result, "command")?;
            let endpoint = command
                .iter()
                .position(|word| string(word) == Ok("--server-endpoint"));
            match (member(result, "port")?, endpoint) {
                (Value::Null, None) => (),
                (Value::Integer(number), Some(at)) => {
                    let number = number.to_string();
                    let address = format!("127.0.0.1:{}", port(&number).map_err(within)?);
                    if command.get(at + 1).map(string) != Some(Ok(address.as_str())) {
                        return Err(within(format!("the command's endpoint is not {address}")));
                    }
                    let log = text_of(&format!("{case}/quint.log"))?.unwrap_or_default();
                    if !log
                        .lines()
                        .any(|line| line.strip_prefix("arg=") == Some(&address))
                    {
                        return Err(within(format!("the log's endpoint is not {address}")));
                    }
                }
                (other, _) => return Err(within(format!("the port {other:?} has no endpoint"))),
            }
        }
        match passed.next() {
            Some(printed) => Err(format!("{:?} has no result", &printed[0])),
            None => Ok(()),
        }
    }
}

impl State {
    /// `marked` writes the state's path as `{state}` and a port behind `127.0.0.1:` as `{port}`,
    /// the recorder's markers.
    fn marked(&self, text: &str) -> String {
        let state = self.dir.to_str().expect("the state's path is text");
        PORT.replace_all(&text.replace(state, "{state}"), "127.0.0.1:{port}")
            .into_owned()
    }

    /// `shown` is the marked text of the output `name`. For `results.json` it also writes the
    /// recorder's markers in place of the date, each result's seconds and port, and the revision,
    /// and writes `{state}` in place of the state's path as a JSON string spells it.
    ///
    /// # Errors
    ///
    /// `shown` refuses bytes that are no UTF-8 and a record whose revision is not the tree's.
    fn shown(&self, name: &str, bytes: &[u8]) -> Result<String, String> {
        let text = std::str::from_utf8(bytes).map_err(|error| format!("{name}: {error}"))?;
        if name != "results.json" {
            return Ok(self.marked(text));
        }
        let state = self.dir.to_str().expect("the state's path is text");
        let spelled = json::text(&Value::String(state.into()));
        let spelled = spelled.trim_matches('"');
        let mut text = self.marked(&text.replace(spelled, "{state}"));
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
        if run.code != Some(row.exit) {
            let (code, exit) = (run.code, row.exit);
            return Err(format!("the exit is {code:?}, recorded {exit}"));
        }
        self.measured(run)?;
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
        let marker = self.dir.join("python-started");
        match fs::symlink_metadata(&marker) {
            Err(error) if error.kind() == ErrorKind::NotFound => (),
            Ok(_) => return Err("the run started python3".into()),
            Err(error) => return Err(format!("{}: {error}", marker.display())),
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
                (Entry::Text(text), Some(bytes)) => self.shown(name, bytes)? == *text,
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

/// Each family of [`FAMILIES`] is replayed whole: every row of its document is started and
/// compared, and the count of the rows that ran is the document's.
#[test]
fn the_tool_gives_the_script_s_exit_streams_and_files_on_every_row_of_each_family() {
    for family in &FAMILIES {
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

fn edited(rows: &mut [Value], label: &str, key: &str, edit: impl FnOnce(&mut Value)) {
    let Value::Object(row) = &mut rows[labelled(rows, label)] else {
        panic!("a row is an object");
    };
    edit(row.get_mut(key).expect("the row holds the member"));
}

fn with_member(document: &Value, label: &str, key: &str, edit: impl FnOnce(&mut Object)) -> Value {
    changed(document, |_, rows| {
        edited(rows, label, key, |member| {
            let Value::Object(member) = member else {
                panic!("{key} is an object");
            };
            edit(member);
        });
    })
}

/// `with_record` replaces every occurrence of `from` in the selected row's `results.json`. It
/// panics if the text lacks `from`.
fn with_record(document: &Value, label: &str, from: &str, to: &str) -> Value {
    with_member(document, label, "files", |files| {
        let text = string(files.get("results.json").unwrap()).unwrap();
        let altered = text.replace(from, to);
        assert_ne!(altered, text, "{label}: the record holds {from}");
        files.insert("results.json", Value::String(altered.as_str().into()));
    })
}

fn with_refusal(document: &Value, label: &str, sentence: &str) -> Value {
    changed(document, |_, rows| {
        edited(rows, label, "refusal", |refusal| {
            let Value::Array(pair) = refusal else {
                panic!("the refusal is a pair");
            };
            pair[1] = Value::String(sentence.into());
        });
    })
}

fn refusal(family: &Family, document: &Value) -> String {
    match checked(family, document) {
        Ok(_) => panic!("{}: the changed document passes", family.name),
        Err(sentence) => sentence,
    }
}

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
        let of_case = ["", "case.qnt", "quint.log", "tlc.json"].map(str::to_owned);
        let of_case = of_case.into_iter().chain([format!("{name}.qnt")]);
        let written = of_case.map(|entry| format!("{typecheck}/{entry}"));
        for file in written.chain(["results.json".to_owned()]) {
            let unrecorded = with_member(&document, &typecheck, "files", |files| {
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
        let reported = |key: &'static str, status: Value| {
            with_member(&document, &typecheck, "reports", |reports| {
                reports
                    .remove(&typecheck)
                    .expect("the row holds its report");
                let pair = vec![Value::String("".into()), status];
                reports.insert(key, Value::Array(pair));
            })
        };
        assert_eq!(
            refusal(family, &reported("a\0b", Value::Null)),
            format!("{typecheck}: \"a\\0b\" is no file name")
        );
        assert_eq!(
            refusal(family, &reported("another", Value::Null)),
            format!("{typecheck}: the row holds other reports than one for each of its cases")
        );
        let wide = with_member(&document, &typecheck, "reports", |reports| {
            let pair = vec![Value::String("".into()), Value::Integer(256u64.into())];
            reports.insert(typecheck.as_str(), Value::Array(pair));
        });
        assert_eq!(
            refusal(family, &wide),
            format!("{typecheck}: 256 is no exit status")
        );
        provenance_is_held(family, &document);
        inputs_are_held(family, &document);
    }
}

fn provenance_is_held(family: &Family, document: &Value) {
    let name = family.name;
    let head = |key: &'static str, value: &str| {
        let value = Value::String(value.into());
        refusal(
            family,
            &changed(document, |head, _| head.insert(key, value)),
        )
    };
    let recorded = object(member(object(document).unwrap(), "recorded").unwrap()).unwrap();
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
            "the rows were recorded at {}, where {COMMIT} stands",
            flipped(COMMIT)
        )
    );
    assert_eq!(
        head("python", "3.9.24"),
        format!("the rows were recorded under another Python than {PYTHON}")
    );
    assert_eq!(head("recorder", " "), "recorded.recorder is empty");
    let model = format!("{} ", text(recorded, "model").unwrap());
    assert!(head("model", &model).starts_with("recorded.model is blob "));
    for key in ["quint", "java", "launcher"] {
        let other = format!("{}exit 0\n", text(recorded, key).unwrap());
        assert_eq!(
            head(key, &other),
            format!("recorded.{key} is another text than the replay installs")
        );
    }
    for path in [
        format!("quint/{name}_check.py"),
        format!("quint/{name}.qnt"),
    ] {
        let other = changed(document, |head, _| {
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
}

fn inputs_are_held(family: &Family, document: &Value) {
    let name = family.name;
    let safety = format!("{name}-safety");
    let probe = |suffix: &str, word: &'static str| {
        let label = format!("{safety}/{suffix}");
        let other = changed(document, |_, rows| {
            edited(rows, &label, "probe", |probe| {
                *probe = Value::String(word.into())
            });
        });
        (label, refusal(family, &other))
    };
    for (suffix, word, held) in [
        ("killed", "term", "\"kill\" and None"),
        ("violated", "kill", "\"\" and Some(1)"),
        ("violated", "a\0b", "\"\" and Some(1)"),
    ] {
        let (label, sentence) = probe(suffix, word);
        assert_eq!(
            sentence,
            format!("{label}: the row starts another probe or status than {held}")
        );
    }
    let label = format!("{safety}/exit-137");
    let status = with_member(document, &label, "reports", |reports| {
        let Some(Value::Array(pair)) = reports.get_mut(&safety) else {
            panic!("the row holds its report");
        };
        pair[1] = Value::Integer(143u64.into());
    });
    assert_eq!(
        refusal(family, &status),
        format!("{label}: the row starts another probe or status than \"\" and Some(137)")
    );
    let stopped = format!("{safety}/runner-term");
    let kept = format!("{safety}/_apalache-out/");
    let cleared = with_member(document, &stopped, "files", |files| {
        files.remove(&kept).expect("the row records the directory");
    });
    assert_eq!(
        refusal(family, &cleared),
        format!("{stopped}: the row records {kept} for another end than a stopped runner's")
    );
    let rows = array(object(document).unwrap(), "rows").unwrap();
    let second = &rows[labelled(rows, &format!("{safety}/second-terminal"))];
    let report = member(object(second).unwrap(), "reports").unwrap().clone();
    let swapped = changed(document, |_, rows| {
        edited(rows, &format!("{safety}/no-marker"), "reports", |reports| {
            *reports = report
        });
    });
    let sentence = refusal(family, &swapped);
    let opening = format!("{name}: the rows' labels, probes and reports have the digest ");
    assert!(sentence.starts_with(&opening), "{sentence}");
    assert!(
        sentence.ends_with(&format!(", where {} stands", family.inputs)),
        "{sentence}"
    );
}

#[test]
fn an_altered_verdict_a_removed_refusal_row_and_an_unwritten_output_each_fail_the_replay() {
    let family = &FAMILIES[0];
    let document = parsed(family);
    let corpus = checked(family, &document).expect("the document is the family's corpus");
    let state = State::new(&corpus);
    let (safety, violated) = ("custody-safety", "custody-safety/violated");
    for label in [safety, violated] {
        assert_eq!(replay(&corpus, &state, Some(label)), Ok(1), "{label}");
    }
    assert_eq!(
        replay(&corpus, &state, Some("custody-absent")),
        Err("the replay executed no row".into())
    );
    let dynamic = [
        (
            safety,
            with_record(
                &document,
                safety,
                r#""returncode": 0"#,
                r#""returncode": 1"#,
            ),
        ),
        (
            safety,
            with_record(
                &document,
                safety,
                r#""complete": true"#,
                r#""complete": false"#,
            ),
        ),
        (
            violated,
            with_record(&document, violated, "(exit 1)", "(exit 0)"),
        ),
    ];
    for (label, altered) in &dynamic {
        let corpus = checked(family, altered).expect("the altered record passes the head's check");
        assert_eq!(
            replay(&corpus, &state, Some(label)),
            Err(format!("{label}: the output results.json differs"))
        );
    }
    let absent = with_member(&document, safety, "files", |files| {
        files.insert("custody-safety/absent.log", Value::String("".into()));
    });
    let corpus_absent = checked(family, &absent).expect("the added file passes the head's check");
    assert_eq!(
        replay(&corpus_absent, &state, Some(safety)),
        Err(format!(
            "{safety}: the output custody-safety/absent.log is missing"
        ))
    );
    let exit = changed(&document, |_, rows| {
        edited(rows, safety, "exit", |exit| {
            *exit = Value::Integer(1u64.into())
        });
    });
    assert_eq!(
        refusal(family, &exit),
        "custody-safety: the row records no passing start"
    );
    let verdict = with_refusal(
        &document,
        violated,
        &format!("custody-safety: {OK} (exit 0)"),
    );
    assert_eq!(
        refusal(family, &verdict),
        format!(
            "{violated}: the row records another end than exit 1 with RuntimeError: custody-safety: {OK} (exit 1)"
        )
    );
    let unreached = "custody-reach-witnessSent/unreached";
    let at = labelled(
        array(object(&document).unwrap(), "rows").unwrap(),
        unreached,
    );
    let next = corpus.rows[at + 1].label;
    let removed = changed(&document, |_, rows| drop(rows.remove(at)));
    assert_eq!(
        refusal(family, &removed),
        format!("custody: row {at} is {next}, where {unreached} stands")
    );
    replay(&corpus, &state, Some(unreached)).expect("the unchanged refusal row passes");
}

fn row_of<'a>(corpus: &'a Corpus<'a>, label: &str) -> &'a Row<'a> {
    let found = corpus.rows.iter().find(|row| row.label == label);
    found.unwrap_or_else(|| panic!("the corpus holds the row {label}"))
}

fn refused(state: &State, row: &Row<'_>, run: &Run, change: impl FnOnce(&mut Run)) -> String {
    let mut changed = run.clone();
    change(&mut changed);
    match state.compared(row, &changed) {
        Ok(()) => panic!("{}: the changed run passes", row.label),
        Err(sentence) => sentence,
    }
}

fn rewritten(run: &mut Run, name: &str, from: &str, to: &str) {
    let Some(Some(bytes)) = run.files.get_mut(name) else {
        panic!("the run wrote {name}");
    };
    let text = String::from_utf8(bytes.clone()).expect("the output is UTF-8");
    assert_eq!(text.matches(from).count(), 1, "{name} holds {from} once");
    *bytes = text.replace(from, to).into_bytes();
}

#[test]
fn each_comparison_of_a_run_refuses_a_change_of_what_it_compares() {
    let family = &FAMILIES[0];
    let document = parsed(family);
    let corpus = checked(family, &document).expect("the document is the family's corpus");
    let state = State::new(&corpus);
    let safety = "custody-safety";
    let row = row_of(&corpus, safety);
    let run = state.start(row).expect("the row starts");
    assert_eq!(state.compared(row, &run), Ok(()));
    let said_of = |change: &dyn Fn(&mut Run)| refused(&state, row, &run, change);
    assert_eq!(
        said_of(&|run| run.code = Some(3)),
        "the exit is Some(3), recorded 0"
    );
    let said = said_of(&|run| run.stdout = run.stdout.replace("All 1 ", "All 2 "));
    assert!(said.starts_with("standard output differs: "), "{said}");
    let said = said_of(&|run| run.stderr.push_str("a line\n"));
    assert!(said.starts_with("standard error differs: "), "{said}");
    let directory = state.dir.to_str().unwrap().to_owned();
    assert_eq!(
        said_of(&|run| run.stdout = run.stdout.replacen(&directory, "{state}", 1)),
        "standard output opens with another line than the evidence's"
    );
    let working = format!("cwd={directory}/out/{safety}\n");
    assert_eq!(
        said_of(&|run| {
            let marked = format!("cwd={{state}}/out/{safety}\n");
            rewritten(run, &format!("{safety}/quint.log"), &working, &marked)
        }),
        format!("{safety}/quint.log holds the marker {{state}} itself")
    );
    let record = String::from_utf8(run.files["results.json"].clone().unwrap()).unwrap();
    let held = |pattern: &str| {
        let found = Regex::new(pattern).unwrap().captures(&record);
        found.expect("the record holds the member")[1].to_owned()
    };
    let (port, seconds) = (held(r#""port": ([0-9]+)"#), held(r#""seconds": ([0-9.]+)"#));
    let (port_member, seconds_member) = (
        format!("\"port\": {port}"),
        format!("\"seconds\": {seconds}"),
    );
    let record_with = |from: &str, to: &str| {
        let (from, to) = (from.to_owned(), to.to_owned());
        said_of(&move |run| rewritten(run, "results.json", &from, &to))
    };
    let other = if port == "1024" { "1025" } else { "1024" };
    assert_eq!(
        record_with(&port_member, &format!("\"port\": {other}")),
        format!("results.json: {safety}: the command's endpoint is not 127.0.0.1:{other}")
    );
    assert_eq!(
        record_with(&port_member, "\"port\": 0"),
        format!("results.json: {safety}: \"0\" is no port")
    );
    assert_eq!(
        record_with(&port_member, "\"port\": null"),
        format!("results.json: {safety}: the port Null has no endpoint")
    );
    let said = record_with(&seconds_member, "\"seconds\": -1.0");
    assert!(said.ends_with(" is no count of seconds"), "{said}");
    let said = record_with(&seconds_member, "\"seconds\": \"{seconds}\"");
    assert!(said.ends_with(" is no count of seconds"), "{said}");
    let said = record_with(&seconds_member, &format!("\"seconds\": 1{seconds}"));
    let opening = format!("results.json: {safety}: the PASS line is ");
    assert!(said.starts_with(&opening), "{said}");
    let date = format!("\"date\": \"{}\"", held(r#""date": "([^"]+)""#));
    let said = record_with(&date, "\"date\": \"{date}\"");
    assert!(said.ends_with(" is no UTC date"), "{said}");
    let log = format!("{safety}/quint.log");
    let endpoint = format!("arg=127.0.0.1:{port}\n");
    let log_with = |to: &'static str| said_of(&|run| rewritten(run, &log, &endpoint, to));
    assert_eq!(
        log_with("arg=127.0.0.1:{port}\n"),
        format!("{log}: \"{{port}}\" is no port")
    );
    assert_eq!(
        log_with("arg=127.0.0.1:1\n"),
        format!("results.json: {safety}: the log's endpoint is not 127.0.0.1:{port}")
    );
    let instance = format!("{safety}/case.qnt");
    let said = said_of(&|run| {
        run.files
            .get_mut(&instance)
            .unwrap()
            .as_mut()
            .unwrap()
            .push(b'\n')
    });
    assert_eq!(said, format!("the output {instance} differs"));
    let said = said_of(&|run| drop(run.files.insert(format!("{safety}/more.log"), Some(vec![]))));
    assert_eq!(
        said,
        format!("the output {safety}/more.log is not recorded")
    );
    let said = said_of(&|run| drop(run.files.remove(&format!("{safety}/tlc.json"))));
    assert_eq!(said, format!("the output {safety}/tlc.json is missing"));
    let marker = state.dir.join("python-started");
    std::os::unix::fs::symlink("no-such-entry", &marker).expect("the marker is planted");
    assert_eq!(
        state.compared(row, &run),
        Err("the run started python3".into())
    );
    fs::remove_file(&marker).expect("the marker is removed");
    assert_eq!(state.compared(row, &run), Ok(()));
    let every = row_of(&corpus, "custody/every-case");
    let run = state.start(every).expect("the row starts");
    assert_eq!(state.compared(every, &run), Ok(()));
    let log = "custody-typecheck/quint.log";
    assert!(matches!(every.files[log], Entry::Digest(_)));
    let said = refused(&state, every, &run, |run| {
        run.files
            .get_mut(log)
            .unwrap()
            .as_mut()
            .unwrap()
            .push(b'\n')
    });
    assert_eq!(said, format!("the output {log} differs"));
}

#[test]
fn a_state_path_that_json_spells_with_escapes_is_marked_in_the_record() {
    let family = &FAMILIES[0];
    let document = parsed(family);
    let corpus = checked(family, &document).expect("the document is the family's corpus");
    let state = State::named(&corpus, "quint-replay-custody-\"\u{e9}-");
    let path = state.dir.to_str().unwrap();
    assert_ne!(
        json::text(&Value::String(path.into())),
        format!("\"{path}\"")
    );
    for label in ["custody-safety", "custody-safety/violated"] {
        assert_eq!(replay(&corpus, &state, Some(label)), Ok(1), "{label}");
    }
    let row = row_of(&corpus, "custody-safety");
    let run = state.start(row).expect("the row starts");
    let said = refused(&state, row, &run, |run| {
        rewritten(run, "results.json", "/tlc.json\"", "/tlc.jso\"")
    });
    assert_eq!(said, "the output results.json differs");
}

fn form(case: &Object) -> (Option<usize>, bool) {
    let steps = array(case, "recipe").unwrap().len();
    let mutated = !array(case, "mutations").unwrap().is_empty();
    let violation = text(case, "expected").unwrap() == "violation";
    let kind = match (
        text(case, "command").unwrap(),
        violation,
        steps > 0,
        mutated,
    ) {
        ("typecheck", ..) => Some(Kind::Typecheck),
        (_, false, ..) if steps == 0 => Some(Kind::Safety),
        (_, false, ..) => Some(Kind::Run),
        (_, true, false, false) => Some(Kind::Reach),
        (_, true, true, false) => Some(Kind::Reached),
        (_, true, true, true) => Some(Kind::Mutant),
        (_, true, false, true) => None,
    };
    (kind.map(|kind| kind as usize), mutated && steps >= 2)
}

fn declaration(family: &Family, change: impl FnOnce(&mut Vec<Value>)) -> String {
    let Ok(Value::Object(mut document)) = json::parse_unique(family.declared) else {
        panic!("the declared recording is an object");
    };
    let Some(Value::Array(mut cases)) = document.remove("cases") else {
        panic!("the declared recording holds cases");
    };
    change(&mut cases);
    document.insert("cases", Value::Array(cases));
    json::text(&Value::Object(document))
}

#[test]
fn a_declaration_without_a_case_of_a_form_or_with_an_unknown_word_is_refused() {
    let family = &FAMILIES[0];
    let lacks = |keep: &dyn Fn(&Object) -> bool| {
        let text = declaration(family, |cases| {
            cases.retain(|case| keep(object(case).unwrap()));
        });
        declared("custody", &text).map(|_| ()).unwrap_err()
    };
    for kind in 0..KINDS - 1 {
        assert_eq!(
            lacks(&|case| form(case).0 != Some(kind)),
            "custody: a form declares no case",
            "{kind}"
        );
    }
    assert_eq!(
        lacks(&|case| !form(case).1),
        "custody: a form declares no case"
    );
    let word = |name: &'static str, key: &'static str, value: Value| {
        let text = declaration(family, |cases| {
            let found = cases.iter_mut().find(|case| match case {
                Value::Object(case) => text(case, "name") == Ok(name),
                _ => false,
            });
            let Some(Value::Object(case)) = found else {
                panic!("the family declares {name}");
            };
            case.insert(key, value);
        });
        declared("custody", &text).map(|_| ()).unwrap_err()
    };
    let mutant = "custody-mutant-DeviceHeldStaysCharged";
    let wrong = Value::Array(vec![Value::Integer(1u64.into())]);
    for (name, key, value, sentence) in [
        (
            "custody-safety",
            "command",
            Value::String("simulate".into()),
            "simulate is no command of a row",
        ),
        (
            "custody-safety",
            "expected",
            Value::String("okay".into()),
            "okay is no expectation",
        ),
        (
            mutant,
            "expected",
            Value::String("ok".into()),
            "the case has a form no probe names",
        ),
        (
            mutant,
            "recipe",
            wrong.clone(),
            "a step of the recipe is no text",
        ),
        (mutant, "mutations", wrong, "a mutation is no pair"),
    ] {
        assert_eq!(word(name, key, value), format!("{name}: {sentence}"));
    }
    let marklog = &FAMILIES[2];
    let text = declaration(marklog, |cases| {
        cases.retain(|case| form(object(case).unwrap()).0.is_some());
    });
    let (_, declared) = declared("marklog", &text).expect("a family may declare no such mutant");
    assert_eq!(declared.bare, None);
    assert_eq!(declared.probes().count(), PROBES.len());
}

#[test]
fn a_family_with_a_mutant_without_a_recipe_holds_two_more_refusing_rows_on_it() {
    for family in &FAMILIES {
        let (_, declared) =
            declared(family.name, family.declared).expect("the family's cases are declared");
        let (wanted, probes) = match family.name {
            "marklog" => (Some("marklog-mutant-two-new-marks-in-place"), 34),
            _ => (None, 32),
        };
        assert_eq!(declared.bare.as_deref(), wanted, "{}", family.name);
        assert_eq!(declared.probes().count(), probes, "{}", family.name);
    }
    let family = &FAMILIES[2];
    let document = parsed(family);
    let corpus = checked(family, &document).expect("the document is the family's corpus");
    let state = State::new(&corpus);
    let case = "marklog-mutant-two-new-marks-in-place";
    let (survives, initial) = (format!("{case}/survives"), format!("{case}/initial"));
    let (survives, initial) = (survives.as_str(), initial.as_str());
    for label in [survives, initial] {
        assert_eq!(replay(&corpus, &state, Some(label)), Ok(1), "{label}");
    }
    let at = labelled(array(object(&document).unwrap(), "rows").unwrap(), survives);
    assert_eq!(at + 2, family.rows);
    let removed = changed(&document, |_, rows| drop(rows.remove(at)));
    assert_eq!(
        refusal(family, &removed),
        format!("marklog: row {at} is {initial}, where {survives} stands")
    );
    let verdict = with_refusal(
        &document,
        survives,
        &format!("{case}: {VIOLATION} (exit 1)"),
    );
    assert_eq!(
        refusal(family, &verdict),
        format!(
            "{survives}: the row records another end than exit 1 with RuntimeError: {case}: {VIOLATION} (exit 0)"
        )
    );
    let record = with_record(&document, survives, "(exit 0)", "(exit 1)");
    let altered = checked(family, &record).expect("the altered record passes the head's check");
    assert_eq!(
        replay(&altered, &state, Some(survives)),
        Err(format!("{survives}: the output results.json differs"))
    );
}

/// The families of `tests/quint_replay/`, `tests/quint_replay_1555/`, `tests/quint_replay_reclaim/`,
/// `tests/quint_replay_report/` and `tests/quint_starts/`, which stand beside this module, then the
/// families whose replay is a file of `tests/` named `quint_<family>_replay.rs` or
/// `quint_<family>_cli.rs`. Two more files compare the native CLI's runs with a recording:
/// `crates/kestrike-tools/tests/standbys_replay.rs` for standbys, against
/// `standbys/native_recorded.json`, and `crates/kestrike-tools/tests/quint_suffix.rs` for suffix,
/// against `suffix_run_recorded.json`. The creation writer's replay is
/// `crates/kestrike-tools/tests/fixture_writers.rs`.
const BESIDE: [&str; 36] = [
    "burst",
    "gate",
    "grace",
    "lookup",
    "episode",
    "identity",
    "parked",
    "reclaim",
    "register",
    "settle",
    "watchdog",
    "report",
    "saturation",
    "watermark",
    "window",
    "allowance",
    "board",
    "capture",
    "claims",
    "coverage",
    "extent",
    "fill",
    "join",
    "keyops",
    "mint",
    "overlap",
    "pool",
    "prefix",
    "preserve",
    "put",
    "read",
    "tenure",
    "visit",
    "standbys",
    "suffix",
    "creation",
];

#[test]
fn each_family_of_the_run_table_has_its_replay_here_or_beside() {
    let mut replayed: Vec<&str> = FAMILIES.iter().map(|family| family.name).collect();
    replayed.extend(BESIDE);
    replayed.sort_unstable();
    let mut table = RUN_TABLE.to_vec();
    table.sort_unstable();
    assert_eq!(replayed, table);
}
