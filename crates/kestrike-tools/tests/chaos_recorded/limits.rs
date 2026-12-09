//! For each eligible row of `judges_limit_command_recorded.json`, the replay starts the built
//! judge tool
//! as `<binary> <tree> <tool> <arguments>` from the tree's top under the address space limit the
//! row's `start` names in kibibytes, and compares standard output, standard error, the exit
//! status and the receipt with what the frozen script gave under the same limit.
//!
//! The script's interpreter sets its character-type locale at its start, and the C library maps
//! the host's locale archive for a locale it finds there. A row whose `start` names
//! `locale_archive` holds a result that rests on that mapping: the recorder's archive has the
//! size the member names. Such a row is eligible where the host's archive has that size.
//! Each other row starts under `LC_ALL=C`, or under a limit below the recorder's archive, and
//! is eligible on every host.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, File};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::json::{Object, Value};

use super::command::{ENVIRONMENT, TOOLS};
use super::judges::{now, receipt};
use super::support::{
    Document, Outcome, Part, Tree, document, items_of, object, snapshot, string, text_of,
    with_exit, with_text,
};
use crate::scratch_support::executable_on;

const NAME: &str = "judges_limit_command_recorded.json";

/// The locale archive the C library maps on a host that holds one.
const ARCHIVE: &str = "/usr/lib/locale/locale-archive";

/// The replay treats a tool still running after 120 seconds as hung.
const LIMIT: Duration = Duration::from_secs(120);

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
/// limit, which a shell sets ahead of the binary, with the null device as standard input and
/// both output streams in files beside the tree. `started` kills a tool that runs past [`LIMIT`],
/// waits for it and panics, and panics where a signal ends the tool.
fn started(tree: &Tree, row: &Object) -> Outcome {
    assert_eq!(row.get("cwd").and_then(string), Some("<scratch>"));
    let search = std::env::var_os("PATH").expect("the test process has a search path");
    let kept = tree.root.parent().expect("a tree stands in its scratch");
    let stream = |name: &str| {
        let path = kept.join(name);
        let file = File::create_new(&path).expect("a stream's file is made");
        (path, file)
    };
    let ((out, stdout), (err, stderr)) = (stream("stdout"), stream("stderr"));
    let limit = whole(row, "address_space").expect("a row names its address space limit");
    let script = format!("ulimit -v {limit} && exec \"$@\"");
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
        stdout: fs::read(out).expect("standard output reads"),
        stderr: fs::read(err).expect("standard error reads"),
        exit: code.unwrap_or_else(|| panic!("{}: the tool ended by {status}", text_of(row, "id"))),
    }
}

fn eligible(row: &Object) -> bool {
    match whole(row, "locale_archive") {
        None => true,
        Some(size) => fs::metadata(ARCHIVE).is_ok_and(|held| held.len() == size),
    }
}

fn differences(document: &Document, row: &Object, since: &str) -> Vec<String> {
    let tree = Tree::build(document, row);
    tree.sources("chaos_judges");
    let before = snapshot(&tree.root);
    let adapt = |row: &Object, part: Part<'_>, recorded: String, gave: &[u8]| match part {
        Part::File(_) => receipt(row, tool_of(row), &recorded, gave, since),
        Part::Stdout | Part::Stderr => Ok(recorded),
    };
    started(&tree, row).differs(&tree, &before, row, &adapt)
}

fn replay(archive: bool) -> (usize, usize) {
    let (document, _) = document(NAME);
    let since = now();
    let rows = document
        .rows()
        .filter(|row| whole(row, "locale_archive").is_some() == archive);
    let (mut listed, mut ran) = (0, 0);
    let mut faults = Vec::new();
    for row in rows {
        listed += 1;
        if !eligible(row) {
            continue;
        }
        ran += 1;
        let found = differences(&document, row, &since);
        if !found.is_empty() {
            faults.push(format!("{}: {}", text_of(row, "id"), found.join("; ")));
        }
    }
    assert!(
        faults.is_empty(),
        "{} rows differ\n{}",
        faults.len(),
        faults.join("\n")
    );
    (listed, ran)
}

#[test]
fn each_judge_tool_gives_each_recorded_row_under_its_address_space_limit() {
    assert_eq!(replay(false), (27, 27));
}

#[test]
fn each_judge_tool_gives_each_row_recorded_under_the_recorder_s_locale_archive() {
    let (listed, ran) = replay(true);
    assert_eq!(listed, 6);
    assert!(ran == 0 || ran == listed);
    println!("{ran} of {listed} rows ran: the others rest on a locale archive of another size");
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
    assert_eq!(pairs, 15);
}

#[test]
fn an_altered_line_and_an_altered_exit_make_the_limit_replay_fail() {
    let (document, _) = document(NAME);
    let since = now();
    let row = document
        .rows()
        .find(|row| eligible(row) && !items_of(row, "written").is_empty())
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
