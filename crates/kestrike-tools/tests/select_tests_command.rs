//! The command replay holds `bash scripts/tool.sh select-tests` to the frozen script's recorded starts.
//! Each row of `select_tests_command_recorded.json` names a subcommand that a starter calls, its argv and
//! a small tree (a base tree of `trees` with the row's `files` over it), and holds what the frozen script
//! gave there: standard output, standard error, the exit status and `written`, each file the start made
//! or changed in the tree with its text. `<top>` in a recorded stream stands for the tree's path.
//!
//! [`each_row_replays_through_the_launcher`] builds each row's tree, copies the checkout's
//! `scripts/tool.sh` into it, and starts that copy with `bash` in the tree. The launcher there finds the
//! stand-ins `rustup`, `cargo` and `rustc` on `PATH`, and execs the test executable's `kestrike-tools`,
//! linked where the launcher names its build, with the tree as the top. The case compares the four
//! results with the row's.

use std::collections::BTreeMap;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::time::Duration;

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::temp_dir::make_temp_dir;

use crate::pre_push_checks::push::top;
use crate::restart::{bounded, shell_word};
use crate::scratch_support::scratch_root;

/// The commit whose script the rows were recorded from.
const COMMIT: &str = "a5acb7e7615a30e733759207906ebf1d15e907b8";
const INTERPRETER: &str = "CPython 3.9.25";
const MACHINE: &str = "aarch64";
const LOADED: [(&str, &str); 1] = [(
    "scripts/select-tests.py",
    "84629a5c5fe63e1706d18a49f043febe83d628e3",
)];
const RECORDER: &str = "502998894a744870f1cbf0b5ae70aa744e10f0e4a46b616f6301e67186c87ad3";
const ROWS: usize = 28;

/// Each subcommand a starter calls, and whether its rows hold a start that exits 0 beside a refusal.
const SUBCOMMANDS: [(&str, bool); 8] = [
    ("check", false),
    ("harness", true),
    ("inventory", true),
    ("listing", true),
    ("registry", true),
    ("run", true),
    ("samples", false),
    ("summaries", true),
];

const HOST: &str = "stand-in-host";
const PIN: &str = "1.99.0";
/// A launcher start on stand-ins and a judgment of a small tree each take well under a second.
const LIMIT: Duration = Duration::from_secs(120);

static RECORDED: LazyLock<Value> = LazyLock::new(|| {
    json::parse_unique(include_str!("select_tests_command_recorded.json"))
        .expect("the recorded document is JSON")
});

#[track_caller]
fn at<'a>(value: &'a Value, key: &str) -> &'a Value {
    let Value::Object(object) = value else {
        panic!("{key} is read from a map");
    };
    object
        .get(key)
        .unwrap_or_else(|| panic!("the recorded document lacks {key}"))
}

#[track_caller]
fn str_of(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("the recorded texts are UTF-8"),
        _ => panic!("a text is recorded"),
    }
}

#[track_caller]
fn array(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        _ => panic!("a list is recorded"),
    }
}

#[track_caller]
fn object(value: &Value) -> &Object {
    match value {
        Value::Object(object) => object,
        _ => panic!("a map is recorded"),
    }
}

fn texts(value: &Value) -> BTreeMap<String, String> {
    object(value)
        .iter()
        .map(|(key, text)| (key.to_string(), str_of(text).to_owned()))
        .collect()
}

/// `Scratch` removes its directory's tree on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let root = scratch_root()
            .canonicalize()
            .expect("the scratch root resolves");
        Self(make_temp_dir("select-tests-command-", &root).expect("the scratch directory is made"))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn made(directory: &Path) {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)
        .unwrap_or_else(|error| panic!("{}: {error}", directory.display()));
}

fn write_new(path: &Path, bytes: &[u8], mode: u32) {
    made(path.parent().expect("each written path has a parent"));
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)
        .and_then(|mut file| file.write_all(bytes))
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

/// The stand-in `rustup` reports `HOST` for `show`, `{PIN}-{HOST}` for `toolchain list`, and the stand-in
/// `cargo` path for `which`. The stand-in `cargo` and `rustc` exit 0 so the launcher's build step succeeds.
fn stand_ins(scratch: &Path) -> PathBuf {
    let bin = scratch.join("bin");
    let cargo = scratch.join("toolchain/cargo");
    let rustup = format!(
        "#!/bin/sh\ncase $1 in\n  show) echo 'Default host: {HOST}' ;;\n  toolchain) echo '{PIN}-{HOST}' ;;\n  \
         which) echo {} ;;\n  *) exit 1 ;;\nesac\n",
        shell_word(&cargo)
    );
    write_new(&bin.join("rustup"), rustup.as_bytes(), 0o700);
    write_new(&cargo, b"#!/bin/sh\nexit 0\n", 0o700);
    write_new(
        &scratch.join("toolchain/rustc"),
        b"#!/bin/sh\nexit 0\n",
        0o700,
    );
    bin
}

/// The launcher execs the path it prints for its build, `target/tools/<HOST>/debug/kestrike-tools` below
/// its own parent's parent, so the link there runs the test executable's binary with the tree as its top.
fn tree(scratch: &Path, row: &Value) -> PathBuf {
    let tree = scratch.join("tree");
    let mut files = texts(at(at(&RECORDED, "trees"), str_of(at(row, "tree"))));
    files.extend(texts(at(row, "files")));
    for (path, text) in &files {
        write_new(&tree.join(path), text.as_bytes(), 0o600);
    }
    let launcher = fs::read(top().join("scripts/tool.sh")).expect("the launcher reads");
    write_new(&tree.join("scripts/tool.sh"), &launcher, 0o600);
    let workflow = format!("env:\n  STABLE: \"{PIN}\"\n");
    write_new(
        &tree.join(".github/workflows/agent-checks.yml"),
        workflow.as_bytes(),
        0o600,
    );
    let built = tree.join("target/tools").join(HOST).join("debug");
    made(&built);
    symlink(
        env!("CARGO_BIN_EXE_kestrike-tools"),
        built.join("kestrike-tools"),
    )
    .expect("the build's path links to the test executable's binary");
    tree
}

/// `entries` uses paths relative to `root` as keys. It stores file contents for files and `-> ` followed
/// by the target bytes for symlinks.
fn entries(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory).expect("the tree lists") {
            let path = entry.expect("the tree lists").path();
            let kind = fs::symlink_metadata(&path)
                .expect("an entry reads")
                .file_type();
            let name = path
                .strip_prefix(root)
                .expect("below the tree")
                .display()
                .to_string();
            if kind.is_dir() {
                pending.push(path);
            } else if kind.is_symlink() {
                let target = fs::read_link(&path).expect("a link reads");
                found.insert(name, [b"-> ", target.as_os_str().as_bytes()].concat());
            } else {
                found.insert(name, fs::read(&path).expect("a file reads"));
            }
        }
    }
    found
}

#[derive(Debug, PartialEq, Eq)]
struct Started {
    stdout: String,
    stderr: String,
    exit: String,
    written: BTreeMap<String, Option<String>>,
}

/// `replay` runs `changed` on the tree between the start's end and the second listing, so a caller can
/// stand for a start that writes a file.
fn replay(row: &Value, changed: impl FnOnce(&Path)) -> Started {
    let scratch = Scratch::new();
    let bin = stand_ins(&scratch.0);
    let tree = tree(&scratch.0, row);
    let before = entries(&tree);
    let mut command = Command::new("/bin/bash");
    command
        .arg(tree.join("scripts/tool.sh"))
        .arg("select-tests")
        .args(array(at(row, "argv")).iter().map(str_of))
        .current_dir(&tree)
        .env_clear()
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .stdin(Stdio::null());
    let output = bounded(command, LIMIT);
    changed(&tree);
    let after = entries(&tree);
    let top = tree.to_str().expect("the scratch path is UTF-8");
    let shown = |bytes: Vec<u8>| {
        String::from_utf8(bytes)
            .expect("the streams are UTF-8")
            .replace(top, "<top>")
    };
    let mut written: BTreeMap<String, Option<String>> = after
        .iter()
        .filter(|(path, bytes)| before.get(*path) != Some(*bytes))
        .map(|(path, bytes)| {
            (
                path.clone(),
                Some(String::from_utf8_lossy(bytes).into_owned()),
            )
        })
        .collect();
    written.extend(
        before
            .keys()
            .filter(|path| !after.contains_key(*path))
            .map(|path| (path.clone(), None)),
    );
    Started {
        stdout: shown(output.stdout),
        stderr: shown(output.stderr),
        exit: output
            .status
            .code()
            .map_or_else(|| format!("{:?}", output.status), |code| code.to_string()),
        written,
    }
}

#[track_caller]
fn recorded(row: &Value) -> Started {
    let Value::Integer(exit) = at(row, "exit") else {
        panic!("an exit status is recorded");
    };
    Started {
        stdout: str_of(at(row, "stdout")).to_owned(),
        stderr: str_of(at(row, "stderr")).to_owned(),
        exit: exit.to_string(),
        written: texts(at(row, "written"))
            .into_iter()
            .map(|(path, text)| (path, Some(text)))
            .collect(),
    }
}

fn rows() -> &'static [Value] {
    array(at(&RECORDED, "rows"))
}

#[test]
fn each_row_replays_through_the_launcher() {
    let mut replayed = 0;
    for row in rows() {
        let name = str_of(at(row, "name"));
        let subcommand = str_of(at(row, "subcommand"));
        assert_eq!(
            replay(row, |_| ()),
            recorded(row),
            "the {subcommand} row {name}"
        );
        replayed += 1;
    }
    assert!(replayed > 0, "the document holds no row");
    assert_eq!(replayed, rows().len());
}

#[test]
fn a_file_the_start_leaves_in_the_tree_is_a_difference() {
    let row = &rows()[0];
    let started = replay(row, |tree| {
        write_new(&tree.join("made.txt"), b"made\n", 0o600);
    });
    assert_eq!(
        started.written,
        BTreeMap::from([("made.txt".to_owned(), Some("made\n".to_owned()))])
    );
    assert_ne!(started, recorded(row));
}

#[test]
fn the_head_names_the_frozen_script_and_its_recorder() {
    let head = at(&RECORDED, "recorded");
    assert_eq!(str_of(at(head, "commit")), COMMIT);
    assert_eq!(str_of(at(head, "interpreter")), INTERPRETER);
    assert_eq!(str_of(at(head, "machine")), MACHINE);
    let loaded: Vec<(&str, &str)> = array(at(head, "loaded"))
        .iter()
        .map(|file| (str_of(at(file, "path")), str_of(at(file, "blob"))))
        .collect();
    assert_eq!(loaded, LOADED);
    let recorder = at(head, "recorder");
    assert_eq!(str_of(at(recorder, "sha256")), RECORDER);
    let command: Vec<&str> = array(at(head, "command")).iter().map(str_of).collect();
    assert_eq!(
        command[..4],
        ["python3", "-I", "-B", str_of(at(recorder, "name"))]
    );
    assert_eq!(command[5], COMMIT);
}

#[test]
fn each_subcommand_a_starter_calls_has_its_rows() {
    assert_eq!(rows().len(), ROWS);
    for row in rows() {
        let subcommand = str_of(at(row, "subcommand"));
        assert!(
            SUBCOMMANDS.iter().any(|(word, _)| *word == subcommand),
            "{subcommand}"
        );
        assert_eq!(str_of(&array(at(row, "argv"))[0]), subcommand);
        let frozen = if matches!(subcommand, "listing" | "run") {
            "script"
        } else {
            "loader"
        };
        assert_eq!(str_of(at(row, "frozen")), frozen, "{subcommand}");
    }
    for (word, passes) in SUBCOMMANDS {
        let exits: Vec<String> = rows()
            .iter()
            .filter(|row| str_of(at(row, "subcommand")) == word)
            .map(|row| recorded(row).exit)
            .collect();
        assert!(
            exits.iter().any(|exit| exit != "0"),
            "{word} has a refusing row"
        );
        assert_eq!(
            exits.iter().any(|exit| exit == "0"),
            passes,
            "{word}'s passing rows"
        );
    }
}
