#![cfg(target_os = "linux")]
//! The command replay holds `bash scripts/tool.sh quint-check` to the frozen `quint/check.py`. Each row
//! of `quint_check_command_recorded.json` is one start of `python3 -I -B quint/check.py ARGS` in a clean
//! worktree of the commit the document's head names, under `LC_ALL=C.UTF-8`, with a scratch directory
//! that holds the stand-ins `quint`, `bin/java` and `bin/git` and the row's `entries`. The row holds the
//! exit status, both streams and `written`, each entry the start made under the scratch directory: a
//! directory, a file's text, or the SHA-256 and byte length of a text longer than 4096 characters.
//! The head's `note` names each row that the frozen script gave again over a model that changed after
//! that commit, and `models` holds that model's blob.
//!
//! [`held`] builds one scratch copy of the tool's inputs: the checkout's `scripts/tool.sh`, a workflow
//! file with one `STABLE` pin, each regular file of the checkout's `quint/`, and a link to the test
//! executable's `kestrike-tools` where the launcher names its build. Each row then gets a scratch
//! directory laid out as the recorder's, and the case starts `bash scripts/tool.sh quint-check ARGS` in
//! the copy with the stand-in `rustup` first on `PATH`. That `rustup` names the stand-ins `cargo` and
//! `rustc`. The case compares the exit status, standard output, standard error and the written entries
//! with the row's.
//!
//! The recorder and the case write the same marks in place of the values that differ from start to
//! start, and the comparison reads everything else byte for byte:
//!
//! - `{scratch}` stands for the row's scratch directory and `{top}` for the top of the tree;
//! - `kestrike-quint-{random}` stands for the directory `mkdtemp` names under `TMPDIR`;
//! - `{date}` stands for the value of `date` in `results.json`;
//! - `{seconds}` stands for the value of each `seconds` in `results.json` and for the duration in a
//!   `PASS` line of standard output.
//!
//! A row names in `differs` each difference the tool states against the script:
//!
//! - `usage`: the script writes `usage:` with its own file name, wrapped at 78 columns, and
//!   `check.py: error:`. The tool writes its one usage line and `quint-check: error:` with the script's
//!   words.
//! - `help`: the script's help holds its own usage and its module text. The tool's help holds its usage
//!   line and one sentence, then the script's option table.
//! - `traceback`: the script ends with a Python traceback. The tool writes `quint-check:` and one line,
//!   the words of the script's `RuntimeError`, or the line [`line`] holds for the row.
//!
//! [`held`] skips a row when a model it names differs in the checkout from the blob the head records,
//! since the frozen script read the recorded model. [`held`] requires at least one replayed row and
//! requires every skipped row to appear in [`SKIPPED`].

use std::collections::BTreeMap;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::python::hexdigest;
use kestrike_tools::red_green::tree::blob_id;
use regex::Regex;
use sha1::Sha1;

use crate::paths::tests::Scratch;
use crate::pre_push_checks::push::top;
use crate::quint_check::head_read;
use crate::restart::{bounded, executable, shell_word};
use crate::scratch_support::scratch_root;

const DOCUMENT: &str = include_str!("quint_check_command_recorded.json");
/// The recorder used `quint/check.py` from this commit.
const COMMIT: &str = "89124748728a9a149164b043544583082d89f2f3";
/// The Git blob id of `quint/check.py` at [`COMMIT`].
const BLOB: &str = "8747df080ea10438b2836b802fe1524cc37038d0";
const PYTHON: &str = "3.9.25";
const LOCALE: &str = "C.UTF-8";
const RECORDER: &str = "command-recorder.py";
const SCRIPT: &str = "quint/check.py";
/// The start the head records: the frozen script under the interpreter's isolated mode.
const START: [&str; 4] = ["python3", "-I", "-B", SCRIPT];
const ROWS: usize = 66;
const MACHINE: &str = "aarch64";
/// `HEAD` preserves the recorder's field order and appends `again` and the note.
const HEAD: [&str; 12] = [
    "commit",
    "blob",
    "python",
    "machine",
    "locale",
    "command",
    "recorder",
    "start",
    "environment",
    "models",
    "again",
    "note",
];
/// The environment of each recorded start, to which a row's `environment` is added.
const ENVIRONMENT: [(&str, &str); 2] =
    [("LC_ALL", LOCALE), ("PATH", "{scratch}/bin:/usr/bin:/bin")];

const HOST: &str = "stand-in-host";
const PIN: &str = "1.99.0";
/// The limit of one start through the launcher.
const LIMIT: Duration = Duration::from_secs(120);
/// `held` spawns at most `WORKERS` threads for one list of rows.
const WORKERS: usize = 4;

const USAGE: &str =
    "usage: quint-check [-h] --quint QUINT [--workers WORKERS] [--case SELECTED] [--output OUTPUT]";
const SENTENCE: &str = "Run the Quint runner's cases and record their results in results.json.";
const TABLE: &str = "optional arguments:\n";
const FAULT: &str = "check.py: error: ";
const TRACEBACK: &str = "Traceback (most recent call last):\n";
const RAISED: &str = "RuntimeError: ";

/// The members of a row, in the recorder's order.
const MEMBERS: [&str; 12] = [
    "name",
    "kind",
    "args",
    "standins",
    "environment",
    "entries",
    "differs",
    "models",
    "exit",
    "stdout",
    "stderr",
    "written",
];
const KINDS: [(&str, usize); 4] = [
    ("option", 8),
    ("family", 45),
    ("failure", 4),
    ("refusal", 9),
];
const DIFFERS: [&str; 3] = ["usage", "help", "traceback"];

static RANDOM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("kestrike-quint-[a-z0-9_]{8}").expect("the pattern compiles"));
static DATE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#""date": "\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d{6})?\+00:00""#)
        .expect("the pattern compiles")
});
static SECONDS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#""seconds": \d+(\.\d+)?(e-?\d+)?"#).expect("the pattern compiles")
});
static PASS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^(PASS \S+) \(\d+(\.\d+)?(e-?\d+)?s\)$").expect("the pattern compiles")
});

/// One recorded entry of `written`.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Entry {
    Directory,
    Text(String),
    Digest { sha256: String, bytes: usize },
}

#[derive(Clone, Debug)]
struct Row {
    name: String,
    kind: String,
    args: Vec<String>,
    standins: BTreeMap<String, String>,
    environment: BTreeMap<String, String>,
    entries: BTreeMap<String, Option<String>>,
    differs: Vec<String>,
    models: Vec<String>,
    exit: String,
    stdout: String,
    stderr: String,
    written: BTreeMap<String, Entry>,
}

/// The parsed document: the blob the head records for each model, and the rows.
struct Recorded {
    models: BTreeMap<String, String>,
    rows: Vec<Row>,
}

fn object<'a>(value: &'a Value, what: &str) -> Result<&'a Object, String> {
    match value {
        Value::Object(object) => Ok(object),
        _ => Err(format!("{what} is no map")),
    }
}

fn member<'a>(object: &'a Object, key: &str, what: &str) -> Result<&'a Value, String> {
    object.get(key).ok_or_else(|| format!("{what} lacks {key}"))
}

fn text(value: &Value, what: &str) -> Result<String, String> {
    match value {
        Value::String(text) => text
            .to_str()
            .map(str::to_owned)
            .ok_or_else(|| format!("{what} is no UTF-8 text")),
        _ => Err(format!("{what} is no text")),
    }
}

fn texts(value: &Value, what: &str) -> Result<Vec<String>, String> {
    match value {
        Value::Array(items) => items.iter().map(|item| text(item, what)).collect(),
        _ => Err(format!("{what} is no list")),
    }
}

fn map_of<T>(
    value: &Value,
    what: &str,
    read: impl Fn(&Value, &str) -> Result<T, String>,
) -> Result<BTreeMap<String, T>, String> {
    object(value, what)?
        .iter()
        .map(|(key, value)| Ok((key.to_string(), read(value, &format!("{what}.{key}"))?)))
        .collect()
}

fn optional(value: &Value, what: &str) -> Result<Option<String>, String> {
    match value {
        Value::Null => Ok(None),
        value => text(value, what).map(Some),
    }
}

/// `entry` reads null as a directory, `{"text": ...}` as a file's text, and `{"sha256": ..., "bytes":
/// ...}` as the digest and length of a longer text.
fn entry(value: &Value, what: &str) -> Result<Entry, String> {
    let Value::Object(held) = value else {
        return match value {
            Value::Null => Ok(Entry::Directory),
            _ => Err(format!("{what} is neither null nor a map")),
        };
    };
    let keys: Vec<String> = held.iter().map(|(key, _)| key.to_string()).collect();
    match keys.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["text"] => text(member(held, "text", what)?, what).map(Entry::Text),
        ["sha256", "bytes"] => {
            let sha256 = text(member(held, "sha256", what)?, what)?;
            let Value::Integer(bytes) = member(held, "bytes", what)? else {
                return Err(format!("{what}.bytes is no integer"));
            };
            let bytes = bytes
                .to_string()
                .parse()
                .map_err(|_| format!("{what}.bytes is no length"))?;
            if sha256.len() != 64 || !sha256.bytes().all(|c| c.is_ascii_hexdigit()) {
                return Err(format!("{what}.sha256 is no SHA-256 digest"));
            }
            Ok(Entry::Digest { sha256, bytes })
        }
        _ => Err(format!("{what} holds the members {keys:?}")),
    }
}

/// `inside` holds for a relative path whose components are names, with one `/` at most at its end.
fn inside(path: &str) -> bool {
    let path = path.strip_suffix('/').unwrap_or(path);
    path.split('/')
        .all(|name| !name.is_empty() && name != "." && name != "..")
}

/// `row` reads one row and refuses a row whose members differ from [`MEMBERS`], so a row that lacks
/// its exit status, a stream or `written` is an error that names the member.
fn row(value: &Value, at: usize) -> Result<Row, String> {
    let held = object(value, &format!("row {at}"))?;
    let name = text(member(held, "name", &format!("row {at}"))?, "a row's name")?;
    for key in MEMBERS {
        member(held, key, &format!("the row {name}"))?;
    }
    let keys: Vec<String> = held.iter().map(|(key, _)| key.to_string()).collect();
    if keys != MEMBERS {
        return Err(format!("the row {name} holds the members {keys:?}"));
    }
    let read = |key: &str| member(held, key, &name);
    let named = |key: &str| format!("{name}.{key}");
    let Value::Integer(exit) = read("exit")? else {
        return Err(format!("{name}.exit is no integer"));
    };
    let row = Row {
        kind: text(read("kind")?, &named("kind"))?,
        args: texts(read("args")?, &named("args"))?,
        standins: map_of(read("standins")?, &named("standins"), text)?,
        environment: map_of(read("environment")?, &named("environment"), text)?,
        entries: map_of(read("entries")?, &named("entries"), optional)?,
        differs: texts(read("differs")?, &named("differs"))?,
        models: texts(read("models")?, &named("models"))?,
        exit: exit.to_string(),
        stdout: text(read("stdout")?, &named("stdout"))?,
        stderr: text(read("stderr")?, &named("stderr"))?,
        written: map_of(read("written")?, &named("written"), entry)?,
        name,
    };
    if let Some(word) = row
        .differs
        .iter()
        .find(|word| !DIFFERS.contains(&word.as_str()))
    {
        return Err(format!("{}.differs names {word}", row.name));
    }
    let paths = row.standins.keys().chain(row.entries.keys());
    if let Some(path) = paths.into_iter().find(|path| !inside(path)) {
        return Err(format!(
            "{}: the path {path} leaves the scratch directory",
            row.name
        ));
    }
    if !KINDS.iter().any(|(kind, _)| *kind == row.kind) {
        return Err(format!("{}.kind is {}", row.name, row.kind));
    }
    Ok(row)
}

/// `recorded` reads the document and refuses a head whose members differ from [`HEAD`], a head that
/// names another commit, another blob of the script, another interpreter, machine, locale, recorder,
/// start or environment, a note that is no text, a list without rows, a row [`row`] refuses, a row name held twice, and a row
/// that names a model the head lacks.
fn recorded(document: &Value) -> Result<Recorded, String> {
    let whole = object(document, "the document")?;
    let head = object(member(whole, "recorded", "the document")?, "recorded")?;
    let stated = |key: &str| text(member(head, key, "recorded")?, &format!("recorded.{key}"));
    let keys: Vec<String> = head.iter().map(|(key, _)| key.to_string()).collect();
    if keys != HEAD {
        return Err(format!("recorded holds the members {keys:?}"));
    }
    for (key, expected) in [
        ("commit", COMMIT),
        ("blob", BLOB),
        ("python", PYTHON),
        ("machine", MACHINE),
        ("locale", LOCALE),
    ] {
        let found = stated(key)?;
        if found != expected {
            return Err(format!(
                "recorded.{key} is {found}, and the case holds {expected}"
            ));
        }
    }
    stated("note")?;
    let recorder = object(member(head, "recorder", "recorded")?, "recorded.recorder")?;
    if text(
        member(recorder, "name", "recorded.recorder")?,
        "recorded.recorder.name",
    )? != RECORDER
    {
        return Err(format!("recorded.recorder.name is not {RECORDER}"));
    }
    let digest = text(
        member(recorder, "sha256", "recorded.recorder")?,
        "recorded.recorder.sha256",
    )?;
    if digest.len() != 64 || !digest.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err("recorded.recorder.sha256 is no SHA-256 digest".into());
    }
    if texts(member(head, "start", "recorded")?, "recorded.start")? != START {
        return Err(format!("recorded.start is not {START:?}"));
    }
    let environment = map_of(
        member(head, "environment", "recorded")?,
        "recorded.environment",
        text,
    )?;
    if !environment
        .iter()
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .eq(ENVIRONMENT)
    {
        return Err(format!("recorded.environment is not {ENVIRONMENT:?}"));
    }
    let models = map_of(member(head, "models", "recorded")?, "recorded.models", text)?;
    let Value::Array(listed) = member(whole, "rows", "the document")? else {
        return Err("rows is no list".into());
    };
    if listed.is_empty() {
        return Err("the document holds no row".into());
    }
    let mut rows: Vec<Row> = Vec::new();
    for (at, value) in listed.iter().enumerate() {
        let row = row(value, at)?;
        if rows.iter().any(|earlier| earlier.name == row.name) {
            return Err(format!("the row {} stands twice", row.name));
        }
        if let Some(model) = row.models.iter().find(|model| !models.contains_key(*model)) {
            return Err(format!(
                "{} names the model {model}, which the head lacks",
                row.name
            ));
        }
        rows.push(row);
    }
    Ok(Recorded { models, rows })
}

static RECORDED: LazyLock<Value> =
    LazyLock::new(|| json::parse_unique(DOCUMENT).expect("the recorded document is JSON"));

/// The scratch copy the rows start in: `tree` is its top, `bin` holds the stand-in `rustup`, and
/// `standins` maps each stand-in text of the rows to the one file that holds it.
struct Launch {
    root: Scratch,
    tree: PathBuf,
    bin: PathBuf,
    standins: BTreeMap<String, PathBuf>,
}

fn made(directory: &Path) {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)
        .unwrap_or_else(|error| panic!("{}: {error}", directory.display()));
}

fn write_new(path: &Path, bytes: &[u8]) {
    made(path.parent().expect("each written path has a parent"));
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .and_then(|mut file| file.write_all(bytes))
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

/// `copied` writes each regular file below `from` to the same path below `to`, and panics at an entry
/// that is neither a regular file nor a directory.
fn copied(from: &Path, to: &Path) {
    made(to);
    for entry in fs::read_dir(from).unwrap_or_else(|error| panic!("{}: {error}", from.display())) {
        let entry = entry.expect("the directory lists");
        let kind = entry.file_type().expect("an entry's type reads");
        let (source, target) = (entry.path(), to.join(entry.file_name()));
        if kind.is_dir() {
            copied(&source, &target);
        } else {
            assert!(kind.is_file(), "{} is a regular file", source.display());
            write_new(&target, &fs::read(&source).expect("a file reads"));
        }
    }
}

/// The stand-in `rustup` reports `HOST` for `show`, `{PIN}-{HOST}` for `toolchain list` and the stand-in
/// `cargo` for `which`; the stand-in `cargo` and `rustc` exit 0. The launcher execs the path it prints
/// for its build, `target/tools/<HOST>/debug/kestrike-tools` below the tree, so the link there runs the
/// test executable's binary with the tree as its top. `launch` writes each distinct stand-in text of
/// `rows` once; [`start`] links a row's stand-ins to those files.
fn launch(rows: &[&Row]) -> Launch {
    let root = Scratch::within(scratch_root(), "quint-check-command");
    let (bin, toolchain) = (root.0.join("standin/bin"), root.0.join("standin/toolchain"));
    made(&bin);
    made(&toolchain);
    let rustup = format!(
        "#!/bin/sh\ncase $1 in\n  show) echo 'Default host: {HOST}' ;;\n  toolchain) echo '{PIN}-{HOST}' ;;\n  \
         which) echo {} ;;\n  *) exit 1 ;;\nesac\n",
        shell_word(&toolchain.join("cargo"))
    );
    executable(&bin.join("rustup"), &rustup);
    executable(&toolchain.join("cargo"), "#!/bin/sh\nexit 0\n");
    executable(&toolchain.join("rustc"), "#!/bin/sh\nexit 0\n");
    let tree = root.0.join("tree");
    let launcher = fs::read(top().join("scripts/tool.sh")).expect("the launcher reads");
    write_new(&tree.join("scripts/tool.sh"), &launcher);
    let workflow = format!("env:\n  STABLE: \"{PIN}\"\n");
    write_new(
        &tree.join(".github/workflows/agent-checks.yml"),
        workflow.as_bytes(),
    );
    let built = tree.join("target/tools").join(HOST).join("debug");
    made(&built);
    symlink(
        env!("CARGO_BIN_EXE_kestrike-tools"),
        built.join("kestrike-tools"),
    )
    .expect("the build's path links to the test executable's binary");
    copied(&top().join("quint"), &tree.join("quint"));
    crate::quint_check::pinned(&tree);
    let mut standins = BTreeMap::new();
    for text in rows.iter().flat_map(|row| row.standins.values()) {
        if !standins.contains_key(text) {
            let path = root.0.join(format!("standin/text-{}", standins.len()));
            executable(&path, &head_read(text));
            standins.insert(text.clone(), path);
        }
    }
    Launch {
        root,
        tree,
        bin,
        standins,
    }
}

/// `listing` maps each path below `root` to its length, a directory's with a trailing `/` to 0.
fn listing(root: &Path) -> BTreeMap<String, u64> {
    let mut found = BTreeMap::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory).expect("the tree lists") {
            let path = entry.expect("the tree lists").path();
            let held = fs::symlink_metadata(&path).expect("an entry reads");
            let name = path
                .strip_prefix(root)
                .expect("below the root")
                .display()
                .to_string();
            if held.is_dir() {
                found.insert(format!("{name}/"), 0);
                pending.push(path);
            } else {
                found.insert(name, held.len());
            }
        }
    }
    found
}

/// What one start left: its exit status, both streams and each entry it made under the row's scratch
/// directory, a directory as `None` and a file as its text, each with the marks in place.
struct Started {
    exit: String,
    stdout: String,
    stderr: String,
    written: BTreeMap<String, Option<String>>,
}

fn marked(text: &str, scratch: &str, tree: &str) -> String {
    let text = text.replace(scratch, "{scratch}").replace(tree, "{top}");
    RANDOM
        .replace_all(&text, "kestrike-quint-{random}")
        .into_owned()
}

/// `start` lays out the row's scratch directory as directory `number` of the launch, starts the
/// launcher in the tree with the row's arguments and environment, and reads what the start left.
fn start(launch: &Launch, row: &Row, number: usize) -> Started {
    let scratch = launch.root.0.join(format!("row-{number}"));
    made(&scratch.join("bin"));
    for (path, text) in &row.standins {
        fs::hard_link(&launch.standins[text], scratch.join(path))
            .unwrap_or_else(|error| panic!("{}: {path}: {error}", row.name));
    }
    for (path, text) in &row.entries {
        match text {
            None => made(&scratch.join(path)),
            Some(text) => write_new(&scratch.join(path), text.as_bytes()),
        }
    }
    let place = scratch.to_str().expect("the scratch path is UTF-8");
    let tree = launch.tree.to_str().expect("the tree's path is UTF-8");
    let placed = |text: &str| text.replace("{scratch}", place);
    let mut command = Command::new("/bin/bash");
    command
        .arg(launch.tree.join("scripts/tool.sh"))
        .arg("quint-check")
        .args(row.args.iter().map(|arg| placed(arg)))
        .current_dir(&launch.tree)
        .env_clear()
        .env(
            "PATH",
            format!("{}:{place}/bin:/usr/bin:/bin", launch.bin.display()),
        )
        .env("LC_ALL", LOCALE)
        .env("QUINT_HOME", &launch.tree)
        .envs(
            row.environment
                .iter()
                .map(|(key, value)| (key, placed(value))),
        )
        .stdin(Stdio::null());
    let output = bounded(command, LIMIT);
    let shown = |bytes: &[u8]| marked(&String::from_utf8_lossy(bytes), place, tree);
    let mut written = BTreeMap::new();
    let mut pending = vec![scratch.clone()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory).expect("the scratch directory lists") {
            let path = entry.expect("the scratch directory lists").path();
            let kind = fs::symlink_metadata(&path)
                .expect("an entry reads")
                .file_type();
            let name = path
                .strip_prefix(&scratch)
                .expect("below the scratch directory");
            let name = name.to_str().expect("an entry's name is UTF-8").to_owned();
            if kind.is_dir() {
                pending.push(path);
                let name = format!("{name}/");
                if name != "bin/" && !row.entries.contains_key(&name) {
                    written.insert(marked(&name, place, tree), None);
                }
                continue;
            }
            let text = if kind.is_file() {
                shown(&fs::read(&path).expect("a file reads"))
            } else {
                format!("{kind:?}")
            };
            let given = row
                .standins
                .get(&name)
                .or(row.entries.get(&name).and_then(Option::as_ref));
            if let Some(given) = given {
                let given = match row.standins.contains_key(&name) {
                    true => head_read(given),
                    false => given.clone(),
                };
                assert_eq!(text, given, "{}: the start changed {name}", row.name);
                continue;
            }
            let text = if name.ends_with("results.json") {
                let dated = DATE.replace_all(&text, r#""date": "{date}""#);
                SECONDS
                    .replace_all(&dated, r#""seconds": "{seconds}""#)
                    .into_owned()
            } else {
                text
            };
            written.insert(marked(&name, place, tree), Some(text));
        }
    }
    Started {
        exit: output
            .status
            .code()
            .map_or_else(|| format!("{:?}", output.status), |code| code.to_string()),
        stdout: PASS
            .replace_all(&shown(&output.stdout), "$1 ({seconds}s)")
            .into_owned(),
        stderr: shown(&output.stderr),
        written,
    }
}

/// The tool's line for a row whose traceback ends in an error other than `RuntimeError`.
fn line(name: &str) -> Result<&'static str, String> {
    match name {
        "an-output-directory-that-exists" => Ok("{scratch}/out: File exists (os error 17)"),
        "a-quint-path-that-names-nothing" => {
            Ok("Quint was not found at '{scratch}/absent': No such file or directory (os error 2)")
        }
        other => Err(format!("{other}: no line stands for the row's traceback")),
    }
}

/// `expected` gives the standard output and standard error the tool owes the row: the recorded
/// streams, with each difference of the row's `differs` applied as the module text states it.
fn expected(row: &Row) -> Result<(String, String), String> {
    let differs = |word: &str| row.differs.iter().any(|named| named == word);
    let stdout = if differs("help") {
        let at = row
            .stdout
            .find(TABLE)
            .ok_or_else(|| format!("{}: the recorded help holds no option table", row.name))?;
        format!("{USAGE}\n\n{SENTENCE}\n\n{}", &row.stdout[at..])
    } else {
        row.stdout.clone()
    };
    let stderr = if differs("usage") {
        let (_, words) = row
            .stderr
            .rsplit_once(FAULT)
            .ok_or_else(|| format!("{}: the recorded stream holds no usage fault", row.name))?;
        format!("{USAGE}\nquint-check: error: {words}")
    } else if differs("traceback") {
        let at = row
            .stderr
            .find(TRACEBACK)
            .ok_or_else(|| format!("{}: the recorded stream holds no traceback", row.name))?;
        let last = row
            .stderr
            .trim_end_matches('\n')
            .rsplit('\n')
            .next()
            .unwrap_or_default();
        let words = match last.strip_prefix(RAISED) {
            Some(words) => words,
            None => line(&row.name)?,
        };
        format!("{}quint-check: {words}\n", &row.stderr[..at])
    } else {
        row.stderr.clone()
    };
    Ok((stdout, stderr))
}

/// `differences` names each of the four observations in which `started` differs from the row.
fn differences(row: &Row, started: &Started) -> Vec<String> {
    let name = &row.name;
    let (stdout, stderr) = match expected(row) {
        Ok(streams) => streams,
        Err(refusal) => return vec![refusal],
    };
    let mut found = Vec::new();
    if started.exit != row.exit {
        found.push(format!(
            "{name}: the exit status is {}, recorded {}",
            started.exit, row.exit
        ));
    }
    if started.stdout != stdout {
        found.push(format!(
            "{name}: standard output is {:?}, expected {stdout:?}",
            started.stdout
        ));
    }
    if started.stderr != stderr {
        found.push(format!(
            "{name}: standard error is {:?}, expected {stderr:?}",
            started.stderr
        ));
    }
    for (path, entry) in &row.written {
        let same = match (started.written.get(path), entry) {
            (None, _) => {
                found.push(format!("{name}: the start left no {path}"));
                continue;
            }
            (Some(None), Entry::Directory) => true,
            (Some(Some(text)), Entry::Text(recorded)) => text == recorded,
            (Some(Some(text)), Entry::Digest { sha256, bytes }) => {
                text.len() == *bytes && hexdigest(text.as_bytes()) == *sha256
            }
            (Some(_), _) => false,
        };
        if !same {
            found.push(format!(
                "{name}: {path} is {:?}, recorded {entry:?}",
                started.written[path]
            ));
        }
    }
    for path in started
        .written
        .keys()
        .filter(|path| !row.written.contains_key(*path))
    {
        found.push(format!(
            "{name}: the start made {path}, which the row lacks"
        ));
    }
    found
}

/// The count of rows [`held`] replayed, and the rows it skipped.
#[derive(Debug)]
struct Tally {
    replayed: usize,
    skipped: Vec<String>,
}

/// The rows [`held`] may skip, in the document's order. Each names a model whose blob in the checkout
/// differs from the recorded one.
const SKIPPED: [&str; 9] = [
    "the-session-family-runs-a-case",
    "the-preserve-family-runs-a-case",
    "the-suffix-family-runs-a-case",
    "the-put-family-runs-a-case",
    "the-settle-family-runs-a-case",
    "the-window-family-runs-a-case",
    "the-watermark-family-runs-a-case",
    "the-keyops-family-runs-a-case",
    "the-join-family-runs-a-case",
];

/// `held` replays each row of `rows` whose models hold the blobs `models` records, `blob_of` giving
/// the checkout's blob id for a path. Up to [`WORKERS`] threads replay those rows, each row in a
/// scratch directory of its own, and the differences stand in the rows' order. It returns an error
/// for an empty list, for a list it skips whole, for a skipped row outside [`SKIPPED`], for each
/// difference a row shows, and for a start that changed the tree.
fn held(
    models: &BTreeMap<String, String>,
    rows: &[Row],
    blob_of: &dyn Fn(&str) -> Option<String>,
) -> Result<Tally, String> {
    if rows.is_empty() {
        return Err("the list holds no row".into());
    }
    let (current, skipped): (Vec<&Row>, Vec<&Row>) = rows.iter().partition(|row| {
        row.models
            .iter()
            .all(|model| blob_of(model).as_ref() == models.get(model))
    });
    if current.is_empty() {
        return Err(format!(
            "no row was replayed: each of the {} rows names a model that differs from its recorded blob",
            rows.len()
        ));
    }
    for row in &skipped {
        let name = &row.name;
        if !SKIPPED.contains(&name.as_str()) {
            return Err(format!(
                "{name}: a model differs from its recorded blob, and the replay skips the rows of SKIPPED alone"
            ));
        }
        if let Some(model) = row.models.iter().find(|model| blob_of(model).is_none()) {
            return Err(format!("{name}: the checkout holds no {model}"));
        }
    }
    let skipped: Vec<String> = skipped.into_iter().map(|row| row.name.clone()).collect();
    let launch = launch(&current);
    let before = listing(&launch.tree);
    let next = AtomicUsize::new(0);
    let replay = || {
        let mut found = Vec::new();
        loop {
            let number = next.fetch_add(1, Ordering::Relaxed);
            let Some(row) = current.get(number) else {
                break found;
            };
            found.push((number, differences(row, &start(&launch, row, number))));
        }
    };
    let mut found: Vec<(usize, Vec<String>)> = thread::scope(|scope| {
        let workers: Vec<_> = (0..WORKERS.min(current.len()))
            .map(|_| scope.spawn(replay))
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| worker.join().expect("a worker replays its rows"))
            .collect()
    });
    found.sort();
    let mut found: Vec<String> = found.into_iter().flat_map(|(_, lines)| lines).collect();
    if listing(&launch.tree) != before {
        found.push("a start changed the tree".into());
    }
    if found.is_empty() {
        Ok(Tally {
            replayed: current.len(),
            skipped,
        })
    } else {
        Err(found.join("\n"))
    }
}

/// `blob_of` gives the Git blob id of the checkout's file at `path`, and `None` where no file stands.
fn blob_of(path: &str) -> Option<String> {
    match fs::read(top().join(path)) {
        Ok(bytes) => Some(blob_id::<Sha1>(&bytes)),
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(error) => panic!("{path}: {error}"),
    }
}

fn document() -> Recorded {
    recorded(&RECORDED).expect("the recorded document binds the frozen script")
}

fn named(rows: &[Row], name: &str) -> Row {
    rows.iter()
        .find(|row| row.name == name)
        .unwrap_or_else(|| panic!("the document holds the row {name}"))
        .clone()
}

/// `without` is the document with `key` removed from its first row.
fn without(key: &str) -> Value {
    let Value::Object(mut whole) = RECORDED.clone() else {
        panic!("the document is a map");
    };
    let Some(Value::Array(rows)) = whole.get_mut("rows") else {
        panic!("the document holds rows");
    };
    let Some(Value::Object(first)) = rows.first_mut() else {
        panic!("the first row is a map");
    };
    assert!(first.remove(key).is_some(), "the first row holds {key}");
    Value::Object(whole)
}

#[test]
fn each_row_replays_through_the_launcher() {
    let Recorded { models, rows } = document();
    let tally =
        held(&models, &rows, &blob_of).unwrap_or_else(|differences| panic!("{differences}"));
    for name in &tally.skipped {
        println!("{name}: a model differs from its recorded blob; the row is skipped");
    }
    println!(
        "{} rows replayed, {} skipped",
        tally.replayed,
        tally.skipped.len()
    );
    assert_eq!(tally.replayed + tally.skipped.len(), ROWS);
    assert_eq!(tally.skipped, SKIPPED);
}

#[test]
fn a_skipped_row_outside_the_named_rows_or_with_a_missing_model_is_refused() {
    let Recorded { models, rows } = document();
    let listed = ["no-argument", "the-watchdog-family-runs-a-case"].map(|name| named(&rows, name));
    assert!(listed[0].models.is_empty());
    assert_eq!(listed[1].models, ["quint/watchdog.qnt"]);
    let changed = |path: &str| match path {
        "quint/watchdog.qnt" => Some("0".repeat(40)),
        path => blob_of(path),
    };
    assert_eq!(
        held(&models, &listed, &changed).unwrap_err(),
        "the-watchdog-family-runs-a-case: a model differs from its recorded blob, and the replay \
         skips the rows of SKIPPED alone"
    );
    let listed = ["no-argument", "the-join-family-runs-a-case"].map(|name| named(&rows, name));
    let missing = |path: &str| (path != "quint/joins.qnt").then(|| blob_of(path)).flatten();
    assert_eq!(
        held(&models, &listed, &missing).unwrap_err(),
        "the-join-family-runs-a-case: the checkout holds no quint/joins.qnt"
    );
}

#[test]
fn the_head_binds_the_rows_to_the_frozen_script() {
    let Recorded { models, rows } = document();
    assert_eq!(rows.len(), ROWS);
    for (kind, count) in KINDS {
        assert_eq!(
            rows.iter().filter(|row| row.kind == kind).count(),
            count,
            "{kind}"
        );
    }
    assert!(
        rows.iter()
            .filter(|row| row.kind == "family")
            .all(|row| row.exit == "0")
    );
    assert_eq!(models.len(), 47);
    assert!(!DOCUMENT.contains("/home/") && !DOCUMENT.contains("/data/"));
    if let Some(blob) = blob_of(SCRIPT) {
        assert_eq!(
            blob, BLOB,
            "{SCRIPT} stands at its frozen blob while it stands"
        );
    }
    let other = |held: &str| {
        let altered = DOCUMENT.replacen(held, &"0".repeat(held.len()), 1);
        assert_ne!(altered, DOCUMENT);
        recorded(&json::parse_unique(&altered).expect("the altered document is JSON"))
            .err()
            .expect("the altered head is refused")
    };
    assert_eq!(
        other(COMMIT),
        format!(
            "recorded.commit is {}, and the case holds {COMMIT}",
            "0".repeat(40)
        )
    );
    assert_eq!(
        other(BLOB),
        format!(
            "recorded.blob is {}, and the case holds {BLOB}",
            "0".repeat(40)
        )
    );
}

#[test]
fn a_row_that_lacks_one_of_its_outputs_is_refused() {
    for key in ["exit", "stdout", "stderr", "written"] {
        let refusal = recorded(&without(key)).err().expect("the row is refused");
        assert_eq!(
            refusal,
            format!("the row help-by-its-short-name lacks {key}")
        );
    }
}

#[test]
fn a_list_that_is_empty_or_skipped_whole_is_refused() {
    let Recorded { models, rows } = document();
    let Value::Object(mut whole) = RECORDED.clone() else {
        panic!("the document is a map");
    };
    whole.insert("rows", Value::Array(Vec::new()));
    let refusal = recorded(&Value::Object(whole))
        .err()
        .expect("the document is refused");
    assert_eq!(refusal, "the document holds no row");
    assert_eq!(
        held(&models, &[], &blob_of).unwrap_err(),
        "the list holds no row"
    );
    let families: Vec<Row> = rows
        .into_iter()
        .filter(|row| row.kind == "family")
        .collect();
    assert_eq!(
        held(&models, &families, &|_| None).unwrap_err(),
        "no row was replayed: each of the 45 rows names a model that differs from its recorded blob"
    );
}

#[test]
fn an_altered_expectation_fails_the_replay() {
    let Recorded { models, rows } = document();
    let mut exit = named(&rows, "no-argument");
    exit.exit = "0".into();
    let mut stdout = named(&rows, "the-workers-option");
    stdout.stdout = stdout.stdout.replace("All 1 expected", "All 2 expected");
    let mut written = named(&rows, "a-case-that-ends-incomplete");
    let Some(Entry::Text(results)) = written.written.get_mut("out/results.json") else {
        panic!("the row records the text of results.json");
    };
    *results = results.replace("\"complete\": false", "\"complete\": true");
    let mut length = named(&rows, "the-watchdog-family-runs-a-case");
    let mut digest = length.clone();
    let copy = "out/watchdog-typecheck/watchdog.qnt";
    let Some(Entry::Digest { bytes, .. }) = length.written.get_mut(copy) else {
        panic!("the row records its model's copy by digest and length");
    };
    *bytes += 1;
    let Some(Entry::Digest { sha256, .. }) = digest.written.get_mut(copy) else {
        panic!("the row records its model's copy by digest and length");
    };
    *sha256 = "0".repeat(sha256.len());
    let altered = [exit, stdout, written, length, digest];
    let unaltered = altered.each_ref().map(|row| named(&rows, &row.name));
    held(&models, &unaltered, &blob_of).expect("the unaltered rows replay");
    let found = held(&models, &altered, &blob_of).unwrap_err();
    let lines: Vec<&str> = found.lines().collect();
    assert_eq!(lines.len(), 5, "{found}");
    assert_eq!(lines[0], "no-argument: the exit status is 2, recorded 0");
    assert!(
        lines[1].starts_with("the-workers-option: standard output is "),
        "{found}"
    );
    assert!(
        lines[2].starts_with("a-case-that-ends-incomplete: out/results.json is "),
        "{found}"
    );
    for line in &lines[3..] {
        assert!(
            line.starts_with(&format!("the-watchdog-family-runs-a-case: {copy} is ")),
            "{found}"
        );
    }
}
