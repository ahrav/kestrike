//! Each row of `endings_recorded.json` holds the runs of one arrangement: each run's four request
//! values, the variables it adds, the bytes its stand-ins replay, each step's outcome with the
//! `artifact.json` bytes behind it, and the ending's code and message with the exit, the bytes of both
//! streams and of `artifact.json` behind it. The document's member `recorded` holds the host's `uname`
//! and `cpu` and the executables' bytes. A row's `library` member holds what replaces the recorded
//! values: the `outcome` of the limited row's `open`, an `exit`, a whole `stderr`, and `replace` pairs
//! of texts of the streams. The test gives each row its own
//! `State`, makes each run through `Run::reproducing` and checks each step's outcome, the record's
//! bytes and the result of `finish` against the row. A run's `closed` field identifies a full script
//! invocation with the specified stream's reader closed. The recording captures the outcome only at
//! run level, and the test checks the last step's refusal against the ending's message, then the
//! ending.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::LazyLock;
use std::sync::atomic::AtomicBool;
use std::thread;

use kestrike_tools::environ::Environ;
use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::process::Interrupt;
use kestrike_tools::test_run::{Reproduction, Run, Stop, finish, release_settings};
use kestrike_tools::text::Text;

use super::fixture::{self, FALLBACK, State};
use super::recorded::{array, artifact, bounded_step, limited_open, object, string};
use super::support::{GRACE, LIMIT, ends, guide, names_in, role_failed, spelled, wanted, watched};
use crate::pre_push_checks::file_size;
use crate::restart::{Start, bounded, started_again};

const ENDING: &str = "TEST_RUN_ENDING_STATE";
const ENDING_STARTED: &str = "TEST_RUN_ENDING_STARTED";
const LIMITED_ROW: &str = "an unwritable record ends as a rejected input with no record named";
const LIMITED_CASE: &str =
    "test_run::endings::an_unwritable_record_ends_as_a_rejected_input_with_no_record_named";
const LIMITED_ROLE: &str = "test_run::endings::role_of_the_limited_ending";
const INTERRUPTED_ROW: &str =
    "an interrupted build of an integration target stops its group and ends with code 5";

static DOCUMENT: LazyLock<Object> = LazyLock::new(|| {
    match json::parse(include_str!("endings_recorded.json")).expect("the document is JSON") {
        Value::Object(document) => document,
        other => panic!("the document is an object, not {other:?}"),
    }
});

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

fn state_of(row: &Object) -> State {
    let executables = object(recorded().get("executables"));
    let bytes = |name: &str| string(executables.get(name)).into_bytes();
    State::new(
        row,
        &[
            ("kestrike", bytes("kestrike")),
            ("store_history", bytes("store_history")),
        ],
    )
}

fn reproduction(request: &Object) -> Reproduction {
    let (Some(Value::Integer(attempts)), Some(Value::Float(watchdog)), Some(Value::Bool(release))) = (
        request.get("attempts"),
        request.get("watchdog"),
        request.get("release"),
    ) else {
        panic!("the request holds an integer, a float and a flag: {request:?}");
    };
    Reproduction {
        target: Text::from(string(request.get("target"))),
        attempts: attempts.clone(),
        watchdog: *watchdog,
        release: *release,
    }
}

fn environ_of(state: &State, recorded_run: &Object) -> Environ {
    let environ = state.environ(recorded_run.get("environment"));
    if reproduction(object(recorded_run.get("request"))).release {
        release_settings(&environ)
    } else {
        environ
    }
}

fn made<'a>(
    state: &State,
    recorded_run: &Object,
    interrupt: &'a Interrupt,
    environ: &'a Environ,
) -> Run<'a> {
    let request = reproduction(object(recorded_run.get("request")));
    Run::reproducing(state.request(None), request, interrupt, environ)
}

fn host() -> kestrike_tools::test_run::Host {
    fixture::host(
        &string(recorded().get("uname")),
        &string(recorded().get("cpu")),
    )
}

fn stepped(
    run: &mut Run<'_>,
    interrupt: &Interrupt,
    state: &Path,
    name: &str,
) -> Result<Option<PathBuf>, Stop> {
    match name {
        "open" => run.open(&Text::from(FALLBACK), host()).map(|()| None),
        _ => bounded_step(run, interrupt, state, name),
    }
}

/// `replaced` expands markers in `text`, then applies the `library.replace` pairs in order, expanding
/// markers in both `from` and `to`.
fn replaced(state: &State, library: Option<&Value>, text: &str) -> String {
    let mut text = state.marked(text);
    if let Some(Value::Object(library)) = library
        && let Some(Value::Array(pairs)) = library.get("replace")
    {
        for pair in pairs {
            let [from, to] = array(Some(pair)) else {
                panic!("a replacement is a pair");
            };
            text = text.replace(
                &state.marked(&string(Some(from))),
                &state.marked(&string(Some(to))),
            );
        }
    }
    text
}

fn after(state: &State, recorded: Option<&Value>) -> Option<String> {
    match recorded.expect("the bytes behind a step are recorded") {
        Value::String(text) => Some(fixture::published(&state.marked(&text.to_string()))),
        Value::Null => None,
        other => panic!("the bytes are a text or null, not {other:?}"),
    }
}

fn code(value: Option<&Value>) -> i32 {
    match value {
        Some(Value::Integer(code)) => code.to_string().parse().expect("a code fits i32"),
        other => panic!("a code is an integer, not {other:?}"),
    }
}

fn interrupted_step(
    run: &mut Run<'_>,
    interrupt: &Interrupt,
    state: &Path,
    name: &str,
) -> Result<Option<PathBuf>, Stop> {
    thread::scope(|scope| {
        let watcher = scope.spawn(|| watched(state, interrupt));
        let outcome = stepped(run, interrupt, state, name);
        let (leader, grandchild, recorded) = watcher
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
        let waited = recorded.elapsed();
        assert_eq!(interrupt.deliveries(), 1, "the watcher records one signal");
        assert!(leader.ended(), "the stand-in has ended");
        assert!(
            state.join("leader.term").exists(),
            "SIGTERM reached the stand-in while it ran"
        );
        assert!(ends(&grandchild), "the grandchild is gone or a zombie");
        assert!(
            waited >= GRACE && waited < LIMIT,
            "SIGKILL follows the grace: {waited:?}"
        );
        outcome
    })
}

fn directory_holds(run: &Run<'_>, state: &State, recorded_run: &Object, name: &str) {
    let Some(Value::String(dir)) = recorded_run.get("dir") else {
        assert_eq!(run.dir(), None, "{name}");
        return;
    };
    let dir = state.path.join("artifacts").join(dir.to_string());
    assert_eq!(
        run.dir().map(Path::as_os_str),
        Some(dir.as_os_str()),
        "{name}"
    );
    let files: Vec<String> = array(recorded_run.get("files"))
        .iter()
        .map(|file| string(Some(file)))
        .collect();
    assert_eq!(names_in(&dir), files, "{name}");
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
            let written = fs::read(dir.join(format!("{stem}.{stream}"))).expect("a file reads");
            let recorded = answer.get(stream).expect("a stream is recorded");
            let replayed = super::standins::raw(recorded, &state.path);
            assert_eq!(written, replayed, "{name}: {stem}.{stream}");
        }
    }
}

/// `units_hold` checks that each child of a run that built started once, with the units that the
/// recording gives the build and with the LTO setting `false` in a release run and none in any other.
/// The recording holds no LTO setting, and no run of it names one in its environment.
fn units_hold(state: &State, recorded_run: &Object, name: &str) {
    let replay = object(recorded_run.get("replay"));
    let Some(Value::Object(build)) = replay.get("build") else {
        return;
    };
    let units = match build.get("units") {
        Some(Value::String(units)) => format!("set:{units}"),
        Some(Value::Null) => "unset".to_owned(),
        other => panic!("the units are a text or null, not {other:?}"),
    };
    let release = reproduction(object(recorded_run.get("request"))).release;
    let lto = if release { "set:false" } else { "unset" };
    let log = fs::read_to_string(state.path.join("units.log")).expect("units.log reads");
    let calls: Vec<&str> = log.lines().collect();
    let wanted: Vec<String> = ["git", "git", "metadata", "rustc", "version", "build"]
        .iter()
        .map(|call| format!("{call} {units} {lto}"))
        .collect();
    assert_eq!(
        calls, wanted,
        "{name}: each child once, with its units and its LTO setting"
    );
}

/// `Stream` holds the bytes written to an open stream, or `None` for a stream whose every write fails
/// with `EPIPE`, as a pipe's does once its reader closed.
struct Stream(Option<Vec<u8>>);

impl Stream {
    fn of(closed: bool) -> Self {
        Self((!closed).then(Vec::new))
    }
}

impl Write for Stream {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let Some(written) = &mut self.0 else {
            return Err(io::Error::from_raw_os_error(libc::EPIPE));
        };
        written.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn failed(state: &State) -> String {
    match fs::read_to_string(state.path.join("standin.failed")) {
        Ok(text) => format!("; a stand-in failed: {text}"),
        Err(_) => String::new(),
    }
}

fn replayed(row: &Object, state: &State) {
    let name = string(row.get("name"));
    let library = row.get("library");
    let runs = array(row.get("runs"));
    for (index, recorded_run) in runs.iter().enumerate() {
        let recorded_run = object(Some(recorded_run));
        let replay = json::text(&Value::Object(object(recorded_run.get("replay")).clone()));
        fs::write(state.path.join("replay.json"), replay).expect("the replay is written");
        match fs::remove_file(state.path.join("units.log")) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                panic!("{name}: units.log is removed: {error}")
            }
            _ => {}
        }
        let hang = recorded_run.get("hang").map(|hang| string(Some(hang)));
        let closed = recorded_run
            .get("closed")
            .map(|closed| string(Some(closed)));
        let hang_file = state.path.join("hang");
        match &hang {
            Some(call) => fs::write(&hang_file, call).expect("the hang is written"),
            None => {
                let _ = fs::remove_file(&hang_file);
            }
        }
        let environ = environ_of(state, recorded_run);
        let interrupt = Interrupt::new();
        let mut run = made(state, recorded_run, &interrupt, &environ);
        let done = array(recorded_run.get("done"));
        for (at, recorded_step) in done.iter().enumerate() {
            let recorded_step = object(Some(recorded_step));
            let step = string(recorded_step.get("step"));
            let outcome = if hang.as_deref() == Some(step.as_str()) {
                interrupted_step(&mut run, &interrupt, &state.path, &step)
            } else {
                stepped(&mut run, &interrupt, &state.path, &step)
            };
            let Some(recorded_outcome) = recorded_step.get("outcome") else {
                assert!(closed.is_some(), "{name}: a step records its outcome");
                if at + 1 == done.len() {
                    let Err(Stop::Refused {
                        code: refused,
                        reason,
                    }) = &outcome
                    else {
                        panic!("{name}: the last step refuses, not {outcome:?}");
                    };
                    let ending = object(recorded_run.get("finish"));
                    let result = kestrike_tools::red_green::runner::RESULTS[*refused as usize];
                    assert_eq!(*refused, code(ending.get("code")), "{name}");
                    assert_eq!(
                        format!("{result}: {reason}"),
                        state.marked(&string(ending.get("message"))),
                        "{name}: the refusal is the ending's message"
                    );
                }
                continue;
            };
            let wanted = wanted(state, recorded_outcome);
            assert_eq!(
                spelled(&outcome),
                spelled(&wanted),
                "{name}: run {index}, {step}{}",
                failed(state)
            );
            assert_eq!(
                artifact(&run),
                after(state, recorded_step.get("after")),
                "{name}: run {index}, artifact.json behind {step}"
            );
        }
        let ending = object(recorded_run.get("finish"));
        let message = Text::from(state.marked(&string(ending.get("message"))));
        let mut out = Stream::of(closed.as_deref() == Some("stdout"));
        let mut err = Stream::of(closed.as_deref() == Some("stderr"));
        let exit = finish(
            &mut run,
            code(ending.get("code")),
            &message,
            &mut out,
            &mut err,
        );
        let overridden = |member: &str| match library {
            Some(Value::Object(library)) => library.get(member),
            _ => None,
        };
        assert_eq!(
            exit,
            code(overridden("exit").or(ending.get("exit"))),
            "{name}: run {index}, the exit{}",
            failed(state)
        );
        for (stream, written) in [("stdout", out.0), ("stderr", err.0)] {
            let recorded = match overridden(stream) {
                Some(whole) => state.marked(&string(Some(whole))),
                None => replaced(state, library, &string(ending.get(stream))),
            };
            assert_eq!(
                String::from_utf8(written.unwrap_or_default()).expect("a stream is UTF-8"),
                recorded,
                "{name}: run {index}, {stream}"
            );
        }
        assert_eq!(
            artifact(&run),
            after(state, ending.get("after")),
            "{name}: run {index}, artifact.json behind finish"
        );
        directory_holds(&run, state, recorded_run, &name);
        units_hold(state, recorded_run, &name);
    }
    assert!(
        !state.path.join("standin.failed").exists(),
        "{name}: {}",
        fs::read_to_string(state.path.join("standin.failed")).unwrap_or_default()
    );
}

#[test]
fn every_recorded_ending_gives_the_scripts_outcomes_record_and_streams() {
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
    let interrupted = row_named(INTERRUPTED_ROW);
    let recorded_run = object(array(interrupted.get("runs")).first());
    let ending = object(recorded_run.get("finish"));
    assert_eq!(
        code(ending.get("exit")),
        5,
        "the interrupted build ends with 5"
    );
}

/// `limited` starts [`LIMITED_ROLE`] over `state` under a soft file size limit of `size` bytes with
/// SIGXFSZ ignored, so a save of `open` and `finish` past the limit fails with `EFBIG` and leaves
/// the bytes the limit lets through. The role checks its own outcomes against the row.
///
/// # Errors
///
/// A role that failed, as [`role_failed`] words it.
fn limited(state: &State, size: u64) -> Result<(), String> {
    let mut command = Command::new(std::env::current_exe().expect("the test executable is named"));
    command
        .args(["--exact", LIMITED_ROLE, "--test-threads=1"])
        .env(ENDING, &state.path)
        .stdin(Stdio::null());
    file_size::started(&mut command, libc::SIG_IGN, Some(size));
    let start = Start::of(&mut command, ENDING_STARTED);
    let output = bounded(command, LIMIT);
    let shown = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    if !output.status.success() {
        return Err(role_failed(&shown, LIMITED_CASE, LIMITED_ROLE));
    }
    assert!(start.taken(), "the role claimed its start");
    assert!(
        shown.contains("test result: ok. 1 passed; 0 failed;"),
        "the role's one case ran: {shown}"
    );
    Ok(())
}

/// The role checks its own outcomes against the row; the parent checks the role's success and the
/// run directory.
#[test]
fn an_unwritable_record_ends_as_a_rejected_input_with_no_record_named() {
    let row = row_named(LIMITED_ROW);
    let state = state_of(row);
    let recorded_run = object(array(row.get("runs")).first());
    let size = match row.get("limit") {
        Some(Value::Integer(size)) => size.to_string().parse().expect("a limit fits u64"),
        other => panic!("the limit is an integer, not {other:?}"),
    };
    limited(&state, size).unwrap_or_else(|failed| panic!("{failed}"));
    let ending = object(recorded_run.get("finish"));
    let dir = state
        .path
        .join("artifacts")
        .join(string(recorded_run.get("dir")));
    let written = fs::read_to_string(dir.join("artifact.json")).expect("artifact.json reads");
    assert_eq!(Some(written), after(&state, ending.get("after")));
    let files: Vec<String> = array(recorded_run.get("files"))
        .iter()
        .map(|file| string(Some(file)))
        .collect();
    assert_eq!(names_in(&dir), files);
}

/// The first role fails where no save of it meets the limit, the second where a directory stands at the file
/// that it writes. It rejects a helper that gives the role's raw text, whose one test ID passes alone with no check
/// made, and one that names that ID as the case to repeat. It does not call the two parents.
#[test]
fn a_failed_limited_role_names_the_case_that_repeats_it() {
    let row = row_named(LIMITED_ROW);
    let ending = limited(&state_of(row), 1 << 20).expect_err("the role's saves succeed");
    let state = state_of(row);
    fs::create_dir(state.path.join("limited.outcome")).expect("the directory is made");
    let open = limited_open(&state.path).expect_err("the role's outcome is not written");
    let run = |words: &[&str]| {
        let mut command = Command::new(std::env::current_exe().expect("the test executable"));
        command.args(words);
        String::from_utf8(bounded(command, LIMIT).stdout).expect("UTF-8")
    };
    for (failed, role, case) in [
        (
            ending,
            "test_run::endings::role_of_the_limited_ending",
            "test_run::endings::an_unwritable_record_ends_as_a_rejected_input_with_no_record_named",
        ),
        (
            open,
            "test_run::recorded::role_of_the_limited_open",
            "test_run::recorded::an_unwritable_artifact_is_a_tool_failure_not_a_reproduction",
        ),
    ] {
        assert!(
            failed.contains(&format!("test {role} ... FAILED\n")),
            "{failed}"
        );
        let last = failed.lines().next_back().expect("a line");
        assert!(
            last.starts_with(&format!(
                "in the original reproduce-test call, set --test to {case}: "
            )),
            "the last line names the case to repeat: {failed}"
        );
        let alone = run(&["--exact", role]);
        assert!(
            alone.contains("test result: ok. 1 passed; 0 failed;"),
            "premise: the role passes alone: {alone}"
        );
        let listed = run(&["--list", "--exact", case]);
        assert!(
            listed.contains(&format!("{case}: test\n")),
            "the named case is listed: {listed}"
        );
    }
    for words in [
        "Give it the ID that the run's own list of failures names.",
        "A role that returns without its parent's setup, as the tools' `role_of_` tests do, passes alone with \
         nothing checked, so take the ID from the list of failures",
    ] {
        assert!(guide().contains(words), "the guide says: {words}");
    }
}

fn dispositions() -> Vec<String> {
    let status = fs::read_to_string("/proc/self/status").expect("the status reads");
    let lines: Vec<String> = status
        .lines()
        .filter(|line| line.starts_with("SigIgn:") || line.starts_with("SigCgt:"))
        .map(str::to_owned)
        .collect();
    assert_eq!(lines.len(), 2, "{status}");
    lines
}

/// The role catches SIGINT and SIGTERM before it reads its dispositions, so a `finish` that ignores
/// either or sets it to its default changes the `SigCgt` line.
#[test]
fn role_of_the_limited_ending() {
    if started_again(ENDING_STARTED).is_none() {
        return;
    }
    let path = PathBuf::from(std::env::var_os(ENDING).expect("the role is named its state"));
    let state = std::mem::ManuallyDrop::new(State {
        path,
        revision: String::new(),
    });
    let row = row_named(LIMITED_ROW);
    let library = row.get("library");
    let recorded_run = object(array(row.get("runs")).first());
    let [recorded_step] = array(recorded_run.get("done")) else {
        panic!("the row records one step");
    };
    let recorded_step = object(Some(recorded_step));
    let ending = object(recorded_run.get("finish"));
    let message = Text::from(state.marked(&string(ending.get("message"))));
    let caught = Arc::new(AtomicBool::new(false));
    for signal in [libc::SIGINT, libc::SIGTERM] {
        signal_hook::flag::register(signal, Arc::clone(&caught))
            .expect("the role takes the signal");
    }
    let environ = environ_of(&state, recorded_run);
    let interrupt = Interrupt::new();
    let mut unopened = made(&state, recorded_run, &interrupt, &environ);
    let mut run = made(&state, recorded_run, &interrupt, &environ);
    let outcome = run.open(&Text::from(FALLBACK), host());
    let opened = artifact(&run);
    let before = dispositions();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = finish(
        &mut run,
        code(ending.get("code")),
        &message,
        &mut out,
        &mut err,
    );
    let (mut plain, mut none) = (Vec::new(), Vec::new());
    let early = finish(&mut unopened, 4, &message, &mut plain, &mut none);
    assert_eq!(dispositions(), before, "finish changes no disposition");
    let fault = object(library).get("outcome").expect("the library's fault");
    assert_eq!(outcome, wanted(&state, fault).map(drop));
    assert_eq!(opened, after(&state, recorded_step.get("after")));
    assert_eq!(exit, code(ending.get("exit")));
    let stdout = replaced(&state, library, &string(ending.get("stdout")));
    assert_eq!(String::from_utf8(out).expect("UTF-8"), stdout);
    assert!(stdout.contains("artifact.json could not be written"));
    assert_eq!(err, b"", "no record is named");
    assert_eq!((early, none), (4, Vec::new()), "an unopened run");
}
