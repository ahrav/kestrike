//! Each row of `command_recorded.json` holds starts of `scripts/reproduce-test.py`: the arguments, the
//! variables a start adds, the signal a case sends once the attempt hangs, and the exit, both streams and
//! the run directory's files, with the bytes each child wrote. The member `recorded` names the
//! commit, the interpreter's release, the blob of each file the recorder loaded, the recorder's text and
//! the host's `uname` and `cpu`. A run's `library` member specifies the tool's substitutions for the
//! script: pairs of texts that replace recorded ones, and a `run` recorded from another start whose
//! outcome the tool gives for the row's own arguments. A run's `locked` member holds the pair that puts
//! `--locked` in the record's build command, which the tool's two Cargo starts take.
//!
//! Each row runs in a state of its own: the stand-ins of [`super::standins`] play Cargo and `rustc`, and
//! [`super::attempts`] simulates each test executable. The case calls [`reproduce`] with two writers
//! and compares the tool's results with the row: exit status, both streams and the run directory's
//! names and bytes, with the clock members of each attempt's entry read as `<clock>`.

use std::cell::Cell;
use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::thread;
use std::time::Duration;

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::process::Interrupt;
use kestrike_tools::test_run::{Process, reproduce};
use kestrike_tools::text::Text;
use sha2::{Digest, Sha256};

use super::attempts::{GRANDCHILD, STATE, wrapper};
use super::fixture::{self, FALLBACK, State};
use super::recorded::{array, object, string};
use super::standins::raw;
use super::support::{Carried, ends, guide, names_in, watched_by};
use crate::pre_push_checks::push::fresh;
use crate::restart::{bounded, executable, shell_word};
use crate::scratch_support::scratch_root;

static DOCUMENT: LazyLock<Object> = LazyLock::new(|| {
    let text = include_str!("../../src/test_run/command_recorded.json");
    match json::parse(text).expect("the document is JSON") {
        Value::Object(document) => document,
        other => panic!("the document is an object, not {other:?}"),
    }
});

/// The [`super::attempts`] role and its grandchild carry the state's path in these variables.
const ATTEMPTS: Carried = Carried {
    leader: STATE,
    grandchild: GRANDCHILD,
};

/// Recorded builds use these names for test executables.
const EXECUTABLES: [&str; 4] = ["kestrike", "store_history", "other_suite", "\u{e9}"];

fn recorded() -> &'static Object {
    object(DOCUMENT.get("recorded"))
}

fn rows() -> impl Iterator<Item = &'static Object> {
    array(DOCUMENT.get("rows"))
        .iter()
        .map(|row| object(Some(row)))
}

fn row_named(name: &str) -> &'static Object {
    rows()
        .find(|row| string(row.get("name")) == name)
        .unwrap_or_else(|| panic!("the row {name} is recorded"))
}

fn words(value: Option<&Value>) -> Vec<String> {
    array(value).iter().map(|word| string(Some(word))).collect()
}

fn state_of(row: &Object) -> (State, String) {
    let state = State::new(row, &[]);
    fs::create_dir(state.path.join("attempt-starts")).expect("the starts directory is made");
    let text = wrapper(&state.path);
    for name in EXECUTABLES {
        executable(&state.path.join(name), &text);
    }
    let digest: String = Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    (state, digest)
}

/// `Expected` derives the expected output from `library.run` when present and from the supplied run
/// otherwise; `digest` holds the wrapper's SHA-256.
struct Expected<'a> {
    state: &'a State,
    source: &'a Object,
    pairs: Vec<(String, String)>,
    locked: Vec<(String, String)>,
    digest: &'a str,
}

fn pairs(state: &State, value: Option<&Value>) -> Vec<(String, String)> {
    let Some(value) = value else {
        return Vec::new();
    };
    array(Some(value))
        .iter()
        .map(|pair| match array(Some(pair)) {
            [from, to] => (
                state.marked(&string(Some(from))),
                state.marked(&string(Some(to))),
            ),
            other => panic!("a replacement is a pair, not {other:?}"),
        })
        .collect()
}

impl<'a> Expected<'a> {
    fn of(state: &'a State, run: &'a Object, digest: &'a str) -> Self {
        let library = run.get("library").map(|library| object(Some(library)));
        let source = library
            .and_then(|library| library.get("run").or_else(|| library.get("outcome")))
            .map_or(run, |twin| object(Some(twin)));
        Self {
            state,
            source,
            pairs: pairs(state, library.and_then(|library| library.get("replace"))),
            locked: pairs(state, source.get("locked")),
            digest,
        }
    }

    fn text(&self, recorded: &str, locked: bool) -> String {
        let mut text = self.state.marked(recorded);
        let applied = self.locked.iter().filter(|_| locked);
        for (from, to) in self.pairs.iter().chain(applied) {
            text = text.replace(from, to);
        }
        text.replace("<executable-sha256>", self.digest)
    }

    fn member(&self, key: &str) -> String {
        self.text(&string(self.source.get(key)), true)
    }

    fn exit(&self) -> u8 {
        match self.source.get("exit") {
            Some(Value::Integer(code)) => code.to_string().parse().expect("an exit is a byte"),
            other => panic!("an exit is an integer, not {other:?}"),
        }
    }

    fn bytes(&self, value: &Value) -> Vec<u8> {
        match object(Some(value)).get("text") {
            Some(text) => self.text(&string(Some(text)), true).into_bytes(),
            None => raw(value, &self.state.path),
        }
    }

    /// `answers` writes `replay.json` and `answers.json` from the source's `replay` and `answers`
    /// objects. The tool passes `--locked` to Cargo for `metadata` and the build, so the stand-ins
    /// expect the word in both calls.
    fn answers(&self) {
        let mut replay = self
            .source
            .get("replay")
            .map_or_else(Object::new, |replay| object(Some(replay)).clone());
        if let Some(Value::Object(metadata)) = replay.get_mut("metadata") {
            let argv = ["metadata", "--format-version", "1", "--locked"];
            metadata.insert("argv", strings(&argv));
        }
        if let Some(Value::Object(build)) = replay.get_mut("build") {
            let mut argv = words(build.get("argv"));
            let at = argv.iter().position(|word| word == "--no-run");
            argv.insert(
                at.expect("the build passes --no-run"),
                "--locked".to_owned(),
            );
            let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
            build.insert("argv", strings(&argv));
        }
        let calls = self
            .source
            .get("answers")
            .map_or_else(Object::new, |calls| object(Some(calls)).clone());
        for (name, value) in [("replay.json", replay), ("answers.json", calls)] {
            let text = self.text(&json::text(&Value::Object(value)), false);
            fs::write(self.state.path.join(name), text).expect("the answers are written");
        }
    }
}

fn strings(words: &[&str]) -> Value {
    Value::Array(
        words
            .iter()
            .map(|word| Value::String(Text::from(*word)))
            .collect(),
    )
}

fn clocked(text: &str) -> String {
    static CLOCK: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r#""(started|seconds)": [0-9.e+-]+"#).expect("the pattern compiles")
    });
    CLOCK.replace_all(text, r#""$1": <clock>"#).into_owned()
}

/// What one call of [`reproduce`] gave: its exit, both streams, and how often it called `quiet`.
struct Ended {
    exit: u8,
    stdout: String,
    stderr: String,
    quieted: usize,
}

/// `started` calls [`reproduce`] with `args` in the state's environment and `interrupt`.
fn started(state: &State, run: &Object, args: &[OsString], interrupt: &Interrupt) -> Ended {
    let environ = state.environ(run.get("environment"));
    let quieted = Cell::new(0);
    let quiet = || {
        quieted.set(quieted.get() + 1);
        Ok(())
    };
    let uname = string(recorded().get("uname"));
    let cpu = string(recorded().get("cpu"));
    let host = || Ok(fixture::host(&uname, &cpu));
    let fallback = || Text::from(FALLBACK);
    let process = Process {
        environ: &environ,
        interrupt,
        quiet: &quiet,
        fallback: &fallback,
        host: &host,
        below: &|| None,
    };
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let exit = reproduce(args, &process, &mut stdout, &mut stderr);
    Ended {
        exit,
        stdout: String::from_utf8(stdout).expect("standard output is UTF-8"),
        stderr: String::from_utf8(stderr).expect("standard error is UTF-8"),
        quieted: quieted.get(),
    }
}

/// `argv` reads each recorded word's surrogate escape of a byte as that byte and each `<state>` as
/// the state's path.
fn argv(state: &State, run: &Object) -> Vec<OsString> {
    let path = state.path.as_os_str().as_bytes();
    array(run.get("argv"))
        .iter()
        .map(|word| {
            let Value::String(word) = word else {
                panic!("a word is a text, not {word:?}");
            };
            let bytes = word.to_os().expect("a recorded word encodes").into_vec();
            let mut out = Vec::with_capacity(bytes.len());
            let mut rest = bytes.as_slice();
            while let Some(at) = rest.windows(7).position(|window| window == b"<state>") {
                out.extend_from_slice(&rest[..at]);
                out.extend_from_slice(path);
                rest = &rest[at + 7..];
            }
            out.extend_from_slice(rest);
            OsString::from_vec(out)
        })
        .collect()
}

fn listed(artifacts: &Path) -> Vec<String> {
    if artifacts.is_dir() {
        names_in(artifacts)
    } else {
        Vec::new()
    }
}

fn signal_of(run: &Object) -> Option<i32> {
    let named = run.get("signal")?;
    Some(match string(Some(named)).as_str() {
        "TERM" => libc::SIGTERM,
        "HUP" => libc::SIGHUP,
        other => panic!("no signal {other}"),
    })
}

/// `refused_words` returns the argument error message when the last line of the recorded `stderr`
/// starts with `reproduce-test.py: error: `, read through `expected` with its markers expanded
/// and its unlocked replacement pairs applied, and `None` otherwise.
fn refused_words(run: &Object, expected: &Expected<'_>) -> Option<String> {
    let stderr = string(run.get("stderr"));
    let line = stderr.lines().last()?;
    let words = line.strip_prefix("reproduce-test.py: error: ")?;
    Some(expected.text(words, false))
}

/// `replayed` starts the tool for each run of `row` in one state, in order, and holds each start to
/// the run's recorded outcome.
fn replayed(row: &Object) {
    let name = string(row.get("name"));
    let (state, digest) = state_of(row);
    let artifacts = state.path.join("artifacts");
    for (index, run) in array(row.get("runs")).iter().enumerate() {
        let run = object(Some(run));
        let label = format!("{name}: run {index}");
        let expected = Expected::of(&state, run, &digest);
        for left in [
            "runs.txt",
            "lists.txt",
            "leader.pid",
            "grandchild.pid",
            "leader.term",
        ] {
            let _ = fs::remove_file(state.path.join(left));
        }
        expected.answers();
        let args = argv(&state, run);
        let before = listed(&artifacts);
        let interrupt = Interrupt::new();
        let ended = match signal_of(run) {
            None => started(&state, run, &args, &interrupt),
            Some(signal) => thread::scope(|scope| {
                let watcher =
                    scope.spawn(|| watched_by(&state.path, &interrupt, signal, &ATTEMPTS));
                let ended = started(&state, run, &args, &interrupt);
                let (leader, grandchild, _) = watcher
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
                assert_eq!(interrupt.deliveries(), 1, "{label}: one signal");
                assert!(leader.ended(), "{label}: the attempt has ended");
                assert!(ends(&grandchild), "{label}: the grandchild is gone");
                ended
            }),
        };
        let made: Vec<String> = listed(&artifacts)
            .into_iter()
            .filter(|entry| !before.contains(entry))
            .collect();
        if let Some(message) = refused_words(run, &expected) {
            assert_eq!(ended.exit, 2, "{label}");
            assert_eq!(ended.stdout, "", "{label}");
            assert!(
                ended.stderr.starts_with("usage: reproduce-test [-h] "),
                "{label}"
            );
            let line = format!("\nreproduce-test: error: {message}\n");
            assert!(ended.stderr.ends_with(&line), "{label}: {}", ended.stderr);
            assert_eq!((made, ended.quieted), (Vec::new(), 0), "{label}");
            continue;
        }
        if words(run.get("argv")) == ["-h"] {
            assert_eq!((ended.exit, ended.stderr.as_str()), (0, ""), "{label}");
            assert!(
                ended.stdout.starts_with("usage: reproduce-test [-h] "),
                "{label}"
            );
            assert!(
                ended
                    .stdout
                    .contains(include_str!("../../src/test_run/help.md"))
            );
            continue;
        }
        let failed = fs::read_to_string(state.path.join("standin.failed")).unwrap_or_default();
        assert_eq!(
            ended.exit,
            expected.exit(),
            "{label}: {}{failed}",
            ended.stdout
        );
        assert_eq!(ended.stdout, expected.member("stdout"), "{label}");
        assert_eq!(ended.stderr, expected.member("stderr"), "{label}");
        assert_eq!(ended.quieted, 1, "{label}: quiet ahead of the ending");
        let Some(Value::String(dir)) = expected.source.get("dir") else {
            assert_eq!(made, Vec::<String>::new(), "{label}: no directory");
            continue;
        };
        let dir = state.marked(&dir.to_string());
        assert_eq!(made, std::slice::from_ref(&dir), "{label}");
        let files = object(expected.source.get("files"));
        let names: Vec<String> = files.iter().map(|(file, _)| file.to_string()).collect();
        assert_eq!(names_in(&artifacts.join(&dir)), names, "{label}");
        for (file, value) in files.iter() {
            let file = file.to_string();
            let bytes = fs::read(artifacts.join(&dir).join(&file)).expect("a file is read");
            let bytes = if file == "artifact.json" {
                clocked(&String::from_utf8(bytes).expect("the record is UTF-8")).into_bytes()
            } else {
                bytes
            };
            let wanted = expected.bytes(value);
            let wanted = if file == "artifact.json" {
                fixture::published(&String::from_utf8_lossy(&wanted)).into_bytes()
            } else {
                wanted
            };
            assert_eq!(
                String::from_utf8_lossy(&bytes),
                String::from_utf8_lossy(&wanted),
                "{label}: {file}"
            );
        }
    }
}

/// `replayed_all` replays each named row in a thread of its own and fails with the rows that fail.
fn replayed_all(names: &[&str]) {
    let failed: Vec<&str> = thread::scope(|scope| {
        let started: Vec<_> = names
            .iter()
            .map(|name| (*name, scope.spawn(|| replayed(row_named(name)))))
            .collect();
        started
            .into_iter()
            .filter_map(|(name, done)| done.join().is_err().then_some(name))
            .collect()
    });
    assert!(failed.is_empty(), "the rows that fail: {failed:?}");
}

const CLEAN: [&str; 3] = [
    "one build, three clean attempts and the record's members",
    "the record's key carries the CI run attempt",
    "a run that names no run ID",
];

#[test]
fn a_run_builds_once_and_stops_exactly_at_n_clean_attempts() {
    replayed_all(&CLEAN);
}

const SELECTIONS: [&str; 4] = [
    "no listed line for the ID",
    "two listed lines for the ID",
    "two ignored lines for the ID",
    "the build names an executable that is absent",
];

#[test]
fn a_selection_that_names_no_one_test_is_rejected_before_any_attempt() {
    replayed_all(&SELECTIONS);
}

const CHECKS: [&str; 8] = [
    "a doc-test ID",
    "no attempt",
    "a watchdog of zero",
    "a watchdog of nan",
    "a watchdog of inf",
    "a negative attempts value",
    "a watchdog of infinity in capitals",
    "a negative watchdog",
];

#[test]
fn the_checks_ahead_of_open_reject_with_no_directory() {
    replayed_all(&CHECKS);
}

const FAULTS: [&str; 3] = [
    "a Cargo that cannot start",
    "an artifacts entry that is a file",
    "a lane that holds a byte that is no UTF-8",
];

#[test]
fn a_fault_ends_the_run_as_rejected_input_with_its_words() {
    replayed_all(&FAULTS);
}

const FIRST_FAILURE: [&str; 1] =
    ["the first failure stops the run and a later pass keeps its evidence"];

#[test]
fn the_first_failure_stops_the_run_and_a_later_pass_keeps_its_evidence() {
    replayed_all(&FIRST_FAILURE);
}

const CODES: [&str; 5] = [
    "a build failure",
    "a cargo metadata that exits 3",
    "an attempt that dies of a signal",
    "an attempt past its watchdog",
    "an attempt past its watchdog that outlives SIGTERM",
];

#[test]
fn a_build_failure_a_crash_and_a_watchdog_expiry_have_their_own_codes() {
    replayed_all(&CODES);
}

const SIGNALS: [&str; 2] = [
    "an interruption stops the attempt and keeps its record",
    "a hangup stops the attempt and keeps its record",
];

#[test]
fn a_signal_stops_the_attempt_s_group_and_keeps_its_record() {
    replayed_all(&SIGNALS);
}

const REFUSALS: [&str; 9] = [
    "no argument",
    "the attempts alone missing",
    "an option of the quarantine lane",
    "the help",
    "an attempts value that int refuses",
    "a watchdog value that float refuses",
    "a value given to the release flag",
    "an option with no value",
    "a prefix that two options share",
];

#[test]
fn an_argument_refusal_writes_the_reader_s_words_and_makes_no_directory() {
    replayed_all(&REFUSALS);
}

const FORMS: [&str; 10] = [
    "a unique prefix of each option",
    "each value joined to its option",
    "the last of a repeated option",
    "an attempts value with a sign and padding",
    "an attempts value with an underscore",
    "an attempts value of a digit outside ASCII",
    "a watchdog in exponent form",
    "a watchdog with padding and an underscore",
    "a watchdog of digits outside ASCII",
    "the test ID given as --test=--",
];

#[test]
fn each_argument_form_the_reader_takes_gives_the_script_s_run() {
    replayed_all(&FORMS);
}

const RELEASE: [&str; 1] =
    ["a release run builds at the lane's unit count whatever the environment names"];

#[test]
fn a_release_start_builds_at_the_lane_s_unit_count() {
    replayed_all(&RELEASE);
}

const ESCAPED: [&str; 2] = [
    "an executable whose path the build spells with two escapes",
    "a listing of that executable that exits 3",
];

#[test]
fn the_record_spells_the_executable_as_the_build_does() {
    replayed_all(&ESCAPED);
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[test]
fn an_executable_replaced_behind_the_build_ends_the_run_as_rejected_input_with_both_digests() {
    for (name, unbound, last) in [
        (CLEAN[0], "not reproduced in 3 attempts\n", 3),
        (FIRST_FAILURE[0], "reproduced: reproduced on attempt 2\n", 2),
    ] {
        let row = row_named(name);
        let run = object(array(row.get("runs")).first());
        assert_eq!(
            string(run.get("stdout")),
            unbound,
            "{name}: the line of a run that binds its verdict to no digest"
        );
        let (state, second) = state_of(row);
        Expected::of(&state, run, &second).answers();
        let (path, kept) = (state.path.join("kestrike"), state.path.join("second"));
        let earlier = state.path.join("earlier");
        fs::create_dir(&earlier).expect("the directory of the earlier starts is made");
        fs::copy(&path, earlier.join("kestrike")).expect("the row's executable is copied");
        fs::rename(&path, &kept).expect("the row's executable is set aside as the second");
        let (at, aside) = (shell_word(&path), shell_word(&kept));
        let (twin, runs) = (
            shell_word(&earlier.join("kestrike")),
            shell_word(&state.path.join("runs.txt")),
        );
        let first = format!(
            "#!/bin/sh\nran=0\n[ -f {runs} ] && ran=$(/usr/bin/wc -l < {runs})\ncase \" $* \" in \
             *\" --list \"*) ran=0 ;; esac\n[ \"$ran\" -lt {} ] && exec {twin} \"$@\"\n/usr/bin/mv \
             {aside} {at} || exit 125\nexec {at} \"$@\"\n",
            last - 1
        );
        executable(&path, &first);
        let ended = started(&state, run, &argv(&state, run), &Interrupt::new());
        let refusal = format!(
            "rejected input: another build wrote the test executable {} during the run: its SHA-256 \
             was {} behind the build and is {second} behind the last start\n",
            path.display(),
            hex(&Sha256::digest(first.as_bytes()))
        );
        assert_eq!((ended.exit, ended.stdout), (2, refusal), "{name}");
        assert!(
            !kept.exists(),
            "{name}: the last start put the second executable at the build's path"
        );
    }
}

#[test]
fn each_row_stands_in_one_case() {
    let groups: [&[&str]; 11] = [
        &CLEAN as &[&str],
        &SELECTIONS as &[&str],
        &CHECKS as &[&str],
        &FAULTS as &[&str],
        &FIRST_FAILURE as &[&str],
        &CODES as &[&str],
        &SIGNALS as &[&str],
        &REFUSALS as &[&str],
        &FORMS as &[&str],
        &RELEASE as &[&str],
        &ESCAPED as &[&str],
    ];
    let mut named: Vec<&str> = groups.concat();
    named.sort_unstable();
    let mut recorded: Vec<String> = rows().map(|row| string(row.get("name"))).collect();
    recorded.sort_unstable();
    assert_eq!(named, recorded);
}

const LIMIT: Duration = Duration::from_secs(300);

const TOOL: &str = env!("CARGO_BIN_EXE_kestrike-tools");

/// When the tool receives SIGHUP during a hung attempt, the row specifies these outcomes:
/// exit 5, `interruption: interrupted by signal 1`, the record saved and the attempt's group stopped.
/// The case waits for the attempt's leader and its grandchild before it sends SIGHUP to the tool, which
/// `env --default-signal` starts with the three handled signals at their default actions.
#[test]
fn a_hangup_sent_to_the_tool_stops_the_attempt_and_ends_with_code_5() {
    let row = row_named("a hangup stops the attempt and keeps its record");
    let run = object(array(row.get("runs")).first());
    let (state, digest) = state_of(row);
    let expected = Expected::of(&state, run, &digest);
    expected.answers();
    let top = state.path.join("tree");
    fs::write(state.path.join("cwd"), top.as_os_str().as_bytes()).expect("cwd is written");
    let mut command = Command::new("/usr/bin/env");
    command
        .args(["--default-signal=HUP,INT,TERM", TOOL])
        .arg(&state.path)
        .arg("reproduce-test")
        .args(words(run.get("argv")).iter().map(|word| state.marked(word)))
        .current_dir(&top)
        .env_clear()
        .envs(state.environ(run.get("environment")))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let child = command.spawn().expect("the tool starts");
    let unrecorded = Interrupt::new();
    let (leader, grandchild, _) = watched_by(&state.path, &unrecorded, libc::SIGHUP, &ATTEMPTS);
    let pid = libc::pid_t::try_from(child.id()).expect("a process ID fits pid_t");
    // SAFETY: `kill` takes two integers and touches no memory; `child` is this case's own child,
    // unreaped until `wait_with_output` below, so `pid` names it.
    assert_eq!(
        unsafe { libc::kill(pid, libc::SIGHUP) },
        0,
        "SIGHUP is sent"
    );
    let output = child.wait_with_output().expect("the tool ends");
    assert_eq!(output.status.code(), Some(i32::from(expected.exit())));
    let shown = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    assert_eq!(shown(&output.stdout), expected.member("stdout"));
    assert_eq!(shown(&output.stderr), expected.member("stderr"));
    assert!(leader.ended(), "the attempt has ended");
    assert!(ends(&grandchild), "the attempt's grandchild is gone");
}

fn tool_in(
    state: &State,
    run: &Object,
    directory: &Path,
    launcher: &[&str],
    variables: &[(&str, &Path)],
) -> (Option<i32>, String, String) {
    fs::write(state.path.join("cwd"), directory.as_os_str().as_bytes()).expect("cwd");
    let mut started = launcher.iter().copied().chain([TOOL]);
    let mut command = Command::new(started.next().expect("the tool's path is a word"));
    command
        .args(started)
        .arg(&state.path)
        .arg("reproduce-test")
        .args(words(run.get("argv")).iter().map(|word| state.marked(word)))
        .current_dir(directory)
        .env_clear()
        .envs(state.environ(run.get("environment")))
        .envs(variables.iter().copied())
        .stdin(Stdio::null());
    let output = bounded(command, LIMIT);
    let shown = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    (
        output.status.code(),
        shown(&output.stdout),
        shown(&output.stderr),
    )
}

fn said(program: &str, word: &str) -> String {
    let mut command = Command::new(program);
    command.arg(word).stdin(Stdio::null());
    let output = bounded(command, LIMIT);
    assert!(output.status.success(), "{program} {word}");
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

#[test]
fn the_record_names_no_host_and_spells_a_path_below_the_top_from_it_and_another_by_its_name() {
    let row = row_named(CLEAN[0]);
    let run = object(array(row.get("runs")).first());
    let (state, digest) = state_of(row);
    Expected::of(&state, run, &digest).answers();
    let place = state.path.to_str().expect("the scratch path is UTF-8");
    let top = state.path.join("tree");
    let built = "target/debug/deps/kestrike";
    fs::create_dir_all(top.join("target/debug/deps")).expect("the build's directory is made");
    fs::create_dir_all(top.join("crates/kestrike")).expect("the package's directory is made");
    executable(&top.join(built), &wrapper(&state.path));
    let answers = state.path.join("replay.json");
    let replay = fs::read_to_string(&answers)
        .expect("the replay is read")
        .replace(
            &format!("{place}/pkg/"),
            &format!("{place}/tree/crates/kestrike/"),
        )
        .replace(
            &format!("{place}/kestrike\\\""),
            &format!("{place}/tree/{built}\\\""),
        );
    fs::write(&answers, replay).expect("the replay is written");
    let (exit, stdout, stderr) = tool_in(&state, run, &top, &[], &[]);
    let failed = fs::read_to_string(state.path.join("standin.failed")).unwrap_or_default();
    assert_eq!(
        (exit, stdout.as_str()),
        (Some(0), "not reproduced in 3 attempts\n"),
        "{stderr}{failed}"
    );
    let text = fs::read_to_string(state.path.join("artifacts/ci-7-1-nightly/artifact.json"))
        .expect("the record is read");
    let Ok(Value::Object(record)) = json::parse(&text) else {
        panic!("the record is an object");
    };
    assert_eq!(string(record.get("package_root")), "crates/kestrike");
    assert_eq!(string(object(record.get("executable")).get("path")), built);
    assert_eq!(
        words(object(record.get("build")).get("command"))[0],
        "cargo"
    );
    for attempt in array(record.get("attempts")) {
        assert_eq!(words(object(Some(attempt)).get("command"))[0], built);
    }
    // A guide that gives this word and `package_root` one base is wrong: from there the word leads nowhere.
    assert!(top.join(built).is_file() && !top.join("crates/kestrike").join(built).exists());
    for words in [
        "with the words behind it, in `package_root`, the package's own directory, where the command was to run; \
         a recorded command need not have started.",
        "A path inside the tree is found from the tree's top.",
        "Of a package outside the tree the record holds the directory's name alone: take the directory from the \
         package's own metadata",
        "Of an executable outside the tree the record holds the file's name alone: take the file from the place \
         where the run's build wrote it, and check that its digest is the recorded `sha256` of the executable.",
    ] {
        assert!(guide().contains(words), "the guide says: {words}");
    }
    let host = object(record.get("host"));
    let members: Vec<String> = host.iter().map(|(name, _)| name.to_string()).collect();
    assert_eq!(members, ["architecture", "cpu", "kernel", "processors"]);
    assert_eq!(string(host.get("kernel")), said("/usr/bin/uname", "-r"));
    assert_eq!(
        string(host.get("architecture")),
        said("/usr/bin/uname", "-m")
    );
    let online: u64 = said("/usr/bin/getconf", "_NPROCESSORS_ONLN")
        .parse()
        .expect("a count of processors");
    assert_eq!(host.get("processors"), Some(&Value::Integer(online.into())));
    let machine = Text::from(said("/usr/bin/uname", "-m"));
    let model = kestrike_tools::cpuinfo::cpu_model(None, Path::new("/proc"), &machine, &machine);
    assert_eq!(
        host.get("cpu"),
        Some(&Value::String(model.expect("the CPU model is UTF-8")))
    );
    assert!(!text.contains(place), "{text}");
}

#[test]
fn a_start_under_an_ignored_sigchld_ends_with_the_sigchld_sentence_and_starts_no_git() {
    let refusal = "rejected input: supervise: SIGCHLD is ignored, so the child's exit cannot be \
                   read\n";
    let started = |first: bool| {
        let row = row_named(CLEAN[0]);
        let run = object(array(row.get("runs")).first());
        let (state, digest) = state_of(row);
        Expected::of(&state, run, &digest).answers();
        let vacant = state.path.join("vacant");
        fs::create_dir(&vacant).expect("the directory that holds no Git is made");
        let mut path = vacant.into_os_string();
        path.push(format!(":{}/bin:/usr/bin:/bin", state.path.display()));
        let later = [("PATH", Path::new(&path))];
        let variables: &[(&str, &Path)] = if first { &[] } else { &later };
        let ignoring = ["/usr/bin/env", "--ignore-signal=CHLD"];
        let top = state.path.join("tree");
        let (exit, stdout, stderr) = tool_in(&state, run, &top, &ignoring, variables);
        let git = fs::read_to_string(state.path.join("units.log")).unwrap_or_default();
        (exit, stdout, stderr.contains("panicked"), git)
    };
    let refused = (Some(2), refusal.to_owned(), false, String::new());
    assert_eq!(
        [started(true), started(false)],
        [refused.clone(), refused],
        "the exit, standard output, a panic and the stand-in's log of its Git starts, with `git` \
         in the first PATH entry and then in a later one"
    );
}

#[test]
fn a_start_below_the_top_of_its_repository_is_refused_by_the_top_s_name_with_no_directory_made() {
    let row = row_named(CLEAN[0]);
    let run = object(array(row.get("runs")).first());
    let (state, digest) = state_of(row);
    let expected = Expected::of(&state, run, &digest);
    expected.answers();
    let top = state.path.join("tree");
    let below = top.join("below");
    fs::create_dir(&below).expect("the directory below the top is made");
    let started = |directory: &Path, variables: &[(&str, &Path)]| {
        tool_in(&state, run, directory, &[], variables)
    };
    let refusal = format!(
        "rejected input: {} is not the top level of its repository, {}\n",
        below.display(),
        top.display()
    );
    let redirected = [("GIT_WORK_TREE", below.as_path())];
    assert_eq!(
        started(&below, &redirected),
        (Some(2), refusal, String::new()),
        "Git names the top it finds from the directory, whatever work tree the variable names"
    );
    assert!(
        !state.path.join("artifacts").exists(),
        "the refused start makes no directory"
    );
    let taken = (
        Some(i32::from(expected.exit())),
        expected.member("stdout"),
        expected.member("stderr"),
    );
    assert_eq!(started(&top, &[]), taken, "a start at the top runs the row");
}

#[test]
fn the_read_of_the_top_level_hands_a_git_file_the_kernel_refuses_to_no_shell() {
    let row = row_named(CLEAN[0]);
    let run = object(array(row.get("runs")).first());
    let (state, digest) = state_of(row);
    Expected::of(&state, run, &digest).answers();
    let ran = state.path.join("shell-ran");
    executable(
        &state.path.join("bin/git"),
        &format!(": > {}\n", shell_word(&ran)),
    );
    let top = state.path.join("tree");
    let (exit, stdout, stderr) = tool_in(&state, run, &top, &[], &[]);
    assert!(
        !ran.exists(),
        "a shell ran the file: {exit:?}\n{stdout}{stderr}"
    );
    assert_eq!(
        (exit, stdout.lines().next()),
        (Some(0), Some("not reproduced in 3 attempts")),
        "{stdout}{stderr}"
    );
}

#[test]
fn a_binary_s_unit_test_is_built_by_bin_and_run_from_the_test_artifact_of_the_kind_bin() {
    let row = row_named(CLEAN[0]);
    let run = object(array(row.get("runs")).first());
    let (state, digest) = state_of(row);
    Expected::of(&state, run, &digest).answers();
    let place = state.path.to_str().expect("the scratch path is UTF-8");
    let line = |kind: &str, test: bool, executable: &str| {
        format!(
            "{{\"reason\": \"compiler-artifact\", \"target\": {{\"name\": \"kestrike-bind\", \
             \"kind\": [\"{kind}\"]}}, \"profile\": {{\"test\": {test}}}, \"executable\": \
             \"{place}/{executable}\"}}\n"
        )
    };
    let built = [
        line("test", true, "store_history"),
        line("bin", false, "other_suite"),
        line("bin", true, "kestrike"),
    ]
    .concat();
    let asked = [
        "test",
        "-p",
        "kestrike",
        "--bin",
        "kestrike-bind",
        "--locked",
        "--no-run",
        "--message-format=json",
    ];
    let answers = state.path.join("replay.json");
    let text = fs::read_to_string(&answers).expect("the replay is read");
    let Ok(Value::Object(mut replay)) = json::parse(&text) else {
        panic!("the replay is an object");
    };
    let Some(Value::Object(build)) = replay.get_mut("build") else {
        panic!("the replay answers the build");
    };
    let mut stdout = Object::new();
    stdout.insert("text", Value::String(Text::from(built)));
    build.insert("stdout", Value::Object(stdout));
    build.insert("argv", strings(&asked));
    fs::write(&answers, json::text(&Value::Object(replay))).expect("the replay is written");
    let mut args = argv(&state, run);
    let target = args
        .iter()
        .position(|word| word == "--target")
        .expect("the row names its target");
    args[target] = OsString::from("--bin");
    args[target + 1] = OsString::from("kestrike-bind");
    let ended = started(&state, run, &args, &Interrupt::new());
    let failed = fs::read_to_string(state.path.join("standin.failed")).unwrap_or_default();
    assert_eq!(
        (ended.exit, ended.stdout.as_str()),
        (0, "not reproduced in 3 attempts\n"),
        "{}{failed}",
        ended.stderr
    );
    let record = state.path.join("artifacts/ci-7-1-nightly/artifact.json");
    let record = fs::read_to_string(record).expect("the record is read");
    let Ok(Value::Object(record)) = json::parse(&record) else {
        panic!("the record is an object");
    };
    assert_eq!(string(record.get("target")), "kestrike-bind");
    let command = words(object(record.get("build")).get("command"));
    assert_eq!(command[1..], asked, "the recorded build");
}

fn lock_rows() -> impl Iterator<Item = &'static Object> {
    array(DOCUMENT.get("locks"))
        .iter()
        .map(|row| object(Some(row)))
}

/// The tool uses the test runner's Cargo. Where the package's `Cargo.lock` is absent or names
/// another version, `cargo metadata --locked` rejects the tree and the tool exits 2, whereas the
/// script lets Cargo write the lock and then builds and runs the test. A third tree with a lock that
/// satisfies its manifest is the control, which the tool runs to exit 0.
#[test]
fn a_tree_whose_lock_is_absent_or_stale_ends_as_rejected_input() {
    let cargo = std::env::var_os("CARGO").expect("Cargo names itself to the cases");
    let mut seen = 0;
    for row in lock_rows() {
        let name = string(row.get("name"));
        let twin = object(row.get("library"));
        let recorded_run = object(row.get("run"));
        assert_eq!(
            recorded_run.get("exit"),
            Some(&Value::Integer(0u64.into())),
            "{name}: the script"
        );
        let tree = fresh(scratch_root(), "reproduce-lock-");
        let (exit, stdout, stderr) = locked_start(row, &tree, &cargo);
        let marked = |key: &str| string(twin.get(key)).replace("<tree>", path_text(&tree));
        assert_eq!(exit, Some(2), "{name}: {stdout}{stderr}");
        assert_eq!(stdout, marked("stdout"), "{name}");
        assert_eq!(stderr, marked("stderr"), "{name}");
        let dir = tree.join("artifacts").join(string(twin.get("dir")));
        assert_eq!(names_in(&dir), words(twin.get("files")), "{name}");
        let refusal = fs::read_to_string(dir.join("metadata.stderr")).expect("metadata.stderr");
        assert!(refusal.contains("--locked"), "{name}: {refusal}");
        fs::remove_dir_all(&tree).expect("the tree is removed");
        seen += 1;
    }
    assert_eq!(seen, 2, "one row for each state of the lock");
    let tree = fresh(scratch_root(), "reproduce-lock-");
    let row = lock_rows().next().expect("a lock row");
    let lock = "version = 4\n\n[[package]]\nname = \"lockless\"\nversion = \"0.1.0\"\n";
    fs::write(tree.join("Cargo.lock"), lock).expect("the lock is written");
    let (exit, stdout, _) = locked_start(row, &tree, &cargo);
    assert_eq!(
        (exit, stdout.as_str()),
        (Some(0), "not reproduced in 1 attempts\n")
    );
    fs::remove_dir_all(&tree).expect("the tree is removed");
}

fn path_text(path: &Path) -> &str {
    path.to_str().expect("the scratch path is UTF-8")
}

/// `locked_start` writes the row's package into `tree`, with the row's lock where it names one, and
/// starts the built tool in `tree` with `scratch_root()` as the ceiling of Git's search for a
/// repository.
fn locked_start(
    row: &Object,
    tree: &Path,
    cargo: &std::ffi::OsStr,
) -> (Option<i32>, String, String) {
    fs::create_dir(tree.join("src")).expect("the source directory is made");
    fs::write(tree.join("Cargo.toml"), string(row.get("manifest"))).expect("the manifest");
    fs::write(tree.join("src/lib.rs"), string(row.get("source"))).expect("the source");
    if let Some(Value::String(lock)) = row.get("lock") {
        fs::write(tree.join("Cargo.lock"), lock.to_string()).expect("the lock is written");
    }
    let mut command = Command::new(TOOL);
    command
        .arg(tree)
        .arg("reproduce-test")
        .args([
            "--package",
            "lockless",
            "--target",
            "lib",
            "--test",
            "passes",
        ])
        .args(["--attempts", "1", "--run-id", "lock", "--lane", "nightly"])
        .arg("--artifacts")
        .arg(tree.join("artifacts"))
        .arg("--cargo")
        .arg(cargo)
        .current_dir(tree)
        .env("CARGO_TARGET_DIR", tree.join("target"))
        .env("GIT_CEILING_DIRECTORIES", scratch_root())
        .env_remove("GITHUB_RUN_ID")
        .env_remove("GITHUB_RUN_ATTEMPT")
        .stdin(Stdio::null());
    let output = bounded(command, LIMIT);
    let shown = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    (
        output.status.code(),
        shown(&output.stdout),
        shown(&output.stderr),
    )
}
