//! For each eligible row of `judges_limit_command_recorded.json`, the replay starts the built
//! judge tool
//! as `<binary> <tree> <tool> <arguments>` from the tree's top under the address space limit the
//! row's `start` names in kibibytes, and compares standard output, standard error, the exit
//! status and the receipt with what the frozen script gave under the same limit.
//!
//! The tool and the interpreter exhaust memory at different stages under one limit. A row whose
//! `start` names `tool_address_space` records the script's result for an exhaustion at a stage
//! that the tool reaches under that other limit: the replay starts the tool under
//! `tool_address_space` and compares its result with the row's own.
//!
//! The script's interpreter sets its character-type locale at its start, and the C library maps
//! the host's locale archive for a locale it finds there. A row whose `start` names
//! `locale_archive` holds a result that rests on that mapping: the recorder's archive has the
//! size the member names. Such a row is eligible where the host's archive has that size.
//! Each other row starts under `LC_ALL=C`, or under a limit below the recorder's archive.
//! A row whose `start` names a `locale` is eligible where `locale -a` lists that locale.
//! A row whose `start` names neither is eligible on every host.
//!
//! Ahead of the start, the replay plants what a row's `start` names beside its limit: under
//! `named`, a file in the directory `in` whose name is the bytes of the hexadecimal `name`,
//! holding the bytes of `hex`; under `integers`, the member `member` at the front of the JSON
//! object in `path`, a list of `count` copies of the integer `value`.
//!
//! A row whose `start` names `stdout` or `stderr` starts the tool with that stream `broken`, the
//! writing end of a pipe with no reader, `full`, the device `/dev/full`, or `closed`, a
//! descriptor absent at the start. Each other stream is a file beside the tree.
//!
//! The script's interpreter ends an exception that no handler catches with a traceback on
//! standard error and exit 1, or exit 120 where it cannot write the traceback. A traceback's
//! frame lines name the interpreter's own files and lines: each line that starts `  File "` and
//! the source line behind it. The replay takes the frame lines out of a recorded standard error
//! ([`unframed`]) and compares every other line with the tool's.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::Write as _;
use std::os::unix::ffi::OsStringExt as _;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::json::{Object, Value};

use super::command::{ENVIRONMENT, TOOLS};
use super::judges::{now, receipt};
use super::roots::{end, read, stream};
use super::support::{
    Document, Outcome, Part, Tree, array, document, items_of, object, snapshot, string, text_of,
    with_exit, with_text,
};
use crate::scratch_support::executable_on;

const NAME: &str = "judges_limit_command_recorded.json";

/// The locale archive the C library maps on a host that holds one.
const ARCHIVE: &str = "/usr/lib/locale/locale-archive";

/// The replay treats a tool still running after 120 seconds as hung.
const LIMIT: Duration = Duration::from_secs(120);

/// The count of the rows for which [`conditional`] gives `false`.
const UNCONDITIONAL: usize = 44;

/// The count of the rows for which [`conditional`] gives `true`.
const CONDITIONAL: usize = 14;

fn unhex(digits: &str) -> Vec<u8> {
    assert!(
        digits.len().is_multiple_of(2),
        "{digits:?} holds whole bytes"
    );
    let pair = |at: usize| u8::from_str_radix(&digits[at..at + 2], 16).expect("two digits");
    (0..digits.len()).step_by(2).map(pair).collect()
}

/// `planted` writes below the tree the files the row's `start` names under `named` and the
/// list its `integers` names.
///
/// # Panics
///
/// `planted` panics for a named file whose name is empty, is `.` or `..`, or holds a slash or
/// a NUL byte, so each file stands in the directory its `in` names.
fn planted(tree: &Tree, row: &Object) {
    let start = row.get("start").and_then(object).expect("a row's start");
    for file in start.get("named").and_then(array).unwrap_or_default() {
        let file = object(file).expect("a named file is an object");
        let name = unhex(text_of(file, "name"));
        let inside = !name.is_empty()
            && name != b"."
            && name != b".."
            && !name.iter().any(|byte| matches!(byte, b'/' | 0));
        assert!(inside, "{name:?} names no entry of its directory");
        let name = OsString::from_vec(name);
        let path = tree.below(text_of(file, "in")).join(name);
        let mut made = File::create_new(&path).expect("a named file is made");
        made.write_all(&unhex(text_of(file, "hex")))
            .expect("a named file is written");
    }
    if let Some(grown) = start.get("integers").and_then(object) {
        let path = tree.below(text_of(grown, "path"));
        let old = fs::read(&path).expect("the grown document reads");
        let rest = old.strip_prefix(b"{").expect("the document is an object");
        let count: usize = match grown.get("count") {
            Some(Value::Integer(count)) => count.to_string().parse().expect("a count"),
            other => panic!("a count is a whole number: {other:?}"),
        };
        let value = match grown.get("value") {
            Some(Value::Integer(value)) => value.to_string(),
            other => panic!("a value is an integer: {other:?}"),
        };
        let mut text = format!("{{\"{}\":[", text_of(grown, "member")).into_bytes();
        for at in 0..count {
            if at > 0 {
                text.push(b',');
            }
            text.extend_from_slice(value.as_bytes());
        }
        text.extend_from_slice(b"],");
        text.extend_from_slice(rest);
        fs::write(&path, text).expect("the grown document is written");
    }
}

fn tool_of(row: &Object) -> &'static str {
    let script = text_of(row, "tool");
    let found = TOOLS.iter().find(|(path, _)| *path == script);
    found.unwrap_or_else(|| panic!("{script} has no tool")).1
}

fn whole(row: &Object, key: &str) -> Option<u64> {
    let start = row.get("start").and_then(object).expect("a row's start");
    match start.get(key)? {
        Value::Integer(count) => Some(count.to_string().parse().expect("a whole number")),
        other => panic!("{key} is a whole number: {other:?}"),
    }
}

/// `environment` gives the recorder's variables with the row's, a row's value taking the place
/// of the recorder's under the same name.
fn environment(row: &Object) -> BTreeMap<OsString, OsString> {
    let mut environ: BTreeMap<OsString, OsString> = ENVIRONMENT
        .iter()
        .map(|(name, value)| (OsString::from(name), OsString::from(value)))
        .collect();
    let own = row.get("env").and_then(object);
    for (name, value) in own.into_iter().flat_map(Object::iter) {
        let value = string(value).expect("a variable's value is text");
        environ.insert(name.to_os().expect("a variable's name"), value.into());
    }
    environ
}

/// `started` runs the built binary for `row` from the tree's top under the row's address space
/// limit, or under its `tool_address_space` where the row's `start` names one, which a shell
/// sets ahead of the binary, with the null device as standard input and
/// each output stream as the row's `start` names it: a file beside the tree, a `broken` or a
/// `full` stream, or a `closed` one, which the shell closes ahead of the binary. `started`
/// kills a tool that runs past [`LIMIT`], waits for it and panics, and panics where a signal
/// ends the tool.
fn started(tree: &Tree, row: &Object) -> Outcome {
    assert_eq!(row.get("cwd").and_then(string), Some("<scratch>"));
    let search = std::env::var_os("PATH").expect("the test process has a search path");
    let kept = tree.root.parent().expect("a tree stands in its scratch");
    let ((stdout, out), (stderr, err)) = (stream(row, kept, "stdout"), stream(row, kept, "stderr"));
    let limit = whole(row, "address_space").expect("a row names its address space limit");
    let limit = whole(row, "tool_address_space").unwrap_or(limit);
    let mut script = format!("ulimit -v {limit} && exec \"$@\"");
    for (number, name) in [(1, "stdout"), (2, "stderr")] {
        if end(row, name) == "closed" {
            script.push_str(&format!(" {number}>&-"));
        }
    }
    let words = items_of(row, "args").iter();
    let mut child = Command::new(executable_on("sh", &search))
        .args(["-c", &script, "sh", env!("CARGO_BIN_EXE_kestrike-tools")])
        .arg(&tree.root)
        .arg(tool_of(row))
        .args(words.map(|word| tree.fill(string(word).expect("an argument is text"))))
        .current_dir(&tree.root)
        .env_clear()
        .envs(environment(row))
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(stderr)
        .spawn()
        .expect("the tool starts");
    let begun = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().expect("the start is waited for") {
            break status;
        }
        if begun.elapsed() > LIMIT {
            let killed = child.kill();
            let ended = child.wait();
            panic!(
                "{}: the tool ran past {LIMIT:?}: {killed:?}, {ended:?}",
                text_of(row, "id")
            );
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let code = status.code().and_then(|code| u8::try_from(code).ok());
    Outcome {
        stdout: read(out.as_deref()),
        stderr: read(err.as_deref()),
        exit: code.unwrap_or_else(|| panic!("{}: the tool ended by {status}", text_of(row, "id"))),
    }
}

/// `listed_locales` gives the names `locale -a` prints, and none where the program does not
/// start or fails.
fn listed_locales() -> Vec<String> {
    let listed = Command::new("locale").arg("-a").output();
    let Ok(listed) = listed else {
        return Vec::new();
    };
    if !listed.status.success() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&listed.stdout);
    text.lines().map(str::to_owned).collect()
}

fn eligible(row: &Object, locales: &[String]) -> bool {
    let start = row.get("start").and_then(object).expect("a row's start");
    let named = start.get("locale").and_then(string);
    let archive = match whole(row, "locale_archive") {
        None => true,
        Some(size) => fs::metadata(ARCHIVE).is_ok_and(|held| held.len() == size),
    };
    archive && named.is_none_or(|name| locales.iter().any(|listed| listed == name))
}

fn conditional(row: &Object) -> bool {
    let start = row.get("start").and_then(object).expect("a row's start");
    start.get("locale_archive").is_some() || start.get("locale").is_some()
}

/// `unframed` gives `recorded` without the frame lines of each traceback in it: a line that
/// starts `  File "`, and the line behind it where that line starts with four spaces, the
/// frame's source line.
fn unframed(recorded: &str) -> String {
    let mut kept = String::new();
    let mut framed = false;
    for line in recorded.split_inclusive('\n') {
        let source = framed && line.starts_with("    ");
        framed = line.starts_with("  File \"");
        if !framed && !source {
            kept.push_str(line);
        }
    }
    kept
}

/// `owed` gives the row whose result the tool owes for `row`: `row` itself, or, for a row whose
/// `start` holds `exhausts`, `row` with the standard output, the standard error, the exit and
/// the receipt of the row [`faulted`] gives, or, for a row whose `start` holds
/// `exhausts_hashing`, with those of the row [`unhashed`] gives. A row with `exhausts` records
/// a limit under which the tool exhausts memory during the decision, a row with
/// `exhausts_at_the_ledger` a limit under which it does so ahead of the ledger's row, and a row
/// with `exhausts_hashing` a limit under which the tool exhausts memory while it hashes the
/// judges' sources at the start. The tool owes the script's result for the stage in which the
/// tool exhausts, whatever the script gave under the row's own limit.
fn owed(document: &Document, row: &Object) -> Object {
    let start = row.get("start").and_then(object).expect("a row's start");
    let form = if start.get("exhausts").is_some() {
        faulted(document, row, false)
    } else if start.get("exhausts_at_the_ledger").is_some() {
        faulted(document, row, true)
    } else if start.get("exhausts_hashing").is_some() {
        unhashed(document, row)
    } else {
        return row.clone();
    };
    let mut owed = row.clone();
    for key in ["stdout", "stderr", "exit", "written"] {
        let value = form.get(key).expect("a row holds each part of its result");
        owed.insert(key, value.clone());
    }
    owed
}

/// `faulted` gives the row of `document` that records the script's result for a `MemoryError`
/// during the decision for `row`'s command: the row with the tool, the arguments, the
/// environment and planted `integers` of `row` and with `: invalid: judge fault: MemoryError: `
/// in a standard output, exit 2 and a receipt, and, with `unread`, a receipt whose `rows` holds
/// no row, the fault ahead of the ledger's row.
///
/// # Panics
///
/// `faulted` panics where `document` holds no such row.
fn faulted<'a>(document: &'a Document, row: &Object, unread: bool) -> &'a Object {
    let plant = |row: &Object| {
        let start = row.get("start").and_then(object).expect("a row's start");
        start.get("integers").cloned()
    };
    let same = |other: &Object| {
        let command = ["tool", "args", "env"];
        command.iter().all(|key| other.get(key) == row.get(key)) && plant(other) == plant(row)
    };
    let fault = |other: &Object| {
        text_of(other, "stdout").contains(": invalid: judge fault: MemoryError: ")
            && matches!(other.get("exit"), Some(Value::Integer(code)) if code.to_string() == "2")
            && !items_of(other, "written").is_empty()
    };
    let bare = |other: &Object| {
        let texts = items_of(other, "written").iter().filter_map(object);
        let mut texts = texts.filter_map(|entry| entry.get("text").and_then(string));
        texts.any(|text| text.contains("\"rows\": {}"))
    };
    let mut rows = document.rows();
    let found = rows.find(|other| same(other) && fault(other) && (!unread || bare(other)));
    found.unwrap_or_else(|| panic!("{}: no row holds its fault", text_of(row, "id")))
}

/// `unhashed` gives the row of `document` that records the script's result for a `MemoryError`
/// while it hashes the judge's sources at the start of `row`'s command: the row with the tool,
/// the arguments and the environment of `row`, with ordinary output streams, with a traceback
/// that names the frame `in sources` and ends with `MemoryError`, with exit 1 and no receipt.
///
/// # Panics
///
/// `unhashed` panics where `document` holds no such row.
fn unhashed<'a>(document: &'a Document, row: &Object) -> &'a Object {
    let same = |other: &Object| {
        let command = ["tool", "args", "env"];
        let start = other.get("start").and_then(object).expect("a row's start");
        let plain = ["stdout", "stderr", "integers"];
        command.iter().all(|key| other.get(key) == row.get(key))
            && plain.iter().all(|key| start.get(key).is_none())
    };
    let traced = |other: &Object| {
        let stderr = text_of(other, "stderr");
        stderr.contains(", in sources\n")
            && stderr.ends_with("\nMemoryError\n")
            && matches!(other.get("exit"), Some(Value::Integer(code)) if code.to_string() == "1")
            && items_of(other, "written").is_empty()
    };
    let found = document.rows().find(|other| same(other) && traced(other));
    found.unwrap_or_else(|| panic!("{}: no row holds its traceback", text_of(row, "id")))
}

fn differences(document: &Document, row: &Object, since: &str) -> Vec<String> {
    let owed = owed(document, row);
    let tree = Tree::build(document, row);
    tree.sources("chaos_judges");
    planted(&tree, row);
    let before = snapshot(&tree.root);
    let adapt = |row: &Object, part: Part<'_>, recorded: String, gave: &[u8]| match part {
        Part::File(_) => receipt(row, tool_of(row), &recorded, gave, since),
        Part::Stderr => Ok(unframed(&recorded)),
        Part::Stdout => Ok(recorded),
    };
    started(&tree, row).differs(&tree, &before, &owed, &adapt)
}

/// `replay` takes the rows for which [`conditional`] gives `conditional_rows`, starts each
/// that is [`eligible`] and gives the ids of the rows it started and of the rows it left.
///
/// # Panics
///
/// `replay` panics with each started row that differs and its differences.
fn replay(conditional_rows: bool) -> (Vec<String>, Vec<String>) {
    let (document, _) = document(NAME);
    let since = now();
    let locales = listed_locales();
    let rows = document
        .rows()
        .filter(|row| conditional(row) == conditional_rows);
    let (mut ran, mut left) = (Vec::new(), Vec::new());
    let mut faults = Vec::new();
    for row in rows {
        let id = text_of(row, "id").to_owned();
        if !eligible(row, &locales) {
            left.push(id);
            continue;
        }
        let found = differences(&document, row, &since);
        if !found.is_empty() {
            faults.push(format!("{id}: {}", found.join("; ")));
        }
        ran.push(id);
    }
    assert!(
        faults.is_empty(),
        "{} rows differ\n{}",
        faults.len(),
        faults.join("\n")
    );
    (ran, left)
}

#[test]
fn each_judge_tool_gives_each_recorded_row_under_its_address_space_limit() {
    let (ran, left) = replay(false);
    assert_eq!((ran.len(), left.len()), (UNCONDITIONAL, 0));
}

#[test]
fn each_judge_tool_gives_each_row_recorded_under_the_recorder_s_locales() {
    let (ran, left) = replay(true);
    assert_eq!(ran.len() + left.len(), CONDITIONAL);
    for id in &ran {
        println!("ran: {id}");
    }
    for id in &left {
        println!("left, its locale archive or its locale is not the recorder's: {id}");
    }
    println!("{} of {CONDITIONAL} conditional rows ran", ran.len());
}

#[test]
fn one_command_is_refused_under_one_limit_and_held_under_another() {
    let (document, rows) = document(NAME);
    assert_eq!(document.rows().count(), rows);
    let same = |left: &Object, right: &Object| {
        ["tool", "args", "env"]
            .iter()
            .all(|key| left.get(key) == right.get(key))
    };
    let exit = |row: &Object| match row.get("exit") {
        Some(Value::Integer(code)) => code.to_string(),
        other => panic!("a row's exit is an integer: {other:?}"),
    };
    let refused = document.rows().filter(|row| {
        exit(row) == "2" && text_of(row, "stdout").contains(": invalid: judge fault: MemoryError: ")
    });
    let pairs = refused
        .filter(|refused| {
            document
                .rows()
                .any(|held| same(held, refused) && exit(held) == "0")
        })
        .count();
    assert_eq!(pairs, 19);
}

#[test]
fn an_altered_line_and_an_altered_exit_make_the_limit_replay_fail() {
    let (document, _) = document(NAME);
    let since = now();
    let locales = listed_locales();
    let row = document
        .rows()
        .find(|row| eligible(row, &locales) && !items_of(row, "written").is_empty())
        .expect("the file holds a row with a receipt");
    assert_eq!(differences(&document, row, &since), [""; 0]);
    let line = text_of(row, "stdout").replace(": invalid: ", ": held: ");
    assert_ne!(line, text_of(row, "stdout"));
    let found = differences(&document, &with_text(row, "stdout", &line), &since);
    assert!(
        found.iter().any(|one| one.starts_with("stdout: ")),
        "{found:?}"
    );
    let found = differences(&document, &with_exit(row, 0), &since);
    assert!(
        found.iter().any(|one| one.starts_with("exit: ")),
        "{found:?}"
    );
    let mut bare = row.clone();
    bare.insert("written", Value::Array(Vec::new()));
    let found = differences(&document, &bare, &since);
    assert!(
        found.iter().any(|one| one.contains("the row records none")),
        "{found:?}"
    );
}

#[test]
fn each_row_holds_the_script_s_result_and_no_other() {
    let (document, _) = document(NAME);
    let other: Vec<&str> = document
        .rows()
        .filter(|row| row.get("kept").is_some())
        .map(|row| text_of(row, "id"))
        .collect();
    assert_eq!(other, [""; 0]);
}

#[test]
fn a_recorded_traceback_loses_its_frame_lines_and_keeps_every_other_line() {
    let recorded = "Error processing line 1 of a.pth:\n\nFatal Python error: init\n\
                    Traceback (most recent call last):\n  File \"a.py\", line 1, in <module>\n    \
                    main()\n  File \"<frozen x>\", line 2, in f\nOSError: [Errno 12] no\n\n\
                    During handling of the above exception, another exception occurred:\n\n\
                    Traceback (most recent call last):\n  File \"b.py\", line 3, in g\n    \
                    data = file.read(bound + 1)\nMemoryError\n";
    let kept = "Error processing line 1 of a.pth:\n\nFatal Python error: init\n\
                Traceback (most recent call last):\nOSError: [Errno 12] no\n\n\
                During handling of the above exception, another exception occurred:\n\n\
                Traceback (most recent call last):\nMemoryError\n";
    assert_eq!(unframed(recorded), kept);
    let line = "ks-row: cannot report the verdict: MemoryError\n";
    assert_eq!(unframed(line), line);
}
