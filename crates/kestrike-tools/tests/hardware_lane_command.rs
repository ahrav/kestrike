#![cfg(target_os = "linux")]
//! Each row of `hardware_lane_command_recorded.json` holds one input of `run`, `sweep`, `judge` or
//! `platform` and the frozen script's standard output, standard error, exit status and written
//! files on it. The case lays each input in a scratch directory, runs `bash scripts/tool.sh
//! hardware-lane` there, and compares the four results with the row after the normalizations the
//! document's head names.

use std::collections::BTreeMap;
use std::fs::{self, DirBuilder};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::temp_dir::make_temp_dir;

use crate::restart::bounded;
use crate::scratch_support::scratch_root;

const RECORDED: &str = include_str!("hardware_lane_command_recorded.json");

/// The rows in the document's order.
const ROWS: [&str; 8] = [
    "judge: the receipts of both roles credit the profile",
    "judge: receipts of another revision credit nothing",
    "run: an admitted role on an unsupported platform row is not credited",
    "run: a platform row the manifest lacks is refused",
    "sweep: one provisioned role on an unsupported platform row is not credited",
    "sweep: a durable custody marker holds the host",
    "platform: a row of the committed manifest",
    "platform: a row the committed manifest lacks",
];

/// The subcommands the lane's starters call; each has two rows or more, with two exit statuses.
const SUBCOMMANDS: [&str; 4] = ["judge", "run", "sweep", "platform"];

/// The files the frozen script loads, each named in the head with its blob at the head's commit.
const LOADED: [&str; 4] = [
    "scripts/hardware-lane.py",
    "scripts/reproduce-test.py",
    "scripts/select-tests.py",
    "scripts/rust-lane.sh",
];

/// The JSON members whose values both sides replace with [`PLACEHOLDER`] in a written file.
const MEMBERS: [&str; 3] = ["host", "monotonic_ns", "wall_diagnostic"];

const PLACEHOLDER: &str = "\"{normalized}\"";

/// The variables of the test process that reach the launcher: `PATH` holds bash, rustup, Cargo
/// and Git, and the others place the toolchains, Cargo's registry, its jobs and its scratch files.
const KEPT: [&str; 6] = [
    "PATH",
    "HOME",
    "RUSTUP_HOME",
    "CARGO_HOME",
    "CARGO_BUILD_JOBS",
    "TMPDIR",
];

/// The launcher builds the binary under `target/tools` where the checkout needs a fresh build.
const BUILT_WITHIN: Duration = Duration::from_secs(1800);

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout's top resolves")
}

fn member<'a>(value: &'a Value, key: &str, context: &str) -> &'a Value {
    match value {
        Value::Object(object) => object
            .get(key)
            .unwrap_or_else(|| panic!("{context} holds no {key}")),
        _ => panic!("{context} is no object"),
    }
}

fn string<'a>(value: &'a Value, key: &str, context: &str) -> &'a str {
    match member(value, key, context) {
        Value::String(text) => text.to_str().expect("UTF-8"),
        _ => panic!("{key} of {context} is no string"),
    }
}

fn object<'a>(value: &'a Value, key: &str, context: &str) -> &'a Object {
    match member(value, key, context) {
        Value::Object(object) => object,
        _ => panic!("{key} of {context} is no object"),
    }
}

fn array<'a>(value: &'a Value, key: &str, context: &str) -> &'a [Value] {
    match member(value, key, context) {
        Value::Array(items) => items,
        _ => panic!("{key} of {context} is no array"),
    }
}

fn git(top: &Path, args: &[&str]) -> (bool, String) {
    let output = Command::new("git")
        .arg("-C")
        .arg(top)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .expect("git starts");
    let stdout = String::from_utf8(output.stdout).expect("UTF-8");
    (output.status.success(), stdout.trim_end().to_owned())
}

fn normalized(text: &str, name: &str) -> String {
    let key = format!("\"{name}\": ");
    let mut kept: Vec<String> = Vec::new();
    let mut skipping: Option<String> = None;
    for line in text.split('\n') {
        if let Some(indent) = &skipping {
            if let Some(rest) = line
                .strip_prefix(indent.as_str())
                .and_then(|rest| rest.strip_prefix(['}', ']']))
            {
                let opened = kept.last_mut().expect("the opening line is kept");
                opened.push_str(PLACEHOLDER);
                opened.push_str(rest);
                skipping = None;
            }
            continue;
        }
        let mut line = line.to_owned();
        let mut from = 0;
        let mut opened = false;
        while let Some(at) = line[from..].find(&key) {
            let start = from + at + key.len();
            let rest = &line[start..];
            if rest == "{" || rest == "[" {
                let indent = line.len() - line.trim_start_matches(' ').len();
                skipping = Some(line[..indent].to_owned());
                kept.push(line[..start].to_owned());
                opened = true;
                break;
            }
            let end = if rest.starts_with("{}") || rest.starts_with("[]") {
                start + 2
            } else if rest.starts_with('"') {
                let bytes = line.as_bytes();
                let mut end = start + 1;
                while bytes[end] != b'"' {
                    end += if bytes[end] == b'\\' { 2 } else { 1 };
                }
                end + 1
            } else {
                start
                    + rest
                        .bytes()
                        .take_while(|byte| b"0123456789.eE+-".contains(byte))
                        .count()
            };
            line.replace_range(start..end, PLACEHOLDER);
            from = start;
        }
        if !opened {
            kept.push(line);
        }
    }
    kept.join("\n")
}

fn shown(text: &str, input: &Path, path: Option<&str>) -> String {
    let mut text = text.replace(input.to_str().expect("UTF-8"), "{input}");
    if path.is_some_and(|path| path.ends_with(".json") || path.ends_with(".jsonl")) {
        for name in MEMBERS {
            text = normalized(&text, name);
        }
    }
    text
}

fn walk(directory: &Path, input: &Path, files: &BTreeMap<String, String>, found: &mut Vec<Entry>) {
    for entry in fs::read_dir(directory).expect("a written directory lists") {
        let path = entry.expect("a written entry reads").path();
        let relative = path
            .strip_prefix(input)
            .expect("the entry stands under the input")
            .to_str()
            .expect("UTF-8")
            .to_owned();
        let metadata = fs::symlink_metadata(&path).expect("a written entry is described");
        if metadata.is_dir() {
            let prefix = format!("{relative}/");
            if !files.keys().any(|laid| laid.starts_with(&prefix)) {
                found.push((relative, None));
            }
            walk(&path, input, files, found);
        } else {
            let bytes = fs::read(&path).expect("a written file reads");
            if files.get(&relative).map(String::as_bytes) != Some(&bytes[..]) {
                let text = String::from_utf8(bytes).expect("a written file holds UTF-8");
                let text = shown(&text, input, Some(&relative));
                found.push((relative, Some(text)));
            }
        }
    }
}

type Entry = (String, Option<String>);

fn written(input: &Path, files: &BTreeMap<String, String>) -> Vec<Entry> {
    let mut found = Vec::new();
    walk(input, input, files, &mut found);
    found.sort();
    found
}

fn recorded_written(row: &Value, name: &str) -> Vec<Entry> {
    array(row, "written", name)
        .iter()
        .map(|entry| {
            let path = string(entry, "path", name).to_owned();
            match string(entry, "kind", name) {
                "directory" => (path, None),
                "file" => {
                    let bytes = string(entry, "bytes", name).to_owned();
                    (path, Some(bytes))
                }
                kind => panic!("{name}: an entry of kind {kind}"),
            }
        })
        .collect()
}

fn exit(row: &Value, name: &str) -> i32 {
    match member(row, "exit", name) {
        Value::Integer(code) => code.to_string().parse().expect("an exit status fits"),
        _ => panic!("exit of {name} is no integer"),
    }
}

fn document() -> Value {
    json::parse(RECORDED).expect("the recorded document is JSON")
}

fn words<'a>(row: &'a Value, key: &str, name: &str) -> Vec<&'a str> {
    array(row, key, name)
        .iter()
        .map(|word| match word {
            Value::String(text) => text.to_str().expect("UTF-8"),
            _ => panic!("{key} of {name} holds a word that is no string"),
        })
        .collect()
}

/// `head_holds` panics unless the head's commit is an ancestor of the checkout's `HEAD`, the head
/// names exactly the files of [`LOADED`] with each one's blob at that commit, and the head's
/// normalized members are those of [`MEMBERS`].
fn head_holds(document: &Value, top: &Path) {
    let head = member(document, "head", "the document");
    let commit = string(head, "commit", "the head");
    assert!(
        commit.len() == 40 && commit.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "the head's commit {commit:?} is no full commit name"
    );
    assert!(
        git(top, &["merge-base", "--is-ancestor", commit, "HEAD"]).0,
        "the head's commit {commit} is no ancestor of HEAD"
    );
    let loaded = member(head, "loaded", "the head");
    let named: Vec<&str> = object(head, "loaded", "the head")
        .iter()
        .map(|(path, _)| path.to_str().expect("UTF-8"))
        .collect();
    assert_eq!(named, LOADED, "the files the head names");
    for path in LOADED {
        let (found, blob) = git(top, &["rev-parse", "--verify", &format!("{commit}:{path}")]);
        assert!(found, "{commit} holds no {path}");
        assert_eq!(string(loaded, path, "loaded"), blob, "the blob of {path}");
    }
    for key in ["interpreter", "machine", "command", "recorder_sha256"] {
        string(head, key, "the head");
    }
    let normalized = member(head, "normalized", "the head");
    assert_eq!(words(normalized, "members", "normalized"), MEMBERS);
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn replay(top: &Path, inputs: &Object, row: &Value) {
    let name = string(row, "name", "a row");
    let root = scratch_root()
        .canonicalize()
        .expect("the scratch root resolves");
    let case = Scratch(
        make_temp_dir("hardware-lane-command-", &root).expect("the case's directory is made"),
    );
    let input = case.0.join("input");
    let mut builder = DirBuilder::new();
    builder.mode(0o700).recursive(true);
    builder.create(&input).expect("the input directory is made");
    let mut files = BTreeMap::new();
    for (path, text) in object(row, "files", name).iter() {
        let path = path.to_str().expect("UTF-8").to_owned();
        let Value::String(text) = text else {
            panic!("{name}: the file {path} holds no string");
        };
        let text = text.to_str().expect("UTF-8");
        let text = match text.strip_prefix('@') {
            Some(named) => match inputs.get(named) {
                Some(Value::String(shared)) => shared.to_str().expect("UTF-8"),
                _ => panic!("{name}: the document holds no input {named}"),
            },
            None => text,
        };
        let at = input.join(&path);
        builder
            .create(at.parent().expect("a laid file has a parent"))
            .expect("a laid file's directory is made");
        fs::write(&at, text).expect("a laid file is written");
        files.insert(path, text.to_owned());
    }
    let mut command = Command::new("bash");
    command
        .arg(top.join("scripts/tool.sh"))
        .arg("hardware-lane")
        .args(words(row, "argv", name))
        .current_dir(&input)
        .env_clear()
        .envs(
            KEPT.iter()
                .filter_map(|key| Some((key, std::env::var_os(key)?))),
        )
        .env("GIT_CEILING_DIRECTORIES", &case.0)
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .stdin(Stdio::null());
    for (key, _) in object(row, "env", name).iter() {
        let key = key.to_str().expect("UTF-8");
        command.env(key, string(member(row, "env", name), key, name));
    }
    let output = bounded(command, BUILT_WITHIN);
    let text = |bytes: Vec<u8>| shown(&String::from_utf8(bytes).expect("UTF-8"), &input, None);
    assert_eq!(
        (
            output.status.code(),
            text(output.stdout),
            text(output.stderr)
        ),
        (
            Some(exit(row, name)),
            string(row, "stdout", name).to_owned(),
            string(row, "stderr", name).to_owned()
        ),
        "{name}: the exit status, standard output and standard error"
    );
    assert_eq!(
        written(&input, &files),
        recorded_written(row, name),
        "{name}: the written entries"
    );
}

#[test]
fn the_head_names_the_frozen_script_s_commit_and_each_loaded_file_s_blob() {
    head_holds(&document(), &top());
}

/// Every row of [`ROWS`] runs, in the document's order, and each subcommand of [`SUBCOMMANDS`] holds
/// rows of two exit statuses or more.
#[test]
fn each_row_gives_the_frozen_script_s_streams_exit_and_files_through_the_launcher() {
    let document = document();
    let top = top();
    head_holds(&document, &top);
    let inputs = object(&document, "inputs", "the document");
    let rows = array(&document, "rows", "the document");
    let names: Vec<&str> = rows
        .iter()
        .map(|row| string(row, "name", "a row"))
        .collect();
    assert_eq!(names, ROWS, "the rows");
    for subcommand in SUBCOMMANDS {
        let exits: std::collections::BTreeSet<i32> = rows
            .iter()
            .filter(|row| words(row, "argv", "a row").first() == Some(&subcommand))
            .map(|row| exit(row, "a row"))
            .collect();
        assert!(
            exits.len() >= 2,
            "{subcommand}: rows of the exit statuses {exits:?}"
        );
    }
    let mut executed = 0;
    for row in rows {
        replay(&top, inputs, row);
        executed += 1;
    }
    assert_eq!(executed, ROWS.len(), "the executed rows");
}
