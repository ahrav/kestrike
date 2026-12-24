#![cfg(target_os = "linux")]
//! This module compares `judge-quint` command output with recorded runs of the Python judge it
//! replaces.
//!
//! `judge_quint_replay_recorded.json` holds one row for each recorded start: the word, its arguments
//! and environment, the files of a fresh directory, the exit status, both streams and every file the
//! start made or changed. Each replay case recreates the row's directory, launches this executable
//! to run `judge-quint` ([`judge_command`]), and compares the exit status, streams and file changes
//! with the recording. The replay expands fixture tokens before launch and normalizes the captured
//! output.
//!
//! A start writes the judge's two streams to its own standard output and standard error, so
//! [`bounded`] reads them under its limit on a child's output. On standard output, [`PREAMBLE`]
//! precedes the judge's bytes, and [`judged`] skips that prefix.
//!
//! [`document`] refuses a document recorded from another commit or blob and a row without one of
//! its outputs. [`replayed`] refuses rows whose per-word counts or ordered `<word> <name>` digest
//! differ from [`ROWS`] or [`NAMES`], respectively, and a word with zero replayed rows. The replay
//! prints a message and skips a `properties` row when the checkout's model digest differs from the
//! recorded digest.
//!
//! Every other row is compared strictly, so a change that moves the registry's cases removes the
//! rows that rest on them in the same change and names them with the reason. [`MOVED`] names the
//! rows that left that way.
//!
//! A family listed in `tests/quint_starts/born_in_rust.json` adds cases and preserves every recorded
//! row: [`started`] runs each row on evidence that also holds those cases, and [`historical`] maps each
//! output back to the recorded form.
//!
//! Stream and changed-file comparisons use normalized text decoded as UTF-8 with replacement.
//! For inline records, [`incidental`] also normalizes usage blocks, program prefixes and OS-error
//! text on both sides. Digest records compare the length and SHA-256 of normalized text before
//! the incidental step.
//!
//! [`RETIRED`] lists the row names that [`replayed`] skips. Retire a row when `judge-quint`
//! intentionally changes its expected result, and document why.
//!
//! Where the checkout's registry declares a case that neither the recorded fixture nor a listed
//! family holds, [`started`] makes each row's files from the enlarged fixture as [`completed`]: with
//! a made result of that case,
//! which this module builds from the runner's declaration of the case. No start recorded a made
//! result, the document holds nothing of one, and it is no evidence of a model run or of a lane.
//! [`started`] returns the tool's end without what the made cases add to it
//! ([`Completed::taken_out`]), so each row's comparison holds for every other line of the end.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{Read, Write};
use std::ops::Range;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

use rustix::fs::{AtFlags, FileType, Mode, OFlags, mkdirat, openat, statat, symlinkat};

use kestrike_tools::environ::Environ;
use kestrike_tools::json::Integer;
use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::judge_quint::{
    model_digests, model_files, run_declared, shard_manifest, with_judge,
};
use kestrike_tools::paths::single;
use kestrike_tools::python::hexdigest;
use kestrike_tools::quint_check::DISPATCH;
use kestrike_tools::quint_check::{Case, CaseFields, Command as Form, Expected, LoadedCases};
use kestrike_tools::stream::catch_file_size_signal;

use crate::paths::tests::Scratch;
use crate::quint_replay_report::swept;
use crate::restart::{Start as Token, bounded, started_again, without_token_with};
use crate::scratch_support::scratch_root;

/// `COMMIT` identifies the source commit for the recorded rows.
const COMMIT: &str = "4494d456b96cb52fcb07f995ac13388bd4719ed1";
/// `BLOB` identifies the script blob at that commit.
const BLOB: &str = "e3587bee08aafa337d0784ca114dd9bfb4770ab1";
/// [`overlay`] requires exactly one line of the head's program to match `CLEAN`.
const CLEAN: &str = r#"assert git("status", "--porcelain", "--untracked-files=all") == "", "the worktree holds a change""#;
/// [`overlay`] requires `over.step` to be `STEP`.
const STEP: &str = "step 5 of command";
const PROGRAM: &str = "8716b177cb4cca25d6ba31270a1aac710f45657b6a426ea8ec9f8f68728702bb";

/// `ROWS` pairs each word with the count of rows the document holds for it. The word `outcomes`
/// held one row, which [`MOVED`] names.
const ROWS: [(&str, usize); 5] = [
    ("shard", 5),
    ("judge", 70),
    ("pins", 70),
    ("derive", 68),
    ("properties", 48),
];

/// [`held`] compares `NAMES` with the SHA-256 hex digest of the document's `<word> <name>` lines,
/// one per row in document order.
const NAMES: &str = "03aa575bf585a7656987fcd792660b042cdd208bb5d0fa7d5d6af37eba92ae2c";

/// `MOVED` names the rows, recorded at [`COMMIT`], that the document held and holds no longer. Each
/// rested on the set of cases the registry named when it was recorded, and left in the change that
/// gave the capture family its replay case, `capture-replay`, which that set lacks.
/// `shard_1_lists_its_cases` held the listing of the shard the new case joins, and
/// `the_runner_s_cases_stand_with_their_outcomes`, the one row of the word `outcomes`, held every
/// case with its outcome. Each other name stood once for each of `judge`, `pins` and `derive`, over
/// evidence recorded for that set, on which the tool's output under the registry's present cases is
/// no longer the recorded one: a shard's evidence names the cases of its recorded command, and a
/// whole run's holds no result for the new case.
const MOVED: [&str; 17] = [
    "shard_1_lists_its_cases",
    "the_runner_s_cases_stand_with_their_outcomes",
    "a_case_without_its_files_is_a_tool_failure",
    "a_case_without_its_log_is_a_mismatch",
    "a_loop_on_a_case_that_declares_none_is_a_mismatch",
    "a_missing_case_is_a_tool_failure",
    "a_negative_time_is_malformed_evidence",
    "a_repeated_case_is_a_tool_failure",
    "a_retained_input_that_differs_is_a_tool_failure",
    "a_summary_other_than_the_log_s_is_a_mismatch",
    "a_time_that_is_no_number_is_malformed_evidence",
    "a_tlc_case_without_a_port_is_a_mismatch",
    "an_exit_status_against_the_outcome_is_a_mismatch",
    "an_exit_status_that_is_no_integer_is_a_mismatch",
    "an_extra_case_is_a_tool_failure",
    "another_command_is_a_mismatch",
    "other_inputs_are_a_tool_failure",
];

/// `LANE` lists the lane's file names in an evidence directory and in a shard's directory.
const LANE: [&str; 9] = [
    "identity.json",
    "pins.txt",
    "quint-shards.json",
    "quint.argv",
    "quint.exit",
    "quint.txt",
    "receipt.json",
    "report.json",
    "results.json",
];

/// A start takes the variables of `RUN_VARIABLES` from its row alone.
const RUN_VARIABLES: [&str; 4] = [
    "GITHUB_RUN_ID",
    "GITHUB_RUN_ATTEMPT",
    "GITHUB_JOB",
    "QUINT_HOST_RUN",
];

/// The replay copies the variables of `KEPT` from the test process to the CLI when set. The CLI
/// finds the `git` executable on `PATH`, and Git reads its user configuration under `HOME`.
const KEPT: [&str; 2] = ["PATH", "HOME"];

const PROFILE: &str = "LLVM_PROFILE_FILE";

/// Time allowed to run one row or list the cases, including capture of both streams.
const WITHIN: Duration = Duration::from_secs(1800);

/// `STARTS` caps the starts one case runs at one time, where the host has that many processors.
const STARTS: usize = 7;

/// `APART` marks a process that [`apart`] started to run one case of this module.
const APART: &str = "KESTRIKE_TOOLS_JUDGE_QUINT_REPLAY_APART";

/// `CASE` bounds one case in a process of its own.
const CASE: Duration = Duration::from_secs(3600);

const REGISTRY: &str = "verification/quint/expected.json";
const REGISTRY_SHA256: &str = "69fa149a902c3e443e55b3a9179be5e51b33656d76741cbaae8f01836350c70b";
/// `QUINT_INSTALL` is the registry's `quint.install` digest for the recorded rows.
const QUINT_INSTALL: &str = "7e5d51b424ed8be7f29b2d930374c3b55a530a6869efca9b1f8ddec9a2fb6754";
const ENTRIES_SHA256: &str = "029565fb065d13053a84652716c03142dfb4e91775cecdea580e81f8990f019e";
/// `LOSS_MODEL` is the loss model's path and the blob it held in the tree the rows were recorded
/// from, where it stood beside the paths of `over`.
const LOSS_MODEL: (&str, &str) = ("quint/loss.qnt", "5f3e877efa59bdb0665177218468ee5906710bfe");
/// `LOSS_CHECK` is the loss check program's path and the blob it held in that tree: the base's
/// text with the declarations of `crates/kestrike-tools/src/quint_check/loss.rs` entered by hand.
const LOSS_CHECK: (&str, &str) = (
    "quint/loss_check.py",
    "76a934693b1a5ae78efe630ce1db6a42faab1dd9",
);
/// `LOSS_TRACES` is the directory of the loss model's traces and their count in that tree.
const LOSS_TRACES: (&str, usize) = ("crates/kestrike/src/failover/loss_replay_fixtures", 118);
/// `WATCHDOG_MODEL` pins the watchdog model's path and its Git blob id in the tree that produced
/// the recorded rows.
const WATCHDOG_MODEL: (&str, &str) = (
    "quint/watchdog.qnt",
    "76873b88e32a582ee74a9b265feea7cbe1fb9e0c",
);
/// `WATCHDOG_CHECK` pins the watchdog check program's path and its Git blob id in the tree that
/// produced the recorded rows. The pinned program combines the base commit's text with the
/// outcome that `crates/kestrike-tools/src/quint_check/watchdog.rs` specifies for
/// `watchdog-run-disarm-then-rearm`.
const WATCHDOG_CHECK: (&str, &str) = (
    "quint/watchdog_check.py",
    "e491ed9b9625f644b940f4b9d7ef3012a08eff6b",
);
/// `SESSION_MODEL` pins the session model's path and its Git blob id in the tree that produced the
/// recorded rows.
const SESSION_MODEL: (&str, &str) = (
    "quint/session.qnt",
    "1f9be188ed7f3906c001d8d31a7858a497e6644c",
);
/// `SESSION_RUNNER` pins the runner's path and its Git blob id in the tree that produced the
/// recorded rows: the base's text with the mutation of `mutant-ready-skips-pending` and the least
/// trace of each reach witness, as `crates/kestrike-tools/src/quint_check/session_cases.rs`
/// declares them.
const SESSION_RUNNER: (&str, &str) = ("quint/check.py", "6f1c51c4fe3720e2637ba48f1b791bc8d6d6df70");
const RECORDED: &str = "tests/judge_quint_replay_recorded.json";
const RECORDED_SHA256: &str = "0b398d57b7dbbbd6e9dadce02154368fc8c6dba2ca20d0e9c89cd10bfab8961f";

const START: &str = "KESTRIKE_TOOLS_JUDGE_QUINT_REPLAY_START_";

const PREAMBLE: &str = "\nrunning 1 test\n";

const STACK: usize = 8 << 20;

#[derive(Debug, PartialEq)]
enum Held {
    Text(String),
    /// A stream or a file of more than the document's limit: its length in bytes and its SHA-256.
    Digest {
        bytes: usize,
        sha256: String,
    },
}

#[derive(Debug)]
struct Row {
    word: String,
    name: String,
    arguments: Vec<String>,
    /// The start's working directory is the checkout's top, or else the row's directory.
    at_top: bool,
    environment: Vec<(String, String)>,
    /// The row gives no revision, so its outputs hold the checkout's HEAD.
    head: bool,
    /// A `properties` row's model path and the SHA-256 of the model it was recorded from.
    model: Option<(String, String)>,
    derived: Vec<(String, String)>,
    status: i32,
    stdout: Held,
    stderr: Held,
    written: BTreeMap<String, Held>,
}

/// One case of the runner: its name, its shard, whether it declares a violation, its port, and
/// its places in the fixture's `commands`, `tails` and `logs`.
#[derive(Clone, Debug)]
struct Made {
    name: String,
    shard: usize,
    violation: bool,
    port: Option<String>,
    command: usize,
    tail: usize,
    log: usize,
}

#[derive(Clone, Debug)]
struct Fixture {
    commands: Vec<String>,
    tails: Vec<String>,
    logs: Vec<String>,
    cases: Vec<Made>,
}

#[derive(Debug)]
struct Document {
    fixture: Fixture,
    /// The files of a row's directory, by the row's name.
    files: HashMap<String, Vec<Value>>,
    rows: Vec<Row>,
}

fn member<'a>(object: &'a Object, name: &str, of: &str) -> Result<&'a Value, String> {
    object
        .get(name)
        .ok_or_else(|| format!("{of} holds no {name}"))
}

fn object_of<'a>(value: &'a Value, of: &str) -> Result<&'a Object, String> {
    match value {
        Value::Object(object) => Ok(object),
        _ => Err(format!("{of} is no object")),
    }
}

fn items_of<'a>(value: &'a Value, of: &str) -> Result<&'a [Value], String> {
    match value {
        Value::Array(items) => Ok(items),
        _ => Err(format!("{of} is no array")),
    }
}

fn text_of(value: &Value, of: &str) -> Result<String, String> {
    match value {
        Value::String(text) => text
            .to_str()
            .map(str::to_owned)
            .ok_or_else(|| format!("{of} is no UTF-8 text")),
        _ => Err(format!("{of} is no text")),
    }
}

fn count_of(value: &Value, of: &str) -> Result<usize, String> {
    match value {
        Value::Integer(count) => count
            .to_string()
            .parse()
            .map_err(|_| format!("{of} is no count")),
        _ => Err(format!("{of} is no count")),
    }
}

fn texts_of(value: &Value, of: &str) -> Result<Vec<String>, String> {
    items_of(value, of)?
        .iter()
        .map(|item| text_of(item, of))
        .collect()
}

fn pairs_of(value: &Value, of: &str) -> Result<Vec<(String, String)>, String> {
    object_of(value, of)?
        .iter()
        .map(|(name, value)| Ok((name.to_string(), text_of(value, of)?)))
        .collect()
}

/// `held_of` reads a stored stream or file. A stored text holds `<shared:N>` in the place of each
/// occurrence of the N-th text of `shared`, which `held_of` puts back.
fn held_of(value: &Value, shared: &[String], of: &str) -> Result<Held, String> {
    match value {
        Value::String(_) => {
            let mut text = text_of(value, of)?;
            for (at, whole) in shared.iter().enumerate() {
                text = text.replace(&format!("<shared:{at}>"), whole);
            }
            Ok(Held::Text(text))
        }
        Value::Object(digest) => Ok(Held::Digest {
            bytes: count_of(member(digest, "bytes", of)?, of)?,
            sha256: text_of(member(digest, "sha256", of)?, of)?,
        }),
        _ => Err(format!("{of} is neither a text nor a digest")),
    }
}

/// `model_of` returns the validated `(path, sha256)` pair from `row["model"]`.
fn model_of(
    row: &Object,
    word: &str,
    arguments: &[String],
    stdout: &Held,
    of: &str,
) -> Result<Option<(String, String)>, String> {
    let printed = match stdout {
        Held::Text(text) if word == "properties" => match json::parse(text) {
            Ok(Value::Object(printed)) => match printed.get("sha256") {
                Some(digest) => Some(text_of(digest, of)?),
                None => None,
            },
            _ => None,
        },
        _ => None,
    };
    let Some(model) = row.get("model") else {
        return match printed {
            Some(_) => Err(format!("{of} prints a model's digest and holds no model")),
            None => Ok(None),
        };
    };
    if word != "properties" {
        return Err(format!(
            "{of} holds a model, which a row of properties alone holds"
        ));
    }
    let model = object_of(model, of)?;
    let path = text_of(member(model, "path", of)?, of)?;
    let sha256 = text_of(member(model, "sha256", of)?, of)?;
    if model.len() != 2 {
        return Err(format!(
            "{of} holds a model of other members than its path and its digest"
        ));
    }
    let [_, name] = arguments else {
        return Err(format!("{of} holds other arguments than one model"));
    };
    if !single(OsStr::new(name)) {
        return Err(format!(
            "{of} names the model {name:?}, which is no file name"
        ));
    }
    if path != format!("quint/{name}") {
        return Err(format!(
            "{of} names the model {path}, and its argument quint/{name}"
        ));
    }
    let hexadecimal = sha256.len() == 64
        && sha256
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
    if !hexadecimal || printed.as_deref() != Some(sha256.as_str()) {
        return Err(format!(
            "{of} holds the model digest {sha256:?}, which its recorded output does not print"
        ));
    }
    Ok(Some((path, sha256)))
}

fn row_of(value: &Value, shared: &[String]) -> Result<Row, String> {
    let row = object_of(value, "a row")?;
    let word = text_of(member(row, "word", "a row")?, "a row's word")?;
    let name = text_of(member(row, "name", "a row")?, "a row's name")?;
    let of = format!("the row {word} {name}");
    let status = match member(row, "status", &of)? {
        Value::Integer(status) => status
            .to_string()
            .parse()
            .map_err(|_| format!("{of} holds a status that is no exit status"))?,
        _ => return Err(format!("{of} holds a status that is no exit status")),
    };
    let written = object_of(member(row, "written", &of)?, &of)?
        .iter()
        .map(|(path, held)| Ok((path.to_string(), held_of(held, shared, &of)?)))
        .collect::<Result<_, String>>()?;
    let arguments = texts_of(member(row, "arguments", &of)?, &of)?;
    let stdout = held_of(member(row, "stdout", &of)?, shared, &of)?;
    let model = model_of(row, &word, &arguments, &stdout, &of)?;
    let environment = pairs_of(member(row, "environment", &of)?, &of)?;
    let own = |name: &str| name.starts_with(START) || name == PROFILE || KEPT.contains(&name);
    if let Some((name, _)) = environment.iter().find(|(name, _)| own(name)) {
        return Err(format!(
            "{of} sets {name}, a variable of the replay's own start"
        ));
    }
    let at_top = match text_of(member(row, "directory", &of)?, &of)?.as_str() {
        "checkout" => true,
        "scratch" => false,
        other => {
            return Err(format!(
                "{of} starts in {other:?}, which is neither checkout nor scratch"
            ));
        }
    };
    let head = match row.get("head") {
        None => false,
        Some(Value::Bool(true)) => true,
        Some(_) => return Err(format!("{of} holds a head other than true")),
    };
    Ok(Row {
        arguments,
        at_top,
        environment,
        head,
        model,
        derived: match row.get("derived") {
            Some(derived) => pairs_of(derived, &of)?,
            None => Vec::new(),
        },
        status,
        stdout,
        stderr: held_of(member(row, "stderr", &of)?, shared, &of)?,
        written,
        word,
        name,
    })
}

fn fixture_of(value: &Value) -> Result<Fixture, String> {
    let of = "the fixture";
    let fixture = object_of(value, of)?;
    let cases = items_of(member(fixture, "cases", of)?, of)?
        .iter()
        .map(|case| match items_of(case, of)? {
            [name, shard, violation, port, command, tail, log] => Ok(Made {
                name: text_of(name, of)?,
                shard: count_of(shard, of)?,
                violation: match count_of(violation, of)? {
                    0 => false,
                    1 => true,
                    _ => {
                        return Err(format!(
                            "{of} holds a case whose violation is neither 0 nor 1"
                        ));
                    }
                },
                port: match port {
                    Value::Null => None,
                    port => Some(count_of(port, of)?.to_string()),
                },
                command: count_of(command, of)?,
                tail: count_of(tail, of)?,
                log: count_of(log, of)?,
            }),
            _ => Err(format!("{of} holds a case of another form")),
        })
        .collect::<Result<Vec<Made>, String>>()?;
    let commands = texts_of(member(fixture, "commands", of)?, of)?;
    let tails = texts_of(member(fixture, "tails", of)?, of)?;
    let logs = texts_of(member(fixture, "logs", of)?, of)?;
    for case in &cases {
        let name = &case.name;
        if !single(OsStr::new(name)) {
            return Err(format!(
                "{of} holds the case {name:?}, which is no file name"
            ));
        }
        if !kestrike_tools::judge_quint::SHARDS.contains(&case.shard) {
            return Err(format!(
                "{of} holds the case {name} of the shard {}, which is no shard",
                case.shard
            ));
        }
        for (place, table, length) in [
            (case.command, "commands", commands.len()),
            (case.tail, "tails", tails.len()),
            (case.log, "logs", logs.len()),
        ] {
            if place >= length {
                return Err(format!(
                    "{of} holds the case {name}, which names the place {place} of {table}, past its end"
                ));
            }
        }
    }
    Ok(Fixture {
        commands,
        tails,
        logs,
        cases,
    })
}

/// `names` returns the SHA-256 hex digest of one line `<word> <name>` for each of `rows`, in order.
fn names(rows: &[Row]) -> String {
    let lines: String = rows
        .iter()
        .map(|row| format!("{} {}\n", row.word, row.name))
        .collect();
    hexdigest(lines.as_bytes())
}

/// `held` checks that `rows` are the recorded rows: for each word of [`ROWS`] its count, no row of
/// another word, and the digest [`NAMES`].
fn held(rows: &[Row]) -> Result<(), String> {
    for (word, recorded) in ROWS {
        let found = rows.iter().filter(|row| row.word == word).count();
        if found != recorded {
            return Err(format!(
                "the document holds {found} rows of {word}, and {recorded} were recorded"
            ));
        }
    }
    if let Some(row) = rows
        .iter()
        .find(|row| ROWS.iter().all(|(word, _)| row.word != *word))
    {
        return Err(format!("the document holds a row of the word {}", row.word));
    }
    let found = names(rows);
    if found != NAMES {
        return Err(format!(
            "the document's rows digest to {found}, and the recorded rows to {NAMES}"
        ));
    }
    Ok(())
}

/// `invocation` returns the exact text [`overlay`] requires for the head's `command`.
fn invocation(
    base: &str,
    over: &str,
    blobs: &[(String, String)],
    registry: &str,
    sha256: &str,
) -> String {
    let paths: Vec<&str> = blobs.iter().map(|(path, _)| path.as_str()).collect();
    let pinned: Vec<String> = blobs
        .iter()
        .map(|(path, blob)| format!("{path} {blob}"))
        .collect();
    let (model, model_blob) = LOSS_MODEL;
    let (check, check_blob) = LOSS_CHECK;
    let (traces, count) = LOSS_TRACES;
    let (watchdog, watchdog_blob) = WATCHDOG_MODEL;
    let (watchdog_check, watchdog_check_blob) = WATCHDOG_CHECK;
    let (session, session_blob) = SESSION_MODEL;
    let (runner, runner_blob) = SESSION_RUNNER;
    format!(
        "1. A new checkout TREE at the base {base}. \
         2. In TREE, `git restore --source {over} --worktree -- {paths}`, then, for each path of \
         over.changed, the text of its blob of over.blobs written at that path, and the registry \
         of SHA-256 {sha256} written at {registry}: the model's text is `model` of the head of \
         crates/kestrike-tools/tests/quint_replay_report/watermark_run_recorded.json, the check \
         program's is the lines of \
         crates/kestrike-tools/src/quint_check/watermark_check_recorded.json, each with a line \
         feed behind it, and the registry is the text of {registry} of the commit that holds \
         these rows with its quint.install set to {QUINT_INSTALL} and, for each case of its \
         tests that the fixture of these rows names no case of, the text `, \"CASE\"` of tests \
         and the line of cases that starts `    \"CASE\": {{` taken out, every other byte \
         unchanged. Then \
         the loss family's files, which the head's note states: {model} and each of the {count} \
         traces of {traces} written as the commit that holds these rows holds them, and at \
         {check} the base's text with the declarations of \
         crates/kestrike-tools/src/quint_check/loss.rs entered by hand. Then the watchdog \
         family's files, which the head's note states: {watchdog} written as the commit that \
         holds these rows holds it, and at {watchdog_check} the base's text with the outcome of \
         the directed run watchdog-run-disarm-then-rearm of \
         crates/kestrike-tools/src/quint_check/watchdog.rs entered by hand. Then the session \
         family's files, which the head's note states: {session} written as the commit that holds \
         these rows holds it, and at {runner} the base's text with the mutation of \
         mutant-ready-skips-pending and the least trace of each reach witness of \
         crates/kestrike-tools/src/quint_check/session_cases.rs entered by hand. The head's \
         entered holds each of the three files entered by hand with the blob of the base's text, \
         the blob entered and the lines of their difference: `git apply` of those lines, each \
         with a line feed behind it, at the top of TREE writes the file. \
         3. The check of the tree the rows come from, in TREE: `git rev-parse HEAD` prints the \
         base; `git status --porcelain --untracked-files=all` prints the line ` M PATH` for \
         {registry}, for each path of over.paths, for {model}, for {check}, for each of the \
         {count} traces of {traces}, for {watchdog}, for {watchdog_check}, for {session} and for \
         {runner}, and no other line; `git hash-object PATH` gives the blob over.blobs names for \
         each path: {pinned}, for the loss family's two: {model} {model_blob}, {check} \
         {check_blob}, for the watchdog family's two: {watchdog} {watchdog_blob}, \
         {watchdog_check} {watchdog_check_blob}, and for the session family's two: {session} \
         {session_blob}, {runner} {runner_blob}; `sha256sum {registry}` gives {sha256}. \
         4. At the top of TREE, `LC_ALL=C.UTF-8 python3 -I -B -c \"$LIFTED\" \"$PROGRAM\" {base}`, \
         its standard output written to a new file outside TREE, with PROGRAM the text under \
         program and LIFTED that text with its one line `{CLEAN}` replaced by the line `pass`: \
         the program's assertion of a clean worktree is lifted for the overlay, and the check \
         of step 3 stands in its place. \
         5. The head the program prints holds no over, no note and no entered, and its \
         normalization ends ahead of the two entries on incidental data: this step lays over \
         behind commit and note behind python, both written by hand, sets command to this text, \
         lays entered behind it and appends those two entries to normalization. It then takes \
         out of rows, under every word, and out of files each row and each entry named {moved}, \
         and leaves the others in the order and the form the program printed; the head's rows \
         keeps the program's own counts, 308 rows in all.",
        paths = paths.join(" "),
        pinned = pinned.join(", "),
        moved = MOVED.join(", "),
    )
}

/// `overlay` validates the head's `over` and `command` against its commit, program, registry,
/// and `sweep`, the `over` of the sweep recording.
fn overlay(head: &Object, sweep: &Object) -> Result<(), String> {
    let base = text_of(member(head, "commit", "the head")?, "the head's commit")?;
    let over = object_of(member(head, "over", "the head")?, "the head's over")?;
    let of = "the head's over";
    let second = text_of(member(over, "commit", of)?, "over.commit")?;
    let paths = texts_of(member(over, "paths", of)?, "over.paths")?;
    let blobs = pairs_of(member(over, "blobs", of)?, "over.blobs")?;
    if !blobs.iter().map(|(path, _)| path).eq(&paths) {
        return Err("over.blobs names other paths than over.paths".into());
    }
    let changed = texts_of(member(over, "changed", of)?, "over.changed")?;
    if let Some(path) = changed.iter().find(|path| !paths.contains(path)) {
        return Err(format!(
            "over.changed names {path}, which over.paths does not list"
        ));
    }
    let registry = object_of(member(head, "registry", "the head")?, "the head's registry")?;
    let path = text_of(
        member(registry, "path", "the head's registry")?,
        "the registry's path",
    )?;
    let sha256 = text_of(
        member(registry, "sha256", "the head's registry")?,
        "the digest",
    )?;
    let laid = text_of(member(over, "registry", of)?, "over.registry")?;
    if laid != path {
        return Err(format!(
            "over.registry names {laid}, and the head's registry is {path}"
        ));
    }
    if path != REGISTRY {
        return Err(format!(
            "the head's registry is {path}, and the rows were recorded over {REGISTRY}"
        ));
    }
    if sha256 != REGISTRY_SHA256 {
        return Err(format!(
            "the head's registry digests to {sha256}, and the rows were recorded over {REGISTRY_SHA256}"
        ));
    }
    if over.len() != 6 {
        return Err("the head's over holds other members than its six".into());
    }
    let step = text_of(member(over, "step", of)?, "over.step")?;
    if step != STEP {
        return Err(format!(
            "over.step reads {step:?}, and {STEP:?} writes the member"
        ));
    }
    let program = text_of(member(head, "program", "the head")?, "the program")?;
    let asserted = program.lines().filter(|line| *line == CLEAN).count();
    if asserted != 1 {
        return Err(format!(
            "the program asserts a clean worktree on {asserted} lines"
        ));
    }
    if program.contains("\"over\"") {
        return Err("the program writes a member over".into());
    }
    if hexdigest(program.as_bytes()) != PROGRAM {
        return Err("the program is another text than the one the command starts".into());
    }
    let command = text_of(member(head, "command", "the head")?, "the command")?;
    if command != invocation(&base, &second, &blobs, &path, &sha256) {
        return Err(
            "the head's command is not the invocation its commit, over and registry give".into(),
        );
    }
    for key in ["commit", "paths", "blobs", "changed"] {
        if member(over, key, of)? != member(sweep, key, "the sweep recording's over")? {
            return Err(format!("over.{key} is not the sweep recording's"));
        }
    }
    Ok(())
}

/// `document` reads the recorded document from `text`.
///
/// # Errors
///
/// `document` returns a sentence for a text that is no JSON object of the document's form, for a
/// head that names another commit than [`COMMIT`] or another script blob than [`BLOB`], and for a
/// row that lacks its status, a stream or its written files.
fn document(text: &str) -> Result<Document, String> {
    let parsed =
        json::parse_unique(text).map_err(|error| format!("the document is no JSON: {error:?}"))?;
    let whole = object_of(&parsed, "the document")?;
    let head = object_of(member(whole, "recorded", "the document")?, "the head")?;
    let commit = text_of(member(head, "commit", "the head")?, "the head's commit")?;
    if commit != COMMIT {
        return Err(format!(
            "the document was recorded from the commit {commit}, and the replay holds it to {COMMIT}"
        ));
    }
    let script = object_of(member(head, "script", "the head")?, "the head's script")?;
    let blob = text_of(member(script, "blob", "the head's script")?, "the blob")?;
    if blob != BLOB {
        return Err(format!(
            "the document was recorded from the blob {blob}, and the replay holds it to {BLOB}"
        ));
    }
    overlay(head, swept()?)?;
    let shared = texts_of(member(whole, "shared", "the document")?, "the shared texts")?;
    let rows = items_of(member(whole, "rows", "the document")?, "the rows")?
        .iter()
        .map(|row| row_of(row, &shared))
        .collect::<Result<Vec<_>, String>>()?;
    let files = object_of(member(whole, "files", "the document")?, "the files")?
        .iter()
        .map(|(name, files)| Ok((name.to_string(), items_of(files, "a row's files")?.to_vec())))
        .collect::<Result<HashMap<_, _>, String>>()?;
    if let Some(row) = rows.iter().find(|row| !files.contains_key(&row.name)) {
        return Err(format!("the document holds no files of {}", row.name));
    }
    Ok(Document {
        fixture: fixture_of(member(whole, "fixture", "the document")?)?,
        files,
        rows,
    })
}

fn top() -> &'static Path {
    static TOP: OnceLock<PathBuf> = OnceLock::new();
    TOP.get_or_init(|| {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .expect("the checkout's top resolves")
    })
}

fn recorded() -> Document {
    document(&text()).unwrap_or_else(|refusal| panic!("{refusal}"))
}

/// `git` returns the standard output of `git -C <top> <words>`, which must exit 0.
fn git(words: &[&str]) -> String {
    let mut command = Command::new("git");
    command.arg("-C").arg(top()).args(words);
    let ended = bounded(command, Duration::from_secs(120));
    assert!(ended.status.success(), "git {words:?}: {ended:?}");
    String::from_utf8(ended.stdout).expect("git writes UTF-8")
}

/// The paths Git tracks in the checkout, sorted.
fn tracked() -> &'static BTreeSet<String> {
    static TRACKED: OnceLock<BTreeSet<String>> = OnceLock::new();
    TRACKED.get_or_init(|| {
        git(&["ls-files", "-z"])
            .split_terminator('\0')
            .map(str::to_owned)
            .collect()
    })
}

fn head() -> &'static str {
    static HEAD: OnceLock<String> = OnceLock::new();
    HEAD.get_or_init(|| git(&["rev-parse", "HEAD"]).trim().to_owned())
}

/// `checkout_digest` returns the SHA-256 of the checkout's file `path`, read once a process.
fn checkout_digest(path: &str) -> String {
    static DIGESTS: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    let digests = DIGESTS.get_or_init(Mutex::default);
    if let Some(digest) = digests.lock().expect("the digests' lock").get(path) {
        return digest.clone();
    }
    let read = fs::read(top().join(path)).unwrap_or_else(|error| panic!("{path}: {error}"));
    let digest = hexdigest(&read);
    let mut digests = digests.lock().expect("the digests' lock");
    digests.insert(path.to_owned(), digest.clone());
    digest
}

/// [`Declaration`] pairs the registry text from [`recorded_tree`] and [`narrowed`] with its SHA-256
/// digest and uses its `tests` names as the roster.
struct Declaration {
    registry: String,
    digest: String,
    names: Vec<String>,
}

/// `recorded_tree` returns the registry `text` with [`QUINT_INSTALL`] as `quint.install` and every
/// other byte unchanged.
///
/// # Panics
///
/// `recorded_tree` panics unless `text` is a JSON object with a text `quint.install` that `text`
/// contains exactly once in the literal form `"install": "<value>"`.
fn recorded_tree(text: &str) -> String {
    let install = json::parse_unique(text)
        .map_err(|error| format!("the registry is no JSON: {error:?}"))
        .and_then(|parsed| {
            let of = "the registry";
            let quint = object_of(member(object_of(&parsed, of)?, "quint", of)?, "quint")?;
            text_of(member(quint, "install", "quint")?, "quint.install")
        })
        .unwrap_or_else(|refusal| panic!("{refusal}"));
    let declared = format!("\"install\": \"{install}\"");
    assert_eq!(
        text.matches(&declared).count(),
        1,
        "the registry spells quint.install other than once"
    );
    text.replacen(&declared, &format!("\"install\": \"{QUINT_INSTALL}\""), 1)
}

/// `narrowed` returns the registry `text` as [`json::line`] writes it, with each of `names`
/// removed from `tests` and `cases`. When `blocked` is an object, `narrowed` also removes the
/// matching keys from it.
///
/// # Panics
///
/// `narrowed` panics unless `text` is a JSON object whose `tests` list holds each of `names`
/// once and whose `cases` map holds each of them.
fn narrowed(text: &str, names: &[String]) -> String {
    let Ok(Value::Object(mut registry)) = json::parse_unique(text) else {
        panic!("the registry is no JSON object");
    };
    let Some(Value::Array(tests)) = registry.get_mut("tests") else {
        panic!("the registry holds no list of tests");
    };
    for name in names {
        let held = tests.len();
        tests.retain(
            |test| !matches!(test, Value::String(test) if test.to_str() == Some(name.as_str())),
        );
        assert_eq!(
            tests.len() + 1,
            held,
            "the registry's tests hold {name} other than once"
        );
    }
    let Some(Value::Object(cases)) = registry.get_mut("cases") else {
        panic!("the registry holds no map of cases");
    };
    for name in names {
        assert!(
            cases.remove(name).is_some(),
            "the registry's cases lack {name}"
        );
    }
    if let Some(Value::Object(blocked)) = registry.get_mut("blocked") {
        for name in names {
            blocked.remove(name);
        }
    }
    json::line(&Value::Object(registry))
}

fn tests_of(registry: &str) -> Vec<String> {
    json::parse_unique(registry)
        .map_err(|error| format!("the registry is no JSON: {error:?}"))
        .and_then(|parsed| {
            let of = "the registry";
            texts_of(member(object_of(&parsed, of)?, "tests", of)?, of)
        })
        .unwrap_or_else(|refusal| panic!("{refusal}"))
}

fn declaration() -> &'static Declaration {
    static DECLARATION: OnceLock<Declaration> = OnceLock::new();
    DECLARATION.get_or_init(|| {
        let whole = fs::read_to_string(top().join(REGISTRY))
            .unwrap_or_else(|error| panic!("{REGISTRY}: {error}"));
        let registry = narrowed(&recorded_tree(&whole), &crate::quint_cases::added());
        let names = tests_of(&registry);
        Declaration {
            digest: hexdigest(registry.as_bytes()),
            registry,
            names,
        }
    })
}

/// For [`REGISTRY`], the judged digest covers the narrowed registry text serialized by
/// [`json::line`].
fn judged_digest(path: &str) -> String {
    if path == REGISTRY {
        declaration().digest.clone()
    } else {
        checkout_digest(path)
    }
}

struct Laid(Scratch);

impl Laid {
    fn new(registry: &str, names: &[String]) -> Self {
        let made = Self(Scratch::within(
            scratch_root(),
            "judge-quint-replay-declared",
        ));
        let mut directory = made.path().to_owned();
        for part in ["verification", "quint"] {
            directory.push(part);
            make(&directory);
        }
        put(&made.path().join(REGISTRY), registry);
        let mut lines = names.join("\n");
        lines.push('\n');
        put(&made.path().join("roster"), &lines);
        made
    }

    fn path(&self) -> &Path {
        &self.0.0
    }
}

/// The `models` member an identity record of the checkout holds, as JSON text: the digests of
/// the tool's listing and then the digest of the judge's sources.
fn models() -> &'static str {
    static MODELS: OnceLock<String> = OnceLock::new();
    MODELS.get_or_init(|| {
        let environ: Environ = std::env::vars_os().collect();
        let files = model_files(top(), &environ).expect("the checkout lists its model files");
        let digests = model_digests(top(), &files)
            .digests()
            .expect("each listed file reads");
        json::line(&Value::Object(with_judge(&digests)))
    })
}

fn quint_check_command() -> Command {
    let top = top();
    let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-tools"));
    command
        .arg(top)
        .arg("quint-check")
        .current_dir(top)
        .env_clear()
        .envs(
            KEPT.iter()
                .filter_map(|name| Some((name, std::env::var_os(name)?))),
        )
        .env(PROFILE, "/dev/null");
    command
}

/// The child runs the judge only after it claims the returned `Token` with `started_again`.
fn judge_command(directory: Option<&Path>, laid: &Path, arguments: &[String]) -> (Command, Token) {
    let _: fn() = a_start_under_the_laid_declaration;
    let mut command = Command::new(std::env::current_exe().expect("the test executable is known"));
    command
        .arg("--exact")
        .arg(crate::case_id(
            module_path!(),
            stringify!(a_start_under_the_laid_declaration),
        ))
        .args(["--nocapture", "--quiet", "--test-threads=1"])
        .current_dir(directory.unwrap_or(top()))
        .env_clear()
        .envs(
            KEPT.iter()
                .filter_map(|name| Some((name, std::env::var_os(name)?))),
        )
        .env(PROFILE, "/dev/null")
        .env(format!("{START}DECLARED"), laid)
        .env(format!("{START}ARGC"), arguments.len().to_string());
    for (at, argument) in arguments.iter().enumerate() {
        command.env(format!("{START}ARG{}", at + 1), argument);
    }
    let token = Token::of(&mut command, &format!("{START}ROLE"));
    (command, token)
}

#[test]
fn a_start_under_the_laid_declaration() {
    if started_again(&format!("{START}ROLE")).is_none() {
        return;
    }
    let variable = |name: &str| {
        std::env::var_os(format!("{START}{name}"))
            .unwrap_or_else(|| panic!("the start names its {name}"))
    };
    let laid = PathBuf::from(variable("DECLARED"));
    let count: usize = variable("ARGC")
        .to_str()
        .and_then(|count| count.parse().ok())
        .expect("a count of arguments");
    let arguments: Vec<OsString> = (1..=count)
        .map(|at| variable(&format!("ARG{at}")))
        .collect();
    let names: BTreeSet<String> = fs::read_to_string(laid.join("roster"))
        .expect("the laid roster reads")
        .lines()
        .map(str::to_owned)
        .collect();
    let environ: Environ = std::env::vars_os()
        .filter(|(name, _)| !name.as_encoded_bytes().starts_with(START.as_bytes()))
        .collect();
    let admits = |name: &str| names.contains(name);
    let (stdout, stderr) = (std::io::stdout(), std::io::stderr());
    let own = |stream: BorrowedFd<'_>| {
        File::from(
            stream
                .try_clone_to_owned()
                .expect("the stream's descriptor duplicates"),
        )
    };
    let (mut out, mut err) = (own(stdout.as_fd()), own(stderr.as_fd()));
    catch_file_size_signal().expect("SIGXFSZ is caught");
    let code = std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(STACK)
            .spawn_scoped(scope, || {
                run_declared(
                    top(),
                    &arguments,
                    &environ,
                    kestrike_tools::judge_quint::Declared::new(&admits, &laid),
                    &mut out,
                    &mut err,
                )
            })
            .expect("the judge's thread starts")
            .join()
            .expect("the judge's thread ends")
    });
    std::process::exit(i32::from(code));
}

#[test]
fn each_replay_command_discards_its_child_coverage_profile() {
    let (directory, laid) = (Path::new("row"), Path::new("laid"));
    for (tool, command) in [
        ("quint-check", quint_check_command()),
        ("judge-quint", judge_command(Some(directory), laid, &[]).0),
    ] {
        let profile = command
            .get_envs()
            .find(|(name, _)| *name == "LLVM_PROFILE_FILE")
            .and_then(|(_, value)| value);
        assert_eq!(profile, Some("/dev/null".as_ref()), "{tool}");
    }
}

/// A case's input texts as `quint-check cases` lists them for the checkout, and the `inputs` member
/// a result of the case holds: the SHA-256 of each text by its file's name, as JSON text.
struct Inputs {
    texts: Vec<(String, String)>,
    digests: String,
}

/// Each case's [`Inputs`] by the case's name, listed once a process.
fn inputs() -> &'static HashMap<String, Inputs> {
    static INPUTS: OnceLock<HashMap<String, Inputs>> = OnceLock::new();
    INPUTS.get_or_init(|| {
        let mut command = quint_check_command();
        command.arg("cases");
        let ended = bounded(command, WITHIN);
        assert!(
            ended.status.success(),
            "quint-check cases: {}",
            String::from_utf8_lossy(&ended.stderr)
        );
        let listing = String::from_utf8(ended.stdout).expect("the listing is UTF-8");
        let parsed = json::parse(&listing).expect("the listing is JSON");
        let of = "the listing";
        let listed = |case: &Value| {
            let case = object_of(case, of)?;
            let texts = pairs_of(member(case, "inputs", of)?, of)?;
            let pairs: Vec<String> = texts
                .iter()
                .map(|(file, text)| format!("\"{file}\": \"{}\"", hexdigest(text.as_bytes())))
                .collect();
            let digests = format!("{{{}}}", pairs.join(", "));
            Ok((
                text_of(member(case, "name", of)?, of)?,
                Inputs { texts, digests },
            ))
        };
        items_of(&parsed, of)
            .and_then(|cases| cases.iter().map(listed).collect::<Result<_, String>>())
            .unwrap_or_else(|refusal| panic!("{refusal}"))
    })
}

impl Fixture {
    fn made(&self, name: &str) -> Option<&Made> {
        self.cases.iter().find(|case| case.name == name)
    }

    /// The cases `select` picks, in the runner's order: every case for `all`, or one shard's.
    fn selected(&self, select: &Value) -> Result<Vec<&Made>, String> {
        let of = "a selector";
        let shard = match select {
            Value::String(word) if word.to_str() == Some("all") => None,
            shard => Some(count_of(shard, of)?),
        };
        let shards = kestrike_tools::judge_quint::SHARDS;
        if let Some(shard) = shard.filter(|shard| !shards.contains(shard)) {
            return Err(format!("{of} names {shard}, which is no shard"));
        }
        let picked = |case: &&Made| shard.is_none_or(|shard| case.shard == shard);
        Ok(self.cases.iter().filter(picked).collect())
    }

    /// A case's result with its tokens `<case>`, `<port>` and `<inputs>`.
    fn entry(&self, case: &Made) -> String {
        let (expected, status) = if case.violation {
            ("violation", 1)
        } else {
            ("ok", 0)
        };
        format!(
            "{{\"case\": \"{}\", \"command\": {}, \"expected\": \"{expected}\", \"returncode\": {status}, \
             \"seconds\": 1.0, \"port\": {}, \"inputs\": <inputs>{}}}",
            case.name,
            self.commands[case.command],
            case.port.as_deref().unwrap_or("null"),
            self.tails[case.tail]
        )
    }

    /// `filled` returns `text` with the directory, the port and the input digests of the case
    /// `name` under `output` in the place of their tokens. A name the runner lists no case of
    /// keeps the token of its inputs.
    fn filled(&self, text: &str, name: &str, port: Option<&str>, output: &str) -> String {
        let text = text
            .replace("<case>", &format!("{output}/{name}"))
            .replace("<port>", port.unwrap_or("None"));
        match inputs().get(name) {
            Some(inputs) => text.replace("<inputs>", &inputs.digests),
            None => text,
        }
    }
}

/// `Rooted` holds the row's directory descriptor as the starting point for entry lookup.
/// [`Rooted::at`] opens each directory above an entry with `openat`, `O_NOFOLLOW` and
/// `O_DIRECTORY` relative to its parent descriptor, and passes the descriptor of the entry's own
/// directory to `make`. If a symlink replaces an opened directory at its path, `make` still
/// receives the descriptor for the original directory.
struct Rooted<'h> {
    path: PathBuf,
    held: OwnedFd,
    /// After it opens the directories above an entry, [`Rooted::at`] calls `between` with the
    /// entry's path, then calls `make`.
    between: &'h dyn Fn(&str),
}

const DIRECTORY: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

fn unwatched(_: &str) {}

impl<'h> Rooted<'h> {
    /// `opened` opens the row's directory `path` with `O_NOFOLLOW` and `O_DIRECTORY`.
    fn opened(path: &Path) -> Rooted<'static> {
        Rooted::watched(path, &unwatched)
    }

    /// `watched` opens `path` as [`Rooted::opened`] does and installs `between` as the pre-entry
    /// callback.
    fn watched(path: &Path, between: &'h dyn Fn(&str)) -> Self {
        let held = rustix::fs::open(path, DIRECTORY, Mode::empty())
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        Self {
            path: path.to_owned(),
            held,
            between,
        }
    }

    /// `at` opens each directory above the document's path `relative` beneath the row's
    /// descriptor and calls `make` with the descriptor of the directory that holds the entry and
    /// the entry's own name. For a path of one name, that descriptor is the row's own.
    ///
    /// # Panics
    ///
    /// `at` requires each `/`-separated part of `relative` to be a single file name and panics on
    /// a violation, including an empty `relative` or a leading, trailing, or doubled `/`. `at`
    /// also panics where a directory above the entry is a link or fails to open, and where `make`
    /// fails.
    fn at<T>(
        &self,
        relative: &str,
        make: impl FnOnce(BorrowedFd<'_>, &OsStr) -> rustix::io::Result<T>,
    ) -> T {
        let mut names: Vec<&OsStr> = relative.split('/').map(OsStr::new).collect();
        assert!(
            names.iter().all(|name| single(name)),
            "{relative:?} is no path of file names below the row's directory"
        );
        let leaf = names.pop().expect("a split yields one part at least");
        let mut opened: Option<OwnedFd> = None;
        let mut walked = PathBuf::new();
        for name in names {
            walked.push(name);
            let above = opened.as_ref().map_or(self.held.as_fd(), AsFd::as_fd);
            let next = openat(above, name, DIRECTORY, Mode::empty()).unwrap_or_else(|error| {
                let linked = statat(above, name, AtFlags::SYMLINK_NOFOLLOW)
                    .is_ok_and(|entry| FileType::from_raw_mode(entry.st_mode) == FileType::Symlink);
                assert!(
                    !linked,
                    "{relative} runs through the link {}",
                    walked.display()
                );
                panic!("{relative}: {}: {error}", walked.display())
            });
            opened = Some(next);
        }
        (self.between)(relative);
        let above = opened.as_ref().map_or(self.held.as_fd(), AsFd::as_fd);
        make(above, leaf).unwrap_or_else(|error| panic!("{relative}: {error}"))
    }

    fn directory(&self, relative: &str) {
        self.at(relative, |above, name| {
            mkdirat(above, name, Mode::from_raw_mode(0o755))
        });
    }

    /// `file` creates the file `relative` exclusively and writes `text` to it.
    fn file(&self, relative: &str, text: &str) {
        let flags =
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let made = self.at(relative, |above, name| {
            openat(above, name, flags, Mode::from_raw_mode(0o644))
        });
        fs::File::from(made)
            .write_all(text.as_bytes())
            .unwrap_or_else(|error| panic!("{relative}: {error}"));
    }

    fn link(&self, relative: &str, target: &str) {
        self.at(relative, |above, name| symlinkat(target, above, name));
    }

    /// `read` returns the bytes of the file `relative`, opened with `O_NOFOLLOW` and `O_NONBLOCK`.
    fn read(&self, relative: &str) -> Vec<u8> {
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        let opened = self.at(relative, |above, name| {
            openat(above, name, flags, Mode::empty())
        });
        let kind = rustix::fs::fstat(&opened).map(|status| FileType::from_raw_mode(status.st_mode));
        assert!(
            matches!(kind, Ok(FileType::RegularFile)),
            "{relative} is no regular file"
        );
        let mut bytes = Vec::new();
        fs::File::from(opened)
            .read_to_end(&mut bytes)
            .unwrap_or_else(|error| panic!("{relative}: {error}"));
        bytes
    }
}

/// `expanded` returns `text` with each token of an input in its place: the row's directory, the
/// checkout's `models`, the digest of its registry, each shard's `--case` lines and the digest of
/// each named file below the row's directory as it stands, read through [`Rooted::read`].
fn expanded(text: &str, rooted: &Rooted<'_>, fixture: &Fixture) -> String {
    let scratch = rooted.path.to_str().expect("a UTF-8 path");
    let mut text = text.replace("<scratch>", scratch);
    if text.contains("\"<models>\"") {
        text = text.replace("\"<models>\"", models());
    }
    if text.contains("<registry-sha256>") {
        text = text.replace("<registry-sha256>", &judged_digest(REGISTRY));
    }
    for shard in 0..2 {
        let token = format!("<case-arguments:{shard}>");
        if text.contains(&token) {
            let mut names: Vec<&str> = fixture
                .cases
                .iter()
                .filter(|case| case.shard == shard)
                .map(|case| case.name.as_str())
                .collect();
            names.sort_unstable();
            let lines: Vec<String> = names.iter().map(|name| format!("--case\n{name}")).collect();
            text = text.replace(&token, &lines.join("\n"));
        }
    }
    while let Some(at) = text.find("<sha256:") {
        let end = at + text[at..].find('>').expect("a digest token ends");
        let read = rooted.read(&text[at + 8..end]);
        text.replace_range(at..=end, &hexdigest(&read));
    }
    text
}

/// `put` creates the file `path` exclusively and writes `text` to it.
fn put(path: &Path, text: &str) {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .open(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    file.write_all(text.as_bytes())
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

fn make(path: &Path) {
    DirBuilder::new()
        .mode(0o755)
        .create(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

/// A `<sha256:path>` token can reference a file created by an earlier entry in `files`.
fn materialized(rooted: &Rooted<'_>, files: &[Value], fixture: &Fixture) {
    for made in files {
        let of = "a file of a row";
        let entry = object_of(made, of).expect(of);
        let text = |name: &str| text_of(entry.get(name).expect(of), of).expect(of);
        let path = text("path");
        match text("kind").as_str() {
            "directory" => rooted.directory(&path),
            "file" => rooted.file(&path, &expanded(&text("text"), rooted, fixture)),
            "link" => rooted.link(&path, &expanded(&text("target"), rooted, fixture)),
            "results" => rooted.file(&path, &results(entry, rooted, fixture)),
            "cases" => cases(rooted, &path, entry, fixture),
            kind => panic!("{kind} is no kind of a row's file"),
        }
    }
}

/// The text of a results record: the entry's `head` members, then each selected case's result in
/// the runner's order, a case of `omit` left out and a case of `replace` in its replacement's
/// text, then the results of `append`.
fn results(entry: &Object, rooted: &Rooted<'_>, fixture: &Fixture) -> String {
    let of = "a results entry";
    let text = |name: &str| text_of(entry.get(name).expect(of), of).expect(of);
    let output = expanded(&text("output"), rooted, fixture);
    let omitted = match entry.get("omit") {
        Some(omit) => texts_of(omit, of).expect(of),
        None => Vec::new(),
    };
    let replaced = match entry.get("replace") {
        Some(replace) => pairs_of(replace, of).expect(of),
        None => Vec::new(),
    };
    let selected = fixture.selected(entry.get("select").expect(of));
    let mut texts: Vec<String> = selected
        .unwrap_or_else(|refusal| panic!("{refusal}"))
        .into_iter()
        .filter(|case| !omitted.contains(&case.name))
        .map(|case| {
            let own = replaced.iter().find(|(name, _)| *name == case.name);
            let result = own.map_or_else(|| fixture.entry(case), |(_, text)| text.clone());
            fixture.filled(&result, &case.name, case.port.as_deref(), &output)
        })
        .collect();
    if let Some(append) = entry.get("append") {
        for pair in items_of(append, of).expect(of) {
            match texts_of(pair, of).expect(of).as_slice() {
                [name, text] => {
                    let port = fixture.made(name).and_then(|case| case.port.as_deref());
                    texts.push(fixture.filled(text, name, port, &output));
                }
                _ => panic!("an appended result is a name and a text"),
            }
        }
    }
    format!(
        "{{{}, \"results\": [{}]}}\n",
        expanded(&text("head"), rooted, fixture),
        texts.join(", ")
    )
}

/// `cases` makes the directory `path` and, for each selected case in name order up to the entry's
/// `first`, the case's directory with its input texts and its log. A file of `texts` takes the
/// entry's text, a file of `links` is a symbolic link, and a file of `without` is left out.
fn cases(rooted: &Rooted<'_>, path: &str, entry: &Object, fixture: &Fixture) {
    let of = "a cases entry";
    let selected = fixture.selected(entry.get("select").expect(of));
    let mut selected = selected.unwrap_or_else(|refusal| panic!("{refusal}"));
    rooted.directory(path);
    selected.sort_unstable_by(|a, b| a.name.cmp(&b.name));
    let first = match entry.get("first") {
        Some(first) => count_of(first, of).expect(of),
        None => selected.len(),
    };
    let own = |member: &str, name: &str| -> Option<&Value> {
        object_of(entry.get(member)?, of).expect(of).get(name)
    };
    let pairs =
        |files: Option<&Value>| files.map_or_else(Vec::new, |files| pairs_of(files, of).expect(of));
    for case in selected.into_iter().take(first) {
        let listed = &inputs()
            .get(&case.name)
            .unwrap_or_else(|| panic!("the checkout's runner lists no case {}", case.name))
            .texts;
        let directory = format!("{path}/{}", case.name);
        rooted.directory(&directory);
        let mut texts: Vec<(&str, &str)> = listed
            .iter()
            .map(|(file, text)| (file.as_str(), text.as_str()))
            .collect();
        texts.push(("quint.log", &fixture.logs[case.log]));
        let own_texts = pairs(own("texts", &case.name));
        for (file, text) in &own_texts {
            match texts.iter_mut().find(|(name, _)| name == file) {
                Some(slot) => slot.1 = text,
                None => texts.push((file, text)),
            }
        }
        let links = pairs(own("links", &case.name));
        let without = own("without", &case.name)
            .map_or_else(Vec::new, |files| texts_of(files, of).expect(of));
        if let Some((file, _)) = texts.iter().find(|(file, _)| !single(OsStr::new(file))) {
            panic!(
                "the case {} names the file {file:?}, which is no file name",
                case.name
            );
        }
        for (file, text) in texts {
            let made = format!("{directory}/{file}");
            if let Some((_, target)) = links.iter().find(|(name, _)| name == file) {
                rooted.link(&made, target);
            } else if !without.iter().any(|name| name == file) {
                rooted.file(&made, text);
            }
        }
    }
}

/// `snapshot` returns each entry below `scratch` by its path from there: `directory`, `link` with
/// its target, `file` with the SHA-256 of its bytes for a regular file, or `other` for an entry of
/// any other kind, which it does not open. A regular file is opened without blocking and without
/// following a link, and read where the opened descriptor is a regular file.
fn snapshot(scratch: &Path) -> BTreeMap<String, String> {
    let mut found = BTreeMap::new();
    let mut pending = vec![scratch.to_owned()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory).expect("the directory lists") {
            let path = entry.expect("the directory lists").path();
            let kind = fs::symlink_metadata(&path).expect("the entry's kind reads");
            let state = if kind.file_type().is_symlink() {
                let target = fs::read_link(&path).expect("the link reads");
                format!("link {}", target.display())
            } else if kind.is_dir() {
                pending.push(path.clone());
                "directory".to_owned()
            } else if kind.is_file() {
                regular(&path).map_or_else(
                    || "other".to_owned(),
                    |bytes| format!("file {}", hexdigest(&bytes)),
                )
            } else {
                "other".to_owned()
            };
            let relative = path
                .strip_prefix(scratch)
                .expect("a path below the scratch");
            found.insert(relative.to_str().expect("a UTF-8 path").to_owned(), state);
        }
    }
    found
}

/// `regular` returns the bytes of the regular file at `path`, or `None` where the entry opened
/// there is of another kind.
fn regular(path: &Path) -> Option<Vec<u8>> {
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    if !file
        .metadata()
        .expect("the opened file's kind reads")
        .is_file()
    {
        return None;
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).expect("the file reads");
    Some(bytes)
}

/// The lane's files that stand as regular files in the evidence directory and in each directory
/// of its `shards`, as paths below `scratch`, sorted.
fn lane_files(scratch: &Path) -> Vec<String> {
    let evidence = scratch.join("evidence");
    let mut directories = vec!["evidence".to_owned()];
    if let Ok(shards) = fs::read_dir(evidence.join("shards"))
        && fs::symlink_metadata(evidence.join("shards")).is_ok_and(|kind| kind.is_dir())
    {
        for shard in shards {
            let shard = shard.expect("the shards list");
            if shard.file_type().is_ok_and(|kind| kind.is_dir()) {
                let name = shard.file_name();
                directories.push(format!("evidence/shards/{}", name.to_str().expect("UTF-8")));
            }
        }
    }
    let mut found: Vec<String> = directories
        .iter()
        .flat_map(|directory| LANE.iter().map(move |name| format!("{directory}/{name}")))
        .filter(|path| fs::symlink_metadata(scratch.join(path)).is_ok_and(|kind| kind.is_file()))
        .collect();
    found.sort_unstable();
    found
}

/// The ending of a path's last name from its last `.`, where a `.` stands behind its first
/// character; else the empty text.
fn ending(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name.rfind('.') {
        Some(at) if at > 0 => &name[at..],
        _ => "",
    }
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(directory, _)| directory)
}

/// The tracked paths under the directory `directory`.
fn under(directory: &str) -> impl Iterator<Item = &'static String> {
    let prefix = format!("{directory}/");
    tracked()
        .range(prefix.clone()..)
        .take_while(move |path| path.starts_with(&prefix))
}

/// `stands_for` returns what stands for the bound member `key`: the topmost directory below the
/// top whose every tracked file is bound; else the key's directory with each ending whose every
/// tracked file directly in that directory is bound, where the key has such an ending and those
/// files are more than one; else the key. `whole` holds, for each directory looked at, whether
/// every tracked file under it is bound.
fn stands_for(key: &str, bound: &BTreeSet<&str>, whole: &mut HashMap<String, bool>) -> String {
    let parts: Vec<&str> = key.split('/').collect();
    for depth in 1..parts.len() {
        let directory = parts[..depth].join("/");
        let held = *whole
            .entry(directory.clone())
            .or_insert_with(|| under(&directory).all(|path| bound.contains(path.as_str())));
        if held {
            return format!("<every tracked file under {directory}>");
        }
    }
    let directory = parent(key);
    let beside: Vec<&str> = if directory.is_empty() {
        tracked().iter().map(String::as_str).collect()
    } else {
        under(directory).map(String::as_str).collect()
    };
    let beside: Vec<&str> = beside
        .into_iter()
        .filter(|path| parent(path) == directory)
        .collect();
    let endings: BTreeSet<&str> = beside.iter().map(|path| ending(path)).collect();
    let whole: Vec<&str> = endings
        .into_iter()
        .filter(|found| !found.is_empty())
        .filter(|found| {
            beside
                .iter()
                .filter(|path| ending(path) == *found)
                .all(|path| bound.contains(path))
        })
        .collect();
    let covered = beside
        .iter()
        .filter(|path| whole.contains(&ending(path)))
        .count();
    if whole.contains(&ending(key)) && covered > 1 {
        if directory == "quint"
            && whole == [".qnt"]
            && beside.iter().all(|path| ending(path) != ".py")
        {
            return "<every tracked *.py and *.qnt file of quint>".into();
        }
        let endings: Vec<String> = whole.iter().map(|found| format!("*{found}")).collect();
        let directory = if directory.is_empty() { "." } else { directory };
        return format!(
            "<every tracked {} file of {directory}>",
            endings.join(" and ")
        );
    }
    key.to_owned()
}

/// `members` returns the place, the name and the value of each member `"<name>": "<value>"` of
/// `text` whose name holds no quote or backslash and whose value is 64 lowercase hexadecimal
/// digits, from left to right, no two overlapping.
fn members(text: &str) -> Vec<(usize, usize, &str, &str)> {
    let bytes = text.as_bytes();
    let (mut found, mut floor, mut from) = (Vec::new(), 0, 0);
    while let Some(at) = text[from..].find("\": \"") {
        let close = from + at;
        let (value, end) = (close + 4, close + 68);
        let hexadecimal = bytes.get(end) == Some(&b'"')
            && bytes[value..end]
                .iter()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
        let open = text[floor..close].rfind('"').map(|open| floor + open);
        match open {
            Some(open) if hexadecimal && !text[open + 1..close].contains('\\') => {
                found.push((open, end + 1, &text[open + 1..close], &text[value..end]));
                (floor, from) = (end + 1, end + 1);
            }
            _ => from = close + 1,
        }
    }
    found
}

/// `collapsed` returns `text` with each member that names a tracked file of the checkout by its
/// SHA-256 written as what [`stands_for`] it with the value `<checkout-sha256>`, and each run of
/// such members that stand for one thing, parted by a comma and white space alone, written once.
fn collapsed(text: &str) -> String {
    let found: Vec<_> = members(text)
        .into_iter()
        .filter(|(_, _, name, digest)| tracked().contains(*name) && judged_digest(name) == *digest)
        .collect();
    let bound: BTreeSet<&str> = found.iter().map(|(_, _, name, _)| *name).collect();
    let (mut out, mut at, mut end) = (String::new(), 0, 0);
    let mut last: Option<String> = None;
    let mut whole = HashMap::new();
    for (start, stop, name, _) in found {
        let stand = stands_for(name, &bound, &mut whole);
        let gap = &text[end..start];
        let parted = gap
            .strip_prefix(',')
            .is_some_and(|rest| rest.chars().all(char::is_whitespace));
        if last.as_deref() == Some(stand.as_str()) && parted {
            (at, end) = (stop, stop);
            continue;
        }
        out.push_str(&text[at..start]);
        out.push_str(&format!("\"{stand}\": \"<checkout-sha256>\""));
        (at, end) = (stop, stop);
        last = Some(stand);
    }
    out.push_str(&text[at..]);
    out
}

#[test]
fn the_receipt_model_group_requires_every_remaining_model() {
    let mut models: BTreeSet<&str> = under("quint")
        .map(String::as_str)
        .filter(|path| ending(path) == ".qnt")
        .collect();
    let kept = "quint/session.qnt";
    let born = crate::quint_starts::born_in_rust();
    let born: usize = born.iter().map(|family| family.models.len()).sum();
    assert_eq!(models.len(), 47 + born);
    assert!(models.contains(kept));
    assert_eq!(
        stands_for(kept, &models, &mut HashMap::new()),
        "<every tracked *.py and *.qnt file of quint>"
    );
    assert!(models.remove("quint/binder.qnt"));
    assert_eq!(stands_for(kept, &models, &mut HashMap::new()), kept);
}

/// What one start gave, with each normalization of the document's head applied.
#[derive(Debug)]
struct Given {
    status: Option<i32>,
    stdout: String,
    stderr: String,
    /// Each file the start made or changed, by its path below the row's directory.
    written: BTreeMap<String, String>,
    /// Each entry the start removed, and each entry it made or changed that is no regular file.
    other: Vec<String>,
}

/// `normalized` returns `text` as the document holds it: the row's directory as `<scratch>`, then
/// the checkout's top as `<checkout>`, the checkout's HEAD as `<head>` in a row that gives no
/// revision, the checkout's bound files collapsed, and each digest of `digests` as its token. The
/// row's directory stands below the checkout's top, so its path is replaced first.
fn normalized(text: &str, scratch: &Path, row: &Row, digests: &[(String, String)]) -> String {
    let mut text = text
        .replace(scratch.to_str().expect("a UTF-8 path"), "<scratch>")
        .replace(top().to_str().expect("a UTF-8 path"), "<checkout>");
    if row.head {
        text = text.replace(head(), "<head>");
    }
    let mut text = collapsed(&text);
    for (digest, token) in digests {
        text = text.replace(digest, token);
    }
    text
}

/// The most starts one case runs at one time: the smaller of [`STARTS`] and the host's processors.
fn most() -> usize {
    std::thread::available_parallelism().map_or(1, |count| count.get().min(STARTS))
}

pub(crate) fn shard_of(name: &str) -> usize {
    let odd = ['1', '3', '5', '7', '9', 'b', 'd', 'f'];
    usize::from(hexdigest(name.as_bytes()).ends_with(odd))
}

fn pins() -> Object {
    let text = fs::read_to_string(top().join(REGISTRY)).expect("the registry reads");
    match json::parse_unique(&text) {
        Ok(Value::Object(mut registry)) => match registry.remove("cases") {
            Some(Value::Object(pins)) => pins,
            _ => panic!("the registry holds no cases"),
        },
        _ => panic!("the registry is no JSON object"),
    }
}

/// `evidence` returns the result tail and the log that the judge credits for the declared case `f`.
///
/// # Panics
///
/// `evidence` panics, naming the case, for a form its sample does not cover: a case that is no TLC
/// check of an invariant without a loop, and a violation whose sample trace is not longer than the
/// `after` the case declares. The judge would refuse such evidence where the case's form is at fault.
fn evidence(f: &CaseFields, pin: Option<&Value>) -> (String, String) {
    if f.command == Form::Typecheck {
        return (String::new(), "typecheck completed\n".into());
    }
    let invariant = f.invariant.as_deref().is_some_and(|text| !text.is_empty());
    let plain = f.command == Form::Tlc && invariant && !f.lasso;
    assert!(plain, "{}: no evidence of this form", f.name);
    let steps = f.recipe.len() + 1;
    let explored = "states left on queue\nThe depth of the complete state graph search is";
    if f.expected == Expected::Ok {
        let distinct = match pin {
            Some(Value::Object(pin)) => pin.get("distinct").map(json::line),
            _ => None,
        };
        let distinct = distinct.unwrap_or_else(|| panic!("{}: the registry pins no count", f.name));
        let depth = match &f.depth {
            Some(declared) => declared.as_str().to_owned(),
            None if f.recipe.is_empty() => "5".to_owned(),
            None => steps.to_string(),
        };
        let log = format!(
            "{distinct} states generated, {distinct} distinct states found, 0 {explored} {depth}\n\
             Model checking completed. No error has been found.\n[ok] No violation found\n"
        );
        let tail = format!(", \"states\": [{distinct}, {distinct}, 0], \"depth\": {depth}");
        return (tail, log);
    }
    let trace = match &f.trace {
        Some(trace) => trace.to_string().parse().expect("a trace length counts"),
        None if f.recipe.is_empty() => 4,
        None => steps,
    };
    let short = |after: &&Integer| **after >= Integer::from(trace);
    if let Some(after) = f.after.as_ref().filter(short) {
        panic!(
            "{}: no evidence of this form: the sample trace of {trace} states is not longer than \
             the {after} the case declares",
            f.name
        );
    }
    let states: String = (1..=trace)
        .map(|at| format!("State {at}: fixture\n"))
        .collect();
    let log = format!(
        "17 states generated, 7 distinct states found, 0 {explored} 5\n\
         Error: Invariant q_inv is violated.\n[violation] Found an issue\n{states}"
    );
    let tail = format!(", \"states\": [17, 7, 0], \"depth\": 5, \"trace\": {trace}");
    (tail, log)
}

/// `born` returns the cases of the listed families as a fixture with its own tables.
fn born() -> &'static Fixture {
    static BORN: OnceLock<Fixture> = OnceLock::new();
    BORN.get_or_init(|| {
        let families = crate::quint_starts::born_in_rust();
        let loaded = DISPATCH.load_cases(&top().join("quint"));
        let loaded = loaded.unwrap_or_else(|refusal| panic!("{refusal}"));
        let pins = pins();
        let mut born = Fixture {
            commands: Vec::new(),
            tails: Vec::new(),
            logs: Vec::new(),
            cases: Vec::new(),
        };
        for case in loaded.cases() {
            let f = case.fields();
            if !families.iter().any(|family| family.family == f.family) {
                continue;
            }
            let at = born.cases.len();
            let port = (f.command == Form::Tlc).then(|| 50_000 + at as u16);
            let argv = loaded.command(case, OsStr::new("quint"), Path::new("<case>"), port);
            let argv = argv.unwrap_or_else(|refusal| panic!("{refusal}"));
            let word =
                |word: &std::ffi::OsString| Value::String(word.to_string_lossy().as_ref().into());
            let (tail, log) = evidence(f, pins.get(&f.name));
            born.commands.push(json::line(&Value::Array(
                argv[1..].iter().map(word).collect(),
            )));
            born.tails.push(tail);
            born.logs.push(log);
            born.cases.push(Made {
                name: f.name.clone(),
                shard: shard_of(&f.name),
                violation: f.expected == Expected::Violation,
                port: port.map(|port| port.to_string()),
                command: at,
                tail: at,
                log: at,
            });
        }
        born
    })
}

fn enlarged(fixture: &Fixture) -> Fixture {
    let born = born();
    let mut whole = fixture.clone();
    let (commands, tails, logs) = (whole.commands.len(), whole.tails.len(), whole.logs.len());
    whole.commands.extend(born.commands.iter().cloned());
    whole.tails.extend(born.tails.iter().cloned());
    whole.logs.extend(born.logs.iter().cloned());
    whole.cases.extend(born.cases.iter().map(|case| Made {
        command: case.command + commands,
        tail: case.tail + tails,
        log: case.log + logs,
        ..case.clone()
    }));
    whole
}

type Tally = [(usize, String); 2];

fn tally(fixture: &Fixture) -> Tally {
    [0, 1].map(|shard| {
        let cases = fixture.cases.iter().filter(|case| case.shard == shard);
        (cases.count(), shard_logs(fixture, shard))
    })
}

/// `Added` holds the recorded fixture's case names and each shard's tally before and after [`enlarged`].
struct Added<'a> {
    frozen: BTreeSet<&'a str>,
    was: Tally,
    is: Tally,
}

/// The rows of one replayed document share one `Prepared` value.
struct Prepared<'a> {
    fixture: Fixture,
    added: Added<'a>,
}

fn prepared(frozen: &Fixture) -> Prepared<'_> {
    let fixture = enlarged(frozen);
    let added = Added {
        frozen: frozen.cases.iter().map(|case| case.name.as_str()).collect(),
        was: tally(frozen),
        is: tally(&fixture),
    };
    Prepared { fixture, added }
}

/// For a credited document, `names` must match the case names in `born().cases`. Any other document
/// must leave `names` empty.
fn listed(mut names: Vec<String>, credited: bool) -> Result<usize, String> {
    let mut born: Vec<&str> = born().cases.iter().map(|case| case.name.as_str()).collect();
    born.sort_unstable();
    names.sort_unstable();
    let wanted = if credited { born.as_slice() } else { &[] };
    if names == wanted {
        Ok(names.len())
    } else {
        Err(format!(
            "the cases beside the fixture's are {names:?}, and the listed ones {wanted:?}"
        ))
    }
}

fn kept(members: &mut Object, added: &Added) -> Result<usize, String> {
    let names = members.iter().map(|(name, _)| name.to_string());
    let beside: Vec<String> = names
        .filter(|name| !added.frozen.contains(name.as_str()))
        .collect();
    for name in &beside {
        members.remove(name);
    }
    listed(beside, !members.is_empty())
}

/// `moved` requires each shard entry to hold the tally of `from` and gives it the tally of `to`.
fn moved(shards: &mut Object, from: &Tally, to: &Tally) -> Result<(), String> {
    let names: Vec<String> = shards.iter().map(|(name, _)| name.to_string()).collect();
    for name in names {
        let index = match name
            .strip_prefix("quint-shard-")
            .map(|rest| rest.as_bytes())
        {
            Some([b'0', b'-', ..]) => 0,
            Some([b'1', b'-', ..]) => 1,
            _ => return Err(format!("{name} names no shard")),
        };
        let Some(Value::Object(entry)) = shards.get_mut(&name) else {
            return Err(format!("{name} is no shard's entry"));
        };
        let held = ["cases", "case_logs_sha256"].map(|key| entry.get(key).map(json::line));
        let (count, logs) = &from[index];
        if held != [Some(count.to_string()), Some(format!("\"{logs}\""))] {
            return Err(format!(
                "{name} holds {held:?}, and its evidence {:?}",
                from[index]
            ));
        }
        entry.insert("cases", Value::Integer(to[index].0.into()));
        entry.insert(
            "case_logs_sha256",
            Value::String(to[index].1.as_str().into()),
        );
    }
    Ok(())
}

fn settled_in(document: &mut Object, added: &Added) -> Result<(), String> {
    if let Some(Value::Object(cases)) = document.get_mut("cases") {
        kept(cases, added)?;
    }
    if let Some(Value::Object(shards)) = document.get_mut("shards") {
        moved(shards, &added.is, &added.was)?;
    }
    if let Some(Value::Object(bounds)) = document.get_mut("bounds")
        && let Some(Value::Object(cases)) = bounds.get_mut("cases")
    {
        kept(cases, added)?;
    }
    let (mut beside, mut credited) = (Vec::new(), false);
    if let Some(Value::Array(executed)) = document.get_mut("executed") {
        executed.retain(|name| {
            let name = text_of(name, "an executed case").unwrap_or_default();
            let frozen = added.frozen.contains(name.as_str());
            if !frozen {
                beside.push(name);
            }
            frozen
        });
        credited = !executed.is_empty();
    }
    let gone = listed(beside, credited)?;
    if gone > 0 {
        let count = member(document, "executions", "the receipt")?;
        let count = count_of(count, "the receipt's executions")?;
        let count = count.checked_sub(gone).ok_or_else(|| {
            format!("the receipt's executions {count} is below the {gone} listed cases removed")
        })?;
        document.insert("executions", Value::Integer(count.into()));
    }
    for part in ["receipt", "report"] {
        if let Some(Value::Object(part)) = document.get_mut(part) {
            settled_in(part, added)?;
        }
    }
    Ok(())
}

fn settled_text(raw: &str, part: &str, outcomes: bool, added: &Added) -> Result<String, String> {
    let Ok(mut document @ Value::Object(_)) = json::parse(raw) else {
        return Ok(raw.to_owned());
    };
    let layouts: [fn(&Value) -> String; 2] = [json::line_sorted, |value| {
        json::indented_by_nonfinite(value, 2)
    }];
    let written =
        |document: &Value, layout: fn(&Value) -> String| format!("{}\n", layout(document));
    let found = layouts
        .into_iter()
        .find(|layout| written(&document, *layout) == raw);
    let Some(layout) = found else {
        return Err(format!(
            "{part} parses to a document the tool's writers write otherwise"
        ));
    };
    let Value::Object(whole) = &mut document else {
        unreachable!("the parse above gave an object");
    };
    if outcomes {
        kept(whole, added)?;
    } else if part.ends_with("quint-shards.json") {
        moved(whole, &added.is, &added.was)?;
    } else {
        settled_in(whole, added)?;
    }
    Ok(written(&document, layout))
}

/// `without` returns `raw` unchanged where it lacks a final `\n`. Otherwise it removes the
/// `mark`-delimited items that `gone` names and keeps the remaining items' order and bytes and the
/// final `\n`. It refuses a listing that holds an item of `gone` twice or lacks one.
fn without(raw: &str, mark: &str, gone: &[String]) -> Result<String, String> {
    let Some(body) = raw.strip_suffix('\n') else {
        return Ok(raw.to_owned());
    };
    let wanted: BTreeSet<&str> = gone.iter().map(String::as_str).collect();
    let mut seen = BTreeSet::new();
    let mut kept = Vec::new();
    for item in body.split(mark) {
        if !wanted.contains(item) {
            kept.push(item);
        } else if !seen.insert(item) {
            return Err(format!("the listing repeats the listed line {item}"));
        }
    }
    if let Some(missing) = wanted.difference(&seen).next() {
        return Err(format!("the listing lacks the listed line {missing}"));
    }
    Ok(format!("{}\n", kept.join(mark)))
}

/// The first name of `names` that does not sort behind the name ahead of it, with that name ahead.
fn unordered<'a>(names: impl IntoIterator<Item = &'a str>) -> Option<(&'a str, &'a str)> {
    let mut ahead: Option<&str> = None;
    for name in names {
        if let Some(ahead) = ahead.filter(|ahead| *ahead >= name) {
            return Some((ahead, name));
        }
        ahead = Some(name);
    }
    None
}

/// `in_name_order` holds one raw output of a start to the name order the tool writes its cases in, over
/// each whole sequence that [`Completed::taken_out`] or [`historical`] removes a name from by its place
/// beside two neighbors or by membership alone: the lines of a shard's listing, the entries of the
/// output of `pins`, and every `executed` list of a JSON document. The take-out asserts a made case's
/// place against the two names beside it, and the mapping removes a listed name wherever it stands, so
/// without this read a made case that stood out of its place beside a listed one, or a listed name
/// anywhere, would leave the recorded text behind both. A `cases` object needs no such read: the
/// mapping refuses a document whose members its writer orders otherwise.
///
/// # Errors
///
/// `in_name_order` names, with `part` and the sequence, the first name that does not sort behind the
/// one ahead of it. It refuses an output of `pins` that ends in a line feed and is no list of
/// entries, and an `executed` list that holds an item other than a name.
fn in_name_order(row: &Row, part: &str, succeeded: bool, raw: &str) -> Result<(), String> {
    let fault = |of: &str, (ahead, name): (&str, &str)| {
        format!("{part} holds {name} behind {ahead} in {of}, out of name order")
    };
    let listing = (part == "stdout" && succeeded)
        .then(|| raw.strip_suffix('\n'))
        .flatten();
    match (row.word.as_str(), listing) {
        ("shard", Some(lines)) => {
            if let Some(pair) = unordered(lines.split('\n')) {
                return Err(fault("the shard's listing", pair));
            }
        }
        ("pins", Some(_)) => {
            let entries = spans(&format!("{{{raw}}}"), 0)
                .ok_or_else(|| format!("{part} of pins is no list of entries"))?;
            if let Some(pair) = unordered(entries.iter().map(|(name, _)| name.as_str())) {
                return Err(fault("the output of pins", pair));
            }
        }
        _ => {}
    }
    let Ok(document @ Value::Object(_)) = json::parse(raw) else {
        return Ok(());
    };
    let mut open = vec![&document];
    while let Some(value) = open.pop() {
        let members = match value {
            Value::Object(members) => members,
            Value::Array(items) => {
                open.extend(items);
                continue;
            }
            _ => continue,
        };
        for (name, member) in members.iter() {
            open.push(member);
            let (Some("executed"), Value::Array(items)) = (name.to_str(), member) else {
                continue;
            };
            let names = items.iter().map(|item| match item {
                Value::String(name) => name.to_str(),
                _ => None,
            });
            let names: Option<Vec<&str>> = names.collect();
            let names = names.ok_or_else(|| format!("{part} lists an executed case of no name"))?;
            if let Some(pair) = unordered(names) {
                return Err(fault("an executed list", pair));
            }
        }
    }
    Ok(())
}

/// `historical` maps one output of a start on enlarged evidence back to the recorded form.
fn historical(
    row: &Row,
    part: &str,
    succeeded: bool,
    raw: &str,
    added: &Added,
) -> Result<String, String> {
    let born = born();
    let listing = part == "stdout" && succeeded;
    let mapped = match row.word.as_str() {
        "shard" if listing => {
            let index = usize::from(row.arguments.last().is_some_and(|index| index == "1"));
            let gone = born.cases.iter().filter(|case| case.shard == index);
            let gone: Vec<String> = gone.map(|case| case.name.clone()).collect();
            without(raw, "\n", &gone)?
        }
        "pins" if listing => {
            let pins = pins();
            let line = |case: &Made| {
                let name = json::line(&Value::String(case.name.as_str().into()));
                let pin = pins.get(&case.name).map(json::line).unwrap_or_default();
                format!("    {name}: {pin}")
            };
            let gone: Vec<String> = born.cases.iter().map(line).collect();
            without(raw, ",\n", &gone)?
        }
        "judge" | "derive" | "outcomes" if part != "stderr" => {
            settled_text(raw, part, row.word == "outcomes", added)?
        }
        _ => raw.to_owned(),
    };
    Ok(mapped)
}

/// `leftover` names, with `part`, a listed case whose name `text` holds.
fn leftover(part: &str, text: &str) -> Option<String> {
    let named = |case: &&Made| text.contains(case.name.as_str());
    let case = born().cases.iter().find(named)?;
    Some(format!("{part} names the listed case {}", case.name))
}

/// `recorded_form` returns one output of the row's start as the document holds it, with the fault of
/// its way there, if any. `enlarged` is the output behind the take-out; [`historical`] maps it, and
/// [`normalized`] gives the mapped text the document's form, or `enlarged` itself where the mapping
/// refused it. A mapped output must name no listed case ([`leftover`]). The scan reads the normalized
/// text, in which the row's directory and the checkout's top stand as their tokens, so a path that
/// holds a listed case's name names no case.
fn recorded_form(
    row: &Row,
    part: &str,
    succeeded: bool,
    enlarged: &str,
    added: &Added,
    scratch: &Path,
    digests: &[(String, String)],
) -> (String, Option<String>) {
    let (mapped, fault) = match historical(row, part, succeeded, enlarged, added) {
        Ok(mapped) => (Cow::Owned(mapped), None),
        Err(fault) => (Cow::Borrowed(enlarged), Some(fault)),
    };
    let text = normalized(&mapped, scratch, row, digests);
    let fault = fault.or_else(|| leftover(part, &text));
    (text, fault)
}

fn manifest(text: &str, added: &Added) -> String {
    let Ok(Value::Object(mut shards)) = json::parse(text) else {
        return text.to_owned();
    };
    if shard_manifest(&shards) != text || moved(&mut shards, &added.was, &added.is).is_err() {
        return text.to_owned();
    }
    shard_manifest(&shards)
}

fn made_cases() -> &'static [String] {
    static MADE: OnceLock<Vec<String>> = OnceLock::new();
    MADE.get_or_init(|| {
        let document = recorded();
        let row = document.rows.first().expect("the document holds a row");
        let completed = completed(&enlarged(&document.fixture), row, &document);
        completed
            .made
            .iter()
            .map(|made| made.name.clone())
            .collect()
    })
}

fn rostered(fixture: &Fixture) -> Result<(), String> {
    let families = crate::quint_starts::born_in_rust();
    let loaded = DISPATCH.load_cases(&top().join("quint"));
    let loaded = loaded.map_err(|refusal| refusal.to_string())?;
    let recorded = |family: &str| !families.iter().any(|born| born.family == family);
    let made = made_cases();
    let added = crate::quint_cases::added();
    let own = loaded.cases().iter();
    let own = own.filter(|case| !made.contains(&case.fields().name));
    let own = own.filter(|case| !added.contains(&case.fields().name));
    let mut own = own.filter(|case| recorded(&case.fields().family));
    let pins = pins();
    for made in &fixture.cases {
        let Some(case) = own.next() else {
            return Err(format!("the declarations end ahead of {}", made.name));
        };
        let f = case.fields();
        let port = made.port.as_deref().and_then(|port| port.parse().ok());
        let argv = loaded.command(case, OsStr::new("quint"), Path::new("<case>"), port);
        let argv = argv.map_err(|refusal| refusal.to_string())?;
        let words = argv[1..].iter().map(|word| word.to_string_lossy());
        let words = words.map(|word| Value::String(word.as_ref().into()));
        let tlc = f.command == Form::Tlc;
        let violation = f.expected == Expected::Violation;
        let command = json::line(&Value::Array(words.collect()));
        let declared = (f.name.as_str(), shard_of(&f.name), violation, tlc, command);
        let port = made.port.as_deref().unwrap_or("None");
        let command = fixture.commands[made.command].replace("<port>", port);
        let tail = &fixture.tails[made.tail];
        let held = (
            made.name.as_str(),
            made.shard,
            made.violation,
            made.port.is_some(),
            command,
        );
        if held != declared {
            return Err(format!(
                "the fixture holds {held:?}, and the declarations {declared:?}"
            ));
        }
        let pin = match pins.get(&f.name) {
            Some(Value::Object(pin)) => pin.get("distinct").map(json::line),
            _ => return Err(format!("the registry pins no {}", f.name)),
        };
        if let Some(count) = pin.filter(|count| !tail.contains(&format!(", {count}, 0]"))) {
            return Err(format!(
                "{} holds {tail}, and the registry pins {count}",
                f.name
            ));
        }
    }
    match own.next() {
        Some(case) => Err(format!("the fixture ends ahead of {}", case.fields().name)),
        None => Ok(()),
    }
}

/// `admitted` contains the runner cases named in the roster from [`declaration`], `pins` is the
/// `cases` map of the registry from [`declaration`], and `shards` holds the names each shard
/// selects among `admitted`.
struct Declared {
    loaded: LoadedCases<'static>,
    admitted: Vec<Case>,
    pins: Object,
    shards: Vec<BTreeSet<String>>,
}

/// All callers in a process share one case selection computed under the judge's declaration and
/// sharding rules.
fn declared() -> &'static Declared {
    static DECLARED: OnceLock<Declared> = OnceLock::new();
    DECLARED.get_or_init(|| {
        let declared = declared_under(runner_cases(), &declaration().registry);
        declared.unwrap_or_else(|refusal| panic!("{refusal}"))
    })
}

fn runner_cases() -> LoadedCases<'static> {
    let loaded = DISPATCH.load_cases(&top().join("quint"));
    loaded.unwrap_or_else(|refusal| panic!("{refusal}"))
}

fn declared_under(loaded: LoadedCases<'static>, registry: &str) -> Result<Declared, String> {
    use kestrike_tools::judge_quint::{Pinned, SHARDS, declared_cases, shard_cases};
    let Ok(Value::Object(registry)) = json::parse_unique(registry) else {
        return Err("the narrowed registry is no JSON object".to_owned());
    };
    let admitted = admitted(loaded.cases(), &crate::quint_cases::added());
    let cases = declared_cases(&registry, &admitted, Pinned::Checked);
    let cases = cases.map_err(|error| error.to_string())?;
    let mut shards = Vec::new();
    for index in SHARDS {
        let selected = shard_cases(&cases, index as u64).map_err(|error| error.to_string())?;
        let names = selected.into_iter().map(|case| case.fields().name.clone());
        shards.push(names.collect());
    }
    let Some(Value::Object(pins)) = registry.get("cases") else {
        return Err("the registry's cases are no object".to_owned());
    };
    Ok(Declared {
        loaded,
        admitted,
        pins: pins.clone(),
        shards,
    })
}

fn admitted(listed: &[Case], added: &[String]) -> Vec<Case> {
    let kept = |case: &&Case| !added.contains(&case.fields().name);
    listed.iter().filter(kept).cloned().collect()
}

/// `sole` returns the place of `part` in `text`, which holds it once.
fn sole(text: &str, part: &str) -> usize {
    let mut found = text.match_indices(part);
    match (found.next(), found.next()) {
        (Some((at, _)), None) => at,
        _ => panic!("{part} stands other than once in {:?}", shown(text)),
    }
}

/// `swapped` returns `text` with `now` in the place of `was`, which `text` holds once.
fn swapped(text: &str, was: &str, now: &str) -> String {
    let at = sole(text, was);
    format!("{}{now}{}", &text[..at], &text[at + was.len()..])
}

/// `items` returns the items of the JSON array whose `[` is the byte at `open` of `text`, in
/// their order, each as the value it decodes to with the range of its own text in `text`, which
/// starts and ends on a byte that is no white space. `open` is a character boundary of `text`,
/// at its end or ahead of it; for such an `open`, `items` returns `None` where no such array
/// stands there.
///
/// `items` parts the array's text at each comma that stands in no string and in no deeper
/// bracket, and holds what it parts to the reader of the tools crate: [`json::parse`] reads the
/// whole array, and the text of each range decodes by itself to the item at its place.
///
/// # Panics
///
/// `items` panics where `open` is no character boundary of `text` or lies behind its end. For an
/// array that [`json::parse`] reads, it panics unless the ranges, each decoded alone, give as
/// many values as the whole array decodes to, each equal to the item at its place by the
/// equality of [`Value`]. Under that equality a float that is not a number equals no value,
/// itself included, so `items` also panics for an array that holds one, however its ranges
/// part it.
fn items(text: &str, open: usize) -> Option<Vec<(Value, Range<usize>)>> {
    if !text[open..].starts_with('[') {
        return None;
    }
    let (mut depth, mut quoted, mut escaped) = (0usize, false, false);
    let (mut ranges, mut from, mut close) = (Vec::new(), open + 1, None);
    for (at, byte) in text.bytes().enumerate().skip(from) {
        if quoted {
            (quoted, escaped) = (escaped || byte != b'"', !escaped && byte == b'\\');
            continue;
        }
        match byte {
            b'"' => quoted = true,
            b'[' | b'{' => depth += 1,
            b',' | b']' if depth == 0 => {
                let held = &text[from..at];
                let start = from + held.len() - held.trim_start().len();
                ranges.push(start..start + held.trim().len());
                from = at + 1;
                if byte == b']' {
                    close = Some(at);
                    break;
                }
            }
            b']' | b'}' if depth > 0 => depth -= 1,
            _ => {}
        }
    }
    let whole = &text[open..=close?];
    let Ok(Value::Array(decoded)) = json::parse(whole) else {
        return None;
    };
    // An array of no item parts into one empty range, which is no item.
    ranges.retain(|at| !at.is_empty());
    let alone: Option<Vec<Value>> = ranges
        .iter()
        .map(|at| json::parse(&text[at.clone()]).ok())
        .collect();
    assert!(
        alone.as_ref() == Some(&decoded),
        "the texts between the commas of {:?} decode to other items than the list holds",
        shown(whole)
    );
    Some(decoded.into_iter().zip(ranges).collect())
}

/// A range of a text with the text that takes its place.
type Cut = (usize, usize, String);

/// `cut` returns `text` with each of `cuts` made, none of which overlaps another.
fn cut(text: &str, mut cuts: Vec<Cut>) -> String {
    cuts.sort_unstable_by_key(|at| std::cmp::Reverse(at.0));
    let mut text = text.to_owned();
    let mut floor = text.len();
    for (from, to, with) in cuts {
        assert!(to <= floor, "two cuts of a text overlap");
        text.replace_range(from..to, &with);
        floor = from;
    }
    text
}

/// The layout of an end of the tool that lists cases, named for the writer of the tools crate
/// that the tool gives such an end its text with.
#[derive(Clone, Copy)]
enum Layout {
    /// A report, a receipt or a pair of both on one line, as the tool prints it by
    /// [`json::line_sorted`].
    Line,
    /// A report or a receipt as the tool writes its file, by [`json::indented_by_nonfinite`] with
    /// two spaces a level, and the number of objects that stand around a list of cases in it.
    Indented(usize),
    /// The output of `pins`, which writes each entry's name and value by [`json::line`].
    Entries,
}

impl Layout {
    /// The layout of a list that stands one object deeper.
    fn below(self) -> Self {
        match self {
            Layout::Indented(around) => Layout::Indented(around + 1),
            flat => flat,
        }
    }

    /// `written` returns the text that the layout's writer gives `list` at the layout's depth.
    fn written(self, list: Value) -> String {
        match self {
            Layout::Line => json::line_sorted(&list),
            Layout::Entries => json::line(&list),
            Layout::Indented(around) => {
                let mut held = list;
                for _ in 0..around {
                    let mut outer = Object::new();
                    outer.insert("", held);
                    held = Value::Object(outer);
                }
                json::indented_by_nonfinite(&held, 2)
            }
        }
    }

    /// `apart` returns the text that the layout's writer gives one item of a list with the one
    /// separator that parts it from its neighbor. `frame` is a list of the neighbor alone, which
    /// holds the text `beside`, the neighbor's name, first and last, and `whole` is that list
    /// with the item ahead of the neighbor where `follows`, and behind it otherwise.
    fn apart(self, whole: Value, frame: Value, beside: &Value, follows: bool) -> String {
        let (whole, frame) = (self.written(whole), self.written(frame));
        let quoted = json::line(beside);
        let at = if follows {
            frame.find(&quoted)
        } else {
            frame.rfind(&quoted).map(|at| at + quoted.len())
        };
        let (head, tail) = frame.split_at(at.expect("the writer names the neighbor"));
        let own = whole
            .strip_prefix(head)
            .and_then(|rest| rest.strip_suffix(tail));
        own.unwrap_or_else(|| panic!("the writer frames a list of {quoted} in two ways"))
            .to_owned()
    }
}

/// One case that [`completed`] gives a made result.
struct Completion {
    name: String,
    /// The fixture's case whose form the made result takes.
    like: String,
    /// The members the made result states behind its inputs: its trace and action counts.
    stated: Object,
    /// The constants the runner gives the case.
    constants: Object,
}

/// A fixture completed, for one row, with a made result of each case that the checkout's registry
/// declares and the fixture lacks. The replay builds a made result itself, so no start recorded
/// it and the recorded document holds nothing of it; it shows nothing about the case's model or
/// its test.
struct Completed<'a> {
    /// The row whose files the fixture completes.
    row: &'a Row,
    /// What the row's start reads in the document's place: the completed fixture, and the row's
    /// files as [`counted`] leaves them. It holds no row and no other row's files.
    document: Document,
    made: Vec<Completion>,
    /// For each shard a made case joins: the digest of the shard's logs with the count of its
    /// cases, in the fixture as given and then in the completed one.
    shards: Vec<[(String, usize); 2]>,
}

/// `completed` returns `fixture` with a made result of each case that the registry declares and
/// `fixture` lacks, for the row `row`. `fixture` is the fixture the row's start reads its cases
/// from, and `document` gives the row's files: [`started`] passes the document's recorded fixture
/// enlarged by the listed cases ([`enlarged`]), and not the recorded fixture itself. A file of the
/// row then holds the made case wherever it holds the cases of its selection: the case's result in
/// a results record, its directory with its log and its input texts, and its name in a shard's
/// command. What a row omits or replaces stays as the row states it, and a `first` that a row
/// states keeps the cases of `fixture` it held, as [`counted`] has it; those are the recorded cases
/// while each listed case sorts behind them, which [`started`] asserts ([`behind_cutoffs`]).
///
/// A made result states by value what the checkout declares of the case: its name, its command
/// from the runner's argv, its shard from the judge's selection, its outcome and exit status from
/// the declared outcome, the digests of its input texts from the runner's listing, and the trace
/// and action counts of the runner's steps. It states no port. Its `seconds` is the constant 1.0
/// that [`Fixture::entry`] writes into every case's result, and no measured time.
///
/// Its log and the members behind its inputs are text of the fixture's first case that the
/// runner declares a passing replay of committed traces, with the two counts changed, and
/// `completed` does not read whether that log passed a judge.
///
/// By value, `completed` asserts that each case it makes is declared a passing replay of
/// committed traces and that a shard selects it. By text, it asserts that the log and the
/// members it takes hold each count of their own case once. It cuts nothing.
///
/// # Panics
///
/// `completed` panics, naming the case, for a declared case that the fixture lacks and that is no
/// passing replay of committed traces: it derives no log for another kind of case. It panics as
/// [`counted`] does, naming the row and the made cases, for a `first` of the row that it cannot
/// count them into.
fn completed<'a>(fixture: &Fixture, row: &'a Row, document: &Document) -> Completed<'a> {
    let declared = declared();
    let listed = &declared.admitted;
    let held: BTreeSet<&str> = fixture
        .cases
        .iter()
        .map(|case| case.name.as_str())
        .collect();
    let steps = |case: &Case| match DISPATCH.replay_steps(case) {
        Ok(Some(steps)) if case.fields().expected == Expected::Ok => Some(steps),
        _ => None,
    };
    let counts = |steps: &[Integer]| {
        let actions = Integer::sum(steps).expect("the steps sum");
        (steps.len().to_string(), actions.to_string())
    };
    let like = || {
        let like = fixture.cases.iter().find_map(|held| {
            let case = listed.iter().find(|case| case.fields().name == held.name)?;
            Some((held, counts(&steps(case)?)))
        });
        like.expect("the fixture holds a passing replay of committed traces")
    };
    let mut whole = fixture.clone();
    let mut made = Vec::new();
    let absent = |case: &&Case| !held.contains(case.fields().name.as_str());
    for case in listed.iter().filter(absent) {
        let name = &case.fields().name;
        let Some(own) = steps(case) else {
            panic!(
                "the registry declares {name}, which the recorded fixture lacks, and the replay \
                 makes a result of a passing replay of committed traces alone"
            );
        };
        let (traces, actions) = counts(&own);
        let (like, (like_traces, like_actions)) = like();
        let swap = |text: &str, member: [&str; 2], close: &str| {
            let [lead, actions_lead] = member;
            let text = swapped(
                text,
                &format!("{lead}{like_traces}{close}"),
                &format!("{lead}{traces}{close}"),
            );
            swapped(
                &text,
                &format!("{actions_lead}{like_actions}{close}"),
                &format!("{actions_lead}{actions}{close}"),
            )
        };
        let log = swap(&fixture.logs[like.log], [" traces=", " actions="], " ");
        let tail = format!("{}, ", fixture.tails[like.tail]);
        let tail = swap(&tail, ["\"traces\": ", "\"actions\": "], ", ");
        let tail = tail.strip_suffix(", ").expect("the tail's close");
        let members = tail
            .strip_prefix(", ")
            .expect("the tail opens with a comma");
        let Ok(Value::Object(stated)) = json::parse(&format!("{{{members}}}")) else {
            panic!("{name}: {tail:?} holds no members");
        };
        let argv = declared
            .loaded
            .command(case, OsStr::new("quint"), Path::new("<case>"), None)
            .unwrap_or_else(|refusal| panic!("{refusal}"));
        let word = |word: &OsString| Value::String(word.to_str().expect("a UTF-8 word").into());
        let shard = declared
            .shards
            .iter()
            .position(|names| names.contains(name));
        whole.commands.push(json::line(&Value::Array(
            argv.iter().skip(1).map(word).collect(),
        )));
        whole.logs.push(log);
        whole.tails.push(tail.to_owned());
        whole.cases.push(Made {
            name: name.clone(),
            shard: shard.unwrap_or_else(|| panic!("no shard selects {name}")),
            violation: case.fields().expected != Expected::Ok,
            port: None,
            command: whole.commands.len() - 1,
            tail: whole.tails.len() - 1,
            log: whole.logs.len() - 1,
        });
        let settings = DISPATCH
            .constants(case)
            .unwrap_or_else(|refusal| panic!("{refusal}"));
        let mut constants = Object::new();
        for (constant, value) in settings.entries() {
            constants.insert(constant.as_str(), Value::String(value.as_str().into()));
        }
        made.push(Completion {
            name: name.clone(),
            like: like.name.clone(),
            stated,
            constants,
        });
    }
    let joined: BTreeSet<usize> = whole.cases[fixture.cases.len()..]
        .iter()
        .map(|case| case.shard)
        .collect();
    let of = |fixture: &Fixture, shard: usize| {
        let cases = fixture.cases.iter().filter(|case| case.shard == shard);
        (shard_logs(fixture, shard), cases.count())
    };
    let shards = joined
        .into_iter()
        .map(|shard| [of(fixture, shard), of(&whole, shard)])
        .collect();
    let files = counted(fixture, &whole, &row.name, &document.files[&row.name]);
    let document = Document {
        fixture: whole,
        files: HashMap::from([(row.name.clone(), files)]),
        rows: Vec::new(),
    };
    Completed {
        row,
        document,
        made,
        shards,
    }
}

/// `counted` returns `files`, the files of the row `row`, with the `first` of each `cases` entry
/// that states one of at least one grown by the made cases that sort into it. `given` is the
/// fixture [`completed`] was given and `whole` the completed one; from [`started`], `given` is the
/// recorded fixture enlarged by the listed cases, so the names this function calls recorded are the
/// first `first` of that roster. They are the recorded start's while each listed case sorts behind
/// the last of them, which [`started`] asserts ahead of this count ([`behind_cutoffs`]). The
/// recorded start made the directories of the entry's first `first` cases, of every case or of one
/// shard's, in name order. The count
/// that `counted` gives is the number of cases of the completed selection that sort at or ahead
/// of the last of those recorded cases, so [`cases`] makes the same recorded cases and each made
/// case that sorts ahead of the last of them, and no made case takes the place of a case the
/// recorded start held. A `first` of zero stays zero, a made case that sorts behind the last of
/// those cases gets no directory, and the document keeps its count: `counted` changes a copy.
///
/// # Panics
///
/// One assertion guards the count, ahead of any directory: the names under it, the made ones
/// left out, are the row's recorded first `first` names in their order, with the same last
/// name. Where it fails, as for a `first` past the recorded selection, `counted` panics with the
/// row and each made case under the count. That the count grew by the number of those made
/// cases follows from the guard by arithmetic; `counted` asserts it too, and it guards nothing
/// of its own.
///
/// `counted` also panics, with the row and each made case under the count, where it derives no
/// count: for a `first` that is the whole length of the recorded selection, and for a `first` of
/// one with a made case that sorts ahead of the row's one case.
fn counted(given: &Fixture, whole: &Fixture, row: &str, files: &[Value]) -> Vec<Value> {
    let of = "a file of a row";
    let mut files = files.to_vec();
    for entry in &mut files {
        let Value::Object(entry) = entry else {
            panic!("{of} is no object");
        };
        let (Some(Value::String(kind)), Some(first)) = (entry.get("kind"), entry.get("first"))
        else {
            continue;
        };
        if kind.to_str() != Some("cases") {
            continue;
        }
        let first = count_of(first, of).expect(of);
        if first == 0 {
            continue;
        }
        let select = entry.get("select").expect(of).clone();
        let sorted = |fixture: &Fixture| {
            let selected = fixture.selected(&select);
            let mut names: Vec<String> = selected
                .unwrap_or_else(|refusal| panic!("{refusal}"))
                .iter()
                .map(|case| case.name.clone())
                .collect();
            names.sort_unstable();
            names
        };
        let (recorded, raised) = (sorted(given), sorted(whole));
        let last = recorded.get(first - 1);
        let held = last.map_or(raised.len(), |last| {
            raised.iter().filter(|name| *name <= last).count()
        });
        let (kept, made): (Vec<&String>, Vec<&String>) = raised[..held]
            .iter()
            .partition(|name| given.made(name).is_some());
        let firsts = recorded.get(..first);
        assert!(
            firsts.is_some_and(|names| kept.iter().copied().eq(names))
                && raised[..held].last() == last,
            "the row {row} would make other cases than its recorded first {first} beside the \
             made cases {made:?}"
        );
        assert!(
            first < recorded.len(),
            "the row {row} states a first of {first}, the whole of its recorded selection, and \
             the replay derives no count there; the made cases under it are {made:?}"
        );
        assert!(
            first > 1 || made.is_empty(),
            "the row {row} makes one case, the made cases {made:?} sort ahead of it, and the \
             replay derives no count for a first of one"
        );
        assert_eq!(
            held,
            first + made.len(),
            "the row {row} counts other cases than its first {first} and the made cases \
             {made:?} among them"
        );
        let held = Integer::from_digits(false, &held.to_string()).expect("a count's digits");
        *entry.get_mut("first").expect(of) = Value::Integer(held);
    }
    files
}

impl Completion {
    /// `taken` takes the made case's entry out of a listing of cases: it pushes onto `cuts` the
    /// range of `text` that holds the entry with the one separator that parts it from its
    /// neighbor, the entry behind it or else the entry ahead. `members` are the listing's members
    /// by name with the range of each value, `layout` is the listing's, and `row` is the row
    /// whose end holds it. A listing that holds neither the case [`Completion::like`] nor the
    /// made case gives no cut.
    ///
    /// By value, `taken` asserts the entry's place: the listing holds the made case once, between
    /// the names that order around its own. By text, it asserts every byte of the cut, before
    /// the cut is made.
    ///
    /// In a report and in a receipt's bounds the range equals the text that the tool's writer of
    /// `layout` gives the asserted entry beside its neighbor: the name, the `: `, the value and
    /// the separator ([`Layout::apart`]). The asserted entry is the like case's bounds as the
    /// listing holds them, with the made case's constants and stated counts in their place. The
    /// `seconds` of those bounds are therefore the like case's, the constant 1.0 that
    /// [`Fixture::entry`] writes into every case's result.
    ///
    /// In the output of `pins` the asserted entry is the registry's entry of the case, and its
    /// name, its `: ` and its value equal the text that [`json::line`] gives them. The separator
    /// is compared with the listing's own text, since `pins` writes it from words of its own
    /// that no writer gives for a value: it equals the separator that stays beside the cut, the
    /// one ahead of the removed one or else the one behind it. The take-out stands ahead of
    /// [`normalized`], which changes neither separator, and `taken` reads both as the tool wrote
    /// them. The separator that stays is
    /// held to the recording by length and digest: a row that holds its standard output so
    /// compares the length and the SHA-256 of the whole text with the recorded pair
    /// ([`unequal`]). The comparison rests on that separator staying, which holds for one made
    /// case in a listing, so [`Completed::taken_out`] stops ahead of any cut where an output of
    /// `pins` holds more than one.
    ///
    /// # Panics
    ///
    /// `taken` panics for a listing that holds the made case without the like case, and unless
    /// a listing that holds the like case holds the made case once, in its place by name and
    /// beside a neighbor, in the text that the writer gives the asserted entry.
    ///
    /// For the output of `pins`, two stops name the made case and the row. Both apply where a
    /// made entry stands to be removed, in a listing that holds the like case: the listing
    /// holds no second separator, or the row holds its standard output as text, which
    /// [`unequal`] compares behind [`incidental`]. A listing of one entry holds no separator and
    /// reaches neither stop: `taken` cuts nothing from it and compares no frame where its entry
    /// is neither case's, and panics as above where it is the made case's or the like case's.
    fn taken(
        &self,
        text: &str,
        members: &[(String, Range<usize>)],
        layout: Layout,
        row: &Row,
        cuts: &mut Vec<Cut>,
    ) {
        let name = self.name.as_str();
        let value = |range: &Range<usize>| {
            json::parse(&text[range.clone()]).expect("a member's value is JSON")
        };
        let held: Vec<usize> = (0..members.len())
            .filter(|at| members[*at].0 == name)
            .collect();
        let Some((_, like)) = members.iter().find(|(key, _)| *key == self.like) else {
            assert!(held.is_empty(), "{name} stands without {}", self.like);
            return;
        };
        let [at] = held[..] else {
            panic!("a listing of the cases holds {name} other than once");
        };
        assert!(
            (at == 0 || members[at - 1].0.as_str() < name)
                && members
                    .get(at + 1)
                    .is_none_or(|next| name < next.0.as_str()),
            "{name} stands out of its place by name"
        );
        let expected = if matches!(layout, Layout::Entries) {
            declared().pins.get(name).cloned()
        } else {
            let Value::Object(like) = value(like) else {
                panic!("the bounds of {} are no object", self.like);
            };
            let mut bounds = Object::new();
            for (member, of_like) in like.iter() {
                let own = match member.to_str() {
                    Some("constants") => Value::Object(self.constants.clone()),
                    _ => self.stated.get_text(member).unwrap_or(of_like).clone(),
                };
                bounds.insert(member.clone(), own);
            }
            Some(Value::Object(bounds))
        };
        let expected = expected.unwrap_or_else(|| panic!("the registry holds no entry of {name}"));
        let range = &members[at].1;
        let follows = text[range.end..].starts_with(',');
        let beside = if follows {
            members.get(at + 1)
        } else {
            at.checked_sub(1).map(|ahead| &members[ahead])
        };
        let Some((beside, _)) = beside else {
            panic!("{name} stands alone in its listing");
        };
        let listed = |members: Vec<(&str, &Value)>| {
            let mut list = Object::new();
            for (member, value) in members {
                list.insert(member, value.clone());
            }
            Value::Object(list)
        };
        let neighbor = Value::String(beside.as_str().into());
        let (own, other) = ((name, &expected), (beside.as_str(), &neighbor));
        let own = if matches!(layout, Layout::Entries) {
            let entry = layout.written(listed(vec![own]));
            let entry = entry.strip_prefix('{').and_then(|it| it.strip_suffix('}'));
            let entry = entry.expect("the writer gives an object its braces");
            let between = |ahead: usize| {
                let end = members.get(ahead).filter(|_| ahead + 1 < members.len())?;
                let rest = text[end.1.end..].strip_prefix(',')?;
                Some(&text[end.1.end..text.len() - rest.trim_start().len()])
            };
            let removed = if follows { at } else { at - 1 };
            let stays = removed
                .checked_sub(1)
                .map_or_else(|| between(removed + 1), between);
            let Some(stays) = stays else {
                panic!(
                    "the row {} lists the completed case {name} beside one entry, and its \
                     listing holds no second separator to compare the removed one with",
                    row.name
                );
            };
            assert!(
                matches!(row.stdout, Held::Digest { .. }),
                "the row {} holds its standard output as text, which compares behind \
                 `incidental`, and the replay takes the completed case {name} out of a listing \
                 that a row holds by its length and digest alone",
                row.name
            );
            assert_eq!(
                between(removed),
                Some(stays),
                "the listing parts {name} from its neighbor otherwise than the entries that stay"
            );
            if follows {
                format!("{entry}{stays}")
            } else {
                format!("{stays}{entry}")
            }
        } else {
            let both = if follows {
                vec![own, other]
            } else {
                vec![other, own]
            };
            layout.apart(listed(both), listed(vec![other]), &neighbor, follows)
        };
        let to = if follows {
            text.len() - text[range.end + 1..].trim_start().len()
        } else {
            range.end
        };
        let from = to.saturating_sub(own.len());
        assert_eq!(
            text.get(from..to),
            Some(own.as_str()),
            "the tool's end holds the entry of {name} in another text than its writer gives it"
        );
        cuts.push((from, to, String::new()));
    }
}

/// `spans` returns the members of the JSON object whose `{` is the byte at `open` of `text`, each
/// by its name with the range of its value's text, or `None` where no such object stands there.
fn spans(text: &str, open: usize) -> Option<Vec<(String, Range<usize>)>> {
    let members = json::member_spans(text, open).ok()?;
    let named = |(name, range): (_, Range<usize>)| (format!("{name}"), range);
    Some(members.into_iter().map(named).collect())
}

impl Completed<'_> {
    /// `shard` reads the object at `open` of `text` as an entry of a shard manifest and pushes
    /// onto `cuts` the change of its `case_logs_sha256` and of its `cases`: for `written`, from
    /// the digest and the count of a shard of the fixture as given to those of the completed
    /// shard, and otherwise back. An object that is no such entry, and an entry of a shard that
    /// no made case joins, gives no cut.
    ///
    /// # Panics
    ///
    /// `shard` panics for an entry that holds the digest it changes beside another count than
    /// that digest's shard has, and, where it changes an entry back, for an entry that holds the
    /// digest of a joined shard's logs without the made logs.
    fn shard(&self, text: &str, open: usize, written: bool, cuts: &mut Vec<Cut>) {
        let Some(members) = spans(text, open) else {
            return;
        };
        let range = |name: &str| members.iter().find(|(key, _)| key == name);
        let (Some((_, logs)), Some((_, cases))) = (range("case_logs_sha256"), range("cases"))
        else {
            return;
        };
        for [given, whole] in &self.shards {
            let (was, now) = if written {
                (given, whole)
            } else {
                (whole, given)
            };
            let held = &text[logs.clone()];
            assert!(
                written || held != format!("\"{}\"", now.0),
                "the tool's end holds the digest of a shard's logs without its made cases"
            );
            if held != format!("\"{}\"", was.0) {
                continue;
            }
            assert_eq!(
                &text[cases.clone()],
                was.1.to_string(),
                "the shard of the logs {} counts other cases",
                was.0
            );
            cuts.push((logs.start + 1, logs.end - 1, now.0.clone()));
            cuts.push((cases.start, cases.end, now.1.to_string()));
        }
    }

    /// `as_written` returns the shard manifest `text`, stated for the fixture as given, as the
    /// judge derives it from the completed evidence: each shard a made case joins holds the digest
    /// of its logs with the made logs among them, and counts the made cases.
    fn as_written(&self, text: &str) -> String {
        let mut cuts = Vec::new();
        for (_, entry) in spans(text, 0).unwrap_or_default() {
            self.shard(text, entry.start, true, &mut cuts);
        }
        cut(text, cuts)
    }

    /// `places` walks the object at `open` of `text`, a report, a receipt, a shard manifest or an
    /// object that holds one, and pushes onto `cuts` what the made cases add to it: each made
    /// case's entry in a `cases` object, by [`Completion::taken`]; in a receipt each made case's
    /// name in `executed` with their number in `executions`; and the digest and the count of a
    /// manifest's entry of a completed shard, by [`Completed::shard`]. `layout` is the layout of
    /// a list of cases that the object holds.
    ///
    /// By value, `places` asserts of a made case in `executed` that exactly one item of the list
    /// is its name, counting every item as [`items`] decodes it, in whatever spelling, and that
    /// this one item stands in its place by name between the items beside it. The cut is taken
    /// from the ranges of the decoded items and from no search of the text: it runs from that
    /// item's first byte up to the first byte of the item behind it, or else, for the last
    /// item, from the end of the item ahead of it through that item's last byte. By text,
    /// `places` asserts every byte of the cut: it equals the text that the tool's writer of
    /// `layout` gives the name with the one separator that parts it from that neighbor. The
    /// receipt's `executions` are the list's length in decimal digits before they are lowered.
    ///
    /// # Panics
    ///
    /// `places` reads an `executed` member in an object that holds `executions` as well, and no
    /// other. It panics where that member is no list, and where the list holds a made case
    /// without its like case. For a list that holds the like case it panics, naming the row and
    /// the made case: unless exactly one decoded item of the list is the made case's name;
    /// unless that item orders by name behind the item ahead of it and ahead of the item behind
    /// it, where each stands; and unless the cut's text is the writer's. In such a list a name
    /// that stands once in another spelling than the writer's is therefore not cut: the replay
    /// stops at that item's place by name where the item stands out of it, and otherwise at the
    /// text. `places` does not check that the whole list is sorted, and it does not check the
    /// spelling of an item that stays.
    /// Where it takes a made case out of the list, it panics unless the `executions` state the
    /// list's length.
    fn places(&self, text: &str, open: usize, layout: Layout, cuts: &mut Vec<Cut>) {
        let Some(members) = spans(text, open) else {
            return;
        };
        let object = |at: &Range<usize>| text[at.start..].starts_with('{');
        for (name, at) in members.iter().filter(|(_, at)| object(at)) {
            match name.as_str() {
                "cases" => {
                    let listing = spans(text, at.start).expect("the cases are an object");
                    for made in &self.made {
                        made.taken(text, &listing, layout, self.row, cuts);
                    }
                }
                "bounds" | "receipt" | "report" | "shards" => {
                    self.places(text, at.start, layout.below(), cuts);
                }
                _ => self.shard(text, at.start, false, cuts),
            }
        }
        let range = |name: &str| members.iter().find(|(key, _)| key == name);
        let (Some((_, list)), Some((_, count))) = (range("executed"), range("executions")) else {
            return;
        };
        let Some(executed) = items(text, list.start) else {
            panic!("the executed cases are no list");
        };
        let row = &self.row.name;
        let held = |name: &str| -> Vec<usize> {
            let name = Value::String(name.into());
            (0..executed.len())
                .filter(|at| executed[*at].0 == name)
                .collect()
        };
        let before = |one: usize, other: usize| match (&executed[one].0, &executed[other].0) {
            (Value::String(one), Value::String(other)) => one < other,
            _ => false,
        };
        let mut taken = 0;
        for made in &self.made {
            let name = made.name.as_str();
            let runs = held(name);
            if held(&made.like).is_empty() {
                assert!(runs.is_empty(), "{name} ran without {}", made.like);
                continue;
            }
            let [at] = runs[..] else {
                panic!(
                    "the row {row} lists the completed case {name} {} times among the {} items \
                     of its executed cases, and the replay takes out a name that stands once",
                    runs.len(),
                    executed.len()
                );
            };
            assert!(
                (at == 0 || before(at - 1, at)) && (at + 1 == executed.len() || before(at, at + 1)),
                "the row {row} lists the completed case {name} out of its place by name among \
                 the executed cases"
            );
            let (own, range) = &executed[at];
            let follows = at + 1 < executed.len();
            let beside = if follows {
                executed.get(at + 1)
            } else {
                at.checked_sub(1).map(|ahead| &executed[ahead])
            };
            let Some((beside, stays)) = beside else {
                panic!("{name} ran alone");
            };
            let (from, to) = if follows {
                (range.start, stays.start)
            } else {
                (stays.end, range.end)
            };
            let both = if follows {
                vec![own.clone(), beside.clone()]
            } else {
                vec![beside.clone(), own.clone()]
            };
            let frame = Value::Array(vec![beside.clone()]);
            let written = layout.apart(Value::Array(both), frame, beside, follows);
            assert_eq!(
                &text[from..to],
                written,
                "the row {row} lists the run of the completed case {name} in another text than \
                 its writer gives it"
            );
            cuts.push((from, to, String::new()));
            taken += 1;
        }
        if taken > 0 {
            assert_eq!(
                &text[count.clone()],
                executed.len().to_string(),
                "the receipt counts other executions than it lists"
            );
            let without = (executed.len() - taken).to_string();
            cuts.push((count.start, count.end, without));
        }
    }

    /// `taken_out` returns `text`, a stream or a file of the tool's end on the completed
    /// evidence, without what the made cases add to it, so that the rest compares with the end
    /// recorded on evidence that lacks them. A text that opens with a brace alone on its line is
    /// read in the layout of the tool's files, another text that opens with a brace in the layout
    /// of the tool's printed line, and any other text as the output of `pins`.
    ///
    /// What `taken_out` cuts, and what it asserts of each cut before it makes any:
    ///
    /// - A made case's entry in the `cases` of a report or of a receipt's bounds, and its entry
    ///   in the output of `pins`, each with one separator. [`Completion::taken`] asserts the
    ///   entry's place by value and every byte of the cut by text. In a report and in a
    ///   receipt's bounds the tool's writer of that layout gives the text of the asserted entry
    ///   and of its separator. In the output of `pins` the writer gives the text of the asserted
    ///   entry alone, and the separator that stays in the listing gives the removed one's.
    /// - A made case's name in the `executed` of a receipt that holds its `executions` as well,
    ///   with one separator, and that many from the `executions`. [`Completed::places`] asserts
    ///   by value that exactly one decoded item of the list is the name and that it stands in
    ///   its place, takes the cut from that item's own range, asserts the cut by text against
    ///   the writer's, and asserts the count by text before it lowers it.
    /// - In a shard manifest's entry that holds the digest of the completed shard's logs, the
    ///   digest and the count, in whose place it puts those of the shard as given.
    ///   [`Completed::shard`] asserts both by text before it changes them.
    ///
    /// An asserted entry of bounds holds the like case's `seconds`, the constant 1.0 that
    /// [`Fixture::entry`] writes into every case's result; no cut removes a measured time. A text
    /// that holds none of these places returns as it stands, and so does a listing or an
    /// `executed` list that holds neither a made case nor its like case, and an `executed` list
    /// in an object without `executions`, which [`Completed::places`] does not read.
    ///
    /// # Panics
    ///
    /// `taken_out` itself panics, naming the row and each made case, for an output of `pins` that
    /// holds more than one made case. Its other stops are those of [`Completion::taken`],
    /// [`Completed::places`] and [`Completed::shard`], each where that function states it, and
    /// that of [`cut`], which refuses two cuts that overlap.
    fn taken_out(&self, text: &str) -> String {
        let mut cuts = Vec::new();
        if text.starts_with('{') {
            let layout = if text.starts_with("{\n") {
                Layout::Indented(1)
            } else {
                Layout::Line
            };
            self.places(text, 0, layout, &mut cuts);
            return cut(text, cuts);
        }
        let listing = format!("{{{text}}}");
        if let Some(members) = spans(&listing, 0) {
            let held = |made: &&Completion| members.iter().any(|(key, _)| *key == made.name);
            let listed: Vec<&str> = self
                .made
                .iter()
                .filter(held)
                .map(|made| &*made.name)
                .collect();
            assert!(
                listed.len() < 2,
                "the row {} lists the completed cases {} in one output, and the replay compares \
                 a removed separator with one that stays for one completed case alone",
                self.row.name,
                listed.join(", ")
            );
            for made in &self.made {
                made.taken(&listing, &members, Layout::Entries, self.row, &mut cuts);
            }
        }
        let listing = cut(&listing, cuts);
        listing[1..listing.len() - 1].to_owned()
    }
}

/// `behind_cutoffs` holds each listed case behind every cutoff of the row's files. A `cases` entry that
/// states a `first` of one or more makes the first `first` cases of its selection in name order, which
/// the recording counted over `frozen`, the recorded fixture. The replay counts them over the enlarged
/// one ([`counted`]), so a case of `listed` that sorted at or ahead of the last of those recorded cases
/// would take the place of a recorded case under the same count.
///
/// # Errors
///
/// `behind_cutoffs` names the first such case of `listed` with the cutoff's name and count, and returns
/// the refusal of an entry it cannot read.
fn behind_cutoffs(files: &[Value], frozen: &Fixture, listed: &Fixture) -> Result<(), String> {
    let of = "a file of a row";
    for entry in files {
        let entry = object_of(entry, of)?;
        let (Some(Value::String(kind)), Some(first)) = (entry.get("kind"), entry.get("first"))
        else {
            continue;
        };
        let first = count_of(first, of)?;
        if kind.to_str() != Some("cases") || first == 0 {
            continue;
        }
        let select = member(entry, "select", of)?;
        let mut recorded = frozen.selected(select)?;
        recorded.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        let Some(cutoff) = recorded.get(first - 1) else {
            continue;
        };
        let ahead = |case: &&&Made| case.name <= cutoff.name;
        if let Some(case) = listed.selected(select)?.iter().find(ahead) {
            return Err(format!(
                "the listed case {} sorts at or ahead of {}, the last of the first {first} recorded \
                 cases that a row makes",
                case.name, cutoff.name
            ));
        }
    }
    Ok(())
}

/// Runs `judge-quint` with the row's files, arguments and environment.
///
/// `started` builds the row's files from the fixture returned by [`completed`], which it gives the
/// fixture of `prepared`, the document's recorded fixture enlarged by the listed cases, and the row's
/// files of `document`. It holds each raw output
/// to name order ([`in_name_order`]) ahead of the two removals, and records a fault of that read.
/// Each output behind [`Completed::taken_out`] takes the document's form by [`recorded_form`], whose
/// fault `started` records.
///
/// The child test process runs `judge_quint::run_declared` under `laid`.
///
/// # Panics
///
/// `started` panics, naming the row, where a listed case sorts at or ahead of a cutoff of the row's
/// files ([`behind_cutoffs`]), ahead of the row's directory.
fn started(row: &Row, document: &Document, prepared: &Prepared, laid: &Laid) -> Given {
    let added = &prepared.added;
    if let Err(fault) = behind_cutoffs(&document.files[&row.name], &document.fixture, born()) {
        panic!("the row {}: {fault}", row.name);
    }
    let completed = completed(&prepared.fixture, row, document);
    let (fixture, document) = (&completed.document.fixture, &completed.document);
    let made = Scratch::within(scratch_root(), "judge-quint-replay");
    let scratch = made.0.as_path();
    let rooted = Rooted::opened(scratch);
    materialized(&rooted, &document.files[&row.name], fixture);
    let before = snapshot(scratch);
    let arguments: Vec<String> = row
        .arguments
        .iter()
        .map(|argument| argument.replace("<scratch>", scratch.to_str().expect("a UTF-8 path")))
        .collect();
    let (mut command, token) =
        judge_command((!row.at_top).then_some(scratch), laid.path(), &arguments);
    for name in RUN_VARIABLES {
        command.env_remove(name);
    }
    command.envs(row.environment.iter().map(|(name, value)| (name, value)));
    let ended = bounded(command, WITHIN);
    let after = snapshot(scratch);
    let mut digests: Vec<(String, String)> = Vec::new();
    let mut named = |digest: String, token: String| {
        if !digests.iter().any(|(held, _)| *held == digest) {
            digests.push((digest, token));
        }
    };
    for (name, text) in &row.derived {
        let text = expanded(&manifest(text, added), &rooted, fixture);
        let text = completed.as_written(&text);
        named(
            hexdigest(text.as_bytes()),
            format!("<sha256:derived/{name}>"),
        );
    }
    for path in lane_files(scratch) {
        let read = regular(&scratch.join(&path)).expect("the lane's file reads");
        named(hexdigest(&read), format!("<sha256:{path}>"));
    }
    let succeeded = ended.status.success();
    let mut faults = Vec::new();
    let mut text = |bytes: &[u8], part: &str| {
        let raw = String::from_utf8_lossy(bytes);
        faults.extend(in_name_order(row, part, succeeded, &raw).err());
        let enlarged = completed.taken_out(&raw);
        let (text, fault) =
            recorded_form(row, part, succeeded, &enlarged, added, scratch, &digests);
        faults.extend(fault);
        text
    };
    let (mut written, mut other) = (BTreeMap::new(), Vec::new());
    for (path, state) in &after {
        if before.get(path) == Some(state) {
            continue;
        }
        if state.starts_with("file ") {
            let read = regular(&scratch.join(path)).expect("the written file reads");
            written.insert(path.clone(), text(&read, path));
        } else {
            other.push(format!("{path} is a {state}"));
        }
    }
    other.extend(
        before
            .keys()
            .filter(|path| !after.contains_key(*path))
            .map(|path| format!("{path} is removed")),
    );
    let judged = judged(&ended.stdout).unwrap_or_else(|unled| {
        other.push(unled);
        &ended.stdout
    });
    if !token.taken() {
        other.push("the start left its token unclaimed".to_owned());
    }
    let (stdout, stderr) = (text(judged, "stdout"), text(&ended.stderr, "stderr"));
    other.extend(faults);
    Given {
        status: ended.status.code(),
        stdout,
        stderr,
        written,
        other,
    }
}

/// The judge's bytes follow [`PREAMBLE`] on a start's standard output.
fn judged(stdout: &[u8]) -> Result<&[u8], String> {
    stdout.strip_prefix(PREAMBLE.as_bytes()).ok_or_else(|| {
        format!(
            "the start's standard output begins {:?} and not with the test harness's line for \
             one case",
            shown(&String::from_utf8_lossy(stdout))
        )
    })
}

fn shown(text: &str) -> String {
    let mut shown: String = text.chars().take(400).collect();
    if shown.len() < text.len() {
        shown.push_str(" ...");
    }
    shown
}

/// The pieces of a text: its lines, each cut ahead of every member that follows another on the
/// line.
fn pieces(text: &str) -> impl Iterator<Item = &str> {
    text.split('\n').flat_map(|line| line.split(", \""))
}

/// `alone` returns the first four pieces of `text` that `other` holds fewer times, as shown.
fn alone(text: &str, other: &str) -> Vec<String> {
    let mut held: HashMap<&str, usize> = HashMap::new();
    for piece in pieces(other) {
        *held.entry(piece).or_default() += 1;
    }
    pieces(text)
        .filter(|piece| match held.get_mut(piece) {
            Some(count) if *count > 0 => {
                *count -= 1;
                false
            }
            _ => true,
        })
        .take(4)
        .map(shown)
        .collect()
}

/// `unequal` returns how `given` differs from what the document holds: for a held text the
/// pieces that one side alone holds, and for a held digest both lengths and digests.
/// `incidental` normalizes usage blocks, program-name prefixes and OS-error text for comparison. It
/// replaces a line starting with `usage: ` and all immediately following lines starting with a space
/// with `<usage>\n`. At the start of a remaining line, it replaces `judge-quint.py: error: ` or
/// `judge-quint: error: ` with `<program>: error: `. It replaces the script's `[Errno N] <words>`,
/// with an optional `: '<path>'` suffix, and the tool's `<words> (os error N)` with `<os-error N>`.
fn incidental(text: &str) -> String {
    static SCRIPT: OnceLock<regex::Regex> = OnceLock::new();
    static TOOL: OnceLock<regex::Regex> = OnceLock::new();
    let script = SCRIPT.get_or_init(|| {
        regex::Regex::new(r"\[Errno (\d+)\] [^:'\n]+(?:: '(?:[^'\\\n]|\\.)*')?").expect("a pattern")
    });
    let tool = TOOL.get_or_init(|| {
        regex::Regex::new(r"[A-Z][a-z][a-z ]*? \(os error (\d+)\)").expect("a pattern")
    });
    let mut lines = Vec::new();
    let mut usage = false;
    for line in text.split_inclusive('\n') {
        if line.starts_with("usage: ") {
            usage = true;
            lines.push("<usage>\n".to_owned());
            continue;
        }
        if usage && line.starts_with(' ') {
            continue;
        }
        usage = false;
        let line = ["judge-quint.py: error: ", "judge-quint: error: "]
            .iter()
            .find_map(|program| line.strip_prefix(program))
            .map_or_else(
                || line.to_owned(),
                |rest| format!("<program>: error: {rest}"),
            );
        lines.push(line);
    }
    let text = lines.concat();
    let text = script.replace_all(&text, "<os-error $1>");
    tool.replace_all(&text, "<os-error $1>").into_owned()
}

fn unequal(held: &Held, given: &str) -> Option<String> {
    match held {
        Held::Text(text) if incidental(text) == incidental(given) => None,
        Held::Text(text) => {
            let (text, given) = (incidental(text), incidental(given));
            Some(format!(
                "the script alone gave {:?}, the tool alone {:?}",
                alone(&text, &given),
                alone(&given, &text)
            ))
        }
        Held::Digest { bytes, sha256 } => {
            let found = hexdigest(given.as_bytes());
            (given.len() != *bytes || found != *sha256).then(|| {
                format!(
                    "the script gave {bytes} bytes of SHA-256 {sha256}, the tool {} bytes of SHA-256 \
                     {found}, which start {:?}",
                    given.len(),
                    shown(given)
                )
            })
        }
    }
}

/// `differences` returns one line for each part of `given` that differs from the row: the exit
/// status, a stream, a written file, a file the row holds and the start did not write, and an
/// entry the start removed or made as another kind than a file.
fn differences(row: &Row, given: &Given) -> Vec<String> {
    let of = format!("{} {}", row.word, row.name);
    let mut found = Vec::new();
    if given.status != Some(row.status) {
        found.push(format!(
            "{of}: status: the script exited {}, the tool {:?}",
            row.status, given.status
        ));
    }
    for (part, held, text) in [
        ("stdout", &row.stdout, &given.stdout),
        ("stderr", &row.stderr, &given.stderr),
    ] {
        found.extend(unequal(held, text).map(|how| format!("{of}: {part}: {how}")));
    }
    for (path, held) in &row.written {
        match given.written.get(path) {
            Some(text) => {
                found.extend(unequal(held, text).map(|how| format!("{of}: {path}: {how}")))
            }
            None => found.push(format!(
                "{of}: {path}: the script wrote it, the tool did not"
            )),
        }
    }
    for path in given
        .written
        .keys()
        .filter(|path| !row.written.contains_key(*path))
    {
        found.push(format!(
            "{of}: {path}: the tool wrote it, the script did not"
        ));
    }
    found.extend(given.other.iter().map(|entry| format!("{of}: {entry}")));
    found
}

/// What a replay of one word gave: the count of rows that ran and each difference found.
#[derive(Debug)]
struct Replayed {
    executed: usize,
    differences: Vec<String>,
}

/// `replayed` starts the tool on each row of `word` that `chosen` admits and compares what each
/// start gave with its row. A `properties` row whose model differs in the checkout from the
/// recorded digest is passed over with a printed line.
///
/// # Errors
///
/// `replayed` returns the sentence of [`held`] for rows other than the recorded ones, and a
/// sentence for a word of which no row ran.
/// `replayed` skips rows named in `RETIRED`. For the first two entries, the refusal messages differ
/// in the command that mints a host run: the script's sentence names `python3
/// scripts/judge-quint.py host-run` and the tool's `bash scripts/tool.sh judge-quint host-run`. The
/// last three are refusals for which the library fixtures `readers_recorded.json` and
/// `identity_recorded.json` record the tool's messages: nesting past the reader's depth, a link loop
/// and a write to a link, where the script names the path as `PosixPath(...)`.
const RETIRED: [&str; 5] = [
    "shards_under_no_run_are_a_tool_failure",
    "a_host_run_s_name_in_a_ci_variable_is_a_tool_failure",
    "an_identity_nested_past_the_reader_s_depth_is_a_tool_failure",
    "a_case_directory_that_cannot_be_resolved_is_a_tool_failure",
    "a_report_at_a_link_is_not_written",
];

fn replayed(
    document: &Document,
    word: &str,
    chosen: &dyn Fn(&Row) -> bool,
) -> Result<Replayed, String> {
    let declared = declaration();
    let rows = chosen_rows(document, word, chosen)?;
    let laid = Laid::new(&declared.registry, &declared.names);
    Ok(started_rows(document, &rows, &laid))
}

fn chosen_rows<'a>(
    document: &'a Document,
    word: &str,
    chosen: &dyn Fn(&Row) -> bool,
) -> Result<Vec<&'a Row>, String> {
    held(&document.rows)?;
    rostered(&document.fixture)?;
    let mut rows = Vec::new();
    for row in document
        .rows
        .iter()
        .filter(|row| row.word == word && chosen(row) && !RETIRED.contains(&row.name.as_str()))
    {
        match &row.model {
            Some((path, sha256)) if checkout_digest(path) != *sha256 => {
                println!(
                    "{word} {}: passed over, {path} differs from the recorded model",
                    row.name
                );
            }
            _ => rows.push(row),
        }
    }
    if rows.is_empty() {
        return Err(format!("no row of {word} ran"));
    }
    Ok(rows)
}

fn started_rows(document: &Document, rows: &[&Row], laid: &Laid) -> Replayed {
    let shared = prepared(&document.fixture);
    let next = AtomicUsize::new(0);
    let work = || {
        let mut found = Vec::new();
        loop {
            let at = next.fetch_add(1, Ordering::Relaxed);
            let Some(row) = rows.get(at) else {
                return found;
            };
            found.push((at, differences(row, &started(row, document, &shared, laid))));
        }
    };
    let mut found: Vec<(usize, Vec<String>)> = std::thread::scope(|scope| {
        let starts: Vec<_> = (0..most().min(rows.len()))
            .map(|_| scope.spawn(work))
            .collect();
        starts
            .into_iter()
            .flat_map(|start| start.join().expect("a row's start ends"))
            .collect()
    });
    found.sort_by_key(|&(at, _)| at);
    let differences = found.into_iter().flat_map(|(_, found)| found).collect();
    Replayed {
        executed: rows.len(),
        differences,
    }
}

fn settled(word: &str) {
    let document = recorded();
    let replayed =
        replayed(&document, word, &|_| true).unwrap_or_else(|refusal| panic!("{refusal}"));
    assert!(
        replayed.differences.is_empty(),
        "{} differences over {} rows of {word}:\n{}",
        replayed.differences.len(),
        replayed.executed,
        replayed.differences.join("\n")
    );
}

/// `apart` runs `body` in a process of its own. Without [`APART`] it starts this executable with
/// the exact name of `case`, a case of this module, and with [`APART`] set, where the case calls
/// `apart` again and `body` runs. It requires that process to exit 0 within [`CASE`] with one
/// passed case, and prints each line the process wrote about a row it passed over.
///
/// The rows' texts, each case's input texts among them, then stand in the memory of the started
/// process. Each start of a child copies the starting process's page tables while the allocator's
/// locks are held, so those texts add nothing to the starts of the executable's other cases.
fn apart(case: &str, body: impl FnOnce()) {
    if std::env::var_os(APART).is_some() {
        return body();
    }
    let mut command = Command::new(std::env::current_exe().expect("the test executable is known"));
    command
        .arg("--exact")
        .arg(crate::case_id(module_path!(), case))
        .arg("--nocapture")
        .env(APART, "1");
    let output = bounded(command, CASE);
    let stdout = String::from_utf8_lossy(&output.stdout);
    for line in stdout
        .lines()
        .filter(|line| line.contains(": passed over, "))
    {
        println!("{line}");
    }
    assert!(
        output.status.success() && stdout.contains("test result: ok. 1 passed;"),
        "{case} in a process of its own exited with {}\n{stdout}{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn shard_gives_what_the_script_gave_on_each_row() {
    apart(
        stringify!(shard_gives_what_the_script_gave_on_each_row),
        || settled("shard"),
    );
}

#[test]
fn judge_gives_what_the_script_gave_on_each_row() {
    apart(
        stringify!(judge_gives_what_the_script_gave_on_each_row),
        || settled("judge"),
    );
}

#[test]
fn pins_gives_what_the_script_gave_on_each_row() {
    apart(
        stringify!(pins_gives_what_the_script_gave_on_each_row),
        || settled("pins"),
    );
}

#[test]
fn derive_gives_what_the_script_s_function_gave_on_each_row() {
    apart(
        stringify!(derive_gives_what_the_script_s_function_gave_on_each_row),
        || settled("derive"),
    );
}

#[test]
fn properties_gives_what_the_verifier_s_function_gave_on_each_model() {
    apart(
        stringify!(properties_gives_what_the_verifier_s_function_gave_on_each_model),
        || settled("properties"),
    );
}

pub(crate) fn text() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(RECORDED);
    let text = fs::read_to_string(path).expect("the recorded document reads");
    assert_eq!(hexdigest(text.as_bytes()), RECORDED_SHA256, "{RECORDED}");
    text
}

#[derive(Clone, Copy, Debug)]
struct Waits {
    start: Duration,
    answer: Duration,
    release: Duration,
}

const QUEUE_WAITS: Waits = Waits {
    start: Duration::from_secs(10),
    answer: Duration::from_secs(10),
    release: Duration::from_secs(10),
};

#[derive(Debug, PartialEq)]
enum Unanswered {
    Unstarted,
    Silent { ended: bool },
}

fn answered<T: Send + 'static>(
    queue: &Path,
    waits: Waits,
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, Unanswered> {
    let (started, starts) = mpsc::channel();
    let (answer, answers) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        let _ = started.send(Instant::now());
        let _ = answer.send(work());
    });
    let Ok(start) = starts.recv_timeout(waits.start) else {
        return Err(Unanswered::Unstarted);
    };
    let left = (start + waits.answer).saturating_duration_since(Instant::now());
    match answers.recv_timeout(left) {
        Ok(answer) => {
            worker.join().expect("the worker ends behind its answer");
            Ok(answer)
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => match worker.join() {
            Err(panicked) => std::panic::resume_unwind(panicked),
            Ok(()) => panic!("the worker ended with no answer"),
        },
        Err(mpsc::RecvTimeoutError::Timeout) => {
            let end = Instant::now() + waits.release;
            while !worker.is_finished() && Instant::now() < end {
                let writer = OpenOptions::new()
                    .write(true)
                    .custom_flags(libc::O_NONBLOCK)
                    .open(queue);
                drop(writer);
                std::thread::sleep(Duration::from_millis(10));
            }
            let ended = worker.is_finished();
            Err(Unanswered::Silent { ended })
        }
    }
}

fn answered_within<T: Send + 'static>(
    queue: &Path,
    state: &str,
    work: impl FnOnce() -> T + Send + 'static,
) -> T {
    answered(queue, QUEUE_WAITS, work).unwrap_or_else(|unanswered| {
        panic!("{state}: the worker gave no answer under {QUEUE_WAITS:?}: {unanswered:?}")
    })
}

#[test]
fn the_release_of_a_queue_ends_at_its_bound_where_no_reader_comes() {
    let made = Scratch::within(scratch_root(), "judge-quint-release");
    let queue = made.0.join("queue");
    let fifo = Command::new("/usr/bin/mkfifo")
        .arg("-m")
        .arg("600")
        .arg(&queue)
        .status()
        .expect("mkfifo starts");
    assert!(fifo.success());
    let waits = Waits {
        start: Duration::from_secs(10),
        answer: Duration::from_millis(50),
        release: Duration::from_millis(200),
    };
    let (hold, held) = mpsc::channel::<()>();
    let (ends, ended) = mpsc::channel();
    let unread = queue.clone();
    std::thread::spawn(move || {
        let _ = ends.send(answered(&unread, waits, move || held.recv().is_err()));
    });
    let idle = ended.recv_timeout(Duration::from_secs(30));
    drop(hold);
    assert_eq!(idle, Ok(Err(Unanswered::Silent { ended: false })));
    let waits = Waits {
        release: Duration::from_secs(10),
        ..waits
    };
    let reader = queue.clone();
    let blocked = answered(&queue, waits, move || File::open(&reader).is_ok());
    assert_eq!(blocked, Err(Unanswered::Silent { ended: true }));
}

#[test]
fn a_snapshot_hashes_regular_files_alone_and_opens_no_entry_of_another_kind() {
    let made = Scratch::within(scratch_root(), "judge-quint-snapshot");
    let scratch = made.0.clone();
    Rooted::opened(&scratch).file("file", "made\n");
    DirBuilder::new()
        .mode(0o700)
        .create(scratch.join("directory"))
        .expect("the directory is made");
    symlink("file", scratch.join("link")).expect("the link is made");
    let queue = scratch.join("queue");
    let fifo = Command::new("/usr/bin/mkfifo")
        .arg("-m")
        .arg("600")
        .arg(&queue)
        .status()
        .expect("mkfifo starts");
    assert!(fifo.success());
    let found = answered_within(&queue, "the snapshot", move || snapshot(&scratch));
    let found: Vec<(String, String)> = found.into_iter().collect();
    let pairs: Vec<(&str, &str)> = found
        .iter()
        .map(|(path, state)| (path.as_str(), state.as_str()))
        .collect();
    let file = format!("file {}", hexdigest(b"made\n"));
    assert_eq!(
        pairs,
        [
            ("directory", "directory"),
            ("file", file.as_str()),
            ("link", "link file"),
            ("queue", "other"),
        ]
    );
}

#[test]
fn a_document_recorded_from_another_commit_or_blob_is_refused() {
    let text = text();
    for (held, other) in [(COMMIT, "0".repeat(40)), (BLOB, "1".repeat(40))] {
        let refusal = document(&text.replace(held, &other)).expect_err("another head is refused");
        assert!(
            refusal.contains(&other) && refusal.contains(held),
            "{refusal}"
        );
    }
}

fn nested<'a>(head: &'a mut Object, key: &str) -> &'a mut Object {
    match head.get_mut(key) {
        Some(Value::Object(inner)) => inner,
        _ => panic!("the head holds no object {key}"),
    }
}

#[test]
fn a_head_whose_over_or_command_disagrees_with_its_base_blobs_or_registry_is_refused() {
    let text = text();
    let Ok(Value::Object(whole)) = json::parse_unique(&text) else {
        panic!("the document is no JSON object");
    };
    let Some(Value::Object(head)) = whole.get("recorded") else {
        panic!("the document holds no head");
    };
    let sweep = swept().expect("the sweep recording holds its over");
    assert_eq!(overlay(head, sweep), Ok(()));
    let refused = |sweep: &Object, change: &dyn Fn(&mut Object)| {
        let mut head = head.clone();
        change(&mut head);
        overlay(&head, sweep).expect_err("a changed head is refused")
    };
    let word = |text: &str| Value::String(text.into());
    let invoked = "the head's command is not the invocation its commit, over and registry give";
    let (model, joins) = ("quint/watermark.qnt", "quint/joins.qnt");
    let other = "0".repeat(40);
    assert_eq!(
        refused(sweep, &|head| head.insert("commit", word(&other))),
        invoked
    );
    assert_eq!(
        refused(sweep, &|head| nested(head, "registry")
            .insert("sha256", word(&"0".repeat(64)))),
        format!(
            "the head's registry digests to {}, and the rows were recorded over {REGISTRY_SHA256}",
            "0".repeat(64)
        )
    );
    for path in [model, joins] {
        assert_eq!(
            refused(sweep, &|head| nested(nested(head, "over"), "blobs")
                .insert(path, word(&other))),
            invoked,
            "{path}"
        );
    }
    assert_eq!(
        refused(sweep, &|head| nested(head, "over")
            .insert("commit", word(&other))),
        invoked
    );
    let stated = text_of(head.get("command").expect("a command"), "the command").unwrap();
    let program = text_of(head.get("program").expect("a program"), "the program").unwrap();
    assert_eq!(
        refused(sweep, &|head| head.insert(
            "command",
            word(&stated.replace("is lifted for the overlay", "holds"))
        )),
        invoked
    );
    assert_eq!(
        refused(sweep, &|head| head
            .insert("program", word(&program.replace(CLEAN, "pass")))),
        "the program asserts a clean worktree on 0 lines"
    );
    assert_eq!(
        refused(sweep, &|head| head.insert(
            "program",
            word(&format!("{program}\nHEAD[\"over\"] = OVER\n"))
        )),
        "the program writes a member over"
    );
    let cut = program
        .find(CLEAN)
        .expect("the program holds its clean line")
        + CLEAN.len();
    for other in [
        format!("{}\n", &program[..cut]),
        format!("{program}HEAD['over'] = OVER\n"),
    ] {
        assert_eq!(
            refused(sweep, &|head| head.insert("program", word(&other))),
            "the program is another text than the one the command starts"
        );
    }
    assert_eq!(
        refused(sweep, &|head| nested(head, "over")
            .insert("step", word("step 4 of command"))),
        format!("over.step reads \"step 4 of command\", and {STEP:?} writes the member")
    );
    assert_eq!(
        refused(sweep, &|head| nested(head, "over")
            .insert("registry", word("verification/quint/other.json"))),
        format!(
            "over.registry names verification/quint/other.json, and the head's registry is {REGISTRY}"
        )
    );
    assert_eq!(
        refused(sweep, &|head| nested(head, "over")
            .insert("changed", Value::Array(vec![word("quint/window.qnt")]))),
        "over.changed names quint/window.qnt, which over.paths does not list"
    );
    assert_eq!(
        refused(sweep, &|head| {
            nested(nested(head, "over"), "blobs").remove(joins);
        }),
        "over.blobs names other paths than over.paths"
    );
    assert_eq!(
        refused(sweep, &|head| nested(head, "over")
            .insert("tree", word(&other))),
        "the head's over holds other members than its six"
    );
    let mut moved = sweep.clone();
    nested(&mut moved, "blobs").insert(joins, word(&other));
    assert_eq!(
        refused(&moved, &|_| ()),
        "over.blobs is not the sweep recording's"
    );
    for (key, value) in [
        ("commit", word(&other)),
        ("paths", Value::Array(vec![word(model)])),
        ("changed", Value::Array(vec![word(model)])),
    ] {
        let mut moved = sweep.clone();
        moved.insert(key, value);
        assert_eq!(
            refused(&moved, &|_| ()),
            format!("over.{key} is not the sweep recording's")
        );
    }
    let wired = document(&text.replace(STEP, "step 4 of command"))
        .expect_err("the document's reader holds the head to its overlay");
    assert!(wired.starts_with("over.step reads "), "{wired}");
}

#[test]
fn a_row_without_one_of_its_outputs_is_refused() {
    let Ok(Value::Object(whole)) = json::parse_unique(&text()) else {
        panic!("the document is no JSON object");
    };
    let Some(Value::Array(rows)) = whole.get("rows") else {
        panic!("the document holds no rows");
    };
    let Some(Value::Object(row)) = rows.first() else {
        panic!("the document holds no row");
    };
    for output in ["status", "stdout", "stderr", "written"] {
        let mut lacking = row.clone();
        lacking.remove(output);
        let refusal =
            row_of(&Value::Object(lacking), &[]).expect_err("a row without an output is refused");
        assert!(
            refusal.ends_with(&format!("holds no {output}")),
            "{refusal}"
        );
    }
    for (member, value, said) in [
        (
            "directory",
            Value::String("elsewhere".into()),
            "starts in \"elsewhere\", which is neither checkout nor scratch",
        ),
        ("head", Value::Bool(false), "holds a head other than true"),
        ("head", Value::Null, "holds a head other than true"),
    ] {
        let mut other = row.clone();
        other.insert(member, value);
        let refusal =
            row_of(&Value::Object(other), &[]).expect_err("a row of another form is refused");
        assert!(refusal.ends_with(said), "{refusal}");
    }
}

#[test]
fn a_row_that_sets_a_variable_of_the_start_is_refused() {
    let Ok(Value::Object(whole)) = json::parse_unique(&text()) else {
        panic!("the document is no JSON object");
    };
    let Some(Value::Array(rows)) = whole.get("rows") else {
        panic!("the document holds no rows");
    };
    let Some(Value::Object(row)) = rows.first() else {
        panic!("the document holds no row");
    };
    let with = |names: &[String]| {
        let mut environment = Object::new();
        for name in names {
            environment.insert(name.as_str(), Value::String("1".into()));
        }
        let mut row = row.clone();
        row.remove("environment");
        row.insert("environment", Value::Object(environment));
        row_of(&Value::Object(row), &[])
    };
    let ordinary = "GITHUB_RUN_ID".to_owned();
    let read = with(std::slice::from_ref(&ordinary)).expect("a run's variable reads");
    assert_eq!(read.environment, [(ordinary.clone(), "1".to_owned())]);
    let prefixed =
        ["ARGC", "ARG1", "DECLARED", "ROLE", "UNUSED"].map(|part| format!("{START}{part}"));
    let kept = ["PATH", "HOME", "LLVM_PROFILE_FILE"].map(str::to_owned);
    let (start, _) = judge_command(None, Path::new("laid"), &["shard".to_owned()]);
    let set = start
        .get_envs()
        .map(|(name, _)| name.to_str().expect("a UTF-8 name").to_owned());
    let mut reserved: Vec<String> = prefixed.into_iter().chain(kept).chain(set).collect();
    reserved.sort_unstable();
    reserved.dedup();
    assert!(reserved.contains(&format!("{START}ARG1")), "{reserved:?}");
    for reserved in reserved {
        let refusal = with(&[ordinary.clone(), reserved.clone()])
            .expect_err("a row that sets a variable of the start is refused");
        let sentence = format!("sets {reserved}, a variable of the replay's own start");
        assert!(refusal.ends_with(&sentence), "{refusal}");
    }
}

fn watermark_row() -> Object {
    let Ok(Value::Object(whole)) = json::parse_unique(&text()) else {
        panic!("the document is no JSON object");
    };
    let Some(Value::Array(rows)) = whole.get("rows") else {
        panic!("the document holds no rows");
    };
    let name = Value::String("the_properties_of_watermark_qnt".into());
    let found = rows.iter().find_map(|row| match row {
        Value::Object(row) if row.get("name") == Some(&name) => Some(row.clone()),
        _ => None,
    });
    found.expect("the document holds the row")
}

#[test]
fn a_properties_row_whose_model_disagrees_with_its_argument_or_its_output_is_refused() {
    let row = watermark_row();
    let read = row_of(&Value::Object(row.clone()), &[]).expect("the recorded row reads");
    let (path, digest) = read.model.expect("the row holds its model");
    assert_eq!(path, "quint/watermark.qnt");
    let refused = |change: &dyn Fn(&mut Object)| {
        let mut row = row.clone();
        change(&mut row);
        row_of(&Value::Object(row), &[])
            .map(|_| ())
            .expect_err("a changed row is refused")
    };
    let word = |text: &str| Value::String(text.into());
    let of = "the row properties the_properties_of_watermark_qnt";
    let (zeros, upper) = ("0".repeat(64), digest.to_uppercase());
    for other in ["", zeros.as_str(), upper.as_str(), &digest[..63]] {
        assert_eq!(
            refused(&|row| nested(row, "model").insert("sha256", word(other))),
            format!(
                "{of} holds the model digest {other:?}, which its recorded output does not print"
            ),
        );
    }
    assert_eq!(
        refused(&|row| nested(row, "model").insert("path", word("quint/window.qnt"))),
        format!("{of} names the model quint/window.qnt, and its argument quint/watermark.qnt")
    );
    assert_eq!(
        refused(&|row| nested(row, "model").insert("blob", word(&zeros))),
        format!("{of} holds a model of other members than its path and its digest")
    );
    assert_eq!(
        refused(&|row| {
            row.remove("model");
        }),
        format!("{of} prints a model's digest and holds no model")
    );
    let outside = "../verification/quint/expected.json";
    assert_eq!(
        refused(&|row| {
            row.insert(
                "arguments",
                Value::Array(vec![word("properties"), word(outside)]),
            );
            nested(row, "model").insert("path", word(&format!("quint/{outside}")));
        }),
        format!("{of} names the model {outside:?}, which is no file name")
    );
    assert_eq!(
        refused(&|row| row.insert("word", word("judge"))),
        "the row judge the_properties_of_watermark_qnt holds a model, which a row of properties alone holds"
    );
    let stated = format!("\"sha256\": \"{digest}\"");
    let text = text();
    assert_eq!(text.matches(&stated).count(), 1);
    let wired = document(&text.replace(&stated, "\"sha256\": \"\""))
        .map(|_| ())
        .expect_err("the document's reader holds each row to its model");
    assert_eq!(
        wired,
        format!("{of} holds the model digest \"\", which its recorded output does not print")
    );
}

#[test]
fn a_head_that_names_another_registry_in_every_copy_is_refused() {
    let text = text();
    let Ok(Value::Object(whole)) = json::parse_unique(&text) else {
        panic!("the document is no JSON object");
    };
    let Some(Value::Object(head)) = whole.get("recorded") else {
        panic!("the document holds no head");
    };
    let sweep = swept().expect("the sweep recording holds its over");
    assert_eq!(overlay(head, sweep), Ok(()));
    let registry = object_of(head.get("registry").expect("a registry"), "the registry").unwrap();
    let digest = text_of(registry.get("sha256").expect("a digest"), "the digest").unwrap();
    assert_eq!(digest, REGISTRY_SHA256);
    let stated = text_of(head.get("command").expect("a command"), "the command").unwrap();
    let word = |text: &str| Value::String(text.into());
    let other = "0".repeat(64);
    assert_eq!(stated.matches(&digest).count(), 2);
    let mut moved = head.clone();
    nested(&mut moved, "registry").insert("sha256", word(&other));
    moved.insert("command", word(&stated.replace(&digest, &other)));
    assert_eq!(
        overlay(&moved, sweep),
        Err(format!(
            "the head's registry digests to {other}, and the rows were recorded over {digest}"
        ))
    );
    let elsewhere = "verification/quint/other.json";
    assert_eq!(stated.matches(REGISTRY).count(), 4);
    let mut moved = head.clone();
    nested(&mut moved, "registry").insert("path", word(elsewhere));
    nested(&mut moved, "over").insert("registry", word(elsewhere));
    moved.insert("command", word(&stated.replace(REGISTRY, elsewhere)));
    assert_eq!(
        overlay(&moved, sweep),
        Err(format!(
            "the head's registry is {elsewhere}, and the rows were recorded over {REGISTRY}"
        ))
    );
    let wired = document(&text.replace(&digest, &other))
        .map(|_| ())
        .expect_err("the document's reader holds the head to the recorded registry");
    assert!(
        wired.starts_with("the head's registry digests to "),
        "{wired}"
    );
}

fn fixture(change: impl FnOnce(&mut Vec<Value>)) -> Value {
    let Ok(Value::Object(mut whole)) = json::parse_unique(&text()) else {
        panic!("the document is no JSON object");
    };
    let Some(Value::Object(mut fixture)) = whole.remove("fixture") else {
        panic!("the document holds no fixture");
    };
    let Some(Value::Array(cases)) = fixture.get_mut("cases") else {
        panic!("the fixture holds no cases");
    };
    let Some(Value::Array(case)) = cases.first_mut() else {
        panic!("the fixture holds no case");
    };
    change(case);
    Value::Object(fixture)
}

#[test]
fn a_fixture_case_of_no_file_name_or_of_a_place_past_its_table_is_refused() {
    assert!(fixture_of(&fixture(|_| ())).is_ok());
    for name in ["", ".", "..", "../outside", "a/b", "/absolute"] {
        let refusal = fixture_of(&fixture(|case| case[0] = Value::String(name.into())))
            .map(|_| ())
            .expect_err("a name that is no file name is refused");
        assert_eq!(
            refusal,
            format!("the fixture holds the case {name:?}, which is no file name")
        );
    }
    for (place, table) in [(4, "commands"), (5, "tails"), (6, "logs")] {
        let past = fixture(|case| case[place] = Value::Integer(1_000_000u64.into()));
        let refusal = fixture_of(&past)
            .map(|_| ())
            .expect_err("a place past its table is refused");
        assert!(
            refusal.ends_with(&format!("names the place 1000000 of {table}, past its end")),
            "{refusal}"
        );
    }
    for (place, said) in [
        (1, "of the shard 2, which is no shard"),
        (2, "whose violation is neither 0 nor 1"),
    ] {
        let other = fixture(|case| case[place] = Value::Integer(2u64.into()));
        let refusal = fixture_of(&other)
            .map(|_| ())
            .expect_err("a shard or a violation of another value is refused");
        assert!(refusal.ends_with(said), "{refusal}");
    }
}

#[test]
fn a_selector_other_than_all_or_a_shard_is_refused_before_any_case_directory() {
    let document = recorded();
    let fixture = &document.fixture;
    let said = |ended: std::thread::Result<()>| {
        let panicked = ended.expect_err("a malformed selector fails");
        let said = panicked.downcast_ref::<String>();
        said.expect("the failure is a sentence").clone()
    };
    for (select, refusal) in [
        ("null", "a selector is no count"),
        ("\"every\"", "a selector is no count"),
        ("-1", "a selector is no count"),
        ("1.5", "a selector is no count"),
        ("2", "a selector names 2, which is no shard"),
    ] {
        let select = json::parse_unique(select).expect("a JSON value");
        let mut entry = Object::new();
        entry.insert("kind", Value::String("cases".into()));
        entry.insert("select", select);
        entry.insert("first", Value::Integer(1u64.into()));
        entry.insert("output", Value::String("out".into()));
        entry.insert("head", Value::String("\"complete\": true".into()));
        let made = Scratch::within(scratch_root(), "judge-quint-select");
        let rooted = Rooted::opened(&made.0);
        let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            cases(&rooted, "cases", &entry, fixture);
        }));
        assert_eq!(said(ended), refusal);
        let written = fs::read_dir(&made.0).expect("the row's directory lists");
        assert_eq!(written.count(), 0, "{refusal}");
        let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            results(&entry, &rooted, fixture);
        }));
        assert_eq!(said(ended), refusal);
        let files = [Value::Object(entry)];
        let cut = behind_cutoffs(&files, fixture, fixture);
        assert_eq!(cut, Err(refusal.to_owned()));
        let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            counted(fixture, fixture, "a row", &files);
        }));
        assert_eq!(said(ended), refusal);
    }
}

#[test]
fn a_case_the_runner_does_not_list_makes_no_directory() {
    let mut document = recorded();
    let unlisted = "a-case-the-runner-does-not-list";
    document.fixture.cases[0].name = unlisted.into();
    let shard = document.fixture.cases[0].shard;
    let made = Scratch::within(scratch_root(), "judge-quint-cases");
    let path = made.0.join("cases");
    let mut entry = Object::new();
    let shard = u64::try_from(shard).expect("a shard is a small count");
    entry.insert("select", Value::Integer(shard.into()));
    let fixture = &document.fixture;
    let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        cases(&Rooted::opened(&made.0), "cases", &entry, fixture);
    }));
    let panicked = ended.expect_err("an unlisted case fails");
    let said = panicked
        .downcast_ref::<String>()
        .expect("the failure is a sentence");
    assert_eq!(
        said,
        &format!("the checkout's runner lists no case {unlisted}")
    );
    assert!(!path.join(unlisted).exists());
}

#[test]
fn a_row_file_beneath_an_earlier_link_entry_is_refused_before_its_write() {
    let made = Scratch::within(scratch_root(), "judge-quint-below");
    let row = made.0.join("row");
    let elsewhere = made.0.join("elsewhere");
    make(&row);
    make(&elsewhere);
    let entry = |pairs: &[(&str, &str)]| {
        let mut entry = Object::new();
        for &(name, value) in pairs {
            entry.insert(name, Value::String(value.into()));
        }
        Value::Object(entry)
    };
    let target = elsewhere.to_str().expect("a UTF-8 scratch path");
    let files = [
        entry(&[("path", "out"), ("kind", "link"), ("target", target)]),
        entry(&[("path", "out/escape.txt"), ("kind", "file"), ("text", "x")]),
    ];
    let document = recorded();
    let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        materialized(&Rooted::opened(&row), &files, &document.fixture);
    }));
    let panicked = ended.expect_err("an entry beneath a link fails");
    let said = panicked
        .downcast_ref::<String>()
        .expect("the failure is a sentence");
    assert_eq!(said, "out/escape.txt runs through the link out");
    assert!(!elsewhere.join("escape.txt").exists());
}

/// `materialized` requires each `/`-separated part of an entry's path to be a single file name.
#[test]
fn a_row_path_of_an_empty_dot_or_parent_part_is_refused_before_any_entry() {
    let made = Scratch::within(scratch_root(), "judge-quint-parts");
    let row = made.0.join("row");
    make(&row);
    let rooted = Rooted::opened(&row);
    let document = recorded();
    let beside = made.0.join("out");
    let beside = beside.to_str().expect("a UTF-8 scratch path");
    let paths = [
        "",
        "out/",
        beside,
        "out//escape.txt",
        "./out",
        "out/./escape.txt",
        "../out",
        "out/..",
    ];
    for path in paths {
        for kind in ["file", "directory", "link"] {
            let mut entry = Object::new();
            entry.insert("path", Value::String(path.into()));
            entry.insert("kind", Value::String(kind.into()));
            entry.insert("text", Value::String("x".into()));
            entry.insert("target", Value::String("elsewhere".into()));
            let files = [Value::Object(entry)];
            let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                materialized(&rooted, &files, &document.fixture);
            }));
            let panicked = ended.expect_err("a path of no file names fails");
            let said = panicked
                .downcast_ref::<String>()
                .expect("the failure is a sentence");
            assert_eq!(
                said,
                &format!("{path:?} is no path of file names below the row's directory"),
                "{kind}"
            );
            let written = fs::read_dir(&row).expect("the row's directory lists");
            assert_eq!(written.count(), 0, "{kind} {path:?}");
            let around = fs::read_dir(&made.0).expect("the scratch directory lists");
            assert_eq!(around.count(), 1, "{kind} {path:?}");
        }
    }
}

/// Between the parent open and the entry write, the hook replaces the parent path with a symlink
/// to `elsewhere`, for a row's file, a case's text file and a case's link. The write fails with
/// `ENOENT` on the removed directory, and `elsewhere`, outside the row, stays empty.
#[test]
fn a_checked_directory_replaced_by_a_link_before_the_write_takes_no_entry_outside_the_row() {
    let document = recorded();
    let shard = document.fixture.cases[0].shard;
    let name = document
        .fixture
        .cases
        .iter()
        .filter(|made| made.shard == shard)
        .map(|made| made.name.as_str())
        .min()
        .expect("the shard holds a case");
    let shard = u64::try_from(shard).expect("a shard is a small count");
    let listed: Vec<Value> = inputs()[name]
        .texts
        .iter()
        .map(|(file, _)| Value::String(file.clone().into()))
        .collect();
    let own = |member: Value| {
        let mut own = Object::new();
        own.insert(name, member);
        Value::Object(own)
    };
    let cases_entry = |linked: bool| {
        let mut entry = Object::new();
        entry.insert("select", Value::Integer(shard.into()));
        entry.insert("first", Value::Integer(1u64.into()));
        entry.insert("without", own(Value::Array(listed.clone())));
        if linked {
            let mut links = Object::new();
            links.insert("quint.log", Value::String("elsewhere.log".into()));
            entry.insert("links", own(Value::Object(links)));
        }
        entry
    };
    let mut row_files = Vec::new();
    for (path, kind) in [("out", "directory"), ("out/escape.txt", "file")] {
        let mut entry = Object::new();
        entry.insert("path", Value::String(path.into()));
        entry.insert("kind", Value::String(kind.into()));
        entry.insert("text", Value::String("x".into()));
        row_files.push(Value::Object(entry));
    }
    let case_log = format!("cases/{name}/quint.log");
    let case_directory = format!("cases/{name}");
    let text = cases_entry(false);
    let link = cases_entry(true);
    type Make<'m> = &'m dyn Fn(&Rooted<'_>);
    let makes: [(&str, &str, Make<'_>); 3] = [
        ("out/escape.txt", "out", &|rooted| {
            materialized(rooted, &row_files, &document.fixture);
        }),
        (&case_log, &case_directory, &|rooted| {
            cases(rooted, "cases", &text, &document.fixture);
        }),
        (&case_log, &case_directory, &|rooted| {
            cases(rooted, "cases", &link, &document.fixture);
        }),
    ];
    for (entry, checked, make_all) in makes {
        let made = Scratch::within(scratch_root(), "judge-quint-swap");
        let row = made.0.join("row");
        let elsewhere = made.0.join("elsewhere");
        make(&row);
        make(&elsewhere);
        let swapped = row.join(checked);
        let between = |reached: &str| {
            if reached == entry {
                fs::remove_dir(&swapped).expect("the checked directory goes");
                symlink(&elsewhere, &swapped).expect("the link takes its place");
            }
        };
        let rooted = Rooted::watched(&row, &between);
        let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| make_all(&rooted)));
        let panicked = ended.expect_err("a make through the replaced directory fails");
        let said = panicked
            .downcast_ref::<String>()
            .expect("the failure is a sentence");
        let gone = std::io::Error::from_raw_os_error(libc::ENOENT);
        assert_eq!(said, &format!("{entry}: {gone}"));
        let link = fs::symlink_metadata(&swapped).expect("the link stands");
        assert!(link.is_symlink(), "{entry}");
        let outside = fs::read_dir(&elsewhere).expect("the outside directory lists");
        assert_eq!(outside.count(), 0, "{entry}");
        let beside = fs::read_dir(&made.0).expect("the scratch directory lists");
        assert_eq!(beside.count(), 2, "{entry}");
    }
}

#[test]
fn a_case_file_named_outside_its_directory_is_refused_before_any_write() {
    let document = recorded();
    let shard = document.fixture.cases[0].shard;
    let name = document
        .fixture
        .cases
        .iter()
        .filter(|made| made.shard == shard)
        .map(|made| made.name.as_str())
        .min()
        .expect("the shard holds a case");
    let made = Scratch::within(scratch_root(), "judge-quint-cases");
    let path = made.0.join("cases");
    let shard = u64::try_from(shard).expect("a shard is a small count");
    let absolute = made.0.join("absolute.txt");
    let absolute = absolute.to_str().expect("a UTF-8 scratch path");
    for file in [
        "../outside.txt",
        absolute,
        "inner/outside.txt",
        "..",
        "nul\0name",
    ] {
        let mut texts = Object::new();
        texts.insert(file, Value::String("x".into()));
        let mut own = Object::new();
        own.insert(name, Value::Object(texts));
        let mut entry = Object::new();
        entry.insert("select", Value::Integer(shard.into()));
        entry.insert("first", Value::Integer(1u64.into()));
        entry.insert("texts", Value::Object(own));
        let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            cases(&Rooted::opened(&made.0), "cases", &entry, &document.fixture);
        }));
        let panicked = ended.expect_err("a file name outside the case's directory fails");
        let said = panicked
            .downcast_ref::<String>()
            .expect("the failure is a sentence");
        assert_eq!(
            said,
            &format!("the case {name} names the file {file:?}, which is no file name")
        );
        assert!(!path.join("outside.txt").exists(), "{file}");
        assert!(!made.0.join("outside.txt").exists(), "{file}");
        assert!(!made.0.join("absolute.txt").exists(), "{file}");
        let written = fs::read_dir(path.join(name)).expect("the case's directory stands");
        assert_eq!(written.count(), 0, "{file}");
        fs::remove_dir_all(&path).expect("the cases directory goes");
    }
}

#[test]
fn a_digest_token_that_names_a_fifo_is_refused_by_its_path() {
    let document = recorded();
    let made = Scratch::within(scratch_root(), "judge-quint-digest");
    let rooted = Rooted::opened(&made.0);
    rooted.file("empty", "");
    let fifo = made.0.join("fifo");
    let queue = Command::new("mkfifo").arg(&fifo).status();
    assert!(queue.expect("mkfifo starts").success(), "the fifo is made");
    let empty = expanded("<sha256:empty>", &rooted, &document.fixture);
    assert_eq!(empty, hexdigest(b""));
    let (root, fixture) = (made.0.clone(), document.fixture.clone());
    let case = stringify!(a_digest_token_that_names_a_fifo_is_refused_by_its_path);
    let refused = answered_within(&fifo, case, move || {
        let rooted = Rooted::opened(&root);
        let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            expanded("<sha256:fifo>", &rooted, &fixture)
        }));
        ended.map_err(|panicked| panicked.downcast_ref::<String>().cloned())
    });
    let sentence = "fifo is no regular file".to_owned();
    assert_eq!(refused, Err(Some(sentence)));
    rooted.directory("held");
    rooted.file("held/file", "x");
    rooted.link("link", "empty");
    rooted.link("linked", "held");
    let looped = std::io::Error::from_raw_os_error(libc::ELOOP);
    for (token, refusal) in [
        ("<sha256:link>", format!("link: {looped}")),
        (
            "<sha256:linked/file>",
            "linked/file runs through the link linked".to_owned(),
        ),
    ] {
        let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            expanded(token, &rooted, &document.fixture)
        }));
        let panicked = ended.expect_err("a digest through a link is refused");
        let said = panicked.downcast_ref::<String>();
        assert_eq!(said.expect("a sentence"), &refusal);
    }
}

#[test]
fn a_word_of_which_no_row_runs_is_refused() {
    let refusal = replayed(&recorded(), "shard", &|_| false).expect_err("no row ran");
    assert_eq!(refusal, "no row of shard ran");
}

/// The sample evidence of a violation holds four states for a case with no recipe and no stated trace.
/// A case that declares an `after` below that gets its evidence, and one that declares an `after` of
/// four or more is refused by its name, where the judge would otherwise refuse the evidence.
#[test]
fn a_violation_whose_sample_trace_is_not_past_its_declared_after_gets_no_evidence() {
    let loaded = DISPATCH.load_cases(&top().join("quint"));
    let loaded = loaded.unwrap_or_else(|refusal| panic!("{refusal}"));
    let reach = |case: &&Case| {
        let f = case.fields();
        let free = f.recipe.is_empty() && f.trace.is_none() && !f.lasso;
        born().made(&f.name).is_some() && f.expected == Expected::Violation && free
    };
    let case = loaded.cases().iter().find(reach);
    let mut fields = case
        .expect("a listed family declares a free witness")
        .fields()
        .clone();
    let name = fields.name.clone();
    fields.after = Some(Integer::from(3u64));
    let (tail, log) = evidence(&fields, None);
    assert!(tail.ends_with("\"trace\": 4"), "{tail}");
    assert_eq!(log.matches("\nState ").count(), 4, "{log}");
    for after in [4u64, 5] {
        fields.after = Some(Integer::from(after));
        let ended =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| evidence(&fields, None)));
        let panicked = ended.expect_err("a form the sample does not cover is refused");
        let said = panicked.downcast_ref::<String>();
        assert_eq!(
            said.expect("the refusal is a sentence"),
            &format!(
                "{name}: no evidence of this form: the sample trace of 4 states is not longer than \
                 the {after} the case declares"
            )
        );
    }
}

/// # Panics
///
/// `shard_listing` panics unless the tool exits 0 with an empty standard error and writes UTF-8.
fn shard_listing(shard: usize) -> String {
    let declared = declaration();
    let laid = Laid::new(&declared.registry, &declared.names);
    let arguments = ["shard", "--shard", &shard.to_string()].map(str::to_owned);
    let (command, token) = judge_command(None, laid.path(), &arguments);
    let ended = bounded(command, WITHIN);
    assert!(
        token.taken() && ended.status.success() && ended.stderr.is_empty(),
        "shard {shard}: {ended:?}"
    );
    let listing = judged(&ended.stdout).unwrap_or_else(|unled| panic!("shard {shard}: {unled}"));
    String::from_utf8(listing.to_vec()).expect("the tool lists its cases in UTF-8")
}

/// `recorded_listing` returns the length and the SHA-256 of `raw`, a listing of the shard `shard`, without
/// the lines of the cases the recording lacks: the checkout's listed cases of that shard and the made
/// cases that join it. Every other byte stays in place, so the pair is the recording's where the tool
/// lists the recorded names in the recorded order and form.
///
/// # Errors
///
/// `recorded_listing` refuses a listing that ends in no line feed, one whose names do not stand in name
/// order over the whole listing, with the first name out of order, and one that holds a line it
/// removes twice or lacks one ([`without`]).
fn recorded_listing(raw: &str, shard: usize) -> Result<Held, String> {
    let lines = raw.strip_suffix('\n');
    let lines = lines.ok_or("the listing ends in no line feed")?;
    if let Some((ahead, name)) = unordered(lines.split('\n')) {
        return Err(format!(
            "the listing holds {name} behind {ahead}, out of name order"
        ));
    }
    let listed = born().cases.iter().filter(|case| case.shard == shard);
    let listed = listed.map(|case| case.name.clone());
    let made = made_cases().iter().filter(|name| shard_of(name) == shard);
    let gone: Vec<String> = listed.chain(made.cloned()).collect();
    let recorded = without(raw, "\n", &gone)?;
    Ok(Held::Digest {
        bytes: recorded.len(),
        sha256: hexdigest(recorded.as_bytes()),
    })
}

#[test]
fn the_fixture_holds_the_declared_cases_of_the_recorded_families() {
    let document = recorded();
    let mut fixture = document.fixture.clone();
    assert_eq!(fixture.cases.len(), 2722);
    assert_eq!(rostered(&fixture), Ok(()));
    let recorded_shard_1 = Held::Digest {
        bytes: 47_848,
        sha256: "6d892202eab9f8d808c3f00bf6cb528b927b390eef0b614888e2d983fd82e1b4".into(),
    };
    assert!(MOVED.contains(&"shard_1_lists_its_cases"));
    for (shard, row) in ["shard_0_lists_its_cases", "shard_1_lists_its_cases"]
        .into_iter()
        .enumerate()
    {
        let own = fixture.cases.iter().filter(|case| case.shard == shard);
        let mut names: Vec<&str> = own.map(|case| case.name.as_str()).collect();
        names.sort_unstable();
        let listing = format!("{}\n", names.join("\n"));
        let digest = Held::Digest {
            bytes: listing.len(),
            sha256: hexdigest(listing.as_bytes()),
        };
        let held = document.rows.iter().find(|held| held.name == row);
        let held = held.map_or(&recorded_shard_1, |held| &held.stdout);
        assert_eq!(held, &digest, "{row}");
        let live = recorded_listing(&shard_listing(shard), shard);
        assert_eq!(live.as_ref(), Ok(held), "{row}");
    }
    let live = shard_listing(1);
    let lines: Vec<&str> = live.lines().collect();
    let made: Vec<&str> = (made_cases().iter().map(String::as_str))
        .filter(|name| shard_of(name) == 1)
        .collect();
    let [made] = made[..] else {
        panic!("one made case joins shard 1: {made:?}");
    };
    let listing = |lines: &[&str]| format!("{}\n", lines.join("\n"));
    assert_eq!(listing(&lines), live);
    let (last, at) = (lines[lines.len() - 1], lines.len() / 2);
    let mut moved: Vec<&str> = lines.iter().copied().filter(|name| *name != made).collect();
    moved.push(made);
    assert_eq!(
        recorded_listing(&listing(&moved), 1),
        Err(format!(
            "the listing holds {made} behind {last}, out of name order"
        ))
    );
    let mut swapped = lines.clone();
    swapped.swap(at, at + 1);
    let (ahead, name) = (lines[at + 1], lines[at]);
    assert_eq!(
        recorded_listing(&listing(&swapped), 1),
        Err(format!(
            "the listing holds {name} behind {ahead}, out of name order"
        ))
    );
    let returns = recorded_listing(&live.replace('\n', "\r\n"), 1);
    let lacked = returns.expect_err("a listing of other line ends is refused");
    assert!(
        lacked.starts_with("the listing lacks the listed line "),
        "{lacked}"
    );
    assert_eq!(
        recorded_listing(live.trim_end_matches('\n'), 1),
        Err("the listing ends in no line feed".into())
    );
    let join = "a_join_under_a_github_run_credits_every_case";
    let joined = document
        .rows
        .iter()
        .find(|row| row.word == "judge" && row.name == join);
    let manifest = joined.and_then(|row| row.written.get("evidence/quint-shards.json"));
    let Some(Held::Text(manifest)) = manifest else {
        panic!("the document holds the join's manifest");
    };
    for (count, logs) in tally(&fixture) {
        let entry = format!("\"case_logs_sha256\": \"{logs}\",\n    \"cases\": {count},");
        assert!(manifest.contains(&entry), "{entry}");
    }
    fixture.cases[0].shard = 1 - fixture.cases[0].shard;
    let refusal = rostered(&fixture).expect_err("another shard is refused");
    assert!(
        refusal.starts_with("the fixture holds (\"typecheck\", "),
        "{refusal}"
    );
    let mut fixture = recorded().fixture;
    let dropped = fixture.cases.pop().expect("a last case");
    assert_eq!(
        rostered(&fixture),
        Err(format!("the fixture ends ahead of {}", dropped.name))
    );
}

#[test]
fn the_registry_under_the_recorded_tree_and_without_the_listed_cases_is_the_recorded_registry() {
    let whole = fs::read_to_string(top().join(REGISTRY)).expect("the registry reads");
    let listed = born().cases.iter().map(|case| case.name.as_str());
    let made = made_cases().iter().map(String::as_str);
    let added = crate::quint_cases::added();
    let added = added.iter().map(String::as_str);
    let beside: Vec<&str> = listed.chain(made).chain(added).collect();
    let Ok(Value::Object(gated)) = json::parse_unique(&whole) else {
        panic!("the registry is no JSON object");
    };
    let Some(Value::Object(gated)) = gated.get("blocked") else {
        panic!("the registry holds no blocked map");
    };
    let mut text = recorded_tree(&whole);
    for name in &beside {
        assert!(
            gated.get(name).is_none(),
            "{name} stands in `blocked`, which the removal by text leaves in place"
        );
        let declared = format!(", \"{name}\"");
        assert_eq!(text.matches(&declared).count(), 1, "{name}");
        text = text.replacen(&declared, "", 1);
        let pin = format!("\n    \"{name}\": {{");
        let at = text
            .find(&pin)
            .unwrap_or_else(|| panic!("{name} has no line"));
        let end = text[at + 1..].find('\n').expect("the line ends");
        text.replace_range(at..at + 1 + end, "");
    }
    assert_eq!(hexdigest(text.as_bytes()), REGISTRY_SHA256);
    let Ok(Value::Object(mut registry)) = json::parse_unique(&whole) else {
        panic!("the registry is no JSON object");
    };
    let mut entries = Object::new();
    for key in ["tests", "cases", "blocked"] {
        let mut held = registry.remove(key).expect("the registry holds the member");
        match &mut held {
            Value::Array(tests) => tests.retain(|name| {
                let name = text_of(name, "a test").expect("a name");
                !beside.contains(&name.as_str())
            }),
            Value::Object(members) => beside.iter().for_each(|name| {
                members.remove(name);
            }),
            other => panic!("{key} holds {other:?}"),
        }
        entries.insert(key, held);
    }
    let compact = format!("{}\n", json::text_sorted(&Value::Object(entries)));
    assert_eq!(hexdigest(compact.as_bytes()), ENTRIES_SHA256);
}

#[test]
fn the_mapping_to_the_recorded_form_refuses_each_planted_fault() {
    let document = recorded();
    let frozen = &document.fixture;
    let added = prepared(frozen).added;
    let names: Vec<String> = born().cases.iter().map(|case| case.name.clone()).collect();
    let Some(first) = names.first() else {
        return;
    };
    let held = frozen.cases[0].name.as_str();

    assert_ne!(added.was[0], added.is[0], "shard 0 holds a listed case");
    let shards = |count: usize, logs: &str| {
        let mut entry = Object::new();
        entry.insert("cases", Value::Integer(count.into()));
        entry.insert("case_logs_sha256", Value::String(logs.into()));
        let mut shards = Object::new();
        shards.insert("quint-shard-0-1", Value::Object(entry));
        shards
    };
    let (was, is) = (&added.was[0], &added.is[0]);
    for (count, logs) in [(was.0, was.1.as_str()), (is.0 + 1, &is.1), (is.0, "0")] {
        let refusal = moved(&mut shards(count, logs), &added.is, &added.was)
            .expect_err("another tally than the enlarged one is refused");
        let of = "quint-shard-0-1 holds ";
        assert!(
            refusal.starts_with(of) && refusal.contains(", and its evidence "),
            "{refusal}"
        );
    }
    let mut whole = shards(is.0, &is.1);
    assert_eq!(moved(&mut whole, &added.is, &added.was), Ok(()));
    assert_eq!(whole, shards(was.0, &was.1));

    let cases = |listed: &[String]| {
        let mut cases = Object::new();
        cases.insert(held, Value::Null);
        for name in listed {
            cases.insert(name.as_str(), Value::Null);
        }
        cases
    };
    let refusal = kept(&mut cases(&names[1..]), &added)
        .expect_err("a credited set without one listed case is refused");
    assert!(
        refusal.starts_with("the cases beside the fixture's are "),
        "{refusal}"
    );
    let mut whole = cases(&names);
    assert_eq!(kept(&mut whole, &added), Ok(names.len()));
    assert_eq!(whole, cases(&[]));

    let plain: fn(&str) -> String = str::to_owned;
    let pin: fn(&str) -> String = |name| format!("    \"{name}\": {{\"distinct\": 1}}");
    for (mark, line) in [("\n", plain), (",\n", pin)] {
        let gone: Vec<String> = names.iter().map(|name| line(name)).collect();
        let recorded = frozen.cases[..3].iter().map(|case| line(&case.name));
        let recorded: Vec<String> = recorded.collect();
        let (head, tail) = recorded.split_at(1);
        let listing = |parts: &[&[String]]| format!("{}\n", parts.concat().join(mark));
        assert_eq!(
            without(&listing(&[head, &gone, tail]), mark, &gone),
            Ok(listing(&[&recorded]))
        );
        assert_eq!(
            without(&listing(&[head, &gone[1..], tail]), mark, &gone),
            Err(format!("the listing lacks the listed line {}", gone[0]))
        );
        let (twice, rest) = ([&gone[..1], &gone[..1]].concat(), &gone[1..]);
        let short = &rest[..rest.len().saturating_sub(1)];
        assert_eq!(
            without(&listing(&[head, &twice, short, tail]), mark, &gone),
            Err(format!("the listing repeats the listed line {}", gone[0]))
        );
    }

    assert_eq!(
        settled_text("{ \"credited\": false }\n", "stdout", false, &added),
        Err("stdout parses to a document the tool's writers write otherwise".into())
    );
    let written = "{\"credited\": false}\n";
    assert_eq!(
        settled_text(written, "stdout", false, &added),
        Ok(written.to_owned())
    );

    let row = document.rows.iter().find(|row| row.word == "judge");
    let row = row.expect("the document holds a row of judge");
    let scratch = Path::new("/scratch").join(format!("row-{first}"));
    let form = |raw: &str| recorded_form(row, "stderr", false, raw, &added, &scratch, &[]);
    let named = format!("{first} failed\n");
    let fault = format!("stderr names the listed case {first}");
    assert_eq!(form(&named), (named.clone(), Some(fault)));
    let recorded = format!("{held} failed\n");
    assert_eq!(form(&recorded), (recorded.clone(), None));
    // The path of this row's directory holds a listed case's name, and its token holds none.
    let within = format!("{}/evidence is no directory\n", scratch.display());
    let held_as = "<scratch>/evidence is no directory\n".to_owned();
    assert_eq!(form(&within), (held_as, None));

    let receipt = |listed: &[String], executions: usize| {
        let executed = [held].into_iter().chain(listed.iter().map(String::as_str));
        let executed = executed.map(|name| Value::String(name.into()));
        let mut receipt = Object::new();
        receipt.insert("executed", Value::Array(executed.collect()));
        receipt.insert("executions", Value::Integer(executions.into()));
        receipt
    };
    for executions in [0, names.len() - 1] {
        assert_eq!(
            settled_in(&mut receipt(&names, executions), &added),
            Err(format!(
                "the receipt's executions {executions} is below the {} listed cases removed",
                names.len()
            ))
        );
    }
    let mut whole = receipt(&names, names.len() + 1);
    assert_eq!(settled_in(&mut whole, &added), Ok(()));
    assert_eq!(whole, receipt(&[], 1));
}

/// `names`, a sorted list, with the names of `front` moved behind its first name, which sorts ahead of
/// them: the name that follows them then stands out of name order.
fn at_front<'a>(names: &[&'a str], front: &[&'a str]) -> Vec<&'a str> {
    assert!(names[0] < front[0] && !front.contains(&names[1]));
    let rest = names[1..].iter().filter(|name| !front.contains(name));
    let moved = [&names[..1], front].concat().into_iter();
    moved.chain(rest.copied()).collect()
}

/// A row's `first` counts recorded cases in name order. Each listed case of the checkout sorts behind
/// every cutoff of the document's rows. A listed case whose name sorts ahead of a cutoff, or is the
/// cutoff's own, is refused with that cutoff, in a selection of every case and of one shard; one that
/// sorts behind it, one of the other shard and a `first` of zero are not.
#[test]
fn a_listed_case_that_sorts_at_or_ahead_of_a_row_s_cutoff_is_refused() {
    let document = recorded();
    let frozen = &document.fixture;
    for (row, files) in &document.files {
        assert_eq!(behind_cutoffs(files, frozen, born()), Ok(()), "{row}");
    }
    let stated = |entry: &&Value| match entry {
        Value::Object(entry) => entry
            .get("first")
            .is_some_and(|first| json::line(first) != "0"),
        _ => false,
    };
    let cutoffs = document.files.values().flatten().filter(stated).count();
    assert_eq!(cutoffs, 4);

    let planted = |name: &str, shard: usize| {
        let mut case = born().cases[0].clone();
        (case.name, case.shard) = (name.to_owned(), shard);
        Fixture {
            cases: vec![case],
            ..born().clone()
        }
    };
    let files = |select: Value, first: usize| {
        let mut entry = Object::new();
        entry.insert("kind", Value::String("cases".into()));
        entry.insert("select", select);
        entry.insert("first", Value::Integer(first.into()));
        [Value::Object(entry)]
    };
    let refused = |case: &str, cutoff: &str, first: usize| {
        Err(format!(
            "the listed case {case} sorts at or ahead of {cutoff}, the last of the first {first} \
             recorded cases that a row makes"
        ))
    };
    let sorted = |shard: Option<usize>| {
        let own = frozen
            .cases
            .iter()
            .filter(|case| shard.is_none_or(|shard| case.shard == shard));
        let mut names: Vec<&str> = own.map(|case| &*case.name).collect();
        names.sort_unstable();
        names
    };
    let every = || Value::String("all".into());
    let cutoff = sorted(None)[2];
    let ahead = planted("a-case-ahead", 0);
    assert!("a-case-ahead" < cutoff);
    assert_eq!(
        behind_cutoffs(&files(every(), 3), frozen, &ahead),
        refused("a-case-ahead", cutoff, 3)
    );
    assert_eq!(
        behind_cutoffs(&files(every(), 3), frozen, &planted(cutoff, 1)),
        refused(cutoff, cutoff, 3)
    );
    let behind = planted(&format!("{cutoff}-behind"), 0);
    assert_eq!(behind_cutoffs(&files(every(), 3), frozen, &behind), Ok(()));
    assert_eq!(behind_cutoffs(&files(every(), 0), frozen, &ahead), Ok(()));
    let first = sorted(Some(0))[0];
    let shard = || Value::Integer(0usize.into());
    assert_eq!(
        behind_cutoffs(&files(shard(), 1), frozen, &ahead),
        refused("a-case-ahead", first, 1)
    );
    let other = planted("a-case-ahead", 1);
    assert_eq!(behind_cutoffs(&files(shard(), 1), frozen, &other), Ok(()));
}

/// The take-out holds a made case to the two names beside it, and the mapping removes a listed name
/// wherever it stands. A made case that stands out of its place together with the listed name behind
/// it therefore leaves the two removals the text of the ordered output, in the output of `pins` and
/// in a receipt's executed list, and a listed name that stands first leaves the mapping a shard's
/// ordered listing. [`in_name_order`] reads each raw output ahead of both and refuses the moved one
/// by the first name out of order.
#[test]
fn an_output_that_holds_a_made_or_a_listed_case_out_of_name_order_is_refused_ahead_of_both_removals()
 {
    let document = recorded();
    let shared = prepared(&document.fixture);
    let added = &shared.added;
    let [made] = made_cases() else {
        panic!("the replay completes one case: {:?}", made_cases());
    };
    let made = made.as_str();
    let mut names: Vec<&str> = shared
        .fixture
        .cases
        .iter()
        .map(|case| &*case.name)
        .collect();
    names.push(made);
    names.sort_unstable();
    let listed = |name: &&str| born().made(name).is_some();
    let beside = names
        .iter()
        .copied()
        .filter(listed)
        .find(|name| *name > made);
    let beside = beside.expect("a listed case sorts behind the made one");
    let out_of_order = |part: &str, ahead: &str, name: &str| {
        Err(format!(
            "stdout holds {name} behind {ahead} in {part}, out of name order"
        ))
    };
    let row = |word: &str| {
        let listing = |row: &&Row| {
            row.word == word && row.status == 0 && matches!(row.stdout, Held::Digest { .. })
        };
        document
            .rows
            .iter()
            .find(listing)
            .expect("a row of the word that succeeds")
    };

    let pins = &declared().pins;
    let entries = |names: &[&str]| {
        let entry = |name: &&str| {
            let pin = pins.get(name).expect("the registry pins the case");
            format!(
                "    {}: {}",
                json::line(&Value::String((*name).into())),
                json::line(pin)
            )
        };
        format!(
            "{}\n",
            names.iter().map(entry).collect::<Vec<_>>().join(",\n")
        )
    };
    let pins_row = row("pins");
    let completed_pins = completed(&shared.fixture, pins_row, &document);
    let mapped = |raw: &str| {
        historical(
            pins_row,
            "stdout",
            true,
            &completed_pins.taken_out(raw),
            added,
        )
    };
    let moved = at_front(&names, &[made, beside]);
    let (ordered, moved) = (entries(&names), entries(&moved));
    assert_eq!(in_name_order(pins_row, "stdout", true, &ordered), Ok(()));
    let recorded = mapped(&ordered).expect("the ordered output maps");
    assert!(!recorded.contains(made) && !recorded.contains(beside));
    assert_eq!(mapped(&moved).as_ref(), Ok(&recorded));
    assert_eq!(
        in_name_order(pins_row, "stdout", true, &moved),
        out_of_order("the output of pins", beside, names[1])
    );

    let receipt = |names: &[&str]| {
        let executed = names.iter().map(|name| Value::String((*name).into()));
        let mut receipt = Object::new();
        receipt.insert("executed", Value::Array(executed.collect()));
        receipt.insert("executions", Value::Integer(names.len().into()));
        format!("{}\n", json::line_sorted(&Value::Object(receipt)))
    };
    let judge_row = row("judge");
    let completed_judge = completed(&shared.fixture, judge_row, &document);
    let mapped = |raw: &str| {
        historical(
            judge_row,
            "stdout",
            true,
            &completed_judge.taken_out(raw),
            added,
        )
    };
    let moved = at_front(&names, &[made, beside]);
    let (ordered, moved) = (receipt(&names), receipt(&moved));
    assert_eq!(in_name_order(judge_row, "stdout", true, &ordered), Ok(()));
    let recorded = mapped(&ordered).expect("the ordered receipt maps");
    assert!(!recorded.contains(made) && !recorded.contains(beside));
    assert_eq!(mapped(&moved).as_ref(), Ok(&recorded));
    assert_eq!(
        in_name_order(judge_row, "stdout", true, &moved),
        out_of_order("an executed list", beside, names[1])
    );

    let shard_row = row("shard");
    assert_eq!(shard_row.arguments.last().map(String::as_str), Some("0"));
    let own: Vec<&str> = (shared.fixture.cases.iter())
        .filter(|case| case.shard == 0)
        .map(|case| &*case.name)
        .collect();
    let mut own = own;
    own.sort_unstable();
    let first = own.iter().copied().find(listed);
    let first = first.expect("shard 0 holds a listed case");
    let lines = |names: &[&str]| format!("{}\n", names.join("\n"));
    let mapped = |raw: &str| historical(shard_row, "stdout", true, raw, added);
    let moved = at_front(&own, &[first]);
    let (ordered, moved) = (lines(&own), lines(&moved));
    assert_eq!(in_name_order(shard_row, "stdout", true, &ordered), Ok(()));
    let recorded = mapped(&ordered).expect("the ordered listing maps");
    assert_eq!(mapped(&moved).as_ref(), Ok(&recorded));
    assert_eq!(
        in_name_order(shard_row, "stdout", true, &moved),
        out_of_order("the shard's listing", first, own[1])
    );
}

#[test]
fn each_retired_row_stands_in_the_document() {
    let document = recorded();
    let words = |name: &str| -> Vec<String> {
        document
            .rows
            .iter()
            .filter(|row| row.name == name)
            .map(|row| row.word.clone())
            .collect()
    };
    for name in &RETIRED[..4] {
        assert_eq!(words(name), ["judge", "pins", "derive"], "{name}");
    }
    assert_eq!(words(RETIRED[4]), ["judge"]);
}

/// No row that left with the registry's cases stands in the document, under any word, and no files of one.
#[test]
fn no_moved_row_stands_in_the_document() {
    let document = recorded();
    for name in MOVED {
        let held = document.rows.iter().filter(|row| row.name == name);
        assert_eq!(held.count(), 0, "{name}");
        assert!(!document.files.contains_key(name), "{name}");
    }
    assert!(document.rows.iter().all(|row| row.word != "outcomes"));
}

/// The control removes one refusing row from the document: the replay of its word then fails
/// ahead of every start, on the count of the word's rows.
#[test]
fn a_document_without_one_of_its_refusing_rows_fails_the_replay() {
    let mut document = recorded();
    let rows = document.rows.len();
    document
        .rows
        .retain(|row| !(row.word == "judge" && row.name == "a_missing_identity_is_a_tool_failure"));
    assert_eq!(document.rows.len(), rows - 1, "the document holds the row");
    let refusal = replayed(&document, "judge", &|_| true).expect_err("a missing row is refused");
    assert!(refusal.starts_with("the document holds "), "{refusal}");
    assert!(refusal.contains(" rows of judge, and "), "{refusal}");
}

/// The control alters one expected verdict: a run whose record names a failure is an outcome
/// mismatch, which `pins` reports as exit status 1, and the altered row expects the status 0 of a
/// credit. The row compares equal as recorded and differs in its status once altered.
#[test]
fn a_row_with_an_altered_verdict_fails_the_replay() {
    apart(
        stringify!(a_row_with_an_altered_verdict_fails_the_replay),
        || {
            let mut document = recorded();
            let only = |row: &Row| row.name == "a_named_failure_is_a_mismatch";
            let unaltered = replayed(&document, "pins", &only).expect("the row runs");
            assert_eq!((unaltered.executed, unaltered.differences), (1, Vec::new()));
            let row = document
                .rows
                .iter_mut()
                .find(|row| row.word == "pins" && only(row))
                .expect("the document holds the row");
            assert_eq!(row.status, 1);
            row.status = 0;
            let altered = replayed(&document, "pins", &only).expect("the row runs");
            assert_eq!(altered.differences.len(), 1, "{:?}", altered.differences);
            assert!(
                altered.differences[0].contains("status: the script exited 0, the tool Some(1)"),
                "{:?}",
                altered.differences
            );
        },
    );
}

#[test]
fn the_declaration_is_the_checkout_s_registry_under_the_recorded_tree_without_the_added_cases() {
    let added = crate::quint_cases::added();
    let whole = fs::read_to_string(top().join(REGISTRY)).expect("the registry reads");
    let Ok(Value::Object(whole)) = json::parse_unique(&whole) else {
        panic!("the registry is a JSON object");
    };
    let declared = declaration();
    let Ok(Value::Object(narrowed)) = json::parse_unique(&declared.registry) else {
        panic!("the narrowed registry is a JSON object");
    };
    let names = |registry: &Object| {
        let tests = registry.get("tests").expect("the registry lists its tests");
        texts_of(tests, "tests").unwrap_or_else(|refusal| panic!("{refusal}"))
    };
    let listed = names(&whole);
    let kept: Vec<String> = listed
        .iter()
        .filter(|name| !added.contains(name))
        .cloned()
        .collect();
    assert_eq!(kept.len() + added.len(), listed.len());
    assert_eq!(names(&narrowed), kept);
    assert_eq!(declared.names, kept);
    assert_eq!(declared.digest, hexdigest(declared.registry.as_bytes()));
    let pins = |registry: &Object| match registry.get("cases") {
        Some(Value::Object(cases)) => cases.clone(),
        _ => panic!("the registry maps its cases"),
    };
    let (all, held) = (pins(&whole), pins(&narrowed));
    assert_eq!(held.len() + added.len(), all.len());
    for (name, pin) in all.iter() {
        let name = name.to_str().expect("a UTF-8 name");
        let stays = !added.iter().any(|case| case == name);
        assert_eq!(held.get(name), stays.then_some(pin), "{name}");
    }
    for (member, value) in whole.iter() {
        let member = member.to_str().expect("a UTF-8 member");
        if !["tests", "cases", "blocked", "quint"].contains(&member) {
            assert_eq!(narrowed.get(member), Some(value), "{member}");
        }
    }
    let tree = |registry: &Object| match registry.get("quint") {
        Some(Value::Object(tree)) => tree.clone(),
        _ => panic!("the registry pins the Quint tree"),
    };
    let (mut pinned, mut laid) = (tree(&whole), tree(&narrowed));
    let install = |tree: &mut Object| {
        let digest = tree.remove("install").expect("the tree's digest");
        text_of(&digest, "quint.install")
    };
    assert!(install(&mut pinned).is_ok());
    assert_eq!(install(&mut laid), Ok(QUINT_INSTALL.to_owned()));
    assert_eq!(laid, pinned);
    assert_eq!(narrowed.len(), whole.len());
    let mut gates = whole.get("blocked").cloned();
    if let Some(Value::Object(gates)) = &mut gates {
        for name in &added {
            gates.remove(name);
        }
    }
    assert_eq!(narrowed.get("blocked"), gates.as_ref());
}

#[test]
fn a_registry_that_omits_a_runner_case_outside_the_added_cases_is_refused() {
    let (declared, declaration) = (declared(), declaration());
    let added = crate::quint_cases::added();
    let listed = declared.loaded.cases();
    assert_eq!(declared.admitted.len() + added.len(), listed.len());
    let first = declaration.names[0].clone();
    let omitting = narrowed(&declaration.registry, std::slice::from_ref(&first));
    let sentence = format!("the declaration names [] the runner lacks and omits ['{first}']");
    let Err(refused) = declared_under(runner_cases(), &omitting) else {
        panic!("the replay's declaration admits a registry without {first}");
    };
    assert!(refused.contains(&sentence), "{refused}");
}

#[test]
fn a_narrowed_registry_drops_a_name_from_its_tests_its_cases_and_its_blocked_map() {
    let text = r#"{"blocked": {"b": "gate", "c": "gate"}, "tests": ["a", "b", "c"],
        "cases": {"a": {"outcome": "ok"}, "b": {"outcome": "ok"}, "c": {"outcome": "ok"}}}"#;
    let narrowed = narrowed(text, &["b".to_owned()]);
    assert_eq!(
        json::parse_unique(&narrowed).ok(),
        json::parse_unique(
            r#"{"blocked": {"c": "gate"}, "tests": ["a", "c"],
            "cases": {"a": {"outcome": "ok"}, "c": {"outcome": "ok"}}}"#
        )
        .ok()
    );
    assert_eq!(
        narrowed,
        json::line(&json::parse_unique(&narrowed).unwrap())
    );
}

#[test]
#[should_panic(expected = "the registry's tests hold b other than once")]
fn a_narrowed_registry_refuses_a_name_its_tests_lack() {
    narrowed(
        r#"{"tests": ["a"], "cases": {"a": {}, "b": {}}}"#,
        &["b".to_owned()],
    );
}

#[test]
#[should_panic(expected = "the registry's cases lack b")]
fn a_narrowed_registry_refuses_a_name_its_cases_lack() {
    narrowed(
        r#"{"tests": ["a", "b"], "cases": {"a": {}}}"#,
        &["b".to_owned()],
    );
}

#[test]
fn the_recorded_tree_replaces_the_quint_install_and_no_other_byte() {
    let text = r#"{"node": {"install": "aa"},
        "quint": {"version": "1", "install": "bb"}, "cases": {"install": {}}}"#;
    let recorded = text.replace("\"bb\"", &format!("\"{QUINT_INSTALL}\""));
    assert_ne!(recorded, text);
    assert_eq!(recorded_tree(text), recorded);
    assert_eq!(recorded_tree(&recorded), recorded);
}

#[test]
#[should_panic(expected = "the registry spells quint.install other than once")]
fn the_recorded_tree_refuses_a_registry_that_spells_the_quint_install_twice() {
    recorded_tree(r#"{"node": {"install": "aa"}, "quint": {"install": "aa"}}"#);
}

#[test]
#[should_panic(expected = "quint holds no install")]
fn the_recorded_tree_refuses_a_registry_whose_quint_holds_no_install() {
    recorded_tree(r#"{"node": {"install": "aa"}, "quint": {"version": "1"}}"#);
}

#[test]
fn a_declaration_without_one_recorded_case_fails_a_row_that_rests_on_it() {
    apart(
        stringify!(a_declaration_without_one_recorded_case_fails_a_row_that_rests_on_it),
        || {
            let document = recorded();
            let only = |row: &Row| row.name == "complete_evidence_credits_every_case";
            let declared = declaration();
            let first = declared.names[0].as_str();
            let laid = Laid::new(&declared.registry, &declared.names);
            let rows = chosen_rows(&document, "judge", &only).expect("the row is chosen");
            let held = started_rows(&document, &rows, &laid);
            assert_eq!((held.executed, held.differences), (1, Vec::new()));
            let [row] = rows.as_slice() else {
                panic!("{} rows are chosen", rows.len());
            };
            let shared = prepared(&document.fixture);
            let ended = |laid: &Laid, status: i32, reason: &str| {
                let given = started(row, &document, &shared, laid);
                assert_eq!(given.status, Some(status), "{given:?}");
                assert_eq!(given.other, Vec::<String>::new(), "{given:?}");
                assert!(given.stderr.contains(reason), "{reason}: {given:?}");
                given
            };
            let uncredited = |given: Given| {
                let files: Vec<&str> = given.written.keys().map(String::as_str).collect();
                assert_eq!(files, ["evidence/receipt.json", "evidence/report.json"]);
                let read = |file: &str| match json::parse_unique(&given.written[file]) {
                    Ok(Value::Object(held)) => held,
                    other => panic!("{file} is no JSON object: {other:?}"),
                };
                let (report, receipt) =
                    (read("evidence/report.json"), read("evidence/receipt.json"));
                assert_eq!(report.get("credited"), Some(&Value::Bool(false)));
                let Some(Value::Object(selection)) = receipt.get("selection") else {
                    panic!("the receipt holds no selection: {receipt:?}");
                };
                assert_eq!(selection.get("credited"), Some(&Value::Bool(false)));
                let none = Value::Integer(Integer::from(0u64));
                assert_eq!(receipt.get("executions"), Some(&none));
                assert_eq!(receipt.get("executed"), Some(&Value::Array(Vec::new())));
                for text in given.written.values() {
                    assert!(!text.contains("\"credited\": true"), "{text}");
                }
            };
            let fewer = Laid::new(&declared.registry, &declared.names[1..]);
            let lacks = format!("the declaration names ['{first}'] the runner lacks and omits []");
            uncredited(ended(&fewer, 2, &lacks));
            let text = narrowed(&declared.registry, &[first.to_owned()]);
            let narrower = Laid::new(&text, &declared.names);
            let omits = format!("the declaration names [] the runner lacks and omits ['{first}']");
            uncredited(ended(&narrower, 2, &omits));
            let both = Laid::new(&text, &declared.names[1..]);
            let adds = format!("the results miss [], add ['{first}'] or repeat a case");
            uncredited(ended(&both, 2, &adds));
            let unlisted = Laid::new(&declared.registry, &declared.names);
            fs::remove_file(unlisted.path().join("roster")).expect("the roster is removed");
            let unstarted = ended(&unlisted, 101, "the laid roster reads");
            assert_eq!(
                unstarted.written,
                BTreeMap::new(),
                "a start with no roster writes"
            );
            let mut added = crate::quint_cases::added();
            if added.is_empty() {
                return;
            }
            added.sort_unstable();
            let missing: Vec<String> = added.iter().map(|name| format!("'{name}'")).collect();
            let whole = fs::read_to_string(top().join(REGISTRY)).expect("the registry reads");
            let whole = recorded_tree(&whole);
            let unnarrowed = Laid::new(&whole, &tests_of(&whole));
            let misses = format!(
                "the results miss [{}], add [] or repeat a case",
                missing.join(", ")
            );
            uncredited(ended(&unnarrowed, 2, &misses));
        },
    );
}

/// [`bounded`] reads the judge's two streams, so its limit on a child's output bounds them: the
/// document of `blocked-cases` arrives on the start's own standard output behind the test
/// harness's line, and the refusal of a `shard` with no index on its own standard error.
#[test]
fn a_start_writes_the_judge_s_streams_to_its_own() {
    let declared = declaration();
    let laid = Laid::new(&declared.registry, &declared.names);
    let start = |words: &[&str]| {
        let arguments: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
        let (command, token) = judge_command(None, laid.path(), &arguments);
        let ended = bounded(command, WITHIN);
        assert!(token.taken(), "{ended:?}");
        ended
    };
    let printed = start(&["blocked-cases"]);
    assert_eq!(printed.status.code(), Some(0), "{printed:?}");
    let document = printed
        .stdout
        .strip_prefix(PREAMBLE.as_bytes())
        .expect("the test harness's line leads the start's standard output");
    assert!(
        String::from_utf8_lossy(document).contains(&declared.digest),
        "{printed:?}"
    );
    assert_eq!(printed.stderr, b"", "{printed:?}");
    let refused = start(&["shard"]);
    assert_eq!(refused.status.code(), Some(2), "{refused:?}");
    assert_eq!(refused.stdout, PREAMBLE.as_bytes(), "{refused:?}");
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("judge-quint: error: "),
        "{refused:?}"
    );
}

#[test]
fn a_standard_output_that_another_line_leads_is_a_difference() {
    assert_eq!(judged(b"\nrunning 1 test\n{}\n"), Ok(&b"{}\n"[..]));
    assert_eq!(judged(PREAMBLE.as_bytes()), Ok(&b""[..]));
    let unled = judged(b"\nrunning 0 tests\n\ntest result: ok. 0 passed")
        .expect_err("a start that ran no case");
    assert!(unled.contains("running 0 tests"), "{unled}");
}

/// A process that holds a start's variables and no token of its parent runs the case as any
/// other: the case passes, and the judge prints nothing.
#[test]
fn a_process_without_its_parent_s_token_takes_no_start() {
    let declared = declaration();
    let laid = Laid::new(&declared.registry, &declared.names);
    let case = crate::case_id(
        module_path!(),
        stringify!(a_start_under_the_laid_declaration),
    );
    let name = |part: &str| format!("{START}{part}");
    let (role, place, count, word) = (name("ROLE"), name("DECLARED"), name("ARGC"), name("ARG1"));
    let values = [
        (place.as_str(), laid.path().to_str().expect("a UTF-8 path")),
        (count.as_str(), "1"),
        (word.as_str(), "blocked-cases"),
    ];
    let stdout = without_token_with(&case, &[&role], &values).passed();
    assert!(!stdout.contains(&declared.digest), "{stdout}");
}

/// `cut_to_four` assigns case `name` a copy of its log ending before `State 5: ` and a copy of its
/// tail with each literal `"trace": <declared>` replaced by `"trace": 4`.
///
/// # Panics
///
/// `cut_to_four` panics if `fixture` holds no case `name`, if the case's log holds no `State 5: `,
/// or if replacing `"trace": <declared>` with `"trace": 4` leaves the tail unchanged.
fn cut_to_four(fixture: &mut Fixture, name: &str, declared: usize) {
    let at = fixture.cases.iter().position(|made| made.name == name);
    let at = at.unwrap_or_else(|| panic!("the fixture holds no case {name}"));
    let (log, tail) = (fixture.cases[at].log, fixture.cases[at].tail);
    let cut = fixture.logs[log].find("State 5: ");
    let cut = cut.unwrap_or_else(|| panic!("the log of {name} holds no fifth state"));
    let head = fixture.logs[log][..cut].to_owned();
    let count = format!("\"trace\": {declared}");
    let four = fixture.tails[tail].replace(&count, "\"trace\": 4");
    assert_ne!(four, fixture.tails[tail], "{name}: {count}");
    fixture.logs.push(head);
    fixture.tails.push(four);
    fixture.cases[at].log = fixture.logs.len() - 1;
    fixture.cases[at].tail = fixture.tails.len() - 1;
}

/// A `judge` row over the whole fixture records its verdict in the exit status and in
/// `evidence/receipt.json`; exit status `1` is an outcome mismatch. The replay reports a difference
/// for a credit row recorded with status `1`, for that row's receipt digest with its first hex
/// digit changed, and for a receipt recorded with `credited: true` on a row that credits nothing.
#[test]
fn a_whole_fixture_row_with_an_altered_verdict_fails_the_replay() {
    apart(
        stringify!(a_whole_fixture_row_with_an_altered_verdict_fails_the_replay),
        || {
            let mut document = recorded();
            let credits = "complete_evidence_credits_every_case";
            let counted = "a_count_other_than_its_pin_is_a_mismatch_and_pins_prints_it";
            let only = |row: &Row| row.name == credits || row.name == counted;
            let unaltered = replayed(&document, "judge", &only).expect("the rows run");
            assert_eq!((unaltered.executed, unaltered.differences), (2, Vec::new()));
            fn judged<'d>(document: &'d mut Document, name: &str) -> &'d mut Row {
                let named = |row: &&mut Row| row.word == "judge" && row.name == name;
                document
                    .rows
                    .iter_mut()
                    .find(named)
                    .expect("the document holds the row")
            }
            let credit = judged(&mut document, credits);
            assert_eq!(credit.status, 0);
            credit.status = 1;
            let Some(Held::Digest { sha256, bytes }) =
                credit.written.get_mut("evidence/receipt.json")
            else {
                panic!("the document holds the credit's receipt as a text");
            };
            let digit = if sha256.starts_with('0') { "1" } else { "0" };
            sha256.replace_range(..1, digit);
            let length = *bytes;
            let receipt = judged(&mut document, counted)
                .written
                .get_mut("evidence/receipt.json")
                .expect("the document holds the row's receipt");
            let Held::Text(text) = receipt else {
                panic!("the document holds the receipt as a digest");
            };
            let credited = text.replace("\"credited\": false", "\"credited\": true");
            assert_ne!(credited, *text);
            *text = credited;
            let altered = replayed(&document, "judge", &only).expect("the rows run");
            let found = &altered.differences;
            assert_eq!(found.len(), 3, "{found:?}");
            let status = format!("judge {credits}: status: the script exited 1, the tool Some(0)");
            assert_eq!(found[0], status);
            let held =
                format!("judge {credits}: evidence/receipt.json: the script gave {length} bytes");
            assert!(found[1].starts_with(&held), "{found:?}");
            let of = format!("judge {counted}: evidence/receipt.json: ");
            assert!(found[2].starts_with(&of), "{found:?}");
            assert!(found[2].contains("\\\"credited\\\": true"), "{found:?}");
            assert!(found[2].contains("\\\"credited\\\": false"), "{found:?}");
            let mut short = recorded();
            let twin = "allowance-run-mass-invalidation-reached";
            cut_to_four(&mut short.fixture, twin, 11);
            let alone = |row: &Row| row.name == credits;
            let refused = replayed(&short, "judge", &alone).expect("the row runs");
            let found = &refused.differences;
            let status = format!("judge {credits}: status: the script exited 0, the tool Some(1)");
            assert_eq!(found.first(), Some(&status), "{found:?}");
            let sentence = format!(
                "{twin}: the violation's trace holds 4 states, not states 1 to 11 in order"
            );
            let stderr = format!("judge {credits}: stderr: ");
            let named = |line: &&String| line.starts_with(&stderr) && line.contains(&sentence);
            assert!(found.iter().any(|line| named(&line)), "{found:?}");
            let row = short
                .rows
                .iter()
                .find(|row| row.word == "judge" && alone(row));
            let row = row.expect("the document holds the row");
            let declaration = declaration();
            let laid = Laid::new(&declaration.registry, &declaration.names);
            let given = started(row, &short, &prepared(&short.fixture), &laid);
            assert_eq!(given.status, Some(1), "{given:?}");
            uncredited(&given);
        },
    );
}

fn uncredited(given: &Given) {
    let read = |file: &str| {
        let text = given.written.get(file);
        let text = text.unwrap_or_else(|| panic!("the tool wrote no {file}"));
        match json::parse_unique(text) {
            Ok(Value::Object(held)) => held,
            other => panic!("{file} is no JSON object: {other:?}"),
        }
    };
    let (report, receipt) = (read("evidence/report.json"), read("evidence/receipt.json"));
    assert_eq!(report.get("credited"), Some(&Value::Bool(false)));
    let Some(Value::Object(selection)) = receipt.get("selection") else {
        panic!("the receipt holds no selection: {receipt:?}");
    };
    assert_eq!(selection.get("credited"), Some(&Value::Bool(false)));
    let none = Value::Integer(Integer::from(0u64));
    assert_eq!(receipt.get("executions"), Some(&none));
    assert_eq!(receipt.get("executed"), Some(&Value::Array(Vec::new())));
}

/// `shard_logs` computes `case_logs_sha256` by hashing the concatenated lowercase hexadecimal
/// SHA-256 digests of the shard's case logs in case-name order.
fn shard_logs(fixture: &Fixture, shard: usize) -> String {
    let mut cases: Vec<&Made> = fixture
        .cases
        .iter()
        .filter(|case| case.shard == shard)
        .collect();
    cases.sort_unstable_by(|a, b| a.name.cmp(&b.name));
    let digests: String = cases
        .iter()
        .map(|case| hexdigest(fixture.logs[case.log].as_bytes()))
        .collect();
    hexdigest(digests.as_bytes())
}

#[test]
fn a_session_reach_log_below_its_floor_is_refused_by_the_judge() {
    apart(
        stringify!(a_session_reach_log_below_its_floor_is_refused_by_the_judge),
        || {
            let mut document = recorded();
            cut_to_four(&mut document.fixture, "reach-witnessRestart", 12);
            let credited = "complete_evidence_credits_every_case";
            let named = |row: &&Row| row.word == "judge" && row.name == credited;
            let row = document.rows.iter().find(named);
            let row = row.expect("the document holds the row");
            let shared = prepared(&document.fixture);
            let declaration = declaration();
            let laid = Laid::new(&declaration.registry, &declaration.names);
            let given = started(row, &document, &shared, &laid);
            let sentence = "judge-quint: reach-witnessRestart: raw evidence refused: \
                            reach-witnessRestart: the violation's trace holds 4 states labelled \
                            ['1', '2', '3', '4'], not states 1 to N in order with 11 < N <= 4\n";
            assert_eq!((given.status, given.stderr.as_str()), (Some(1), sentence));
            uncredited(&given);
        },
    );
}

#[test]
fn the_take_out_and_then_the_mapping_give_the_recorded_manifest_of_a_join() {
    apart(
        stringify!(the_take_out_and_then_the_mapping_give_the_recorded_manifest_of_a_join),
        || {
            let document = recorded();
            let shared = prepared(&document.fixture);
            let join = "a_join_under_a_github_run_credits_every_case";
            let named = |row: &&Row| row.word == "judge" && row.name == join;
            let row = document.rows.iter().find(named);
            let row = row.expect("the document holds the row");
            let path = "evidence/quint-shards.json";
            let Some(Held::Text(recorded)) = row.written.get(path) else {
                panic!("the document holds the join's manifest as a text");
            };
            let (was, is) = (&shared.added.was[1], &shared.added.is[1]);
            let completed = completed(&shared.fixture, row, &document);
            let joined = |[given, _]: &&[(String, usize); 2]| (given.1, &given.0) == (is.0, &is.1);
            let whole = completed.shards.iter().find(joined);
            let [_, whole] = whole.expect("a made case joins shard 1 of the enlarged fixture");
            assert!(was.0 < is.0 && is.0 < whole.1, "{was:?}, {is:?}, {whole:?}");
            let digests = BTreeSet::from([&was.1, &is.1, &whole.0]);
            assert_eq!(digests.len(), 3, "{was:?}, {is:?}, {whole:?}");
            let entry = format!(
                "\"case_logs_sha256\": \"{}\",\n    \"cases\": {},",
                shard_logs(&document.fixture, 1),
                was.0
            );
            assert!(recorded.contains(&entry), "{entry}");
            let declaration = declaration();
            let laid = Laid::new(&declaration.registry, &declaration.names);
            let given = started(row, &document, &shared, &laid);
            assert_eq!(
                (given.other.as_slice(), given.written.get(path)),
                (&[][..], Some(recorded))
            );
        },
    );
}

#[test]
fn each_entered_difference_applies_to_its_base_and_gives_the_blob_the_command_names() {
    let Ok(Value::Object(whole)) = json::parse_unique(&text()) else {
        panic!("the document is no JSON object");
    };
    type Entered = (String, String, String, Vec<String>);
    let read = || -> Result<Vec<Entered>, String> {
        let head = object_of(member(&whole, "recorded", "the document")?, "the head")?;
        let of = "an entry of the head's entered";
        items_of(member(head, "entered", "the head")?, "the head's entered")?
            .iter()
            .map(|entry| {
                let entry = object_of(entry, of)?;
                if entry.len() != 4 {
                    return Err(format!("{of} holds other members than its four"));
                }
                let text = |name: &str| text_of(member(entry, name, of)?, of);
                let lines = texts_of(member(entry, "diff", of)?, of)?;
                Ok((text("path")?, text("base")?, text("blob")?, lines))
            })
            .collect()
    };
    let entered = read().unwrap_or_else(|refusal| panic!("{refusal}"));
    let named = |(path, _, blob, _): &'_ Entered| (path.clone(), blob.clone());
    let named: Vec<(String, String)> = entered.iter().map(named).collect();
    let pinned = [LOSS_CHECK, WATCHDOG_CHECK, SESSION_RUNNER];
    let pinned = pinned.map(|(path, blob)| (path.to_owned(), blob.to_owned()));
    assert_eq!(named, pinned);
    for (path, base, blob, lines) in &entered {
        let at_commit = git(&["rev-parse", &format!("{COMMIT}:{path}")]);
        assert_eq!(at_commit.trim(), base, "{path}");
        let text = git(&["cat-file", "blob", base]);
        let added = |line: &String| line.starts_with('+') && !line.starts_with("+++");
        let added = lines.iter().position(added);
        let mut altered = lines.clone();
        altered[added.expect("a difference adds a line")].push('x');
        for (lines, same) in [(lines, true), (&altered, false)] {
            let given = rebuilt(&text, path, lines);
            assert_eq!(given == *blob, same, "{path}: {given}");
        }
    }
}

fn scratch_git(directory: &Path, words: &[&str]) -> String {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(directory)
        .args(words)
        .env_clear()
        .envs(std::env::var_os("PATH").map(|path| ("PATH", path)))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_ATTR_NOSYSTEM", "1");
    let ended = bounded(command, Duration::from_secs(120));
    assert!(ended.status.success(), "git {words:?}: {ended:?}");
    String::from_utf8(ended.stdout).expect("git writes UTF-8")
}

fn rebuilt(text: &str, path: &str, lines: &[String]) -> String {
    let made = Scratch::within(scratch_root(), "judge-quint-entered");
    let init = ["init", "--quiet", "--object-format=sha1", "--template="];
    scratch_git(&made.0, &init);
    let (directory, _) = path.rsplit_once('/').expect("the path names a directory");
    make(&made.0.join(directory));
    put(&made.0.join(path), text);
    let mut diff = lines.join("\n");
    diff.push('\n');
    put(&made.0.join("entered.diff"), &diff);
    let counted = scratch_git(&made.0, &["apply", "--numstat", "entered.diff"]);
    let changed: Vec<&str> = counted
        .lines()
        .filter_map(|line| line.splitn(3, '\t').nth(2))
        .collect();
    assert!(
        changed == [path],
        "the difference changes {changed:?}, not {path} alone"
    );
    let summary = scratch_git(&made.0, &["apply", "--summary", "entered.diff"]);
    assert_eq!(summary, "", "{path}");
    scratch_git(&made.0, &["apply", "--whitespace=nowarn", "entered.diff"]);
    let given = scratch_git(&made.0, &["hash-object", "--no-filters", path]);
    given.trim().to_owned()
}

#[test]
fn an_entered_difference_that_changes_a_second_path_is_refused() {
    let own = [
        "--- a/held/file",
        "+++ b/held/file",
        "@@ -1 +1 @@",
        "-a",
        "+b",
    ];
    let other = [
        "diff --git a/held/other b/held/other",
        "new file mode 100644",
        "--- /dev/null",
        "+++ b/held/other",
        "@@ -0,0 +1 @@",
        "+c",
    ];
    let lines: Vec<String> = own
        .iter()
        .chain(&other)
        .map(|&line| line.to_owned())
        .collect();
    let ended = std::panic::catch_unwind(|| rebuilt("a\n", "held/file", &lines));
    let panicked = ended.expect_err("a difference of two paths is refused");
    let said = panicked.downcast_ref::<String>();
    let said = said.expect("the failure is a sentence");
    let sentence = "the difference changes [\"held/file\", \"held/other\"], not held/file alone";
    assert!(said.contains(sentence), "{said}");
}

#[test]
fn the_rebuild_of_an_entered_file_takes_nothing_of_the_caller_s_git_environment() {
    let role = format!("{START}REBUILD");
    let lines = [
        "--- a/held/file",
        "+++ b/held/file",
        "@@ -1 +1 @@",
        "-a",
        "+b",
    ];
    if std::env::var_os(&role).is_some() {
        let given = rebuilt("a\n", "held/file", &lines.map(str::to_owned));
        println!("rebuilt {given}");
        return;
    }
    let other = Scratch::within(scratch_root(), "judge-quint-other-git");
    scratch_git(&other.0, &["init", "--quiet", "--bare"]);
    let before = snapshot(&other.0);
    let case =
        stringify!(the_rebuild_of_an_entered_file_takes_nothing_of_the_caller_s_git_environment);
    let mut command = Command::new(std::env::current_exe().expect("the test executable is known"));
    command
        .arg("--exact")
        .arg(crate::case_id(module_path!(), case))
        .arg("--nocapture")
        .env(&role, "1")
        .env("GIT_DIR", &other.0)
        .env("GIT_DEFAULT_HASH", "sha256")
        .env("GIT_CONFIG_COUNT", "1")
        .env("GIT_CONFIG_KEY_0", "core.autocrlf")
        .env("GIT_CONFIG_VALUE_0", "true");
    let output = bounded(command, Duration::from_secs(120));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stdout}{stderr}");
    let blob = "rebuilt 61780798228d17af2d34fce4cfbdf35556832472\n";
    assert!(stdout.contains(blob), "{stdout}{stderr}");
    assert_eq!(snapshot(&other.0), before);
}
