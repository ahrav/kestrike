//! Each row of `contract_freeze_rows.json` holds a tree, a command line of the validator, a locale
//! and the two streams and the exit status the validator's tool owes. A row whose `source` is
//! `script` holds what `chaos/tools/validate_contract.py` gave at the commit the file names, under
//! Python 3.9.25, started as `python3 -I -B` in the row's directory. A row whose `source` is
//! `amendment` names a judge tool in its ledger. The row stores the script's result under
//! `script`. Its `stdout`, `stderr` and `exit` hold the expected result when the validator
//! interprets the judge tool's name as the files of the judges' library.
//!
//! [`built`] creates the entries of a row's `tree` in their order. It creates an entry marked
//! `tool` for the tool's run alone. The entry `library` copies the files of
//! `judges::files("chaos_judges")` from the checkout to their paths below the tree. Names,
//! arguments and outputs are the hexadecimal digits of their bytes.
//!
//! A row without `stack` runs through the built tool. A row with `stack` runs
//! `chaos_contract::entry::run` on a thread whose stack holds that many bytes, in a second start
//! of this test executable whose working directory is the row's.

use std::ffi::OsString;
use std::fs;
use std::io::Read as _;
use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::chaos_contract::entry::run;
use kestrike_tools::environ::Environ;
use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::judges;
use kestrike_tools::tools::chaos_validate_contract::NAME;

use crate::paths::tests::{Scratch, private_dir};
use crate::restart::{Start, started_again};
use crate::scratch_support::scratch_root;

#[path = "contract_freeze_inputs.rs"]
mod inputs;

use super::contract_host::installed;
use super::roots::CAPTURED;
use super::support::{COMMIT, PYTHON, created, regular, top};

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const RECORDED: &str = include_str!("contract_freeze_rows.json");
const LEDGER: &str = include_str!("../chaos_contract_streams/ledger.json");
const PROJECT: &str = include_str!("../chaos_contract_streams/project.yaml");

/// The variable that names the token's directory to the process that runs one row on a thread.
const ROLE: &str = "KESTRIKE_CHAOS_RECORDED_FREEZE_STACK";

/// The case a second start of this test executable runs for one row with a `stack`.
const CASE: &str = "chaos_recorded::contract_freeze::the_library_gives_each_link_row_on_a_thread_of_the_row_s_stack";

/// The replay treats a process still running after 120 seconds as hung.
const LIMIT: Duration = Duration::from_secs(120);

/// The environment of each `git` command that makes a row's directory a repository. With the same
/// files it gives the commit the same id on every host.
const GIT: [(&str, &str); 10] = [
    ("PATH", "/usr/bin:/bin"),
    ("GIT_CONFIG_NOSYSTEM", "1"),
    ("GIT_ATTR_NOSYSTEM", "1"),
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_AUTHOR_NAME", "replay"),
    ("GIT_AUTHOR_EMAIL", "replay@example.invalid"),
    ("GIT_COMMITTER_NAME", "replay"),
    ("GIT_COMMITTER_EMAIL", "replay@example.invalid"),
    ("GIT_AUTHOR_DATE", "2026-11-20T00:00:00Z"),
    ("GIT_COMMITTER_DATE", "2026-11-20T00:00:00Z"),
];

fn member<'a>(row: &'a Object, name: &str) -> &'a Value {
    row.get(name)
        .unwrap_or_else(|| panic!("a row holds {name}"))
}

fn text(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("a recorded text is UTF-8"),
        other => panic!("{other:?} is no text"),
    }
}

fn count(value: &Value) -> usize {
    match value {
        Value::Integer(count) => count.to_string().parse().expect("a count"),
        other => panic!("{other:?} is no count"),
    }
}

fn list(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("{other:?} is no list"),
    }
}

fn unhex(digits: &str) -> Vec<u8> {
    assert!(digits.len().is_multiple_of(2), "{digits}: whole bytes");
    (0..digits.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&digits[at..at + 2], 16).expect("two hexadecimal digits"))
        .collect()
}

fn name(value: &Value) -> OsString {
    OsString::from_vec(unhex(text(value)))
}

/// The scratch directory of one row, or of one case that builds a tree by hand. The checked
/// helper makes it and gives its path up, so the drop is its one removal.
struct Tree(PathBuf);

impl Tree {
    /// `made` takes the path of a directory the checked helper makes under the scratch root.
    fn made(label: &str) -> Self {
        Self(Scratch::within(scratch_root(), label).released())
    }

    fn path(&self) -> &Path {
        &self.0
    }

    /// `cwd` returns the row's working directory. The name holds ordinary components alone, is
    /// empty or is `.`, the tree's root, so a row names no directory outside the tree. `cwd`
    /// reads the own status of the tree's root and then of each directory the name's components
    /// reach from it, with no link followed. It panics on any other name, at the root or a
    /// component that is a symbolic link, and at one whose status does not read or that is no
    /// directory: a failed read refuses the row and is not taken for the absence of a link. It
    /// judges the recorded name as the tree stands at the call and confines no child behind it.
    fn cwd(&self, row: &Object) -> PathBuf {
        let below = name(member(row, "cwd"));
        let plain = Path::new(&below)
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)));
        assert!(
            plain || below == ".",
            "{below:?} is no name of ordinary components alone, by which a working directory is \
             named below the tree"
        );
        let stands = |at: &Path| {
            let status = fs::symlink_metadata(at);
            let linked = status.as_ref().is_ok_and(fs::Metadata::is_symlink);
            assert!(!linked, "{below:?} passes through a link below the tree");
            let stands = status.is_ok_and(|status| status.is_dir());
            assert!(stands, "{below:?} is no directory that stands in the tree");
        };
        let mut at = self.path().to_path_buf();
        stands(&at);
        for part in Path::new(&below).components().filter(|_| plain) {
            at.push(part);
            stands(&at);
        }
        at
    }
    /// `unlinked` panics where a component of `below` above its last is a symbolic link as the
    /// tree stands at the call, and under `whole` where its last component is one. A component
    /// that is absent is no link: the paths it reads are yet to be made. A status that fails to
    /// read for any other reason refuses the entry, and is not taken for the absence of a link.
    fn unlinked(&self, below: &Path, whole: bool) {
        let mut at = self.path().to_path_buf();
        let mut parts = below.components().peekable();
        while let Some(part) = parts.next() {
            at.push(part);
            if parts.peek().is_none() && !whole {
                break;
            }
            let linked = match fs::symlink_metadata(&at) {
                Ok(status) => status.is_symlink(),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
                Err(error) => panic!("{below:?}: a status below the tree does not read: {error}"),
            };
            assert!(!linked, "{below:?} passes through a link below the tree");
        }
    }

    /// `at` gives the path of the entry `key` names. The name holds ordinary components alone,
    /// or is `.`. `at` panics if it finds a symbolic link before the final component.
    fn at(&self, entry: &Object, key: &str) -> PathBuf {
        let below = name(member(entry, key));
        let plain = Path::new(&below)
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)));
        assert!(
            plain || below == ".",
            "{below:?} names an entry below the tree"
        );
        self.unlinked(Path::new(&below), false);
        self.path().join(below)
    }

    /// `folder` uses [`Tree::at`] for a write directory and also panics if it finds a
    /// symbolic link at the final component.
    fn folder(&self, entry: &Object, key: &str) -> PathBuf {
        let path = self.at(entry, key);
        self.unlinked(Path::new(&name(member(entry, key))), true);
        path
    }

    fn git(&self, folder: &Path, words: &[&str]) -> String {
        let output = crate::git_support::unmaintained(&mut Command::new(
            crate::git_support::git_under(&GIT),
        ))
        .args(words)
        .current_dir(folder)
        .env_clear()
        .envs(GIT)
        .stdin(Stdio::null())
        .output()
        .expect("git starts");
        assert!(output.status.success(), "git {words:?}: {output:?}");
        String::from_utf8(output.stdout).expect("git prints UTF-8")
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let removed = fs::remove_dir_all(self.path());
        if !std::thread::panicking() {
            removed.expect("the scratch directory is removed");
        }
    }
}

fn replaced(fixture: &str, pairs: &Value) -> String {
    let mut data = fixture.to_owned();
    for pair in list(pairs) {
        let [old, new] = list(pair) else {
            panic!("{pair:?} is no pair of texts");
        };
        assert!(data.contains(text(old)), "the fixture holds {old:?}");
        data = data.replace(text(old), text(new));
    }
    data
}

/// `library` copies each file of the judges' library from the checkout to its path below the
/// directory the entry's `library` names, with the directories above it. It panics where a copy's
/// path holds a symbolic link or an entry stands at the copy's name.
fn library(scratch: &Tree, entry: &Object) {
    let folder = scratch.folder(entry, "library");
    let under = name(member(entry, "library"));
    let files = judges::files("chaos_judges").expect("the build lists the judges' library");
    for file in files {
        let below = judges::below_top(file);
        let to = folder.join(&below);
        scratch.unlinked(&Path::new(&under).join(&below), true);
        fs::create_dir_all(to.parent().expect("a library file stands in a directory"))
            .expect("the directories above a library file are made");
        let data = fs::read(top().join(&below)).expect("a library file reads");
        let mut copy = fs::File::create_new(&to).expect("a new library file");
        std::io::Write::write_all(&mut copy, &data).expect("a library file is copied");
    }
}

/// `built` makes the row's tree in a new scratch directory and gives it with the id of the commit
/// its `git` entry made.
fn built(row: &Object) -> (Tree, Option<String>) {
    let scratch = Tree::made("chaos-contract-freeze");
    let mut commit = None;
    for entry in list(member(row, "tree")) {
        let Value::Object(entry) = entry else {
            panic!("{entry:?} is no entry of a tree");
        };
        if entry.get("dir").is_some() {
            fs::create_dir_all(scratch.folder(entry, "dir")).expect("a directory is made");
        } else if entry.get("file").is_some() {
            let data = if let Some(pairs) = entry.get("ledger") {
                replaced(LEDGER, pairs).into_bytes()
            } else if let Some(pairs) = entry.get("project") {
                replaced(PROJECT, pairs).into_bytes()
            } else {
                unhex(text(member(entry, "hex")))
            };
            let mut file = fs::File::create_new(scratch.at(entry, "file")).expect("a new file");
            std::io::Write::write_all(&mut file, &data).expect("a file is written");
        } else if entry.get("link").is_some() {
            symlink(name(member(entry, "to")), scratch.at(entry, "link")).expect("a link");
        } else if entry.get("chain").is_some() {
            let links = count(member(entry, "count"));
            for at in 0..links {
                let target = match at + 1 {
                    next if next < links => OsString::from(format!("l{next}")),
                    _ => name(member(entry, "end")),
                };
                let link = scratch.folder(entry, "chain").join(format!("l{at}"));
                symlink(target, link).expect("a link of the chain");
            }
        } else if entry.get("git").is_some() {
            let folder = scratch.folder(entry, "git");
            scratch.git(
                &folder,
                &[
                    "init",
                    "-q",
                    "-b",
                    "main",
                    "--object-format=sha1",
                    "--template=",
                ],
            );
            scratch.git(&folder, &["add", "-A"]);
            scratch.git(&folder, &["commit", "-q", "-m", "freeze"]);
            commit = Some(
                scratch
                    .git(&folder, &["rev-parse", "HEAD"])
                    .trim()
                    .to_owned(),
            );
        } else if entry.get("library").is_some() {
            library(&scratch, entry);
        } else if entry.get("move").is_some() {
            fs::rename(scratch.at(entry, "move"), scratch.at(entry, "to")).expect("a move");
        } else {
            panic!("an entry of no kind: {entry:?}");
        }
    }
    (scratch, commit)
}

fn words(row: &Object, commit: Option<&str>) -> Vec<OsString> {
    let filled = |word: &Value| {
        let bytes = unhex(text(word));
        match commit {
            Some(commit) if bytes == b"<commit>" => OsString::from(commit),
            _ => OsString::from_vec(bytes),
        }
    };
    list(member(row, "args")).iter().map(filled).collect()
}

/// `finished` polls `child` for its exit and gives its exit status, or `None` for a child a
/// signal ended. It kills and reaps a child still running after [`LIMIT`], then panics.
fn finished(mut child: Child, label: &str) -> (Vec<u8>, Vec<u8>, Option<i32>) {
    let begun = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if begun.elapsed() < LIMIT => std::thread::sleep(Duration::from_millis(5)),
            other => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("{label}: the process has not ended within {LIMIT:?}: {other:?}");
            }
        }
    };
    let mut out = Vec::new();
    let mut err = Vec::new();
    if let Some(mut pipe) = child.stdout.take() {
        pipe.read_to_end(&mut out).expect("standard output is read");
    }
    if let Some(mut pipe) = child.stderr.take() {
        pipe.read_to_end(&mut err).expect("standard error is read");
    }
    (out, err, status.code())
}

/// What one run gave: standard output, standard error and the exit status.
type Gave = (Vec<u8>, Vec<u8>, Option<i32>);

/// The replay calls an `Arm` with a row, the row's scratch directory and its commit.
type Arm = fn(&Object, &Tree, Option<&str>) -> Gave;

/// `tool` starts the built validator in the row's directory under the row's locale, with a pipe
/// for each output stream. Each stream must fit in its pipe because `finished` waits for the
/// child to exit before reading either stream.
fn tool(row: &Object, scratch: &Tree, commit: Option<&str>) -> Gave {
    let mut command = Command::new(BINARY);
    command
        .arg(scratch.path())
        .arg(NAME)
        .args(words(row, commit))
        .current_dir(scratch.cwd(row))
        .env_clear()
        .env("LC_ALL", text(member(row, "locale")))
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for variable in ["LOCPATH", "GCONV_PATH"] {
        if let Some(value) = std::env::var_os(variable) {
            command.env(variable, value);
        }
    }
    let child = command.spawn().expect("the tool starts");
    finished(child, text(member(row, "id")))
}

/// `differences` names each stream and the exit of `gave` that differ from what `row` holds.
fn differences(row: &Object, gave: &Gave) -> Vec<String> {
    let (out, err, code) = gave;
    let mut differences = Vec::new();
    for (stream, written) in [("stdout", out), ("stderr", err)] {
        let owed = unhex(text(member(row, stream)));
        if owed != *written {
            differences.push(format!(
                "{stream}: owed {:?}, gave {:?}",
                owed.escape_ascii().to_string(),
                written.escape_ascii().to_string()
            ));
        }
    }
    let owed = u8::try_from(count(member(row, "exit"))).expect("a row's exit is an exit status");
    if Some(i32::from(owed)) != *code {
        differences.push(format!("the exit: {code:?}"));
    }
    differences
}

/// `recorded` reads the rows of the file, each id named once, and panics unless the file names
/// [`COMMIT`] and [`PYTHON`].
fn recorded() -> Vec<Object> {
    let recorded = match json::parse_unique(RECORDED) {
        Ok(Value::Object(recorded)) => recorded,
        other => panic!("the recorded file is no object with each member named once: {other:?}"),
    };
    assert_eq!(text(member(&recorded, "commit")), COMMIT);
    assert_eq!(text(member(&recorded, "python")), PYTHON);
    let mut ids = std::collections::HashSet::new();
    let mut rows = Vec::new();
    for row in list(member(&recorded, "rows")) {
        let Value::Object(row) = row else {
            panic!("{row:?} is no row");
        };
        let id = text(member(row, "id"));
        assert!(ids.insert(id), "the id {id} names two rows");
        let source = text(member(row, "source"));
        assert!(
            matches!(source, "script" | "amendment"),
            "{id}: {source} is no source"
        );
        assert_eq!(source == "amendment", row.get("script").is_some(), "{id}");
        rows.push(row.clone());
    }
    rows
}

fn terminated(words: &[OsString]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for word in words {
        bytes.extend_from_slice(word.as_bytes());
        bytes.push(0);
    }
    bytes
}

/// `threaded` starts this test executable again on [`CASE`] in the row's directory. The started
/// process reads the arguments and the stack's size from the token's directory and writes both
/// streams and the exit status there. A started process that a signal ends, or that leaves no
/// exit status, gives `None` as its status.
fn threaded(row: &Object, scratch: &Tree, commit: Option<&str>) -> Gave {
    let own = std::env::current_exe().expect("the test executable");
    let mut command = Command::new(own);
    command
        .args(["--exact", CASE, "--test-threads=1"])
        .current_dir(scratch.cwd(row))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let token = Start::of(&mut command, ROLE);
    let place = token.place();
    fs::write(place.join("args"), terminated(&words(row, commit))).expect("the arguments");
    let stack = count(member(row, "stack")).to_string();
    fs::write(place.join("stack"), stack).expect("the stack's size");
    let child = command.spawn().expect("the test executable starts again");
    let (_, _, status) = finished(child, text(member(row, "id")));
    let (stdout, stderr, exit) = left(place);
    let ended = status == Some(0) && token.taken();
    (stdout, stderr, exit.filter(|_| ended))
}

/// `left` returns an exit status only when all three reads succeed and `exit` parses as a
/// decimal `i32`. `left` returns an empty stream for each failed `stdout` or `stderr` read.
fn left(place: &Path) -> Gave {
    let read = |name: &str| {
        let bytes = regular(&place.join(name), CAPTURED);
        bytes
            .inspect_err(|error| eprintln!("the started process left no {name}: {error}"))
            .ok()
    };
    let (exit, stdout, stderr) = (read("exit"), read("stdout"), read("stderr"));
    let exit = exit
        .filter(|_| stdout.is_some() && stderr.is_some())
        .and_then(|exit| String::from_utf8(exit).ok())
        .and_then(|exit| exit.parse::<i32>().ok());
    (stdout.unwrap_or_default(), stderr.unwrap_or_default(), exit)
}

/// `one` is the started process's part of [`threaded`]: it runs the validator's library entry on
/// a thread of the named stack and writes what the entry gave into `place`.
fn one(place: &Path) {
    let bytes = fs::read(place.join("args")).expect("the arguments read");
    let mut words: Vec<&[u8]> = bytes.split(|byte| *byte == 0).collect();
    assert_eq!(words.pop(), Some(&[][..]), "each word ends with a NUL");
    let args: Vec<OsString> = words
        .into_iter()
        .map(|word| OsString::from_vec(word.to_vec()))
        .collect();
    let stack = fs::read_to_string(place.join("stack")).expect("the stack's size reads");
    let stack: usize = stack.parse().expect("a count of bytes");
    let environ: Environ = [("LC_ALL", "C.UTF-8"), ("PATH", "/usr/bin:/bin")]
        .iter()
        .map(|(name, value)| (OsString::from(name), OsString::from(value)))
        .collect();
    let thread = std::thread::Builder::new().stack_size(stack);
    let entry = move || {
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        let exit = run(NAME, &args, &environ, &mut stdout, &mut stderr);
        (stdout, stderr, exit)
    };
    let handle = thread.spawn(entry).expect("the thread starts");
    let (stdout, stderr, exit) = handle.join().expect("the entry returns");
    created(&place.join("stdout"), &stdout).expect("standard output is kept");
    created(&place.join("stderr"), &stderr).expect("standard error is kept");
    created(&place.join("exit"), exit.to_string().as_bytes()).expect("the exit status is kept");
}

/// `replayed` builds each row's tree, runs the row through `run` and gives one line for each row
/// that differs. It panics where a row names another commit than its `git` entry made.
fn replayed(rows: &[&Object], run: Arm) -> Vec<String> {
    let mut differing = Vec::new();
    for row in rows {
        let id = text(member(row, "id"));
        let (scratch, commit) = built(row);
        let named = row.get("commit").map(text);
        assert_eq!(named, commit.as_deref(), "{id}: the tree's commit");
        let found = differences(row, &run(row, &scratch, commit.as_deref()));
        if !found.is_empty() {
            differing.push(format!("{id}: {}", found.join("; ")));
        }
    }
    differing
}

fn settled(differing: &[String], rows: usize) {
    assert!(
        differing.is_empty(),
        "{} of {rows} rows differ:\n{}",
        differing.len(),
        differing.join("\n")
    );
}

/// Each item of the rows with the count of its rows the built tool runs and the count of its
/// rows a thread runs.
const ITEMS: [(&str, usize, usize); 4] = [
    ("191-empty", 6, 0),
    ("191-absent", 7, 0),
    ("C7", 10, 0),
    ("C33", 0, 12),
];

fn split(rows: &[Object]) -> (Vec<&Object>, Vec<&Object>) {
    rows.iter().partition(|row| row.get("stack").is_none())
}

#[test]
fn the_rows_stand_under_their_items_and_under_installed_locales() {
    let rows = recorded();
    let (plain, stacked) = split(&rows);
    let of = |rows: &[&Object], item: &str| {
        rows.iter()
            .filter(|row| text(member(row, "item")) == item)
            .count()
    };
    for (item, tool, thread) in ITEMS {
        assert_eq!(of(&plain, item), tool, "the tool's rows of {item}");
        assert_eq!(of(&stacked, item), thread, "the thread's rows of {item}");
    }
    let listed: usize = ITEMS.iter().map(|(_, tool, thread)| tool + thread).sum();
    assert_eq!(rows.len(), listed, "every row stands under a listed item");
    for row in &rows {
        let id = text(member(row, "id"));
        let locale = text(member(row, "locale"));
        assert!(
            locale == "C.UTF-8" || installed(locale),
            "{id}: the host installs no locale {locale}"
        );
        if let Some(Value::Object(script)) = row.get("script") {
            let same = ["stdout", "stderr", "exit"]
                .iter()
                .all(|key| member(script, key) == member(row, key));
            assert!(!same, "{id}: the amendment's result is the script's");
        }
    }
    for row in &stacked {
        assert_eq!(text(member(row, "locale")), "C.UTF-8", "a thread's row");
        assert_eq!(count(member(row, "stack")), 2 << 20, "a thread's stack");
    }
}

#[test]
fn the_built_tool_gives_each_row_of_the_script_and_of_the_amendment() {
    let rows = recorded();
    let (plain, _) = split(&rows);
    settled(&replayed(&plain, tool), plain.len());
}

#[test]
fn the_library_gives_each_link_row_on_a_thread_of_the_row_s_stack() {
    if let Some(place) = started_again(ROLE) {
        return one(&place);
    }
    let rows = recorded();
    let (_, stacked) = split(&rows);
    settled(&replayed(&stacked, threaded), stacked.len());
}

#[test]
fn a_changed_stream_and_a_changed_exit_make_each_arm_of_the_replay_differ() {
    let rows = recorded();
    let (plain, stacked) = split(&rows);
    let named = |rows: &[&Object], id: &str| -> Object {
        let row = rows.iter().find(|row| text(member(row, "id")) == id);
        (*row.unwrap_or_else(|| panic!("the file holds the row {id}"))).clone()
    };
    let arms: [(Object, Arm); 2] = [
        (named(&plain, "191.a-script-row-with-no-valid-entry"), tool),
        (named(&stacked, "C33.receipts-through-992-links"), threaded),
    ];
    for (row, run) in arms {
        let id = text(member(&row, "id"));
        assert_eq!(replayed(&[&row], run), [""; 0], "{id}");
        let mut changed = row.clone();
        let stream = if text(member(&row, "stdout")).is_empty() {
            "stderr"
        } else {
            "stdout"
        };
        let longer = format!("{}0a", text(member(&row, stream)));
        changed.insert(stream, Value::String(longer.as_str().into()));
        changed.insert("exit", json::parse("7").expect("a number is JSON"));
        let differing = replayed(&[&changed], run);
        let [line] = differing.as_slice() else {
            panic!("{id}: {differing:?}");
        };
        assert!(line.contains(&format!("{stream}: owed ")), "{line}");
        assert!(line.contains("the exit: "), "{line}");
    }
}

#[test]
fn an_entry_below_a_link_is_refused_and_the_link_s_target_stays_as_it_was() {
    let outside = Tree::made("chaos-contract-freeze-outside");
    let sentinel = outside.path().join("sentinel");
    fs::write(&sentinel, "kept").expect("the sentinel is written");
    let hex = |text: &str| -> String { text.bytes().map(|byte| format!("{byte:02x}")).collect() };
    let to = hex(outside.path().to_str().expect("the scratch path is UTF-8"));
    let link = format!(r#"{{"link": "{}", "to": "{to}"}}"#, hex("leak"));
    let edits = [
        format!(r#"{{"file": "{}", "hex": ""}}"#, hex("leak/new")),
        format!(r#"{{"dir": "{}"}}"#, hex("leak/folder")),
        format!(r#"{{"dir": "{}"}}"#, hex("leak")),
        format!(
            r#"{{"chain": "{}", "count": 1, "end": "{}"}}"#,
            hex("leak"),
            hex("x")
        ),
        format!(
            r#"{{"move": "{}", "to": "{}"}}"#,
            hex("leak/sentinel"),
            hex("taken")
        ),
        format!(r#"{{"library": "{}"}}"#, hex("leak")),
    ];
    for edit in edits {
        let row = match json::parse(&format!(r#"{{"tree": [{link}, {edit}]}}"#)) {
            Ok(Value::Object(row)) => row,
            other => panic!("{other:?} is no row"),
        };
        let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| built(&row).1));
        let payload = made.expect_err("the entry is refused");
        let said = payload
            .downcast_ref::<String>()
            .expect("a formatted message");
        assert!(
            said.contains("passes through a link below the tree"),
            "{edit}: {said}"
        );
        let kept = fs::read_to_string(&sentinel).expect("the sentinel reads");
        assert_eq!(kept, "kept", "{edit}");
        let held = fs::read_dir(outside.path())
            .expect("the directory lists")
            .count();
        assert_eq!(held, 1, "{edit}");
    }
}

/// An entry below a regular file is refused where a component's status does not read. The walk
/// of the paths that are yet to be made takes an absent name for no link, and a status that
/// fails for another reason, here a name beneath a file, refuses the entry ahead of its making.
#[test]
fn an_entry_whose_status_does_not_read_is_refused() {
    let hex = |text: &str| -> String { text.bytes().map(|byte| format!("{byte:02x}")).collect() };
    let file = |name: &str| format!(r#"{{"file": "{}", "hex": ""}}"#, hex(name));
    let tree = format!(
        r#"{{"tree": [{}, {}]}}"#,
        file("plain"),
        file("plain/below/new")
    );
    let row = match json::parse(&tree) {
        Ok(Value::Object(row)) => row,
        other => panic!("{other:?} is no row"),
    };
    let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| built(&row).1));
    let payload = made.expect_err("the entry is refused");
    let said = payload
        .downcast_ref::<String>()
        .expect("a formatted message");
    assert!(
        said.contains("a status below the tree does not read"),
        "{said}"
    );
}

/// `at_cwd` gives a row that holds the working directory `cwd` and no other member.
fn at_cwd(cwd: &str) -> Object {
    let hex: String = cwd.bytes().map(|byte| format!("{byte:02x}")).collect();
    match json::parse(&format!(r#"{{"cwd": "{hex}"}}"#)) {
        Ok(Value::Object(row)) => row,
        other => panic!("{other:?} is no row"),
    }
}

/// `refusal` returns the text by which `tree` refuses the working directory `cwd`.
fn refusal(tree: &Tree, cwd: &str) -> String {
    let row = at_cwd(cwd);
    let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| tree.cwd(&row)));
    let payload = read.expect_err("the working directory is refused");
    let said = payload.downcast_ref::<String>();
    said.expect("a formatted message").clone()
}

/// A row's working directory lies below its tree and stands there. A recorded name that is
/// absolute, here an existing directory outside the tree, or that holds `..` is refused where the
/// row's working directory is read, which is ahead of each child's start, and so is a name that
/// is absent or a file, and one that is a link to a directory outside the tree or leads through
/// such a link to a directory that stands there; the empty name, `.` and a nested one give the
/// tree's root and a directory below it.
#[test]
fn a_working_directory_outside_the_tree_is_refused() {
    let tree = Tree::made("chaos-contract-freeze-cwd");
    let outside = Tree::made("chaos-contract-freeze-beside");
    fs::create_dir_all(tree.path().join("tree/two")).expect("the directories are made");
    fs::write(tree.path().join("tree/file"), "").expect("the file is written");
    fs::create_dir(outside.path().join("inner")).expect("the directory is made");
    symlink(outside.path(), tree.path().join("out")).expect("the link is made");
    let beside = outside.path().to_str().expect("the scratch path is UTF-8");
    let above = format!(
        "../{}",
        outside.path().file_name().unwrap().to_str().unwrap()
    );
    let outer = "is no name of ordinary components alone";
    let absent = "is no directory that stands in the tree";
    let linked = "passes through a link below the tree";
    for (cwd, expected) in [
        (beside, outer),
        (above.as_str(), outer),
        ("tree/../..", outer),
        ("tree/absent", absent),
        ("tree/absent/below", absent),
        ("tree/file", absent),
        ("out", linked),
        ("out/inner", linked),
    ] {
        let said = refusal(&tree, cwd);
        assert!(said.contains(expected), "{cwd}: {said}");
    }
    assert_eq!(tree.cwd(&at_cwd("")), tree.path());
    assert_eq!(tree.cwd(&at_cwd(".")), tree.path());
    assert_eq!(tree.cwd(&at_cwd("tree/two")), tree.path().join("tree/two"));
}

/// The tree's root is judged as each directory below it is. The empty name and `.` name the
/// root: where the root is gone they are refused as no directory that stands, and where a link to
/// a directory that stands has taken the root's place they are refused as a link. The root that
/// the case removes and replaces is an entry of a directory of the case's own, which the checked
/// helper made at mode 0700 and which stands until the case's tree is dropped: each name the
/// case vacates is one that this user alone can take, and the drop of the case's tree removes by
/// such a name. The case makes the root again at its end, for the removal of the tree's drop.
#[test]
fn a_working_directory_at_a_root_that_is_gone_or_is_a_link_is_refused() {
    let holder = Tree::made("chaos-contract-freeze-holder");
    let outside = Tree::made("chaos-contract-freeze-aside");
    let tree = Tree(holder.path().join("root"));
    private_dir(tree.path()).expect("the root is made");
    fs::remove_dir(tree.path()).expect("the root is removed");
    for cwd in ["", "."] {
        let said = refusal(&tree, cwd);
        let absent = said.contains("is no directory that stands in the tree");
        assert!(absent, "{cwd:?} at a root that is gone: {said}");
    }
    symlink(outside.path(), tree.path()).expect("the link is made");
    for cwd in ["", "."] {
        let said = refusal(&tree, cwd);
        let linked = said.contains("passes through a link below the tree");
        assert!(linked, "{cwd:?} at a root that is a link: {said}");
    }
    fs::remove_file(tree.path()).expect("the link is removed");
    private_dir(tree.path()).expect("the root is made again");
}

#[test]
fn a_link_or_a_flood_at_a_file_of_the_token_s_directory_gives_no_exit_status() {
    let scratch = Tree::made("chaos-contract-freeze-left");
    let cap = usize::try_from(CAPTURED).expect("the cap fits");
    let flood = vec![b'0'; cap + 1];
    let directory = |name: &str, files: &[(&str, &[u8])]| {
        let at = scratch.path().join(name);
        fs::create_dir(&at).expect("a directory of the case is made");
        for (file, data) in files {
            created(&at.join(file), data).expect("a file of the case is made");
        }
        at
    };
    let whole: [(&str, &[u8]); 3] = [
        ("exit", b"2"),
        ("stdout", b"out"),
        ("stderr", &flood[..cap]),
    ];
    let flooded: [(&str, &[u8]); 3] = [("exit", b"2"), ("stdout", &flood), ("stderr", b"err")];
    let linked: [(&str, &[u8]); 3] = [("exit", b"2"), ("stdout", b"out"), ("held", b"held")];
    let absent: [(&str, &[u8]); 2] = [("stdout", b"out"), ("stderr", b"err")];
    let fed: [(&str, &[u8]); 3] = [("exit", b"2\n"), ("stdout", b"out"), ("stderr", b"err")];
    let places = [
        directory("whole", &whole),
        directory("flooded", &flooded),
        directory("linked", &linked),
        directory("absent", &absent),
        directory("fed", &fed),
    ];
    symlink("held", places[2].join("stderr")).expect("the link is made");
    let gave = places.map(|at| {
        let (stdout, stderr, exit) = left(&at);
        let lead = String::from_utf8_lossy(&stdout[..stdout.len().min(3)]).into_owned();
        (lead, stdout.len(), stderr.len(), exit)
    });
    let owed = [
        ("out", 3, cap, Some(2)),
        ("", 0, 3, None),
        ("out", 3, 0, None),
        ("out", 3, 3, None),
        ("out", 3, 3, None),
    ];
    assert_eq!(
        gave,
        owed.map(|(lead, out, err, exit)| (lead.to_owned(), out, err, exit))
    );
}

#[test]
fn the_started_process_keeps_no_result_through_a_link_in_the_token_s_directory() {
    let scratch = Tree::made("chaos-contract-freeze-one");
    let files = [
        ("stdout", "standard output"),
        ("stderr", "standard error"),
        ("exit", "the exit status"),
    ];
    for (name, file) in files {
        let place = scratch.path().join(name);
        fs::create_dir(&place).expect("a directory of the case is made");
        for (staged, data) in [("args", &b""[..]), ("stack", b"1048576"), ("held", b"kept")] {
            created(&place.join(staged), data).expect("a file of the case is made");
        }
        symlink("held", place.join(name)).expect("the link is made");
        let ended = std::panic::catch_unwind(|| one(&place));
        let target = fs::read(place.join("held")).map_err(|error| error.kind());
        let fault = ended.expect_err("the write at the link ends the started process");
        let said = fault
            .downcast_ref::<String>()
            .expect("the fault holds its words");
        let lead = format!("{file} is kept: ");
        assert!(said.starts_with(&lead), "{name}: {said}");
        assert!(said.contains("AlreadyExists"), "{name}: {said}");
        assert_eq!(target, Ok(b"kept".to_vec()), "{name}");
    }
}
