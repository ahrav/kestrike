#![cfg(target_os = "linux")]
//! This module compares `judge-quint` command output with recorded runs of the Python judge it
//! replaces.
//!
//! `judge_quint_replay_recorded.json` holds one row for each recorded start: the word, its arguments
//! and environment, the files of a fresh directory, the exit status, both streams and every file the
//! start made or changed. Each replay case makes the row's directory, runs `judge-quint` through
//! Cargo's `kestrike-tools` binary and compares the exit status, streams and file changes with the
//! recording. The replay expands fixture tokens before launch and normalizes the captured output.
//!
//! [`document`] refuses a document recorded from another commit or blob and a row without one of
//! its outputs. [`replayed`] refuses rows whose per-word counts or ordered `<word> <name>` digest
//! differ from [`ROWS`] or [`NAMES`], respectively, and a word with zero replayed rows. The replay
//! prints a message and skips a `properties` row when the checkout's model digest differs from the
//! recorded digest.
//!
//! [`replayed`] strictly compares every row it starts, the rows that judge the whole fixture
//! included: the exit status, both streams and each file the start wrote or changed, after the
//! normalization below.
//!
//! Stream and changed-file comparisons use normalized text decoded as UTF-8 with replacement.
//! For inline records, [`incidental`] also normalizes usage blocks, program prefixes and OS-error
//! text on both sides. Digest records compare the length and SHA-256 of normalized text before
//! the incidental step.
//!
//! For each case that starts the tool, [`apart`] launches this executable with the case's exact
//! name. That process holds the document, each case's input texts and the threads that start the
//! rows, at most [`STARTS`] at one time.
//!
//! [`RETIRED`] lists the row names that [`replayed`] skips. Retire a row when `judge-quint`
//! intentionally changes its expected result, and document why.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::OsStr;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{Read, Write};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, symlink};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use rustix::fs::{AtFlags, FileType, Mode, OFlags, mkdirat, openat, statat, symlinkat};

use kestrike_tools::environ::Environ;
use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::judge_quint::{model_digests, model_files, with_judge};
use kestrike_tools::python::hexdigest;
use kestrike_tools::temp_dir::make_temp_dir;

use crate::quint_replay_report::swept;
use crate::restart::bounded;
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

/// `ROWS` pairs each word with the count of rows the document holds for it.
const ROWS: [(&str, usize); 6] = [
    ("shard", 6),
    ("judge", 85),
    ("pins", 85),
    ("derive", 83),
    ("outcomes", 1),
    ("properties", 48),
];

/// [`held`] compares `NAMES` with the SHA-256 hex digest of the document's `<word> <name>` lines,
/// one per row in document order.
const NAMES: &str = "ce0648f2114458c9279411ece887d523a5ecf76aa82da98efa9d9ba9fdf20c72";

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

/// Time allowed to run one row or list the cases, including capture of both streams.
const WITHIN: Duration = Duration::from_secs(1800);

/// `STARTS` caps the starts one case runs at one time, where the host has that many processors.
/// The six replays of a word and the two controls that alter a recorded verdict each run in a
/// process of their own. Together, the eight cases run at most `8 * STARTS` tool processes at one
/// time.
const STARTS: usize = 7;

/// `APART` marks a process that [`apart`] started to run one case of this module.
const APART: &str = "KESTRIKE_TOOLS_JUDGE_QUINT_REPLAY_APART";

/// `CASE` bounds one case in a process of its own.
const CASE: Duration = Duration::from_secs(3600);

const REGISTRY: &str = "verification/quint/expected.json";
const REGISTRY_SHA256: &str = "a3daac1221b953547d1f64c0b999ffbda31acfb4036e87ee8602ebbe93956de5";
const RECORDED: &str = "tests/judge_quint_replay_recorded.json";

#[derive(Debug)]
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
#[derive(Debug)]
struct Made {
    name: String,
    shard: usize,
    violation: bool,
    port: Option<String>,
    command: usize,
    tail: usize,
    log: usize,
}

#[derive(Debug)]
struct Fixture {
    commands: Vec<String>,
    tails: Vec<String>,
    logs: Vec<String>,
    cases: Vec<Made>,
}

#[derive(Debug)]
struct Document {
    /// The SHA-256 of the registry at the recorded commit.
    registry: String,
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

/// `file_name` accepts a single `Component::Normal` and rejects any name containing `/`, including
/// a trailing slash.
fn file_name(name: &str) -> bool {
    let mut parts = Path::new(name).components();
    matches!(
        (parts.next(), parts.next()),
        (Some(Component::Normal(_)), None)
    ) && !name.contains('/')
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
    if !file_name(name) {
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
    Ok(Row {
        arguments,
        at_top: text_of(member(row, "directory", &of)?, &of)? == "checkout",
        environment: pairs_of(member(row, "environment", &of)?, &of)?,
        head: row.get("head") == Some(&Value::Bool(true)),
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
                violation: count_of(violation, of)? == 1,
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
        if !file_name(name) {
            return Err(format!(
                "{of} holds the case {name:?}, which is no file name"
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
    format!(
        "1. A new checkout TREE at the base {base}. \
         2. In TREE, `git restore --source {over} --worktree -- {paths}`, then, for each path of \
         over.changed, the text of its blob of over.blobs written at that path, and the registry \
         of SHA-256 {sha256} written at {registry}: the model's text is `model` of the head of \
         crates/kestrike-tools/tests/quint_replay_report/watermark_run_recorded.json, the check \
         program's is the lines of \
         crates/kestrike-tools/src/quint_check/watermark_check_recorded.json, each with a line \
         feed behind it, and the registry is the one of the commit that holds these rows. \
         3. The check of the tree the rows come from, in TREE: `git rev-parse HEAD` prints the \
         base; `git status --porcelain --untracked-files=all` prints the line ` M PATH` for \
         {registry} and for each path of over.paths, and no other line; `git hash-object PATH` \
         gives the blob over.blobs names for each path: {pinned}; `sha256sum {registry}` gives \
         {sha256}. \
         4. At the top of TREE, `LC_ALL=C.UTF-8 python3 -I -B -c \"$LIFTED\" \"$PROGRAM\" {base}`, \
         its standard output written to a new file outside TREE, with PROGRAM the text under \
         program and LIFTED that text with its one line `{CLEAN}` replaced by the line `pass`: \
         the program's assertion of a clean worktree is lifted for the overlay, and the check \
         of step 3 stands in its place. \
         5. The head the program prints holds no over, and its normalization ends ahead of the \
         two entries on incidental data: this step lays over behind commit, sets command to \
         this text and appends those two entries to normalization.",
        paths = paths.join(" "),
        pinned = pinned.join(", "),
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
    let registry = object_of(member(head, "registry", "the head")?, "the head's registry")?;
    Ok(Document {
        registry: text_of(
            member(registry, "sha256", "the head's registry")?,
            "the digest",
        )?,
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
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(RECORDED);
    let text = fs::read_to_string(&path).expect("the recorded document reads");
    document(&text).unwrap_or_else(|refusal| panic!("{refusal}"))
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

/// Passes the checkout as the CLI's first argument. The working directory is the row's scratch
/// directory when supplied and the checkout otherwise. Copies only the set [`KEPT`] variables
/// from the test process. Sends child coverage profiles outside the paths the replay observes.
fn tool_command(tool: &str, directory: Option<&Path>) -> Command {
    let top = top();
    let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-tools"));
    command
        .arg(top)
        .arg(tool)
        .current_dir(directory.unwrap_or(top))
        .env_clear()
        .envs(
            KEPT.iter()
                .filter_map(|name| Some((name, std::env::var_os(name)?))),
        )
        .env("LLVM_PROFILE_FILE", "/dev/null");
    command
}

#[test]
fn each_replay_command_discards_its_child_coverage_profile() {
    for (tool, directory) in [
        ("quint-check", None),
        ("judge-quint", Some(Path::new("row"))),
    ] {
        let command = tool_command(tool, directory);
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
        let mut command = tool_command("quint-check", None);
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
    fn selected(&self, select: &Value) -> Vec<&Made> {
        let shard = match select {
            Value::Integer(shard) => shard.to_string().parse::<usize>().ok(),
            _ => None,
        };
        self.cases
            .iter()
            .filter(|case| shard.is_none_or(|shard| case.shard == shard))
            .collect()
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
            relative.split('/').all(file_name),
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
        text = text.replace("<registry-sha256>", &checkout_digest(REGISTRY));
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
    let mut texts: Vec<String> = fixture
        .selected(entry.get("select").expect(of))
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
    rooted.directory(path);
    let mut selected = fixture.selected(entry.get("select").expect(of));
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
        if let Some((file, _)) = texts.iter().find(|(file, _)| !file_name(file)) {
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
        .filter(|(_, _, name, digest)| {
            tracked().contains(*name) && checkout_digest(name) == *digest
        })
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
    assert_eq!(models.len(), 47);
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

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Runs `judge-quint` with the row's files, arguments and environment.
fn started(row: &Row, document: &Document) -> Given {
    let fixture = &document.fixture;
    let root = scratch_root()
        .canonicalize()
        .expect("the scratch root resolves");
    let made =
        Scratch(make_temp_dir("judge-quint-replay-", &root).expect("the row's directory is made"));
    let scratch = made.0.as_path();
    let rooted = Rooted::opened(scratch);
    materialized(&rooted, &document.files[&row.name], fixture);
    let before = snapshot(scratch);
    let mut command = tool_command("judge-quint", (!row.at_top).then_some(scratch));
    for argument in &row.arguments {
        command.arg(argument.replace("<scratch>", scratch.to_str().expect("a UTF-8 path")));
    }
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
        let text = expanded(text, &rooted, fixture);
        named(
            hexdigest(text.as_bytes()),
            format!("<sha256:derived/{name}>"),
        );
    }
    for path in lane_files(scratch) {
        let read = regular(&scratch.join(&path)).expect("the lane's file reads");
        named(hexdigest(&read), format!("<sha256:{path}>"));
    }
    let text = |bytes: &[u8]| normalized(&String::from_utf8_lossy(bytes), scratch, row, &digests);
    let (mut written, mut other) = (BTreeMap::new(), Vec::new());
    for (path, state) in &after {
        if before.get(path) == Some(state) {
            continue;
        }
        if state.starts_with("file ") {
            let read = regular(&scratch.join(path)).expect("the written file reads");
            written.insert(path.clone(), text(&read));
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
    Given {
        status: ended.status.code(),
        stdout: text(&ended.stdout),
        stderr: text(&ended.stderr),
        written,
        other,
    }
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

/// `replayed` starts the tool on each row of `word` that `chosen` admits and compares what each
/// start gave with its row. A `properties` row whose model differs in the checkout from the
/// recorded digest is passed over with a printed line.
///
/// # Errors
///
/// `replayed` returns the sentence of [`held`] for rows other than the recorded ones, and a
/// sentence for a word of which no row ran.
fn replayed(
    document: &Document,
    word: &str,
    chosen: &dyn Fn(&Row) -> bool,
) -> Result<Replayed, String> {
    held(&document.rows)?;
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
    let next = AtomicUsize::new(0);
    let work = || {
        let mut found = Vec::new();
        loop {
            let at = next.fetch_add(1, Ordering::Relaxed);
            let Some(row) = rows.get(at) else {
                return found;
            };
            found.push((at, differences(row, &started(row, document))));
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
    Ok(Replayed {
        executed: rows.len(),
        differences,
    })
}

/// `settled` replays every row of `word` and fails with each difference. The failure also says
/// whether the checkout's registry differs from the recorded one, since every row but an argument
/// fault rests on the registry's cases.
fn settled(word: &str) {
    let document = recorded();
    let replayed =
        replayed(&document, word, &|_| true).unwrap_or_else(|refusal| panic!("{refusal}"));
    let moved = if checkout_digest(REGISTRY) == document.registry {
        ""
    } else {
        "\nthe checkout's verification/quint/expected.json differs from the recorded registry"
    };
    assert!(
        replayed.differences.is_empty(),
        "{} differences over {} rows of {word}:\n{}{moved}",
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
fn outcomes_gives_what_the_script_s_runner_gave() {
    apart(
        stringify!(outcomes_gives_what_the_script_s_runner_gave),
        || settled("outcomes"),
    );
}

#[test]
fn properties_gives_what_the_verifier_s_function_gave_on_each_model() {
    apart(
        stringify!(properties_gives_what_the_verifier_s_function_gave_on_each_model),
        || settled("properties"),
    );
}

fn text() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(RECORDED);
    fs::read_to_string(path).expect("the recorded document reads")
}

/// A queue with no writer blocks an open for reading. The snapshot runs on a thread of its own;
/// where it gives no answer within ten seconds, the case opens the queue for writing and closes
/// it, which ends a blocked open and the read behind it, and fails.
#[test]
fn a_snapshot_hashes_regular_files_alone_and_opens_no_entry_of_another_kind() {
    let root = scratch_root()
        .canonicalize()
        .expect("the scratch root resolves");
    let made =
        Scratch(make_temp_dir("judge-quint-snapshot-", &root).expect("the directory is made"));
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
    let (sender, answers) = std::sync::mpsc::channel();
    let walked = std::thread::spawn(move || {
        let _ = sender.send(snapshot(&scratch));
    });
    let found = answers.recv_timeout(Duration::from_secs(10));
    if found.is_err() {
        drop(OpenOptions::new().write(true).open(&queue));
        let _ = walked.join();
        panic!("the snapshot opened the queue");
    }
    walked.join().expect("the snapshot ends");
    let found: Vec<(String, String)> = found.expect("an answer").into_iter().collect();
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
    let mut moved = Object::new();
    for (key, value) in sweep.iter() {
        moved.insert(key.clone(), value.clone());
    }
    nested(&mut moved, "blobs").insert(joins, word(&other));
    assert_eq!(
        refused(&moved, &|_| ()),
        "over.blobs is not the sweep recording's"
    );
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
    assert_eq!(stated.matches(REGISTRY).count(), 3);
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
}

#[test]
fn a_case_the_runner_does_not_list_makes_no_directory() {
    let mut document = recorded();
    let unlisted = "a-case-the-runner-does-not-list";
    document.fixture.cases[0].name = unlisted.into();
    let shard = document.fixture.cases[0].shard;
    let root = scratch_root()
        .canonicalize()
        .expect("the scratch root resolves");
    let made = Scratch(make_temp_dir("judge-quint-cases-", &root).expect("the directory is made"));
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
    let root = scratch_root()
        .canonicalize()
        .expect("the scratch root resolves");
    let made = Scratch(make_temp_dir("judge-quint-below-", &root).expect("the directory is made"));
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
    let root = scratch_root()
        .canonicalize()
        .expect("the scratch root resolves");
    let made = Scratch(make_temp_dir("judge-quint-parts-", &root).expect("the directory is made"));
    let rooted = Rooted::opened(&made.0);
    let document = recorded();
    let paths = [
        "",
        "out/",
        "/out",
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
            let written = fs::read_dir(&made.0).expect("the row's directory lists");
            assert_eq!(written.count(), 0, "{kind} {path:?}");
        }
    }
}

/// Between the parent open and the entry write, the hook replaces the parent path with a symlink
/// to `elsewhere`, for a row's file, a case's text file and a case's link. The write fails on the
/// removed directory, and `elsewhere`, outside the row, stays empty.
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
    let root = scratch_root()
        .canonicalize()
        .expect("the scratch root resolves");
    for (entry, checked, make_all) in makes {
        let made =
            Scratch(make_temp_dir("judge-quint-swap-", &root).expect("the directory is made"));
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
    let root = scratch_root()
        .canonicalize()
        .expect("the scratch root resolves");
    let made = Scratch(make_temp_dir("judge-quint-cases-", &root).expect("the directory is made"));
    let path = made.0.join("cases");
    let shard = u64::try_from(shard).expect("a shard is a small count");
    let absolute = made.0.join("absolute.txt");
    let absolute = absolute.to_str().expect("a UTF-8 scratch path");
    for file in ["../outside.txt", absolute, "inner/outside.txt", ".."] {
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
fn a_word_of_which_no_row_runs_is_refused() {
    let refusal = replayed(&recorded(), "shard", &|_| false).expect_err("no row ran");
    assert_eq!(refusal, "no row of shard ran");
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

/// The control removes one refusing row from the document: the replay of its word then fails
/// ahead of every start, on the count of the word's rows.
#[test]
fn a_document_without_one_of_its_refusing_rows_fails_the_replay() {
    let mut document = recorded();
    let rows = document.rows.len();
    document
        .rows
        .retain(|row| !(row.word == "judge" && row.name == "a_missing_case_is_a_tool_failure"));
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

/// Whole-fixture `judge` rows record their verdict in the exit status and in
/// `evidence/receipt.json`. Exit status `1` signals an outcome mismatch. A credit recorded with
/// status `1`, or a receipt that records `credited: true` where the row credits nothing, fails the
/// replay.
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
            let fixture = &mut short.fixture;
            let at = fixture
                .cases
                .iter()
                .position(|made| made.name == twin)
                .expect("the fixture holds the twin");
            let (log, tail) = (fixture.cases[at].log, fixture.cases[at].tail);
            let cut = fixture.logs[log]
                .find("State 5: ")
                .expect("the twin's log holds a fifth state");
            let head = fixture.logs[log][..cut].to_owned();
            let four = fixture.tails[tail].replace("\"trace\": 11", "\"trace\": 4");
            assert_ne!(four, fixture.tails[tail]);
            fixture.logs.push(head);
            fixture.tails.push(four);
            fixture.cases[at].log = fixture.logs.len() - 1;
            fixture.cases[at].tail = fixture.tails.len() - 1;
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
        },
    );
}
