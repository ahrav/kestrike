#![cfg(target_os = "linux")]
//! Each row of `hardware_lane_command_recorded.json` holds one input of `run`, `sweep`, `judge` or
//! `platform` and the frozen script's standard output, standard error, exit status and written
//! files on it. The case lays each input in a scratch directory, runs `bash scripts/tool.sh
//! hardware-lane` there, and compares the four results with the row after the normalizations the
//! document's head names.
//!
//! No row records a credit of `judge`: the script credited receipts that stood alone, and the
//! judge credits a receipt only beside the files of its run. The launcher's credit is the case
//! [`the_launcher_s_judge_credits_the_paired_receipts_beside_the_files_of_their_runs`], over the
//! document's receipts laid as the lane lays a run.

use std::collections::BTreeMap;
use std::fs::{self, DirBuilder};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use kestrike_tools::json::{self, Object, Value};

use crate::launcher;
use crate::paths::tests::Scratch;
use crate::restart::bounded;
use crate::scratch_support::scratch_root;

const RECORDED: &str = include_str!("hardware_lane_command_recorded.json");

/// The rows in the document's order.
const ROWS: [&str; 7] = [
    "judge: receipts of another revision credit nothing",
    "run: an admitted role on an unsupported platform row is not credited",
    "run: a platform row the manifest lacks is refused",
    "sweep: one provisioned role on an unsupported platform row is not credited",
    "sweep: a durable custody marker holds the host",
    "platform: a row of the committed manifest",
    "platform: a row the committed manifest lacks",
];

/// The subcommands the lane's starters call that have two rows or more, with two exit statuses.
/// `judge` has one row, of one exit status: the module's text says why no row records its credit.
const SUBCOMMANDS: [&str; 3] = ["run", "sweep", "platform"];

/// The commit of `main` at which the frozen script was recorded.
const COMMIT: &str = "7592e8ab22ec6810fe3fce64e2ad1d23224842c1";

/// The files the frozen script loads, each with its blob ID at [`COMMIT`]: the ID that
/// `git rev-parse <commit>:<path>` prints.
const LOADED: [(&str, &str); 4] = [
    (
        "scripts/hardware-lane.py",
        "1e353d5d2597a7036225570dbe0c15c9662eb969",
    ),
    (
        "scripts/reproduce-test.py",
        "628a70ce01803ebde8059e9edd6e02b53981e88a",
    ),
    (
        "scripts/select-tests.py",
        "84629a5c5fe63e1706d18a49f043febe83d628e3",
    ),
    (
        "scripts/rust-lane.sh",
        "22be88546a8c366f43c59e95abba38c1bd719403",
    ),
];

/// The JSON members whose values both sides replace with [`PLACEHOLDER`] in a written file.
const MEMBERS: [&str; 3] = ["host", "monotonic_ns", "wall_diagnostic"];

const PLACEHOLDER: &str = "\"{normalized}\"";

/// The variables of the test process that reach the launcher beside the entries of Cargo's
/// incremental setting that [`launcher::kept`] hands on: `PATH` holds bash, rustup, Cargo and Git,
/// and the others place the toolchains, Cargo's registry, its jobs and its scratch files.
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
    // The judge names a run's file behind every link of the receipt's directory.
    if let Ok(resolved) = input.canonicalize() {
        text = text.replace(resolved.to_str().expect("UTF-8"), "{input}");
    }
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
        let kind = fs::symlink_metadata(&path)
            .expect("a written entry is described")
            .file_type();
        if kind.is_dir() {
            let prefix = format!("{relative}/");
            if !files.keys().any(|laid| laid.starts_with(&prefix)) {
                found.push((relative, Left::Directory));
            }
            walk(&path, input, files, found);
        } else if kind.is_file() {
            let bytes = fs::read(&path).expect("a written file reads");
            if files.get(&relative).map(String::as_bytes) != Some(&bytes[..]) {
                let text = String::from_utf8(bytes).expect("a written file holds UTF-8");
                let text = shown(&text, input, Some(&relative));
                found.push((relative, Left::File(text)));
            }
        } else if kind.is_symlink() {
            found.push((relative, Left::Other("link")));
        } else if kind.is_fifo() {
            found.push((relative, Left::Other("fifo")));
        } else {
            found.push((
                relative,
                Left::Other("neither file, directory, link nor fifo"),
            ));
        }
    }
}

/// What the command left at a path under the input. `Gone` is a laid file that no longer stands
/// as a regular file, and `Other` names the kind of an entry that is neither a regular file nor a
/// directory, which the walk leaves unopened.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Left {
    Directory,
    File(String),
    Gone,
    Other(&'static str),
}

type Entry = (String, Left);

fn written(input: &Path, files: &BTreeMap<String, String>) -> Vec<Entry> {
    let mut found = Vec::new();
    walk(input, input, files, &mut found);
    for laid in files.keys() {
        let stands = fs::symlink_metadata(input.join(laid)).is_ok_and(|entry| entry.is_file());
        if !stands {
            found.push((laid.clone(), Left::Gone));
        }
    }
    found.sort();
    found
}

fn recorded_written(row: &Value, name: &str) -> Vec<Entry> {
    array(row, "written", name)
        .iter()
        .map(|entry| {
            let path = string(entry, "path", name).to_owned();
            match string(entry, "kind", name) {
                "directory" => (path, Left::Directory),
                "file" => {
                    let bytes = string(entry, "bytes", name).to_owned();
                    (path, Left::File(bytes))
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

/// For a well-formed head, `head_holds` returns `Ok(())` when the head's commit matches
/// [`COMMIT`], `loaded` lists the paths in [`LOADED`] in order, each with its pinned blob ID, and
/// `normalized.members` matches [`MEMBERS`] in order. A lookup panics if the requested member is
/// missing or has the wrong kind. An earlier mismatch can return `Err` before that lookup.
fn head_holds(document: &Value) -> Result<(), String> {
    let head = member(document, "head", "the document");
    let commit = string(head, "commit", "the head");
    if commit != COMMIT {
        return Err(format!("the head's commit is {COMMIT}, not {commit}"));
    }
    let loaded = member(head, "loaded", "the head");
    let named: Vec<&str> = object(head, "loaded", "the head")
        .iter()
        .map(|(path, _)| path.to_str().expect("UTF-8"))
        .collect();
    if named != LOADED.map(|(path, _)| path) {
        return Err(format!("the head names the files {named:?}"));
    }
    for (path, blob) in LOADED {
        let recorded = string(loaded, path, "loaded");
        if recorded != blob {
            return Err(format!("the blob of {path} is {blob}, not {recorded}"));
        }
    }
    for key in ["interpreter", "machine", "command", "recorder_sha256"] {
        string(head, key, "the head");
    }
    let normalized = member(head, "normalized", "the head");
    if words(normalized, "members", "normalized") != MEMBERS {
        return Err("the head normalizes other members".to_owned());
    }
    Ok(())
}

fn replay(top: &Path, inputs: &Object, row: &Value) {
    let name = string(row, "name", "a row");
    let case = Scratch::within(scratch_root(), "hardware-lane-command");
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
        .envs(launcher::kept(&KEPT, std::env::vars_os()))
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
    for local in ["/home/", "/data/", "amzn2023"] {
        assert_eq!(
            RECORDED.find(local),
            None,
            "the byte offset of {local} in the recording"
        );
    }
    assert_eq!(head_holds(&document()), Ok(()));
    let altered = |edit: &dyn Fn(&mut Object)| {
        let Value::Object(mut document) = document() else {
            panic!("the document is an object");
        };
        let Some(Value::Object(head)) = document.get_mut("head") else {
            panic!("the document holds its head");
        };
        edit(head);
        head_holds(&Value::Object(document))
    };
    let word = |text: &str| Value::String(text.into());
    let blobs = |edit: &dyn Fn(&mut Object)| {
        altered(&|head| match head.get_mut("loaded") {
            Some(Value::Object(loaded)) => edit(loaded),
            _ => panic!("the head holds its loaded files"),
        })
    };
    // The commit's first parent holds the same blobs of the three scripts.
    let parent = "779398c7b6cd7a22cb1c55de0d5a919ff8acaae4";
    assert_eq!(
        altered(&|head| head.insert("commit", word(parent))),
        Err(format!("the head's commit is {COMMIT}, not {parent}"))
    );
    let (path, blob) = LOADED[3];
    let zeros = "0".repeat(40);
    assert_eq!(
        blobs(&|loaded| loaded.insert(path, word(&zeros))),
        Err(format!("the blob of {path} is {blob}, not {zeros}"))
    );
    let refused = blobs(&|loaded| drop(loaded.remove(path))).expect_err("a file is missing");
    assert!(
        refused.starts_with("the head names the files "),
        "{refused}"
    );
    let refused = blobs(&|loaded| loaded.insert("scripts/tool.sh", word(&zeros)))
        .expect_err("a file is added");
    assert!(
        refused.starts_with("the head names the files "),
        "{refused}"
    );
}

/// Every row of [`ROWS`] runs, in the document's order, and each subcommand of [`SUBCOMMANDS`] holds
/// rows of two exit statuses or more.
#[test]
fn each_row_gives_the_frozen_script_s_streams_exit_and_files_through_the_launcher() {
    let document = document();
    let top = top();
    assert_eq!(head_holds(&document), Ok(()));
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

/// The files and the arguments of a `judge` of the host pair: the document's manifest and its
/// two paired receipts as a sweep's roles leave
/// them: each receipt in a run directory of its own under one artifacts directory, beside the
/// standard output and standard error transcripts of its case, which print what the receipt
/// records, the case's summary lines on the one and, on the other, the line of each
/// observation the case records, whole and in the order of their ordinals, in which the lane
/// relays those lines into the log, and behind them each recorded witness that those lines do
/// not hold, and, in
/// the observer's log `observer/<episode>.jsonl` of the artifacts directory, each event a case
/// records and each role's `end` event of the status 0, which names the exit event of the
/// role's last case. The log's lines stand in the order of their ordinals, as the lane's
/// observer numbers the events it appends, and each `end` event holds the observer's stamp: the
/// ordinal behind its role's last exit event, and that event's host and clock readings. The
/// recorded receipts come from a lane that wrote no outcome of its read behind a case, so each
/// exit event here holds, as `mappings_unchanged`, the one digest its case records ahead of
/// the case and behind it, in the receipt and in the log alike.
fn paired_run(document: &Value) -> (Object, Vec<Value>) {
    let word = |text: &str| Value::String(text.into());
    let mut files = Object::new();
    files.insert("manifest.json", word("@plain"));
    let options = ["judge", "--profile", "host-pair", "--manifest"];
    let mut argv: Vec<Value> = options.map(word).to_vec();
    argv.push(word("manifest.json"));
    let ordinal = |event: &Value| {
        let ordinal = json::text(member(event, "ordinal", "an event"));
        ordinal.parse::<u64>().expect("an ordinal is a count")
    };
    let (mut log, mut events) = (String::new(), Vec::new());
    for role in ["owner", "client"] {
        let name = format!("paired-{role}");
        let text = string(member(document, "inputs", "the document"), &name, "inputs");
        let mut receipt = json::parse(text).expect("the receipt is JSON");
        let Value::Object(top) = &mut receipt else {
            panic!("the receipt is an object")
        };
        let Some(Value::Object(section)) = top.get_mut("hardware") else {
            panic!("the receipt holds its section")
        };
        let Some(Value::Array(cases)) = section.get_mut("cases") else {
            panic!("the section holds its cases")
        };
        for case in cases {
            let read = member(case, "mappings_after", "a case").clone();
            let before = member(case, "mappings", "a case");
            assert_eq!(
                member(before, "sha256", "the mappings"),
                &read,
                "both reads gave one digest"
            );
            let Value::Object(case) = case else {
                panic!("a recorded case is an object")
            };
            let Some(Value::Object(end)) = case.get_mut("end") else {
                panic!("the case records its exit event")
            };
            end.insert("mappings_unchanged", read);
        }
        let section = member(&receipt, "hardware", "the receipt");
        let run = format!("artifacts/{role}");
        if role == "owner" {
            let revision = string(section, "revision", "the section");
            argv.extend([word("--revision"), word(revision)]);
            let episode = string(section, "episode", "the section");
            log = format!("artifacts/observer/{episode}.jsonl");
        }
        for case in array(section, "cases", "the section") {
            let id = string(case, "id", "a case");
            let mut out = String::new();
            for line in array(case, "summary", "a case") {
                let Value::String(line) = line else {
                    panic!("a summary line of a case is no text");
                };
                out.push_str(&format!("{line}\n"));
            }
            // The case's standard error as the lane relays it: the line of each observation
            // the case records, whole and in the order of their ordinals, and then each witness
            // as often as its count less the times those lines hold it.
            let Value::Object(entry) = case else {
                panic!("a recorded case is an object")
            };
            let observed: &[Value] = match entry.get("observed") {
                Some(Value::Array(observed)) => observed,
                _ => &[],
            };
            let mut relayed: Vec<(u64, String)> = observed
                .iter()
                .map(|event| {
                    let name = string(event, "name", "an observation");
                    let detail = string(event, "detail", "an observation");
                    (ordinal(event), format!("observe: {name} {detail}\n"))
                })
                .collect();
            relayed.sort();
            let relayed: String = relayed.into_iter().map(|(_, line)| line).collect();
            let mut err = relayed.clone();
            for (witness, count) in object(case, "witness_counts", "a case").iter() {
                let count: usize = json::text(count).parse().expect("a count is a number");
                let held = relayed.matches(&witness.to_string()).count();
                err.push_str(&format!("{witness}\n").repeat(count - held));
            }
            for (extension, text) in [("stdout", out), ("stderr", err)] {
                let transcript = format!("{run}/{}.{extension}", id.replace("::", "-"));
                assert!(
                    !text.is_empty(),
                    "{transcript} prints what its receipt records"
                );
                files.insert(transcript, word(&text));
            }
            let marked = ["ack", "start", "ready", "killed", "end"];
            let marked = marked.into_iter().filter_map(|key| entry.get(key));
            for event in marked.chain(observed) {
                if matches!(event, Value::Object(_)) {
                    events.push((ordinal(event), json::line_sorted(event)));
                }
            }
        }
        let last = array(section, "cases", "the section").last();
        let last = member(last.expect("the receipt records a case"), "end", "a case");
        let mut end = Object::new();
        end.insert("kind", word("end"));
        for key in ["episode", "profile", "role"] {
            end.insert(key, member(section, key, "the section").clone());
        }
        for key in ["host", "monotonic_ns", "wall_diagnostic"] {
            end.insert(key, member(last, key, "an exit event").clone());
        }
        end.insert("status", Value::Integer(0_u64.into()));
        end.insert(
            "last_exit",
            member(last, "ordinal", "an exit event").clone(),
        );
        let behind = ordinal(last) + 1;
        end.insert("ordinal", Value::Integer(behind.into()));
        events.push((behind, json::line_sorted(&Value::Object(end))));
        files.insert(format!("{run}/receipt.json"), word(&json::text(&receipt)));
        argv.push(word(&format!("{run}/receipt.json")));
    }
    events.sort_by_key(|(ordinal, _)| *ordinal);
    let ordinals: Vec<u64> = events.iter().map(|(ordinal, _)| *ordinal).collect();
    assert!(
        ordinals.windows(2).all(|pair| pair[0] < pair[1]),
        "each event has an ordinal of its own: {ordinals:?}"
    );
    let events: String = events.iter().map(|(_, line)| format!("{line}\n")).collect();
    files.insert(log, word(&events));
    (files, argv)
}

/// The row of a `judge` over `files` with the arguments `argv`, as a row of the document: the
/// row's name, the exit status and the one line on standard output it expects, no line on
/// standard error and no file written or changed.
fn judged_row(name: &str, files: Object, argv: Vec<Value>, exit: u64, line: &str) -> Value {
    let word = |text: &str| Value::String(text.into());
    let mut row = Object::new();
    row.insert("name", word(name));
    row.insert("argv", Value::Array(argv));
    row.insert("env", Value::Object(Object::new()));
    row.insert("files", Value::Object(files));
    row.insert("exit", Value::Integer(exit.into()));
    row.insert("stdout", word(line));
    row.insert("stderr", word(""));
    row.insert("written", Value::Array(Vec::new()));
    Value::Object(row)
}

/// The launcher's `judge` credits the profile over the two receipt paths of [`paired_run`] and
/// leaves every laid file's bytes as they were laid, which a judge that truncates a transcript
/// does not. The client's standard error holds the lines of its three observations as the log
/// holds those events, each with its detail and in the log's order.
#[test]
fn the_launcher_s_judge_credits_the_paired_receipts_beside_the_files_of_their_runs() {
    let document = document();
    let (files, argv) = paired_run(&document);
    let case = "net::host_pair_tests::the_client_fetches_the_volume";
    let stderr = format!("artifacts/client/{}.stderr", case.replace("::", "-"));
    let relayed = format!(
        "observe: pressure at the limits\nobserve: healed with an exact GET\nobserve: history 3 \
         windows judged by the oracle\ntest {case} ... ok\n"
    );
    assert_eq!(
        files.get(&stderr),
        Some(&Value::String(relayed.as_str().into())),
        "the client's standard error"
    );
    let credited = "host-pair: credited on platform row x86_64-nitro-ebs\n";
    let name = "judge: the paired receipts beside their runs' files";
    let row = judged_row(name, files, argv, 0, credited);
    replay(&top(), object(&document, "inputs", "the document"), &row);
}

/// The command turns a run down for its files. The run of [`paired_run`] is laid without the
/// client's standard error transcript and with every other file as the credited case lays it.
/// The launcher's `judge` exits 1 with the one line that names the client's case and the
/// transcript its run directory lacks, and leaves every laid file as it was laid. A command
/// that judges the two receipts alone credits the profile.
#[test]
fn the_launcher_s_judge_refuses_the_paired_receipts_beside_a_run_that_lacks_a_transcript() {
    let document = document();
    let (mut files, argv) = paired_run(&document);
    let case = "net::host_pair_tests::the_client_fetches_the_volume";
    let lost = format!("artifacts/client/{}.stderr", case.replace("::", "-"));
    assert!(
        files.remove(&lost).is_some(),
        "the run lays the client's standard error transcript at {lost}"
    );
    let refused = format!(
        "host-pair: not credited: role client uncredited by its run's files: {case} has no \
         standard error transcript at '{{input}}/{lost}': No such file or directory (os error 2)\n"
    );
    let name = "judge: the paired receipts beside a run that lacks a transcript";
    let row = judged_row(name, files, argv, 1, &refused);
    replay(&top(), object(&document, "inputs", "the document"), &row);
}

fn laid(label: &str, files: &[(&str, &str)]) -> (Scratch, PathBuf, BTreeMap<String, String>) {
    let case = Scratch::within(scratch_root(), label);
    let input = case.0.join("input");
    let mut builder = DirBuilder::new();
    builder.mode(0o700).recursive(true);
    let mut held = BTreeMap::new();
    for (path, text) in files {
        let at = input.join(path);
        builder
            .create(at.parent().expect("a laid file has a parent"))
            .expect("a laid file's directory is made");
        fs::write(&at, text).expect("a laid file is written");
        held.insert((*path).to_owned(), (*text).to_owned());
    }
    (case, input, held)
}

#[test]
fn a_laid_file_that_no_longer_stands_is_an_entry_of_what_the_command_left() {
    let marker = "custody/marker.json";
    let (_case, input, files) = laid("hardware-lane-laid", &[(marker, "{}\n"), ("kept", "a\n")]);
    assert_eq!(written(&input, &files), []);
    fs::remove_file(input.join(marker)).expect("the laid file is removed");
    assert_eq!(written(&input, &files), [(marker.to_owned(), Left::Gone)]);
    fs::remove_dir(input.join("custody")).expect("the laid file's directory is removed");
    assert_eq!(written(&input, &files), [(marker.to_owned(), Left::Gone)]);
}

#[test]
fn a_fifo_and_a_link_are_entries_of_their_kind_and_stay_unopened() {
    let (case, input, files) = laid("hardware-lane-kinds", &[("kept", "a\n")]);
    let outside = case.0.join("outside");
    fs::write(&outside, "another file's text\n").expect("the outside file is written");
    std::os::unix::fs::symlink(&outside, input.join("link")).expect("the link is made");
    std::os::unix::fs::symlink("kept", input.join("to-kept")).expect("the link is made");
    let fifo = std::ffi::CString::new(input.join("fifo").to_str().expect("UTF-8")).expect("no NUL");
    // SAFETY: `fifo` is a NUL-terminated path that outlives the call.
    let made = unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) };
    assert_eq!(made, 0, "{}", std::io::Error::last_os_error());
    assert_eq!(
        written(&input, &files),
        [
            ("fifo".to_owned(), Left::Other("fifo")),
            ("link".to_owned(), Left::Other("link")),
            ("to-kept".to_owned(), Left::Other("link")),
        ]
    );
}
