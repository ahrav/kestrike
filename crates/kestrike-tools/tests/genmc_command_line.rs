#![cfg(target_os = "linux")]
//! Each row of `src/genmc/command_line_recorded.json` holds one start of the frozen GenMC judge script:
//! the files of its checkout, the arguments, the environment, and the exit, both streams and each file
//! the start wrote, by their bytes. The head names the commit and the blob of the script.
//!
//! A case makes the row's checkout in a scratch directory, starts the tools binary there as
//! `bash scripts/tool.sh judge-genmc <args>` and compares the exit, both streams and the written files
//! with the row. The checkout's `scripts/tool.sh` is [`launcher`]'s text, which execs the binary Cargo
//! built with the checkout's physical path as the top, the two words the repository's launcher hands
//! the binary. A row with a `differs` member holds the tool's own end in its `tool` member, and the
//! case compares the tool with that member and requires it to differ from the script's end.
//!
//! [`program`] writes each file a start runs, a stand-in of mode 0755 and the launcher, through a
//! writer child. `execve` refuses a file that some process holds open for writing (`ETXTBSY`), and a
//! child that another test thread forks holds a copy of each descriptor of the test process until its
//! own `execve`. The test process therefore opens such a file for reading alone.
//!
//! [`replay`] returns `Err` for a census row the document lacks, a row outside the census, a row
//! without one of its outputs, a head or a row recorded at another commit or script, and a run that
//! starts no row.

use std::collections::BTreeMap;
use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io::Write;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::process::ExitStatusExt;
use std::path::{Component, Path};
use std::process::Command;
use std::sync::LazyLock;
use std::time::Duration;

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::python::hexdigest;

use crate::genmc_declaration::Scratch;
use crate::restart::{bounded, executable};

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
/// `WITHIN` bounds one start of the launcher.
const WITHIN: Duration = Duration::from_secs(120);
/// The commit of `main` the document was recorded at.
const COMMIT: &str = "30285f48c1002cecc0c3e4be54d483a33e0fb142";
/// The blob of `JUDGE` at `COMMIT`.
const SCRIPT: &str = "73aa6e1bcc6fd38f194ab46b798737695c099707";
const JUDGE: &str = "scripts/judge-genmc.py";
const LAUNCHER: &str = "scripts/tool.sh";

/// Each row's name with its starter, its subcommand and its kind.
const CENSUS: [(&str, &str, &str, &str); 23] = [
    ("lane-identity-admitted", "lane", "identity", "passing"),
    (
        "lane-identity-drift-upstream",
        "lane",
        "identity",
        "refusing",
    ),
    ("lane-options-declared", "lane", "options", "passing"),
    ("lane-options-missing", "lane", "options", "refusing"),
    ("lane-cases-pr", "lane", "cases", "passing"),
    ("lane-cases-not-declared", "lane", "cases", "refusing"),
    ("lane-config-default", "lane", "config", "passing"),
    (
        "lane-config-shaping-build-rustc",
        "lane",
        "config",
        "refusing",
    ),
    ("lane-judge-credited", "lane", "judge", "passing"),
    ("lane-judge-case-failed", "lane", "judge", "refusing"),
    ("lane-judge-drift", "lane", "judge", "refusing"),
    ("lane-judge-interrupted", "lane", "judge", "refusing"),
    ("kani-config-lse-admitted", "kani", "config", "passing"),
    ("kani-config-shaping-env-case", "kani", "config", "refusing"),
    ("kani-config-no-json", "kani", "config", "refusing"),
    ("verifier-derive-credited", "verifier", "derive", "passing"),
    (
        "verifier-derive-pins-contradict",
        "verifier",
        "derive",
        "refusing",
    ),
    (
        "verifier-derive-pins-a-directory",
        "verifier",
        "derive",
        "refusing",
    ),
    (
        "verifier-derive-revision-none",
        "verifier",
        "derive",
        "refusing",
    ),
    ("verifier-cases-scheduled", "verifier", "cases", "passing"),
    (
        "verifier-cases-not-declared",
        "verifier",
        "cases",
        "refusing",
    ),
    (
        "verifier-declared-sources",
        "verifier",
        "declared-sources",
        "passing",
    ),
    (
        "verifier-declared-sources-no-package",
        "verifier",
        "declared-sources",
        "refusing",
    ),
];

/// Each starter with a subcommand it starts.
const STARTS: [(&str, &str); 9] = [
    ("lane", "identity"),
    ("lane", "options"),
    ("lane", "cases"),
    ("lane", "config"),
    ("lane", "judge"),
    ("kani", "config"),
    ("verifier", "derive"),
    ("verifier", "cases"),
    ("verifier", "declared-sources"),
];

static DOCUMENT: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("../src/genmc/command_line_recorded.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

fn at<'a>(object: &'a Object, key: &str) -> Result<&'a Value, String> {
    object
        .get(key)
        .ok_or_else(|| format!("the member {key} is missing"))
}

fn members(value: &Value) -> Result<&Object, String> {
    match value {
        Value::Object(members) => Ok(members),
        other => Err(format!("an object stands where {other:?} does")),
    }
}

fn items(value: &Value) -> Result<&[Value], String> {
    match value {
        Value::Array(items) => Ok(items),
        other => Err(format!("an array stands where {other:?} does")),
    }
}

fn utf8(value: &Value) -> Result<&str, String> {
    match value {
        Value::String(text) => text
            .to_str()
            .ok_or_else(|| format!("the text {text:?} is no UTF-8")),
        other => Err(format!("a string stands where {other:?} does")),
    }
}

fn number(value: &Value) -> Result<u32, String> {
    match value {
        Value::Integer(integer) => integer
            .to_string()
            .parse()
            .map_err(|error| format!("the integer {integer}: {error}")),
        other => Err(format!("an integer stands where {other:?} does")),
    }
}

/// `launcher` is the text of a row's `scripts/tool.sh`: it resolves the checkout's physical path from
/// its own place and execs the binary Cargo built with that path and the caller's arguments.
fn launcher() -> String {
    assert!(!BINARY.contains('\''), "{BINARY} stands in single quotes");
    format!(
        "#!/usr/bin/env bash\ntop=$(CDPATH='' cd -P -- \"${{BASH_SOURCE[0]%/*}}/..\" && pwd -P) || exit 127\n\
         exec '{BINARY}' \"$top\" \"$@\"\n"
    )
}

#[derive(Clone, PartialEq)]
enum Entry {
    File(Vec<u8>),
    Link(Vec<u8>),
    Directory,
}

impl std::fmt::Debug for Entry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::File(bytes) => write!(f, "file {:?}", String::from_utf8_lossy(bytes)),
            Self::Link(target) => write!(f, "link {:?}", String::from_utf8_lossy(target)),
            Self::Directory => write!(f, "directory"),
        }
    }
}

fn walk(top: &Path, relative: &str, found: &mut BTreeMap<String, Entry>) {
    let directory = top.join(relative);
    let listed =
        fs::read_dir(&directory).unwrap_or_else(|error| panic!("{}: {error}", directory.display()));
    for entry in listed {
        let entry = entry.unwrap_or_else(|error| panic!("{}: {error}", directory.display()));
        let name = entry
            .file_name()
            .into_string()
            .unwrap_or_else(|name| panic!("the entry {name:?} is no UTF-8"));
        let path = if relative.is_empty() {
            name
        } else {
            format!("{relative}/{name}")
        };
        if path == LAUNCHER {
            continue;
        }
        let whole = top.join(&path);
        let kind = fs::symlink_metadata(&whole)
            .unwrap_or_else(|error| panic!("{}: {error}", whole.display()))
            .file_type();
        if kind.is_symlink() {
            let target = fs::read_link(&whole)
                .unwrap_or_else(|error| panic!("{}: {error}", whole.display()));
            found.insert(path, Entry::Link(target.into_os_string().into_vec()));
        } else if kind.is_dir() {
            found.insert(path.clone(), Entry::Directory);
            walk(top, &path, found);
        } else {
            let bytes =
                fs::read(&whole).unwrap_or_else(|error| panic!("{}: {error}", whole.display()));
            found.insert(path, Entry::File(bytes));
        }
    }
}

/// `listing` maps each entry under `top` but the launcher to what it holds, by its path under `top`.
fn listing(top: &Path) -> BTreeMap<String, Entry> {
    let mut found = BTreeMap::new();
    walk(top, "", &mut found);
    found
}

struct Tree {
    scratch: Scratch,
    name: String,
}

/// `plain` accepts printable ASCII paths that exclude double quotes, backslashes and colons, so the
/// top's path reads the same in a file, in a JSON text and as a `PATH` entry.
fn plain(path: &str) -> bool {
    path.bytes()
        .all(|byte| (0x20..0x7f).contains(&byte) && !matches!(byte, b'"' | b'\\' | b':'))
}

/// `inside` accepts nonempty paths whose `components()` are all `Component::Normal`, so joining one
/// to a directory keeps the resulting path lexically under it.
fn inside(path: &str) -> bool {
    !path.is_empty()
        && Path::new(path)
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
}

/// `program` creates the file at `path` exclusively and puts `text` in it with the permission bits
/// `mode`, for a file that a start runs. The test process creates the file by an open for reading
/// alone, and the writer child of [`executable`] is the one process that opens it for writing.
/// After the writer exits and releases its descriptor, `program` sets `mode` using `path`.
///
/// # Panics
///
/// `program` propagates the panic of [`executable`] for a writer that fails to start, runs past its
/// limit or fails its write, and for a test process whose ended children the kernel reaps.
fn program(path: &Path, text: &str, mode: u32) -> std::io::Result<()> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_CREAT | libc::O_EXCL)
        .open(path)?;
    executable(path, text);
    fs::set_permissions(path, Permissions::from_mode(mode))
}

/// `place` creates the entry `spec` at `path` exclusively, with `{top}` in a text standing for `top`:
/// a text is a file of mode 0644 and `{"mode": n, "text": ...}` a file of mode `n`, which
/// [`program`] writes where `n` holds an execute bit, since `execve` takes such a file alone.
/// `{"directory": true}` creates a directory. `place` requests mode 0700 for that directory and any
/// missing parents, subject to the process umask.
fn place(path: &Path, spec: &Value, top: &str) -> Result<(), String> {
    let parent = path.parent().expect("a placed entry has a parent");
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(parent)
        .map_err(|error| format!("{}: {error}", parent.display()))?;
    let (text, mode) = match spec {
        Value::String(_) => (utf8(spec)?, 0o644),
        Value::Object(members)
            if members.len() == 1 && members.get("directory") == Some(&Value::Bool(true)) =>
        {
            return DirBuilder::new()
                .mode(0o700)
                .create(path)
                .map_err(|error| format!("{}: {error}", path.display()));
        }
        Value::Object(members) if members.len() == 2 => {
            (utf8(at(members, "text")?)?, number(at(members, "mode")?)?)
        }
        other => return Err(format!("a file spec of another form: {other:?}")),
    };
    let text = text.replace("{top}", top);
    let written = if mode & 0o111 == 0 {
        File::create_new(path).and_then(|mut file| {
            file.write_all(text.as_bytes())?;
            file.set_permissions(Permissions::from_mode(mode))
        })
    } else {
        program(path, &text, mode)
    };
    written.map_err(|error| format!("{}: {error}", path.display()))
}

/// `made` creates a scratch checkout with the files of the head's `top` under the row's `edits`, where
/// `null` leaves a file out, and the launcher, which `bash` reads at mode 0644.
fn made(head: &Object, row: &Object) -> Result<Tree, String> {
    let scratch = Scratch::new("command-line");
    let name = scratch
        .path()
        .to_str()
        .filter(|name| plain(name))
        .ok_or_else(|| {
            format!(
                "the scratch path {} holds a byte outside printable ASCII, a quote, a backslash or a \
                 colon; build into a target directory whose path holds none",
                scratch.path().display()
            )
        })?
        .to_owned();
    let mut files = BTreeMap::new();
    for (path, spec) in members(at(head, "top")?)?.iter() {
        files.insert(path, spec);
    }
    for (path, spec) in members(at(row, "edits")?)?.iter() {
        if matches!(spec, Value::Null) {
            files.remove(path);
        } else {
            files.insert(path, spec);
        }
    }
    for (path, spec) in files {
        let path = path
            .to_str()
            .filter(|path| inside(path) && *path != LAUNCHER)
            .ok_or_else(|| {
                format!("the file name {path:?} leaves the checkout or is the launcher's")
            })?;
        place(&scratch.path().join(path), spec, &name)?;
    }
    fs::create_dir_all(scratch.path().join("scripts"))
        .and_then(|()| program(&scratch.path().join(LAUNCHER), &launcher(), 0o644))
        .map_err(|error| format!("{LAUNCHER}: {error}"))?;
    Ok(Tree { scratch, name })
}

/// `expanded` gives `text` with the top's path in the place of `{top}` and, in the place of each
/// `{sha256 <path>}`, the SHA-256 of the file at `<path>` under the top as it stands at the call.
fn expanded(text: &str, tree: &Tree) -> Result<Vec<u8>, String> {
    let mut out = String::new();
    let mut rest = text;
    while let Some((ahead, behind)) = rest.split_once("{sha256 ") {
        let (path, after) = behind
            .split_once('}')
            .filter(|(path, _)| inside(path))
            .ok_or_else(|| "a digest place names no path under the top".to_owned())?;
        let bytes = fs::read(tree.scratch.path().join(path))
            .map_err(|error| format!("the digest place {path}: {error}"))?;
        out.push_str(ahead);
        out.push_str(&hexdigest(&bytes));
        rest = after;
    }
    out.push_str(rest);
    Ok(out.replace("{top}", &tree.name).into_bytes())
}

/// `End` holds the process exit code, stdout, stderr, and the differences between the checkout
/// listings before and after the run, where `None` stands for a removed entry. Both listings omit
/// the launcher.
#[derive(PartialEq)]
struct End {
    exit: u32,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    written: BTreeMap<String, Option<Entry>>,
}

impl std::fmt::Debug for End {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("End")
            .field("exit", &self.exit)
            .field("stdout", &String::from_utf8_lossy(&self.stdout))
            .field("stderr", &String::from_utf8_lossy(&self.stderr))
            .field("written", &self.written)
            .finish()
    }
}

/// `started` runs `bash scripts/tool.sh judge-genmc` with the row's arguments from the checkout's
/// top, with `row.env` as the command's entire initial environment.
fn started(row: &Object, tree: &Tree) -> Result<End, String> {
    let top = tree.scratch.path();
    let before = listing(top);
    let mut command = Command::new("bash");
    command.args([LAUNCHER, "judge-genmc"]);
    for arg in items(at(row, "args")?)? {
        command.arg(utf8(arg)?.replace("{top}", &tree.name));
    }
    command.env_clear().current_dir(top);
    for (name, value) in members(at(row, "env")?)?.iter() {
        let name = name
            .to_str()
            .ok_or_else(|| format!("the variable {name:?} is no UTF-8"))?;
        command.env(name, utf8(value)?.replace("{top}", &tree.name));
    }
    let out = bounded(command, WITHIN);
    let exit = out
        .status
        .code()
        .and_then(|code| u32::try_from(code).ok())
        .ok_or_else(|| format!("the start ended with the signal {:?}", out.status.signal()))?;
    let after = listing(top);
    let mut written = BTreeMap::new();
    for (path, entry) in &after {
        if before.get(path) != Some(entry) {
            written.insert(path.clone(), Some(entry.clone()));
        }
    }
    for path in before.keys() {
        if !after.contains_key(path) {
            written.insert(path.clone(), None);
        }
    }
    Ok(End {
        exit,
        stdout: out.stdout,
        stderr: out.stderr,
        written,
    })
}

/// `recorded` reads the end that `side` holds, a row or its `tool` member, against the checkout as it
/// stands once the start has ended. A written file is a text and a removed entry is `null`.
fn recorded(side: &Object, tree: &Tree) -> Result<End, String> {
    let mut written = BTreeMap::new();
    for (path, spec) in members(at(side, "written")?)?.iter() {
        let entry = match spec {
            Value::Null => None,
            Value::String(_) => Some(Entry::File(expanded(utf8(spec)?, tree)?)),
            other => return Err(format!("a written entry of another form: {other:?}")),
        };
        let path = path
            .to_str()
            .ok_or_else(|| format!("the written name {path:?} is no UTF-8"))?;
        written.insert(path.to_owned(), entry);
    }
    Ok(End {
        exit: number(at(side, "exit")?)?,
        stdout: expanded(utf8(at(side, "stdout")?)?, tree)?,
        stderr: expanded(utf8(at(side, "stderr")?)?, tree)?,
        written,
    })
}

fn refuses(end: &End) -> bool {
    let uncredited = b"\"credited\": false";
    (end.exit != 0 && !end.stderr.is_empty())
        || end
            .stdout
            .windows(uncredited.len())
            .any(|window| window == uncredited)
}

fn outputs(side: &Object) -> Result<(), String> {
    number(at(side, "exit")?)?;
    utf8(at(side, "stdout")?)?;
    utf8(at(side, "stderr")?)?;
    members(at(side, "written")?).map(|_| ())
}

/// `checked` reads a row ahead of every start: the script blob it names, its starter, subcommand and
/// kind against the census, its first argument against its subcommand, and the four outputs of the
/// row and of its `tool` member where it has a `differs` member.
fn checked(row: &Object, starter: &str, subcommand: &str, kind: &str) -> Result<(), String> {
    let script = utf8(at(row, "script")?)?;
    if script != SCRIPT {
        return Err(format!(
            "the row was recorded beside the script {script}, not {SCRIPT}"
        ));
    }
    for (key, listed) in [
        ("starter", starter),
        ("subcommand", subcommand),
        ("kind", kind),
    ] {
        let held = utf8(at(row, key)?)?;
        if held != listed {
            return Err(format!("the {key} is {held} and the census lists {listed}"));
        }
    }
    if !matches!(kind, "passing" | "refusing") {
        return Err(format!("the kind {kind} is neither passing nor refusing"));
    }
    let word = items(at(row, "args")?)?
        .first()
        .ok_or_else(|| "the arguments are empty".to_owned())?;
    if utf8(word)? != subcommand {
        return Err(format!("the first argument is {word:?}, not {subcommand}"));
    }
    outputs(row)?;
    match row.get("differs") {
        Some(_) => outputs(members(at(row, "tool")?)?).map_err(|why| format!("tool: {why}")),
        None => Ok(()),
    }
}

/// `replayed` makes the row's checkout, starts the tool and compares its end with the row's, or with
/// the row's `tool` member where the row has a `differs` member, whose number the head's `differs`
/// states and whose `tool` end differs from the script's. The tool's end refuses exactly where the
/// row's kind is `refusing`.
fn replayed(head: &Object, row: &Object) -> Result<(), String> {
    let tree = made(head, row)?;
    let ran = started(row, &tree)?;
    let script = recorded(row, &tree)?;
    let held = match row.get("differs") {
        None => script,
        Some(differs) => {
            let stated = number(differs)?.to_string();
            at(members(at(head, "differs")?)?, &stated)
                .map_err(|_| format!("the head states no difference {stated}"))?;
            let tool = recorded(members(at(row, "tool")?)?, &tree)?;
            if tool == script {
                return Err(format!(
                    "the row states the difference {stated} and its two ends are equal"
                ));
            }
            tool
        }
    };
    if ran != held {
        return Err(format!("the tool ended {ran:?} and the row holds {held:?}"));
    }
    let kind = utf8(at(row, "kind")?)?;
    if refuses(&ran) != (kind == "refusing") {
        return Err(format!("the row is {kind} and the tool ended {ran:?}"));
    }
    Ok(())
}

/// `replay` returns the count of rows it started, each of which held.
///
/// # Errors
///
/// `replay` returns `Err` ahead of every start where the head names another commit or script blob than
/// `COMMIT` and `SCRIPT`, two rows share a name, a row's name is outside `census`, `census` names a
/// row the document lacks, or [`checked`] refuses a row. It returns `Err` after attempting every row
/// where a row fails, with each failed row's name, and where it started no row.
fn replay(document: &Object, census: &[(&str, &str, &str, &str)]) -> Result<usize, String> {
    let head = members(at(document, "recorded")?)?;
    let commit = utf8(at(head, "commit")?)?;
    if commit != COMMIT {
        return Err(format!(
            "the document was recorded at the commit {commit}, not {COMMIT}"
        ));
    }
    let script = utf8(at(members(at(head, "scripts")?)?, JUDGE)?)?;
    if script != SCRIPT {
        return Err(format!(
            "the document was recorded beside the script {script}, not {SCRIPT}"
        ));
    }
    let mut rows = BTreeMap::new();
    for row in items(at(document, "rows")?)? {
        let row = members(row)?;
        let name = utf8(at(row, "name")?)?;
        if !census.iter().any(|(listed, ..)| *listed == name) {
            return Err(format!(
                "the document holds the row {name}, which the census does not name"
            ));
        }
        if rows.insert(name, row).is_some() {
            return Err(format!("two rows are named {name}"));
        }
    }
    for (name, starter, subcommand, kind) in census {
        let row = rows
            .get(name)
            .ok_or_else(|| format!("the document holds no row {name}"))?;
        checked(row, starter, subcommand, kind).map_err(|why| format!("{name}: {why}"))?;
    }
    let mut started = 0;
    let mut failed = Vec::new();
    for (name, ..) in census {
        started += 1;
        if let Err(why) = replayed(head, rows[name]) {
            failed.push(format!("{name}: {why}"));
        }
    }
    if started == 0 {
        return Err("no row was started".to_owned());
    }
    if failed.is_empty() {
        Ok(started)
    } else {
        Err(format!(
            "{} rows fail:\n{}",
            failed.len(),
            failed.join("\n")
        ))
    }
}

fn row_named(name: &str) -> &'static Object {
    items(at(&DOCUMENT, "rows").expect("the document holds rows"))
        .expect("the rows are an array")
        .iter()
        .map(|row| members(row).expect("a row is an object"))
        .find(|row| row.get("name").and_then(|held| utf8(held).ok()) == Some(name))
        .unwrap_or_else(|| panic!("the document holds the row {name}"))
}

/// `changed` is a copy of the document whose row `name` went through `change`.
fn changed(name: &str, change: impl Fn(&mut Object)) -> Object {
    let mut document = DOCUMENT.clone();
    let Some(Value::Array(rows)) = document.get_mut("rows") else {
        panic!("the document holds an array of rows");
    };
    let mut met = 0;
    for row in rows {
        let Value::Object(row) = row else {
            panic!("a row is an object");
        };
        if row.get("name").and_then(|held| utf8(held).ok()) == Some(name) {
            change(row);
            met += 1;
        }
    }
    assert_eq!(met, 1, "the document holds one row {name}");
    document
}

fn text(text: &str) -> Value {
    Value::String(text.into())
}

#[test]
fn every_row_replays_through_the_launcher() {
    assert_eq!(replay(&DOCUMENT, &CENSUS), Ok(CENSUS.len()));
}

/// Each start of [`STARTS`] has a passing and a refusing row, each row belongs to one of them, and the
/// subcommands of the census are the choices the tool's help lists.
#[test]
fn each_start_has_both_kinds_and_the_census_names_each_subcommand_of_the_tool() {
    for (starter, subcommand) in STARTS {
        for kind in ["passing", "refusing"] {
            assert!(
                CENSUS
                    .iter()
                    .any(|row| (row.1, row.2, row.3) == (starter, subcommand, kind)),
                "the census names no {kind} row of {starter} {subcommand}"
            );
        }
    }
    for (name, starter, subcommand, _) in CENSUS {
        assert!(STARTS.contains(&(starter, subcommand)), "{name}");
    }
    let head = members(at(&DOCUMENT, "recorded").expect("the document holds its head"))
        .expect("the head is an object");
    let mut asked = row_named("lane-options-declared").clone();
    asked.insert("args", Value::Array(vec![text("-h")]));
    let tree = made(head, &asked).expect("the checkout is made");
    let help = started(&asked, &tree).expect("the help is asked");
    assert_eq!((help.exit, help.stderr.len()), (0, 0), "{help:?}");
    let help = String::from_utf8(help.stdout).expect("the help is UTF-8");
    let choices = help
        .split_once('{')
        .and_then(|(_, behind)| behind.split_once('}'))
        .unwrap_or_else(|| panic!("{help}"))
        .0;
    let mut choices: Vec<&str> = choices.split(',').collect();
    choices.sort_unstable();
    let mut listed: Vec<&str> = CENSUS.iter().map(|row| row.2).collect();
    listed.sort_unstable();
    listed.dedup();
    assert_eq!(listed, choices);
}

#[test]
fn the_runner_refuses_a_row_the_document_lacks_and_a_row_outside_the_census() {
    let mut document = DOCUMENT.clone();
    let Some(Value::Array(rows)) = document.get_mut("rows") else {
        panic!("the document holds an array of rows");
    };
    let credited = text("lane-judge-credited");
    rows.retain(|row| members(row).is_ok_and(|row| row.get("name") != Some(&credited)));
    assert_eq!(rows.len(), CENSUS.len() - 1);
    assert_eq!(
        replay(&document, &CENSUS),
        Err("the document holds no row lane-judge-credited".to_owned())
    );
    assert_eq!(
        replay(&DOCUMENT, &CENSUS[1..]),
        Err(
            "the document holds the row lane-identity-admitted, which the census does not name"
                .to_owned()
        )
    );
}

#[test]
fn the_runner_refuses_a_row_without_one_of_its_outputs() {
    for key in ["exit", "stdout", "stderr", "written"] {
        let document = changed("lane-cases-pr", |row| {
            row.remove(key).expect("the row holds the output");
        });
        assert_eq!(
            replay(&document, &CENSUS),
            Err(format!("lane-cases-pr: the member {key} is missing"))
        );
        let document = changed("kani-config-no-json", |row| {
            let Some(Value::Object(tool)) = row.get_mut("tool") else {
                panic!("the row holds the tool's end");
            };
            tool.remove(key).expect("the tool's end holds the output");
        });
        assert_eq!(
            replay(&document, &CENSUS),
            Err(format!(
                "kani-config-no-json: tool: the member {key} is missing"
            ))
        );
    }
    let document = changed("kani-config-no-json", |row| {
        row.remove("tool").expect("the row holds the tool's end");
    });
    assert_eq!(
        replay(&document, &CENSUS),
        Err("kani-config-no-json: the member tool is missing".to_owned())
    );
}

#[test]
fn the_runner_refuses_a_head_or_a_row_of_another_provenance() {
    let other = "0".repeat(40);
    let mut document = DOCUMENT.clone();
    let Some(Value::Object(head)) = document.get_mut("recorded") else {
        panic!("the document holds its head");
    };
    head.insert("commit", text(&other));
    assert_eq!(
        replay(&document, &CENSUS),
        Err(format!(
            "the document was recorded at the commit {other}, not {COMMIT}"
        ))
    );
    let mut document = DOCUMENT.clone();
    let Some(Value::Object(scripts)) = document.get_mut("recorded").and_then(|head| match head {
        Value::Object(head) => head.get_mut("scripts"),
        _ => None,
    }) else {
        panic!("the head holds its scripts");
    };
    scripts.insert(JUDGE, text(&other));
    assert_eq!(
        replay(&document, &CENSUS),
        Err(format!(
            "the document was recorded beside the script {other}, not {SCRIPT}"
        ))
    );
    let document = changed("lane-cases-pr", |row| row.insert("script", text(&other)));
    assert_eq!(
        replay(&document, &CENSUS),
        Err(format!(
            "lane-cases-pr: the row was recorded beside the script {other}, not {SCRIPT}"
        ))
    );
}

#[test]
fn the_runner_refuses_a_run_that_starts_no_row() {
    let mut document = DOCUMENT.clone();
    document.insert("rows", Value::Array(Vec::new()));
    assert_eq!(replay(&document, &[]), Err("no row was started".to_owned()));
}

/// [`every_row_replays_through_the_launcher`] is the control arm: every row passes with the recorded
/// verdict intact.
#[test]
fn an_altered_verdict_fails_its_row() {
    let (credited, altered) = ("\"verdict\": \"credited\"", "\"verdict\": \"violation\"");
    let document = changed("lane-judge-credited", |row| {
        let stdout = utf8(at(row, "stdout").expect("the row holds its standard output"))
            .expect("the standard output is a text")
            .to_owned();
        assert_eq!(stdout.matches(credited).count(), 1, "{stdout}");
        row.insert("stdout", text(&stdout.replace(credited, altered)));
    });
    let why = replay(&document, &CENSUS).expect_err("the altered row fails");
    assert!(
        why.starts_with("1 rows fail:\nlane-judge-credited: the tool ended End {"),
        "{why}"
    );
}

#[test]
fn a_removed_refusal_fails_its_row() {
    let document = changed("lane-config-shaping-build-rustc", |row| {
        assert_eq!(row.get("exit"), Some(&Value::Integer(2u64.into())));
        assert_ne!(row.get("stderr"), Some(&text("")));
        row.insert("exit", Value::Integer(0u64.into()));
        row.insert("stderr", text(""));
    });
    let why = replay(&document, &CENSUS).expect_err("the row without its refusal fails");
    assert!(
        why.starts_with("1 rows fail:\nlane-config-shaping-build-rustc: the tool ended End {"),
        "{why}"
    );
}

fn stand_in(mode: u64) -> Value {
    let mut spec = Object::new();
    spec.insert("mode", Value::Integer(mode.into()));
    spec.insert("text", text("#!/bin/sh\necho {top}\n"));
    Value::Object(spec)
}

/// `written` returns the `wchar` count of `/proc/thread-self/io`: the bytes that the calling thread's
/// write calls have handed to the kernel, counted on a Linux kernel built with task I/O accounting
/// (`CONFIG_TASK_XACCT`).
fn written() -> u64 {
    const COUNTERS: &str = "/proc/thread-self/io";
    let counters = fs::read_to_string(COUNTERS).unwrap_or_else(|error| {
        panic!("{COUNTERS} reads on a Linux kernel with CONFIG_TASK_XACCT: {error}")
    });
    counters
        .lines()
        .find_map(|line| line.strip_prefix("wchar: "))
        .and_then(|count| count.parse().ok())
        .unwrap_or_else(|| {
            panic!("{COUNTERS} holds wchar on a kernel with CONFIG_TASK_XACCT: {counters:?}")
        })
}

/// The mode 0644 arm is the control: the calling thread's `wchar` rises by the length of the text.
/// At mode 0755 the same text raises it by zero, since the writer child writes the file.
#[test]
fn a_file_with_an_execute_bit_is_written_by_another_process() {
    let scratch = Scratch::new("command-line");
    let placed = "#!/bin/sh\necho placed\n";
    let whole = u64::try_from(placed.len()).expect("a length fits a u64");
    for (name, mode, by_this_thread) in [("bin/plain", 0o644, whole), ("bin/stand-in", 0o755, 0)] {
        let path = scratch.path().join(name);
        let before = written();
        assert_eq!(place(&path, &stand_in(mode), "placed"), Ok(()));
        assert_eq!(written() - before, by_this_thread, "{name}");
        assert_eq!(fs::read_to_string(&path).expect(name), placed, "{name}");
    }
}

/// A stand-in on a free name holds its text and its mode and runs. That placement is the control arm
/// of the two refusals: a taken name keeps its bytes, and a link at the name leaves its target
/// unmade.
#[test]
fn a_stand_in_is_placed_once_with_its_text_and_its_mode() {
    let scratch = Scratch::new("command-line");
    let spec = stand_in(0o755);
    let held = |path: &Path| {
        let mode = fs::symlink_metadata(path)
            .expect("the entry stands")
            .permissions()
            .mode();
        let text = fs::read_to_string(path).expect("the entry reads");
        (mode & 0o7777, text)
    };
    let path = scratch.path().join("bin/stand-in");
    assert_eq!(place(&path, &spec, "placed"), Ok(()));
    let first = (0o755, "#!/bin/sh\necho placed\n".to_owned());
    assert_eq!(held(&path), first);
    let ran = bounded(Command::new(&path), WITHIN);
    assert_eq!(
        (ran.status.code(), ran.stdout.as_slice()),
        (Some(0), b"placed\n".as_slice())
    );
    assert_eq!(
        place(&path, &spec, "again"),
        Err(format!("{}: File exists (os error 17)", path.display()))
    );
    assert_eq!(held(&path), first);
    let (link, target) = (
        scratch.path().join("bin/link"),
        scratch.path().join("bin/target"),
    );
    std::os::unix::fs::symlink(&target, &link).expect("the link is made");
    assert_eq!(
        place(&link, &spec, "linked"),
        Err(format!("{}: File exists (os error 17)", link.display()))
    );
    assert!(
        fs::symlink_metadata(&target).is_err(),
        "the link's target stays unmade"
    );
    let head = members(at(&DOCUMENT, "recorded").expect("the document holds its head"))
        .expect("the head is an object");
    let tree = made(head, row_named("lane-options-declared")).expect("the checkout is made");
    assert_eq!(
        held(&tree.scratch.path().join(LAUNCHER)),
        (0o644, launcher())
    );
    assert_eq!(held(&tree.scratch.path().join("bin/ldd")).0, 0o755);
}

#[test]
fn each_source_names_a_row_of_a_library_document() {
    let documents = [
        (
            "command_recorded.json",
            include_str!("../src/genmc/command_recorded.json"),
        ),
        (
            "derive_recorded.json",
            include_str!("../src/genmc/derive_recorded.json"),
        ),
        (
            "identity_recorded.json",
            include_str!("../src/genmc/identity_recorded.json"),
        ),
        (
            "judgment_recorded.json",
            include_str!("../src/genmc/judgment_recorded.json"),
        ),
    ]
    .map(|(name, text)| {
        let document = json::parse_unique(text).unwrap_or_else(|error| panic!("{name}: {error}"));
        let names: Vec<Value> = items(at(members(&document).expect(name), "rows").expect(name))
            .expect(name)
            .iter()
            .map(|row| at(members(row).expect(name), "name").expect(name).clone())
            .collect();
        (name, names)
    });
    for (name, ..) in CENSUS {
        let sources = items(at(row_named(name), "source").expect(name)).expect(name);
        assert!(!sources.is_empty(), "{name} names no source");
        for source in sources {
            let source = members(source).expect(name);
            let document = utf8(at(source, "document").expect(name)).expect(name);
            let row = at(source, "row").expect(name);
            let (_, names) = documents
                .iter()
                .find(|(held, _)| *held == document)
                .unwrap_or_else(|| panic!("{name} names the document {document}"));
            assert!(
                names.contains(row),
                "{name}: {document} holds no row {row:?}"
            );
        }
    }
}
