//! The cases of the signal record that no run of the fixture can place: the stop a recorded signal
//! reads, a signal while a child is being started, and a signal once the score is written. A case that
//! installs the handlers starts this test executable again for its own test with a role in [`WINDOW`],
//! so the handlers stand in a process of the case's own.
//!
//! The last two cases hold the stand-ins' guard to its rule: a stand-in signals the process its case
//! names only while that process is its parent, and no shell text of the directory sends a signal to
//! the parent a shell read at its start. The case of the guard starts this test executable again too,
//! with no handlers, as the process that adopts an orphaned stand-in.

use std::ffi::{OsStr, OsString};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::plants::{
    Halt, Logged, Outcome, Run, Stopped, conclude, logged, prepare, publish, score, umask,
};
use kestrike_tools::process::{INTERRUPT, Interrupt, install_handlers};

use super::fixture::{Fixture, Held, defaults, hand_over, signal_guard};
use super::repository::Repository;
use super::standins::FAILED;

const WINDOW: &str = "PLANT_RUNNER_WINDOW";
const ARGS: &str = "PLANT_RUNNER_ARGS";

fn raise(signal: i32) {
    // SAFETY: `raise` takes an integer; the handlers record the signal and return.
    assert_eq!(unsafe { libc::raise(signal) }, 0);
}

/// `start_window` starts this test executable again for the test `name` with its role set, in `cwd`
/// with `env`, and fails the case unless that run passes; it returns the run's standard output.
fn start_window(name: &str, cwd: &Path, env: &[(OsString, OsString)]) -> String {
    start_role(name, cwd, env, false)
}

/// `start_role` is [`start_window`]; with `group` the run leads a process group of its own, so a signal
/// sent to its group reaches no process outside the run. [`WINDOW`] holds the test's name.
fn start_role(name: &str, cwd: &Path, env: &[(OsString, OsString)], group: bool) -> String {
    let mut command = Command::new(std::env::current_exe().expect("the test executable is known"));
    super::fixture::defaults(&mut command);
    if group {
        command.process_group(0);
    }
    let output = command
        .args(["--exact", name, "--nocapture", "--test-threads", "1"])
        .current_dir(cwd)
        .env_clear()
        .envs(env.iter().cloned())
        .env(WINDOW, name)
        .output()
        .expect("the test executable starts");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let shown = format!(
        "{}\n{stdout}{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{shown}");
    assert!(stdout.contains("1 passed"), "{shown}");
    stdout
}

/// `within` polls `done` every 20 ms and fails the case with `what` once 30 s have passed.
fn within(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "{what} within 30 s"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The defaults: 28 workers, a floor of 300 runs, 60 s a sweep and 10 sweeps a plant.
#[test]
fn a_run_without_options_takes_the_working_values() {
    let repository = Repository::new();
    let Outcome::Run(inputs) = repository.prepare(&repository.call(&[])) else {
        panic!("a run without options is accepted");
    };
    let options = inputs.options();
    let values = [
        options.workers(),
        options.runs(),
        options.seconds(),
        options.rounds(),
    ]
    .map(ToString::to_string);
    assert_eq!(values, ["28", "300", "60", "10"]);
    assert_eq!(kestrike_tools::plants::FLOOR, 300);
}

/// A recorded SIGHUP reads as the stop 129, and the record keeps the signal.
#[test]
fn the_handler_exits_128_plus_the_signal_outside_a_deferred_region() {
    let interrupt = Interrupt::new();
    interrupt.record(libc::SIGHUP);
    let stop = interrupt
        .check()
        .expect_err("a recorded signal stops the run");
    assert_eq!(Halt::from(stop).code(), 129);
    assert_eq!(interrupt.recorded(), Some(libc::SIGHUP));
}

/// `spawn_window` installs the handlers, hands its own id over, and starts a child that sends this
/// process SIGTERM as it starts: the start returns the interruption once the child, sent SIGTERM in
/// turn, has ended.
fn spawn_window() {
    let place = std::env::current_dir().expect("the case's directory is known");
    install_handlers().expect("the handlers install");
    hand_over(&place, std::process::id()).expect("this process's id is handed over");
    let script = format!(
        "{}trap 'sleep 0.5; echo 15 > terminated; exit 4' TERM; must_signal_tool TERM; \
         i=0; while [ $i -lt 600 ]; do sleep 0.05; i=$((i + 1)); done",
        signal_guard(&place)
    );
    let argv = ["sh", "-c", script.as_str()].map(OsString::from);
    let env: Vec<(OsString, OsString)> = std::env::vars_os().collect();
    let log = place.join("sweep");
    let started = Logged {
        log: &log,
        argv: &argv,
        what: "campaign sweep",
        cwd: None,
        env: &env,
        session: false,
        work: &place,
    };
    match logged(&started, &INTERRUPT) {
        Err(Stopped::Halt(halt)) => assert_eq!(halt, Halt::Interrupted(libc::SIGTERM)),
        other => panic!(
            "the start ends the run, not {other:?}; {}",
            std::fs::read_to_string(place.join(FAILED)).unwrap_or_default()
        ),
    }
    let terminated = std::fs::read_to_string(place.join("terminated")).expect("the child ended");
    assert_eq!(terminated.trim(), "15");
}

/// A signal that the child sends as it starts, before or during the run's first wait for it, stops the
/// child with SIGTERM, waits for it, and ends the run.
#[test]
fn a_signal_in_the_spawn_window_terminates_and_reaps_the_child() {
    if std::env::var_os(WINDOW).is_some() {
        spawn_window();
        return;
    }
    let fx = Fixture::new();
    start_window(
        "plant_runner::signals::a_signal_in_the_spawn_window_terminates_and_reaps_the_child",
        &fx.scratch,
        &fx.env,
    );
}

/// `score_window` runs the store of the arguments in [`ARGS`] and takes the run's last two steps with a
/// writer that writes the score and then records SIGTERM: the exit stays the run's own.
fn score_window() {
    let args: Vec<OsString> = std::env::var(ARGS)
        .expect("the arguments are given")
        .split('\n')
        .map(OsString::from)
        .collect();
    let env: Vec<(OsString, OsString)> = std::env::vars_os()
        .filter(|(name, _)| name != OsStr::new(WINDOW) && name != OsStr::new(ARGS))
        .collect();
    let Outcome::Run(inputs) = prepare(&args, env, std::env::current_dir()) else {
        panic!("the arguments pass the checks");
    };
    let mut run = Run::new(&inputs, &INTERRUPT).expect("the run starts");
    install_handlers().expect("the handlers install");
    let entries = run
        .run_store(&mut std::io::stderr())
        .expect("the store runs");
    assert!(run.remove_trees().expect("the worktrees go").is_empty());
    let written = score::bytes(&score::score(inputs.head(), &entries, run.settings()));
    let write = |target: &Path, bytes: &str| {
        publish(target, bytes, umask().expect("the mask reads"))?;
        raise(libc::SIGTERM);
        Ok::<(), kestrike_tools::ownership::PathError>(())
    };
    let code = conclude(
        inputs.head(),
        &inputs.score(),
        &entries,
        &written,
        write,
        &mut std::io::stdout(),
        &mut std::io::stderr(),
    );
    assert_eq!(INTERRUPT.recorded(), Some(libc::SIGTERM));
    assert_eq!(code, 0);
}

/// A signal that lands once the score is written ends nothing: the run prints its score's lines and
/// keeps its own exit.
#[test]
fn a_signal_that_lands_once_the_score_is_written_leaves_the_run_its_own_exit() {
    if std::env::var_os(WINDOW).is_some() {
        score_window();
        return;
    }
    let mut fx = Fixture::new();
    let args = fx.args(&["p-miss"], &[], None);
    let joined: Vec<String> = args
        .iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let mut env = fx.environment(&[]);
    env.push((ARGS.into(), joined.join("\n").into()));
    let repo = fx.repo.clone();
    let stdout = start_window(
        "plant_runner::signals::a_signal_that_lands_once_the_score_is_written_leaves_the_run_its_own_exit",
        &repo,
        &env,
    );
    fx.no_stand_in_failed();
    let sentence = fx.sentence();
    assert!(stdout.contains(&sentence), "{stdout}");
    fx.verdict("p-miss", "missed", "each expected profile reached 300 runs");
}

const GUARD_CASE: &str = "plant_runner::signals::a_stand_in_whose_parent_is_not_the_named_process_sends_no_signal_and_goes_on";

/// The shell text of a stand-in that calls the guard and then writes what [`report`] gives to `went_on`.
const REPORTS: &str = "signal_tool TERM; echo \"$? [$guard_tool] [$guard_parent]\" > went_on";

/// `report` is the line a stand-in writes once its guard has returned: the guard's status, the id the
/// guard read from the file and the parent it read.
fn report(status: u8, tool: u32, parent: u32) -> String {
    format!("{status} [{tool}] [{parent}]")
}

/// `row` makes the new directory `name` under the fixture's scratch directory, for one start of a
/// stand-in. The guard's text names its files under that directory, so a name with an apostrophe
/// shows that the text quotes the path.
fn row(fx: &Fixture, name: &str) -> std::path::PathBuf {
    let place = fx.scratch.join(name);
    std::fs::create_dir(&place).expect("the row's directory is new");
    place
}

/// What [`under_a_recorder`] saw: the recording shell's id, whether a SIGTERM reached that shell, and
/// the line the stand-in wrote.
struct Recorded {
    recorder: u32,
    signalled: bool,
    went_on: String,
}

/// `under_a_recorder` starts a shell in `place` that writes `signalled` once a SIGTERM reaches it and
/// that runs a stand-in as its child: the stand-in runs `first`, calls the guard and writes its report.
/// The shell leads a process group of its own, so a signal a stand-in sends to its group stays with
/// the shell and the stand-in. The id handed over is what `names` gives for the shell's id, and none
/// where it gives none. The shell has 30 s to end.
fn under_a_recorder(
    fx: &Fixture,
    place: &Path,
    first: &str,
    names: impl FnOnce(u32) -> Option<u32>,
) -> Recorded {
    let stand_in = format!("{}{first}{REPORTS}", signal_guard(place));
    let record = "trap 'echo 15 > signalled' TERM; sh -c \"$1\"; exit 0";
    let mut command = Command::new("sh");
    defaults(&mut command);
    command
        .args(["-c", record, "sh", &stand_in])
        .current_dir(place)
        .env_clear()
        .envs(fx.env.iter().cloned())
        .stdin(Stdio::null());
    let mut recorder = Held::leader(&mut command);
    let id = recorder.id();
    if let Some(named) = names(id) {
        hand_over(place, named).expect("the id is handed over");
    }
    let mut status = None;
    within("the recording shell ends", || {
        status = recorder.ended();
        status.is_some()
    });
    assert_eq!(status.and_then(|status| status.code()), Some(0));
    let went_on = std::fs::read_to_string(place.join("went_on")).expect("the stand-in went on");
    Recorded {
        recorder: id,
        signalled: place.join("signalled").exists(),
        went_on: went_on.trim().to_owned(),
    }
}

/// `ended` is whether the child `id` of this process has ended; it leaves an ended child unreaped.
fn ended(id: u32) -> bool {
    // SAFETY: `siginfo_t` is a plain C struct for which all-zero bytes are a valid value; `waitid` writes
    // only into it, and with `WNOHANG` it leaves the process id 0 there while the child runs.
    unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        let status = libc::waitid(
            libc::P_PID,
            id,
            &mut info,
            libc::WEXITED | libc::WNOWAIT | libc::WNOHANG,
        );
        assert_eq!(status, 0, "{}", std::io::Error::last_os_error());
        info.si_pid() != 0
    }
}

/// `reaped` is whether this call reaped the child `id` of this process. A process that is no child of
/// this one fails the case.
fn reaped(id: libc::pid_t) -> bool {
    // SAFETY: `waitpid` with a null status pointer writes nothing.
    let found = unsafe { libc::waitpid(id, std::ptr::null_mut(), libc::WNOHANG) };
    if found == -1 {
        let error = std::io::Error::last_os_error();
        assert_eq!(
            error.kind(),
            std::io::ErrorKind::Interrupted,
            "the wait for the adopted stand-in: {error}"
        );
    }
    found == id
}

/// `orphaned_stand_in` makes this process the one that adopts its orphans and starts a shell that starts
/// a stand-in and ends once the stand-in runs. It hands the shell's id over once the shell has ended
/// and reaps the shell only after the stand-in, so the id names a process that can take no signal and
/// that no other process can replace. The stand-in, now a child of this process, sends nothing: its
/// guard returns 1 with the shell's id read from the file and this process read as the parent, and a
/// SIGTERM sent to this process would end it. Reaping the stand-in by its id shows that this process
/// adopted it.
fn orphaned_stand_in() {
    let place = std::env::current_dir().expect("the case's directory is known");
    let (on, unused): (libc::c_ulong, libc::c_ulong) = (1, 0);
    // SAFETY: `prctl` with `PR_SET_CHILD_SUBREAPER` reads its four variadic operands as `unsigned long`
    // values, which these are, touches no memory of the caller and sets one flag of this process.
    let adopts = unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, on, unused, unused, unused) };
    assert_eq!(adopts, 0, "{}", std::io::Error::last_os_error());
    let stand_in = format!(
        "{}echo \"$PPID $$\" > started; {REPORTS}",
        signal_guard(&place)
    );
    let start = "sh -c \"$1\" & i=0; while [ ! -s started ] && [ $i -lt 200 ]; do sleep 0.05; \
                 i=$((i + 1)); done; exit 0";
    let mut command = Command::new("sh");
    command
        .args(["-c", start, "sh", &stand_in])
        .stdin(Stdio::null());
    let mut starter = Held::leader(&mut command);
    let id = starter.id();
    within("the starting shell ends", || ended(id));
    let started = std::fs::read_to_string(place.join("started")).expect("the stand-in started");
    let ids: Vec<&str> = started.split_whitespace().collect();
    let [parent, stand_in] = ids[..] else {
        panic!("the stand-in wrote its parent's id and its own, not {started:?}");
    };
    assert_eq!(parent, id.to_string(), "the shell started the stand-in");
    let stand_in: libc::pid_t = stand_in.parse().expect("a process id");
    hand_over(&place, id).expect("the id is handed over");
    within("the adopted stand-in ends", || reaped(stand_in));
    let status = starter.ended().expect("the starting shell had ended");
    assert_eq!(
        status.code(),
        Some(0),
        "the starting shell ended with {status}"
    );
    let went_on = std::fs::read_to_string(place.join("went_on")).expect("the stand-in went on");
    assert_eq!(went_on.trim(), report(1, id, std::process::id()));
}

/// Whether this process is the one a case started for `name` alone: [`WINDOW`] holds the name, and the
/// arguments run that test and no other.
fn plays(name: &str) -> bool {
    let args: Vec<String> = std::env::args().collect();
    std::env::var(WINDOW).is_ok_and(|role| role == name)
        && args.iter().any(|arg| arg == "--exact")
        && args.iter().any(|arg| arg == name)
}

/// A stand-in signals the process its case names only while that process is its parent. Each row starts
/// a stand-in that calls the guard and reports the guard's status and the two ids it read.
///
/// Under a shell that records a SIGTERM, a stand-in handed that shell's id sends the signal and the
/// shell records it. Handed the id of another process of the case, the stand-in sends nothing: the shell
/// records no signal, the other process lives until the case kills it, and the stand-in runs on. Handed
/// no id, it sends nothing once its wait for one is over. A stand-in whose starter has ended, handed the
/// starter's id, sends nothing either.
#[test]
fn a_stand_in_whose_parent_is_not_the_named_process_sends_no_signal_and_goes_on() {
    if plays(GUARD_CASE) {
        orphaned_stand_in();
        return;
    }
    let fx = Fixture::new();
    let named = under_a_recorder(&fx, &row(&fx, "the parent's"), "", Some);
    assert!(named.signalled, "the named parent took no signal");
    assert_eq!(named.went_on, report(0, named.recorder, named.recorder));

    let mut command = Command::new("sleep");
    defaults(&mut command);
    command
        .arg("30")
        .env_clear()
        .envs(fx.env.iter().cloned())
        .stdin(Stdio::null());
    let mut other = Held::leader(&mut command);
    let other_id = other.id();
    let refused = under_a_recorder(&fx, &row(&fx, "other"), "", |_| Some(other_id));
    assert!(!refused.signalled, "the parent took a signal");
    assert_eq!(refused.went_on, report(1, other_id, refused.recorder));
    let status = other.kill();
    assert_eq!(
        status.signal(),
        Some(libc::SIGKILL),
        "the other process ended with {status} before the case killed it"
    );

    let absent = under_a_recorder(&fx, &row(&fx, "absent"), "sleep() { :; }; ", |_| None);
    assert!(!absent.signalled, "the parent took a signal");
    assert_eq!(absent.went_on, "1 [] []");

    start_role(GUARD_CASE, &row(&fx, "orphan"), &fx.env, true);
}

/// No file of this directory holds shell text that sends a signal to the parent a shell read at its
/// start, and none calls the C library for its parent's id. The scan knows two spellings: a `kill` with
/// the shell's parent variable in the same command, and the name of that library call. It finds those
/// spellings and no other way to send a signal.
#[test]
fn no_stand_in_of_the_directory_signals_the_parent_it_read_at_its_start() {
    let (parent, function) = (["PP", "ID"].concat(), ["get", "ppid"].concat());
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/plant_runner");
    let mut read = Vec::new();
    for entry in std::fs::read_dir(&directory).expect("the cases' directory lists") {
        let path = entry.expect("an entry reads").path();
        if path.extension() != Some(OsStr::new("rs")) {
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("a case file reads");
        read.extend(path.file_name().map(std::ffi::OsStr::to_os_string));
        for (number, line) in text.lines().enumerate() {
            let sends = line.match_indices("kill").any(|(at, _)| {
                line[at..]
                    .split(';')
                    .next()
                    .is_some_and(|command| command.contains(&parent))
            });
            assert!(
                !sends && !line.contains(&function),
                "{}:{}: {line}",
                path.display(),
                number + 1
            );
        }
    }
    for name in ["checkout.rs", "fixture.rs", "signals.rs"] {
        assert!(
            read.iter().any(|file| file == name),
            "the scan read no {name}"
        );
    }
}
