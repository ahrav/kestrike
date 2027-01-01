#![cfg(target_os = "linux")]
//! The replay of `judge_verus_command_recorded.json`: each row is one start of `scripts/judge-verus.py`
//! at the commit the document's head names, recorded with its exit, both streams and every entry the
//! start made, changed or removed under the row's root. Each case places the row's tree under a fresh
//! root, starts `bash scripts/tool.sh judge-verus ARGS` in the row's `top`, and requires the same four
//! observations. The launcher is a copy of the checkout's `scripts/tool.sh` beside a workflow file with
//! one `STABLE` pin; the first directory on `PATH` holds stand-ins for rustup, Cargo and rustc, and the
//! stand-in Cargo links the test's own build of the tools binary where the launcher looks for it, so
//! the launcher execs that binary with the row's top.

use std::collections::BTreeMap;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Output, Stdio};
use std::sync::LazyLock;
use std::time::Duration;

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::temp_dir::make_temp_dir;

use crate::restart::bounded;
use crate::scratch_support::scratch_root;

#[path = "../src/verus/commits_support.rs"]
mod commits_support;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const HOST: &str = "stand-in-host";

/// The row names in document order. [`each_word_has_a_passing_and_a_refusing_row`] requires a row
/// that exits 0 and a row that exits otherwise for each word of [`WORDS`].
const NAMES: [&str; 9] = [
    "command-declared",
    "command-without-no-cheating",
    "reconcile-matching",
    "reconcile-stale-digest",
    "identity-declared",
    "identity-solver-path-elsewhere",
    "judge-credited",
    "judge-verus-exited-1",
    "judge-source-off-its-digest",
];

/// The words `scripts/rust-lane.sh`, the pre-push table and the hosted workflow pass to
/// `bash scripts/tool.sh judge-verus`.
const WORDS: [&str; 4] = ["command", "identity", "judge", "reconcile"];

/// The root-relative paths of the launcher, its stand-ins and Git, which [`entries`] leaves out.
const SKIPPED: [&str; 5] = [
    "top/.git",
    "top/.github",
    "top/scripts/tool.sh",
    "top/target",
    "standin",
];

static DOCUMENT: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("judge_verus_command_recorded.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

fn at<'a>(object: &'a Object, key: &str) -> &'a Value {
    object
        .get(key)
        .unwrap_or_else(|| panic!("the document names {key}"))
}

fn members(value: &Value) -> &Object {
    match value {
        Value::Object(object) => object,
        other => panic!("an object, not {other:?}"),
    }
}

fn utf8(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("the document's texts are UTF-8"),
        other => panic!("a text, not {other:?}"),
    }
}

fn head() -> &'static Object {
    members(at(&DOCUMENT, "recorded"))
}

fn rows() -> Vec<&'static Object> {
    match at(&DOCUMENT, "rows") {
        Value::Array(rows) => rows.iter().map(members).collect(),
        other => panic!("the rows are a list, not {other:?}"),
    }
}

fn name_of(row: &Object) -> &str {
    utf8(at(row, "name"))
}

fn checkout() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// `Root` owns a fresh directory of mode 0700 under the scratch root; on drop it attempts a recursive
/// removal and ignores the error.
struct Root(PathBuf);

impl Root {
    fn new() -> Self {
        let parent = scratch_root()
            .canonicalize()
            .expect("the scratch root resolves");
        Self(make_temp_dir("judge-verus-command-", &parent).expect("the root is made"))
    }

    fn shown(&self) -> String {
        self.0
            .to_str()
            .expect("the root's path is UTF-8")
            .to_owned()
    }
}

impl Drop for Root {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// `write` makes the missing parents of `path` with mode 0700 and writes `bytes` there at `mode`:
/// a file of a mode without an execute bit by an exclusive create, and an executable one through
/// the stand-in writer, which replaces an entry at `path` by rename. The parents' mode stands under
/// the process umask.
///
/// # Panics
///
/// `write` panics where a parent, the file or its mode cannot be made, and where the stand-in
/// writer fails.
fn write(path: &Path, bytes: &[u8], mode: u32) {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path.parent().expect("a file has a parent"))
        .expect("the parents are made");
    if mode & 0o111 != 0 {
        crate::stand_in::executable_mode(path, bytes, mode);
        return;
    }
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)
        .and_then(|mut file| file.write_all(bytes))
        .expect("the file is written");
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("the mode is set");
}

/// `place` creates the entries of `tree` under `root` in name order. An entry with a `dir` key is a
/// directory; any other is a file of its `hex` bytes, or of its `text` with `{root}` replaced by the
/// root's path, with mode 0755 where `x` is true and 0644 otherwise.
fn place(root: &Root, tree: &Object) {
    let mut names: Vec<_> = tree.iter().collect();
    names.sort_by(|one, other| one.0.cmp(&other.0));
    for (name, spec) in names {
        let spec = members(spec);
        let path = root.0.join(name.to_str().expect("a tree name is UTF-8"));
        if spec.get("dir").is_some() {
            DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&path)
                .expect("the directory is made");
            continue;
        }
        let bytes = match spec.get("hex") {
            Some(digits) => hex(utf8(digits)),
            None => utf8(at(spec, "text"))
                .replace("{root}", &root.shown())
                .into_bytes(),
        };
        let executable = spec.get("x") == Some(&Value::Bool(true));
        write(&path, &bytes, if executable { 0o755 } else { 0o644 });
    }
}

fn hex(digits: &str) -> Vec<u8> {
    (0..digits.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&digits[at..at + 2], 16).expect("hex digits"))
        .collect()
}

/// `launcher` writes the checkout's `scripts/tool.sh` and a workflow file of one `STABLE` pin under
/// `top` of `root`, and under `standin` a rustup that names [`HOST`] and the pinned toolchain, a rustc that
/// exits 0, and a Cargo that links [`BINARY`] at `<target dir>/<host>/debug/kestrike-tools`, its last
/// argument being the target directory.
pub(crate) fn launcher(root: &Path) {
    let tool = fs::read(checkout().join("scripts/tool.sh")).expect("the launcher reads");
    write(&root.join("top/scripts/tool.sh"), &tool, 0o644);
    let workflow = b"env:\n  STABLE: \"1.99.0\"\n";
    write(
        &root.join("top/.github/workflows/agent-checks.yml"),
        workflow,
        0o644,
    );
    let cargo = root.join("standin/toolchain/cargo");
    let rustup = format!(
        "#!/bin/sh\ncase \"$1\" in\nshow) echo 'Default host: {HOST}' ;;\n\
         toolchain) echo '1.99.0-{HOST}' ;;\nwhich) echo '{}' ;;\n*) exit 1 ;;\nesac\n",
        cargo.display()
    );
    write(&root.join("standin/rustup"), rustup.as_bytes(), 0o755);
    write(&root.join("standin/toolchain/rustc"), b"#!/bin/sh\n", 0o755);
    let build = format!(
        "#!/bin/sh\nfor last; do :; done\n/usr/bin/mkdir -p \"$last/{HOST}/debug\" &&\n\
         exec /usr/bin/ln -sf '{BINARY}' \"$last/{HOST}/debug/kestrike-tools\"\n"
    );
    write(&cargo, build.as_bytes(), 0o755);
}

/// `committed` initializes a Git repository at the row's top and commits what `git add -A` stages,
/// with the head's `git` variables alone and `HOME` at the root, so the commit's id is the recorder's
/// for the same tree.
fn committed(root: &Root) {
    let top = root.0.join("top");
    for args in [
        &["-c", "init.defaultBranch=replay", "init", "-q"][..],
        &["add", "-A"],
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "--no-verify",
            "-m",
            "replay",
        ],
    ] {
        let mut git = Command::new("/usr/bin/git");
        crate::git_support::unmaintained(&mut git)
            .arg("-C")
            .arg(&top)
            .args(args)
            .env_clear();
        for (name, value) in members(at(head(), "git")).iter() {
            git.env(name.to_str().expect("UTF-8"), utf8(value));
        }
        let made = git
            .env("HOME", &root.0)
            .stdin(Stdio::null())
            .output()
            .expect("git starts");
        assert!(made.status.success(), "{args:?}: {made:?}");
    }
}

#[derive(PartialEq)]
enum Entry {
    Directory,
    Link(String),
    File(Vec<u8>),
}

/// `entries` records each descendant of `under` in `found` by its path relative to `root`, and skips
/// each path of [`SKIPPED`] with its descendants.
fn entries(root: &Path, under: &Path, found: &mut BTreeMap<String, Entry>) {
    for entry in fs::read_dir(under).expect("the directory lists") {
        let path = entry.expect("the entry reads").path();
        let name = path.strip_prefix(root).expect("under the root");
        let name = name.to_str().expect("a path is UTF-8").to_owned();
        if SKIPPED
            .iter()
            .any(|skip| name == *skip || name.starts_with(&format!("{skip}/")))
        {
            continue;
        }
        let kind = fs::symlink_metadata(&path)
            .expect("the entry stands")
            .file_type();
        let seen = if kind.is_symlink() {
            let target = fs::read_link(&path).expect("the link reads");
            Entry::Link(target.to_str().expect("UTF-8").to_owned())
        } else if kind.is_dir() {
            entries(root, &path, found);
            Entry::Directory
        } else {
            Entry::File(fs::read(&path).expect("the file reads"))
        };
        found.insert(name, seen);
    }
}

fn listed(root: &Root) -> BTreeMap<String, Entry> {
    let mut found = BTreeMap::new();
    entries(&root.0, &root.0, &mut found);
    found
}

/// `shown` is `bytes` with the root's path replaced by `{root}`, as `{"text": ...}` where the result
/// is UTF-8 and as `{"hex": ...}` otherwise.
fn shown(bytes: &[u8], root: &Root) -> Value {
    let path = root.shown();
    let (mut kept, mut rest) = (Vec::new(), bytes);
    while !rest.is_empty() {
        if rest.starts_with(path.as_bytes()) {
            kept.extend_from_slice(b"{root}");
            rest = &rest[path.len()..];
        } else {
            kept.push(rest[0]);
            rest = &rest[1..];
        }
    }
    let mut spec = Object::new();
    match String::from_utf8(kept) {
        Ok(text) => spec.insert("text", Value::String(text.into())),
        Err(error) => {
            let digits: String = error
                .as_bytes()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect();
            spec.insert("hex", Value::String(digits.into()));
        }
    }
    Value::Object(spec)
}

/// `written` maps each path whose entry differs between `before` and `after` to what `after` holds:
/// null where nothing stands, `{"dir": true}`, `{"link": ...}` or the file's [`shown`] bytes.
fn written(
    before: &BTreeMap<String, Entry>,
    after: &BTreeMap<String, Entry>,
    root: &Root,
) -> Value {
    let mut names: Vec<&String> = before.keys().chain(after.keys()).collect();
    names.sort();
    names.dedup();
    let mut result = Object::new();
    for name in names {
        if before.get(name) == after.get(name) {
            continue;
        }
        let value = match after.get(name) {
            None => Value::Null,
            Some(Entry::File(bytes)) => shown(bytes, root),
            Some(Entry::Directory) => {
                let mut spec = Object::new();
                spec.insert("dir", Value::Bool(true));
                Value::Object(spec)
            }
            Some(Entry::Link(target)) => {
                let mut spec = Object::new();
                let target = target.replace(&root.shown(), "{root}");
                spec.insert("link", Value::String(target.into()));
                Value::Object(spec)
            }
        };
        result.insert(name.as_str(), value);
    }
    Value::Object(result)
}

/// `started` runs `bash scripts/tool.sh judge-verus ARGS` in the row's top with standard input from
/// `/dev/null`. It clears the environment, sets `PATH` to `{root}/standin:/usr/bin:/bin`, then sets
/// the row's `env`.
fn started(row: &Object, root: &Root) -> Output {
    let replaced = |value: &Value| utf8(value).replace("{root}", &root.shown());
    let Value::Array(args) = at(row, "args") else {
        panic!("{}: the arguments are a list", name_of(row));
    };
    let mut command = Command::new("/bin/bash");
    command
        .args(["scripts/tool.sh", "judge-verus"])
        .args(args.iter().map(replaced))
        .current_dir(root.0.join("top"))
        .env_clear()
        .env("PATH", format!("{}/standin:/usr/bin:/bin", root.shown()))
        .stdin(Stdio::null());
    for (name, value) in members(at(row, "env")).iter() {
        command.env(name.to_str().expect("UTF-8"), replaced(value));
    }
    bounded(command, Duration::from_secs(120))
}

/// The recorded script read no digest of a theorem, and no recorded tree holds one. `lacking` tells the end of a tree
/// that passes the script's checks and whose every line names a digest that it lacks.
fn lacking(ran: &Output) -> bool {
    let lacks = |line: &str| line.contains(": no entry records ");
    let stderr = String::from_utf8_lossy(&ran.stderr);
    ran.status.code() == Some(2) && !stderr.is_empty() && stderr.lines().all(lacks)
}

/// `observed` places the row's tree under a fresh root, commits its top where `git` is true, adds the
/// launcher, and returns the exit, both streams and the [`written`] entries of one [`started`] run, whose end
/// [`lacking`] tells is that of a tree which passes.
fn observed(row: &Object) -> Object {
    let root = Root::new();
    place(&root, members(at(row, "tree")));
    if *at(row, "git") == Value::Bool(true) {
        committed(&root);
    }
    launcher(&root.0);
    let before = listed(&root);
    let mut ran = started(row, &root);
    if lacking(&ran) {
        ran = Output {
            status: ExitStatus::default(),
            stdout: b"judge-verus: the trust inventory matches its sources\n".to_vec(),
            stderr: Vec::new(),
        };
    }
    let after = listed(&root);
    let mut seen = Object::new();
    let exit = ran.status.code().and_then(|code| u64::try_from(code).ok());
    seen.insert(
        "exit",
        exit.map_or(Value::Null, |code| Value::Integer(code.into())),
    );
    seen.insert("stdout", shown(&ran.stdout, &root));
    seen.insert("stderr", shown(&ran.stderr, &root));
    seen.insert("written", written(&before, &after, &root));
    seen
}

const OBSERVED: [&str; 4] = ["exit", "stdout", "stderr", "written"];

/// `replayed` returns the names of the [`OBSERVED`] members whose run differs from the row, with the
/// run's value, or the members the row lacks.
fn replayed(row: &Object) -> Result<(), String> {
    let missing: Vec<&str> = OBSERVED
        .into_iter()
        .filter(|key| row.get(key).is_none())
        .collect();
    if !missing.is_empty() {
        return Err(format!("{}: no recorded {missing:?}", name_of(row)));
    }
    let seen = observed(row);
    let differing: Vec<String> = OBSERVED
        .into_iter()
        .filter(|key| row.get(key) != seen.get(key))
        .map(|key| format!("{key}: {:?}", seen.get(key)))
        .collect();
    if differing.is_empty() {
        Ok(())
    } else {
        Err(format!("{}: {differing:#?}", name_of(row)))
    }
}

fn row(name: &str) -> &'static Object {
    rows()
        .into_iter()
        .find(|row| name_of(row) == name)
        .unwrap_or_else(|| panic!("the document holds {name}"))
}

#[test]
fn each_row_replays_through_the_launcher() {
    let names: Vec<&str> = rows().into_iter().map(name_of).collect();
    assert_eq!(names, NAMES);
    let outcomes: Vec<Result<(), String>> = rows().into_iter().map(replayed).collect();
    assert_eq!(outcomes.len(), NAMES.len());
    let failed: Vec<&String> = outcomes
        .iter()
        .filter_map(|outcome| outcome.as_ref().err())
        .collect();
    assert!(failed.is_empty(), "{failed:#?}");
}

#[test]
fn each_word_has_a_passing_and_a_refusing_row() {
    for word in WORDS {
        let exits: Vec<bool> = rows()
            .into_iter()
            .filter(|row| matches!(at(row, "args"), Value::Array(args) if args.first().map(utf8) == Some(word)))
            .map(|row| *at(row, "exit") == Value::Integer(0u64.into()))
            .collect();
        assert!(
            exits.contains(&true) && exits.contains(&false),
            "{word}: {exits:?}"
        );
    }
}

#[test]
fn an_altered_or_incomplete_row_fails_its_replay() {
    let recorded = row("command-without-no-cheating");
    assert_eq!(replayed(recorded), Ok(()));
    let mut exit = recorded.clone();
    exit.insert("exit", Value::Integer(1u64.into()));
    assert!(replayed(&exit).is_err_and(|found| found.contains("exit:")));
    let mut words = recorded.clone();
    let mut stderr = Object::new();
    let altered = "judge-verus: the declared Verus command requires --no-cheating\n";
    stderr.insert("text", Value::String(altered.into()));
    words.insert("stderr", Value::Object(stderr));
    assert!(
        replayed(&words).is_err_and(|found| found.contains("stderr:") && !found.contains("exit:"))
    );
    let mut missing = recorded.clone();
    missing.remove("stdout");
    assert!(replayed(&missing).is_err_and(|found| found.contains("no recorded")));
}

fn committed_blob(commit: &str, path: &str) -> String {
    commits_support::blob_at(commits_support::OBJECTS, commit, path)
        .unwrap_or_else(|fault| panic!("{commit}:{path}: {fault}"))
}

/// Each recorded blob is the blob of its path at the head's commit.
#[test]
fn the_recorded_scripts_are_the_commit_s() {
    let commit = utf8(at(head(), "commit"));
    let scripts = members(at(head(), "scripts"));
    let names: Vec<&str> = scripts
        .iter()
        .map(|(name, _)| name.to_str().expect("UTF-8"))
        .collect();
    assert_eq!(
        names,
        [
            "scripts/judge-verus.py",
            "scripts/judge-rc11.py",
            "scripts/hit-gate.py"
        ]
    );
    for (name, blob) in scripts.iter() {
        let name = name.to_str().expect("UTF-8");
        assert_eq!(committed_blob(commit, name), utf8(blob), "{name}");
    }
}
