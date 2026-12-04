//! Each row of `test_run_recorded.json` holds the runs of one arrangement: each run's request, the bytes
//! its stand-ins write, each step's outcome with the `artifact.json` bytes behind it, and the run
//! directory's name and files. The document's top-level member `recorded` identifies the commit and
//! interpreter release and stores the host's `uname` and `cpu` strings, the shared `executable` string and
//! the stand-in's plan. A row's `library` member holds the outcome of the last step, or pairs of texts
//! of `artifact.json`, that replace the recorded ones. The test gives each row its own `State`. The
//! stand-ins replay the output bytes recorded for that row. The test holds the library to the row's
//! outcomes, bytes, name and files.

use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::process::Interrupt;
use kestrike_tools::test_run::{Run, Stop, build};
use kestrike_tools::text::Text;

use super::fixture::{self, FALLBACK, State};
use super::standins::raw;
use crate::restart::{Start, bounded, started_again};

const LIMITED: &str = "TEST_RUN_LIMITED_STATE";
const LIMITED_STARTED: &str = "TEST_RUN_LIMITED_STARTED";
const ROLE_LIMIT: Duration = Duration::from_secs(120);
const STEP_LIMIT: Duration = Duration::from_secs(120);
/// The pause between two rounds of the watchdog's write-opens.
const RELEASE_PAUSE: Duration = Duration::from_millis(50);
/// `role_of_the_limited_open` uses `FILE_SIZE` as its file-size limit in bytes.
const FILE_SIZE: libc::rlim_t = 64;
/// The name of the executable of more than one read block, which the recorded document's `large`
/// member describes.
const LARGE: &str = "other_suite";

static DOCUMENT: LazyLock<Object> = LazyLock::new(|| {
    match json::parse(include_str!("test_run_recorded.json")).expect("the document is JSON") {
        Value::Object(document) => document,
        other => panic!("the document is an object, not {other:?}"),
    }
});

pub(super) fn object(value: Option<&Value>) -> &Object {
    match value {
        Some(Value::Object(object)) => object,
        other => panic!("an object, not {other:?}"),
    }
}

pub(super) fn string(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.to_string(),
        other => panic!("a text, not {other:?}"),
    }
}

pub(super) fn array(value: Option<&Value>) -> &[Value] {
    match value {
        Some(Value::Array(items)) => items,
        other => panic!("a list, not {other:?}"),
    }
}

fn recorded() -> &'static Object {
    object(DOCUMENT.get("recorded"))
}

fn rows() -> impl Iterator<Item = &'static Object> {
    array(DOCUMENT.get("rows"))
        .iter()
        .map(|row| object(Some(row)))
}

pub(super) fn row_named(name: &str) -> &'static Object {
    rows()
        .find(|row| string(row.get("name")) == name)
        .unwrap_or_else(|| panic!("the row {name} is recorded"))
}

fn host() -> kestrike_tools::test_run::Host {
    fixture::host(
        &string(recorded().get("uname")),
        &string(recorded().get("cpu")),
    )
}

/// `state_of` makes the row's state with the two small executables, and with the large one where the
/// row's serialized text holds [`LARGE`].
pub(super) fn state_of(row: &Object) -> State {
    let executable = string(recorded().get("executable")).into_bytes();
    let mut executables = vec![
        ("kestrike", executable.clone()),
        ("store_history", executable),
    ];
    if json::text(&Value::Object(row.clone())).contains(LARGE) {
        let large = object(recorded().get("large"));
        let count = match large.get("count") {
            Some(Value::Integer(count)) => count.to_string().parse().expect("a count fits usize"),
            other => panic!("the large executable's count is an integer, not {other:?}"),
        };
        executables.push((LARGE, string(large.get("piece")).repeat(count).into_bytes()));
    }
    State::new(row, &executables)
}

pub(super) fn step(run: &mut Run<'_>, name: &str) -> Result<Option<PathBuf>, Stop> {
    match name {
        "open" => run.open(&Text::from(FALLBACK), host()).map(|()| None),
        "resolve" => run.resolve().map(|()| None),
        "build" => build(run).map(Some),
        other => panic!("no step {other}"),
    }
}

/// `bounded_step` runs the step `name` beside a watchdog. Where the step runs past [`STEP_LIMIT`], the
/// watchdog records SIGTERM in `interrupt` and, every [`RELEASE_PAUSE`] until the step ends, attempts a
/// nonblocking write-open on each FIFO it finds in `state`. A successful write-open releases a reader
/// blocked in its open. After the step ends, `bounded_step` panics.
pub(super) fn bounded_step(
    run: &mut Run<'_>,
    interrupt: &Interrupt,
    state: &Path,
    name: &str,
) -> Result<Option<PathBuf>, Stop> {
    let (outcome, timed_out) = thread::scope(|scope| {
        let (done, finished) = mpsc::channel::<()>();
        let watchdog = scope.spawn(move || {
            let Err(RecvTimeoutError::Timeout) = finished.recv_timeout(STEP_LIMIT) else {
                return false;
            };
            interrupt.record(libc::SIGTERM);
            loop {
                let held: Vec<fs::File> = fs::read_dir(state)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_fifo()))
                    .filter_map(|entry| {
                        fs::OpenOptions::new()
                            .write(true)
                            .custom_flags(libc::O_NONBLOCK)
                            .open(entry.path())
                            .ok()
                    })
                    .collect();
                drop(held);
                let Err(RecvTimeoutError::Timeout) = finished.recv_timeout(RELEASE_PAUSE) else {
                    return true;
                };
            }
        });
        let outcome = step(run, name);
        drop(done);
        (outcome, watchdog.join().expect("the watchdog returns"))
    });
    assert!(!timed_out, "{name} ran past {STEP_LIMIT:?}");
    outcome
}

fn wanted(state: &State, outcome: &Value) -> Result<Option<PathBuf>, Stop> {
    if matches!(outcome, Value::String(text) if *text == "ok") {
        return Ok(None);
    }
    let outcome = object(Some(outcome));
    if let Some(path) = outcome.get("returned") {
        return Ok(Some(PathBuf::from(state.marked(&string(Some(path))))));
    }
    if let Some(fault) = outcome.get("fault") {
        return Err(Stop::Fault(Text::from(state.marked(&string(Some(fault))))));
    }
    match (outcome.get("code"), outcome.get("reason")) {
        (Some(Value::Integer(code)), Some(reason)) => Err(Stop::Refused {
            code: code.to_string().parse().expect("a code fits i32"),
            reason: Text::from(state.marked(&string(Some(reason)))),
        }),
        _ => panic!("the outcome {outcome:?} needs the library's outcome"),
    }
}

/// `spelled` borrows the returned path as `&OsStr`. `PathBuf` equality treats a repeated separator as
/// one, and `OsStr` equality compares the bytes.
fn spelled(outcome: &Result<Option<PathBuf>, Stop>) -> Result<Option<&OsStr>, &Stop> {
    outcome
        .as_ref()
        .map(|path| path.as_deref().map(Path::as_os_str))
}

pub(super) fn artifact(run: &Run<'_>) -> Option<String> {
    let path = run.dir()?.join("artifact.json");
    let bytes = fs::read(&path).ok()?;
    Some(String::from_utf8(bytes).expect("artifact.json is UTF-8"))
}

fn replaced(state: &State, library: Option<&Value>, after: &Value) -> Option<String> {
    let Value::String(after) = after else {
        return None;
    };
    let mut text = state.marked(&after.to_string());
    if let Some(Value::Object(library)) = library
        && let Some(Value::Array(pairs)) = library.get("replace")
    {
        for pair in pairs {
            let [from, to] = array(Some(pair)) else {
                panic!("a replacement is a pair");
            };
            text = text.replace(&string(Some(from)), &string(Some(to)));
        }
    }
    Some(text)
}

fn names_in(directory: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(directory)
        .expect("the run directory lists")
        .map(|entry| {
            entry
                .expect("the run directory lists")
                .file_name()
                .into_string()
                .expect("a name is UTF-8")
        })
        .collect();
    names.sort();
    names
}

fn replayed(row: &Object, state: &State) {
    let name = string(row.get("name"));
    let library = row.get("library");
    let runs = array(row.get("runs"));
    for (index, recorded_run) in runs.iter().enumerate() {
        let recorded_run = object(Some(recorded_run));
        let replay = json::text(&Value::Object(object(recorded_run.get("replay")).clone()));
        fs::write(state.path.join("replay.json"), replay).expect("the replay is written");
        let environ = state.environ(row.get("environment"));
        let interrupt = Interrupt::new();
        let request = object(recorded_run.get("request"));
        let mut run = state.run(Some(request), &interrupt, &environ);
        let done = array(recorded_run.get("done"));
        for (at, recorded_step) in done.iter().enumerate() {
            let recorded_step = object(Some(recorded_step));
            let step_name = string(recorded_step.get("step"));
            let outcome = bounded_step(&mut run, &interrupt, &state.path, &step_name);
            let last = index + 1 == runs.len() && at + 1 == done.len();
            let recorded_outcome = match library {
                Some(Value::Object(library)) if last && library.get("outcome").is_some() => {
                    library.get("outcome")
                }
                _ => recorded_step.get("outcome"),
            };
            let recorded_outcome = recorded_outcome.expect("a step records its outcome");
            let wanted = wanted(state, recorded_outcome);
            assert_eq!(
                spelled(&outcome),
                spelled(&wanted),
                "{name}: run {index}, {step_name}"
            );
            let after = recorded_step
                .get("after")
                .expect("a step records its bytes");
            assert_eq!(
                artifact(&run),
                replaced(state, library, after),
                "{name}: run {index}, artifact.json behind {step_name}"
            );
            if step_name == "build" && matches!(outcome, Err(Stop::Refused { code: 3, .. })) {
                let answer = object(object(recorded_run.get("replay")).get("build"));
                let entry = object(run.record().get("build"));
                assert_eq!(
                    entry.get("exit"),
                    answer.get("exit"),
                    "{name}: the build's exit"
                );
                let command: Vec<String> = array(entry.get("command"))
                    .iter()
                    .map(|word| string(Some(word)))
                    .collect();
                let cargo = state.marked("<state>/cargo");
                let wanted = [
                    cargo.as_str(),
                    "test",
                    "-p",
                    "kestrike",
                    "--lib",
                    "--no-run",
                    "--message-format=json",
                ];
                assert_eq!(command, wanted, "{name}: the build's command");
            }
        }
        let artifacts = state.path.join("artifacts");
        match recorded_run.get("dir") {
            Some(Value::String(dir)) => {
                let dir = artifacts.join(state.marked(&dir.to_string()));
                assert_eq!(
                    run.dir().map(Path::as_os_str),
                    Some(dir.as_os_str()),
                    "{name}"
                );
                let files: Vec<String> = array(recorded_run.get("files"))
                    .iter()
                    .map(|file| string(Some(file)))
                    .collect();
                assert_eq!(names_in(&dir), files, "{name}: run {index}");
                let replay = object(recorded_run.get("replay"));
                for (call, stem) in [
                    ("version", "cargo"),
                    ("metadata", "metadata"),
                    ("build", "build"),
                    ("rustc", "rustc"),
                ] {
                    let Some(Value::Object(answer)) = replay.get(call) else {
                        continue;
                    };
                    for stream in ["stdout", "stderr"] {
                        let file = dir.join(format!("{stem}.{stream}"));
                        let written = fs::read(&file).expect("a child's file is read");
                        let recorded = answer.get(stream).expect("a stream is recorded");
                        assert_eq!(
                            written,
                            raw(recorded, &state.path),
                            "{name}: {stem}.{stream}"
                        );
                    }
                }
            }
            _ => assert_eq!(run.dir(), None, "{name}: run {index}"),
        }
    }
    assert!(
        !state.path.join("standin.failed").exists(),
        "{name}: {}",
        fs::read_to_string(state.path.join("standin.failed")).unwrap_or_default()
    );
}

#[test]
fn every_recorded_row_gives_the_scripts_files_and_bytes() {
    let mut held = 0;
    for row in rows().filter(|row| row.get("limit").is_none()) {
        replayed(row, &state_of(row));
        held += 1;
    }
    assert_eq!(
        held + 1,
        array(DOCUMENT.get("rows")).len(),
        "one row runs under its limit"
    );
}

const LIMITED_ROW: &str = "an_unwritable_artifact_is_a_tool_failure_not_a_reproduction";

/// The row's open runs in a child of the test executable under a soft file size limit of
/// [`FILE_SIZE`] bytes with SIGXFSZ ignored, so the save's write fails with `EFBIG` and leaves the bytes
/// the limit lets through.
#[test]
fn an_unwritable_artifact_is_a_tool_failure_not_a_reproduction() {
    let row = row_named(LIMITED_ROW);
    let state = state_of(row);
    let mut command = Command::new(std::env::current_exe().expect("the test executable is named"));
    command
        .args([
            "--exact",
            "test_run::recorded::role_of_the_limited_open",
            "--test-threads=1",
        ])
        .env(LIMITED, &state.path)
        .stdin(Stdio::null());
    let start = Start::of(&mut command, LIMITED_STARTED);
    let output = bounded(command, ROLE_LIMIT);
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(start.taken(), "the role claimed its start");
    let recorded_run = object(array(row.get("runs")).first());
    let [recorded_step] = array(recorded_run.get("done")) else {
        panic!("the row records one step");
    };
    let recorded_step = object(Some(recorded_step));
    let library = object(row.get("library"));
    let outcome = fs::read_to_string(state.path.join("limited.outcome")).expect("the role wrote");
    let wanted: Result<(), Stop> =
        wanted(&state, library.get("outcome").expect("a fault")).map(drop);
    assert_eq!(outcome, format!("{wanted:?}"));
    let dir = state
        .path
        .join("artifacts")
        .join(string(recorded_run.get("dir")));
    let after = replaced(&state, None, recorded_step.get("after").expect("bytes"));
    let written = fs::read_to_string(dir.join("artifact.json")).expect("artifact.json is read");
    assert_eq!(Some(written), after);
    let files: Vec<String> = array(recorded_run.get("files"))
        .iter()
        .map(|file| string(Some(file)))
        .collect();
    assert_eq!(names_in(&dir), files);
}

#[test]
fn role_of_the_limited_open() {
    if started_again(LIMITED_STARTED).is_none() {
        return;
    }
    let path = PathBuf::from(std::env::var_os(LIMITED).expect("the role is named its state"));
    let state = std::mem::ManuallyDrop::new(State {
        path,
        revision: String::new(),
    });
    let row = row_named(LIMITED_ROW);
    let environ = state.environ(row.get("environment"));
    let interrupt = Interrupt::new();
    let mut run = state.run(None, &interrupt, &environ);
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` writes the one `rlimit` that `limit` names, which outlives the call.
    assert_eq!(
        unsafe { libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit) },
        0
    );
    let previous = limit.rlim_cur;
    limit.rlim_cur = FILE_SIZE;
    // SAFETY: `signal` takes a signal number and a disposition constant; `setrlimit` reads the one
    // initialized `rlimit` that `limit` names.
    unsafe {
        assert_ne!(libc::signal(libc::SIGXFSZ, libc::SIG_IGN), libc::SIG_ERR);
        assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &limit), 0);
    }
    let outcome = run.open(&Text::from(FALLBACK), host());
    limit.rlim_cur = previous;
    // SAFETY: `setrlimit` reads the one initialized `rlimit` that `limit` names.
    assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_FSIZE, &limit) }, 0);
    fs::write(state.path.join("limited.outcome"), format!("{outcome:?}"))
        .expect("the outcome is written");
}

const CLEAN_ROW: &str = "builds_once_and_stops_exactly_at_n_clean_attempts";

#[test]
fn the_callers_steps_read_and_change_the_record_between_steps() {
    let row = row_named(CLEAN_ROW);
    let recorded_run = object(array(row.get("runs")).first());
    let state = state_of(row);
    let replay = json::text(&Value::Object(object(recorded_run.get("replay")).clone()));
    fs::write(state.path.join("replay.json"), replay).expect("the replay is written");
    let environ = state.environ(row.get("environment"));
    let interrupt = Interrupt::new();
    let mut run = state.run(None, &interrupt, &environ);
    let no_directory =
        |step: &str| Stop::Fault(Text::from(format!("{step}: the run has no directory")));
    assert_eq!(run.save(), Ok(()));
    assert_eq!(run.resolve(), Err(no_directory("metadata")));
    assert_eq!(build(&mut run), Err(no_directory("build")));
    assert_eq!(
        kestrike_tools::test_run::probe(&run, "git-status", &["git".into()]),
        Err(no_directory("git-status"))
    );
    assert!(
        !state.path.join("artifacts").exists(),
        "the steps ahead of open write nothing"
    );
    assert_eq!(
        bounded_step(&mut run, &interrupt, &state.path, "open"),
        Ok(None)
    );
    assert_eq!(run.package_root(), None);
    for (key, value) in [
        ("result", f64::NAN),
        ("exit", f64::INFINITY),
        ("watchdog_seconds", f64::NEG_INFINITY),
    ] {
        run.record_mut().insert(key, Value::Float(value));
    }
    assert_eq!(run.save(), Ok(()));
    let saved = artifact(&run).expect("artifact.json is written");
    for line in [
        "  \"exit\": Infinity,\n",
        "  \"result\": NaN,\n",
        "  \"watchdog_seconds\": -Infinity\n",
    ] {
        assert!(saved.contains(line), "{line:?} stands in {saved}");
    }
    assert_eq!(
        bounded_step(&mut run, &interrupt, &state.path, "resolve"),
        Ok(None)
    );
    let root = state.path.join("pkg");
    assert_eq!(
        run.package_root(),
        Some(&Text::from(root.to_str().expect("UTF-8")))
    );
    let resolved = artifact(&run).expect("artifact.json is written");
    assert!(resolved.contains("  \"result\": NaN,\n"), "{resolved}");
}
