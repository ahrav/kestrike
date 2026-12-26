//! `harness_stopper_recorded.json` holds calls of `Stopper.run` of `chaos/harness/run_scenario.py`
//! made directly by the recorder, including calls with an empty or a one-word argument vector and
//! calls under an ignored SIGCHLD. The recorder loaded the frozen script under `python3 -I -B`
//! with the row's tree as the working directory and called `Stopper(deadline_s).run` for each
//! name of the row's `names` in turn, with the capture files `<name>.out` and `<name>.err` in the
//! row's tree.
//!
//! A row's standard output holds `returned <exit>` for each call that returned, `late <bool>`
//! where the row holds `pause_ms`, and `deadline_fired <bool>`. An exception ends the calls:
//! standard error holds its class and its words, and the exit is 1.
//!
//! The replay calls `chaos_harness::Stopper::run` with the same vector, variables and files and
//! formats results, faults and deadline checks as the recorder does. A row that names `sigchld`
//! or `cpu` runs in a second start of this test executable: `sigchld` starts it with SIGCHLD
//! ignored, and `cpu` confines the starter and its child to one processor.
//!
//! Each row holds a rule of a frozen script. A change that departs from such a rule by intent
//! retires the affected rows and records the reason for each retirement.

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::{MetadataExt as _, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use kestrike_tools::chaos_harness::Stopper;
use kestrike_tools::environ::Environ;
use kestrike_tools::json::{Object, Value};
use kestrike_tools::process::Interrupt;

use super::roots::CAPTURED;
use super::support::{
    Outcome, PLACE, Tree, created, document, items_of, object, regular, replayed, string, text_of,
    unruled,
};
use crate::pre_push_checks::push::fresh;
use crate::restart::{Start as Token, started_again};
use crate::scratch_support::scratch_root;

const FILE: &str = "harness_stopper_recorded.json";

/// The variable that names the token's directory to the process that runs one row.
const ROLE: &str = "KESTRIKE_CHAOS_RECORDED_STOPPER_ROW";

/// The case a second start of this test executable runs for one row.
const CASE: &str = "chaos_recorded::stopper::the_stopper_gives_each_recorded_call";

/// The variables the recorder gave each command.
const ENVIRONMENT: [(&str, &str); 2] = [("LC_ALL", "C.UTF-8"), ("PATH", "/usr/bin:/bin")];

fn count(row: &Object, key: &str) -> Option<u64> {
    match row.get(key)? {
        Value::Integer(count) => Some(count.to_string().parse().expect("a count fits u64")),
        other => panic!("{key} is an integer: {other:?}"),
    }
}

fn truth(held: bool) -> &'static str {
    if held { "True" } else { "False" }
}

/// `called` makes the row's calls of `Stopper::run` from this process with the capture files
/// under `root`, and gives the recorder's lines for what they returned.
fn called(root: &Path, row: &Object) -> Outcome {
    let place = root.to_str().expect("the scratch path is UTF-8");
    let argv: Vec<OsString> = items_of(row, "args")
        .iter()
        .map(|word| OsString::from(string(word).expect("a word is text").replace(PLACE, place)))
        .collect();
    let environ: Environ = ENVIRONMENT
        .iter()
        .map(|(name, value)| (OsString::from(name), OsString::from(value)))
        .collect();
    let Some(Value::Integer(deadline)) = row.get("deadline_s") else {
        panic!("a row names its deadline");
    };
    let interrupt = Interrupt::new();
    let mut stopper = Stopper::new(&interrupt, deadline);
    let (mut stdout, mut stderr, mut exit) = (String::new(), String::new(), 0);
    for name in items_of(row, "names") {
        let name = string(name).expect("a name is text");
        let (out, err) = (
            root.join(format!("{name}.out")),
            root.join(format!("{name}.err")),
        );
        match stopper.run(&argv, &environ, root, &out, &err) {
            Ok(Some(code)) => stdout.push_str(&format!("returned {code}\n")),
            Ok(None) => stdout.push_str("returned None\n"),
            Err(fault) => {
                stderr.push_str(&format!("{}\n", fault.shown()));
                exit = 1;
                break;
            }
        }
    }
    if let Some(pause) = count(row, "pause_ms") {
        std::thread::sleep(Duration::from_millis(pause));
        stdout.push_str(&format!("late {}\n", truth(stopper.late())));
    }
    stdout.push_str(&format!(
        "deadline_fired {}\n",
        truth(stopper.deadline_fired())
    ));
    Outcome {
        stdout: stdout.into_bytes(),
        stderr: stderr.into_bytes(),
        exit,
    }
}

/// `process` starts this test executable again on [`CASE`] through `env`, with SIGCHLD ignored
/// where the row's `sigchld` is `ignored` and at its default action where the row holds none.
/// The started process makes the row's calls and writes both streams and the exit into the
/// token's directory.
fn process(root: &Path, row: &Object) -> Outcome {
    let own = std::env::current_exe().expect("the test executable");
    let action = match row.get("sigchld").map(string) {
        Some(Some("ignored")) => "--ignore-signal=CHLD",
        None => "--default-signal=CHLD",
        Some(other) => panic!("{other:?} is no action of SIGCHLD a row names"),
    };
    let mut command = Command::new("/usr/bin/env");
    command
        .arg(action)
        .arg(own)
        .args(["--exact", CASE, "--test-threads=1"])
        .stdin(Stdio::null());
    let token = Token::of(&mut command, ROLE);
    let place = token.place();
    fs::write(place.join("top"), root.as_os_str().as_encoded_bytes()).expect("the top is written");
    fs::write(place.join("row"), text_of(row, "id")).expect("the row's id is written");
    let ran = command.output().expect("the row's process starts");
    let said = String::from_utf8_lossy(&ran.stdout);
    assert!(
        ran.status.success() && said.contains("test result: ok. 1 passed") && token.taken(),
        "the row's process ended by {}: {said}{}",
        ran.status,
        String::from_utf8_lossy(&ran.stderr)
    );
    left(place).unwrap_or_else(|fault| panic!("the row's process left no {fault}"))
}

/// # Errors
///
/// `left` returns the name of the first file whose read fails, with the read's error. If all
/// three reads succeed but `exit` fails to parse as a decimal `u8`, `left` reports `exit` and
/// its text.
fn left(place: &Path) -> Result<Outcome, String> {
    let read = |name: &str| {
        let bytes = regular(&place.join(name), CAPTURED);
        bytes.map_err(|error| format!("{name}: {error}"))
    };
    let exit = String::from_utf8_lossy(&read("exit")?).into_owned();
    let code = exit.parse::<u8>();
    Ok(Outcome {
        stdout: read("stdout")?,
        stderr: read("stderr")?,
        exit: code.map_err(|_| format!("exit: {exit:?} is no exit code"))?,
    })
}

/// In the started process, `one` binds the calling thread to the first processor of its affinity
/// set when the row holds `cpu`, makes the row's calls and writes their result into `place`.
/// An entry that already stands at `stdout`, `stderr` or `exit` fails the write.
fn one(place: &Path) {
    let top = PathBuf::from(fs::read_to_string(place.join("top")).expect("the top reads"));
    let id = fs::read_to_string(place.join("row")).expect("the row's id reads");
    let (document, _) = document(FILE);
    let row = document.rows().find(|row| text_of(row, "id") == id);
    let row = row.expect("the row stands in the document");
    if row.get("cpu").is_some() {
        // SAFETY: all-zero bytes are a valid `cpu_set_t`, which `sched_getaffinity` overwrites
        // with this thread's set; `one` is a set of that size, and both outlive their calls.
        // `CPU_ISSET` and `CPU_SET` take an index below `CPU_SETSIZE`.
        unsafe {
            let size = std::mem::size_of::<libc::cpu_set_t>();
            let mut all: libc::cpu_set_t = std::mem::zeroed();
            assert_eq!(libc::sched_getaffinity(0, size, &mut all), 0);
            let limit = usize::try_from(libc::CPU_SETSIZE).expect("a set's size");
            let first = (0..limit).find(|cpu| libc::CPU_ISSET(*cpu, &all));
            let mut one: libc::cpu_set_t = std::mem::zeroed();
            libc::CPU_SET(first.expect("the thread runs on a processor"), &mut one);
            assert_eq!(libc::sched_setaffinity(0, size, &one), 0);
        }
    }
    let outcome = called(&top, row);
    let exit = outcome.exit.to_string();
    created(&place.join("stdout"), &outcome.stdout).expect("standard output is written");
    created(&place.join("stderr"), &outcome.stderr).expect("standard error is written");
    created(&place.join("exit"), exit.as_bytes()).expect("the exit is written");
}

/// `ran` makes the row's calls and adds a line to standard error for each capture file whose
/// permission bits differ from the `mode` its `written` entry records.
fn ran(tree: &Tree, row: &Object) -> Outcome {
    let mut outcome = if row.get("sigchld").is_some() || row.get("cpu").is_some() {
        process(&tree.root, row)
    } else {
        called(&tree.root, row)
    };
    for entry in items_of(row, "written").iter().filter_map(object) {
        let (path, owed) = (text_of(entry, "path"), text_of(entry, "mode"));
        let gave = fs::symlink_metadata(tree.below(path)).map_or_else(
            |error| error.to_string(),
            |held| format!("{:o}", held.mode() & 0o7777),
        );
        if gave != owed {
            let line = format!("{path}: owed the mode {owed}, gave {gave}\n");
            outcome.stderr.extend_from_slice(line.as_bytes());
        }
    }
    outcome
}

#[test]
fn the_stopper_gives_each_recorded_call() {
    if let Some(place) = started_again(ROLE) {
        return one(&place);
    }
    let (document, rows) = document(FILE);
    for row in document.rows() {
        assert_eq!(text_of(row, "tool"), "chaos/harness/run_scenario.py");
    }
    assert_eq!(replayed(&document, &ran, &unruled), rows);
}

#[test]
fn a_link_a_flood_or_no_exit_code_in_the_token_s_directory_is_refused_under_its_file_s_name() {
    let parent = fs::canonicalize(scratch_root()).expect("the scratch root resolves");
    let place = fresh(&parent, "chaos-recorded-stopper-");
    let cap = usize::try_from(CAPTURED).expect("the cap fits");
    let flood = vec![b'0'; cap + 1];
    let directory = |name: &str, files: &[(&str, &[u8])]| {
        let at = place.join(name);
        fs::create_dir(&at).expect("a directory of the case is made");
        for (file, data) in files {
            created(&at.join(file), data).expect("a file of the case is made");
        }
        at
    };
    let whole: [(&str, &[u8]); 3] = [
        ("exit", b"7"),
        ("stdout", b"out"),
        ("stderr", &flood[..cap]),
    ];
    let linked: [(&str, &[u8]); 3] = [("exit", b"7"), ("held", b"held"), ("stderr", b"")];
    let flooded: [(&str, &[u8]); 3] = [("exit", b"7"), ("stdout", b""), ("stderr", &flood)];
    let absent: [(&str, &[u8]); 2] = [("stdout", b""), ("stderr", b"")];
    let coded: [(&str, &[u8]); 3] = [("exit", b"256"), ("stdout", b""), ("stderr", b"")];
    let places = [
        directory("whole", &whole),
        directory("linked", &linked),
        directory("flooded", &flooded),
        directory("absent", &absent),
        directory("coded", &coded),
    ];
    symlink("held", places[1].join("stdout")).expect("the link is made");
    let gave = places
        .map(|at| left(&at).map(|outcome| (outcome.exit, outcome.stdout, outcome.stderr.len())));
    fs::remove_dir_all(&place).expect("the scratch directory is removed");
    let looped = std::io::Error::from_raw_os_error(libc::ELOOP);
    let missing = std::io::Error::from_raw_os_error(libc::ENOENT);
    let owed = [
        Ok((7, b"out".to_vec(), cap)),
        Err(format!("stdout: {looped}")),
        Err(format!("stderr: the file holds more than {CAPTURED} bytes")),
        Err(format!("exit: {missing}")),
        Err("exit: \"256\" is no exit code".to_owned()),
    ];
    assert_eq!(gave, owed);
}

#[test]
fn the_row_s_process_writes_the_row_s_result_and_none_through_a_link_in_the_token_s_directory() {
    let (document, _) = document(FILE);
    let id = "an-empty-vector-behind-its-two-capture-files";
    let row = document.rows().find(|row| text_of(row, "id") == id);
    let row = row.expect("the row stands in the document");
    let parent = fs::canonicalize(scratch_root()).expect("the scratch root resolves");
    let written = |link: Option<&str>| {
        let tree = Tree::build(&document, row);
        let place = fresh(&parent, "chaos-recorded-stopper-");
        let top = tree.root.as_os_str().as_encoded_bytes();
        for (name, data) in [("top", top), ("row", id.as_bytes()), ("held", b"kept")] {
            created(&place.join(name), data).expect("a file of the case is made");
        }
        if let Some(name) = link {
            symlink("held", place.join(name)).expect("the link is made");
        }
        let ended = std::panic::catch_unwind(|| one(&place));
        let target = fs::read(place.join("held")).map_err(|error| error.kind());
        let gave = left(&place).map(|gave| (gave.stdout, gave.stderr, gave.exit));
        fs::remove_dir_all(&place).expect("the scratch directory is removed");
        (ended, target, gave)
    };
    let files = [
        ("stdout", "standard output"),
        ("stderr", "standard error"),
        ("exit", "the exit"),
    ];
    for (name, file) in files {
        let (ended, target, _) = written(Some(name));
        let fault = ended.expect_err("the write at the link ends the row's process");
        let said = fault
            .downcast_ref::<String>()
            .expect("the fault holds its words");
        let lead = format!("{file} is written: ");
        assert!(said.starts_with(&lead), "{name}: {said}");
        assert!(said.contains("AlreadyExists"), "{name}: {said}");
        assert_eq!(target, Ok(b"kept".to_vec()), "{name}");
    }
    let (ended, _, gave) = written(None);
    assert!(
        ended.is_ok(),
        "the row's process writes its three new files"
    );
    let owed = (
        b"deadline_fired False\n".to_vec(),
        b"IndexError: list index out of range\n".to_vec(),
        1,
    );
    assert_eq!(gave, Ok(owed));
}
