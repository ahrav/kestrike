//! The cases of the signal record that no run of the fixture can place: the stop a recorded signal
//! reads, a signal while a child is being started, and a signal once the score is written. A case that
//! installs the handlers starts this test executable again for its own test with a role in [`WINDOW`],
//! so the handlers stand in a process of the case's own. The last case holds the stand-ins' guard to
//! its rule: a stand-in signals the process its case names only while that process is its parent.

use std::ffi::{OsStr, OsString};
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Command, Stdio};

use kestrike_tools::plants::{
    Halt, Logged, Outcome, Run, Stopped, conclude, logged, prepare, publish, score, umask,
};
use kestrike_tools::process::{INTERRUPT, Interrupt, install_handlers};

use super::fixture::{Fixture, Held, defaults, hand_over, signal_guard, withdraw};
use super::repository::Repository;

const WINDOW: &str = "PLANT_RUNNER_WINDOW";
const ARGS: &str = "PLANT_RUNNER_ARGS";

fn raise(signal: i32) {
    // SAFETY: `raise` takes an integer; the handlers record the signal and return.
    assert_eq!(unsafe { libc::raise(signal) }, 0);
}

/// `start_window` starts this test executable again for the test `name` with its role set, in `cwd`
/// with `env`, and fails the case unless that run passes; it returns the run's standard output.
fn start_window(name: &str, cwd: &Path, env: &[(OsString, OsString)]) -> String {
    let mut command = Command::new(std::env::current_exe().expect("the test executable is known"));
    super::fixture::defaults(&mut command);
    let output = command
        .args(["--exact", name, "--nocapture", "--test-threads", "1"])
        .current_dir(cwd)
        .env_clear()
        .envs(env.iter().cloned())
        .env(WINDOW, "1")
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
        "{}trap 'sleep 0.5; echo 15 > terminated; exit 4' TERM; signal_tool TERM; \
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
        other => panic!("the start ends the run, not {other:?}"),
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

/// `under_a_recorder` starts a shell that writes `signalled` once a SIGTERM reaches it and that runs a
/// stand-in as its child: the stand-in calls the guard and then writes the guard's status to `went_on`.
/// The id handed over is what `names` gives for the shell's id. It returns whether the shell recorded
/// a signal, and the status the stand-in wrote.
fn under_a_recorder(fx: &Fixture, names: impl FnOnce(u32) -> u32) -> (bool, String) {
    let (signalled, went_on) = (fx.scratch.join("signalled"), fx.scratch.join("went_on"));
    for marker in [&signalled, &went_on] {
        let _ = std::fs::remove_file(marker);
    }
    withdraw(&fx.scratch);
    let stand_in = format!(
        "{}signal_tool TERM; echo $? > went_on",
        signal_guard(&fx.scratch)
    );
    let record = "trap 'echo 15 > signalled' TERM; sh -c \"$1\"; exit 0";
    let mut command = Command::new("sh");
    defaults(&mut command);
    command
        .args(["-c", record, "sh", &stand_in])
        .current_dir(&fx.scratch)
        .env_clear()
        .envs(fx.env.iter().cloned())
        .stdin(Stdio::null());
    let mut recorder = Held(command.spawn().expect("the recording shell starts"));
    hand_over(&fx.scratch, names(recorder.0.id())).expect("the id is handed over");
    let status = recorder.0.wait().expect("the recording shell ends");
    assert!(status.success(), "the recording shell ended with {status}");
    let went_on = std::fs::read_to_string(&went_on).expect("the stand-in went on");
    (signalled.exists(), went_on.trim().to_owned())
}

/// `orphaned_stand_in` makes this process the one that adopts its orphans and starts a shell that starts
/// a stand-in and ends once the stand-in runs. It hands the shell's id over once the shell has ended
/// and before it reaps the shell, so the id names a process that can take no signal and that no other
/// process can replace. The stand-in, now a child of this process, sends nothing: its guard returns 1
/// with this process read as the parent, and a SIGTERM sent to this process would end it.
fn orphaned_stand_in() {
    let place = std::env::current_dir().expect("the case's directory is known");
    // SAFETY: `prctl` with `PR_SET_CHILD_SUBREAPER` takes integers and sets one flag of this process.
    let adopts = unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) };
    assert_eq!(adopts, 0, "this process adopts its orphans");
    let stand_in = format!(
        "{}echo $PPID > started; signal_tool TERM; echo \"$? $guard_parent\" > went_on",
        signal_guard(&place)
    );
    let start = "sh -c \"$1\" & i=0; while [ ! -s started ] && [ $i -lt 200 ]; do sleep 0.05; \
                 i=$((i + 1)); done; exit 0";
    let mut starter = Held(
        Command::new("sh")
            .args(["-c", start, "sh", &stand_in])
            .stdin(Stdio::null())
            .spawn()
            .expect("the starting shell starts"),
    );
    let id = starter.0.id();
    // SAFETY: `siginfo_t` is a plain C struct for which all-zero bytes are a valid value, and `waitid`
    // writes only into it. `WNOWAIT` leaves the ended shell unreaped.
    let ended = unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        libc::waitid(libc::P_PID, id, &mut info, libc::WEXITED | libc::WNOWAIT)
    };
    assert_eq!(ended, 0, "the starting shell ended");
    let started = std::fs::read_to_string(place.join("started")).expect("the stand-in started");
    assert_eq!(
        started.trim(),
        id.to_string(),
        "the shell started the stand-in"
    );
    hand_over(&place, id).expect("the id is handed over");
    let went_on = place.join("went_on");
    let start = std::time::Instant::now();
    while !went_on.exists() {
        assert!(
            start.elapsed() < std::time::Duration::from_secs(30),
            "the stand-in wrote no status within 30 s"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(
        starter
            .0
            .wait()
            .expect("the starting shell is reaped")
            .success(),
        "the starting shell failed"
    );
    // SAFETY: `waitpid` with a null status pointer writes nothing. It reaps each remaining child, the
    // adopted stand-in, and returns -1 once this process has none.
    while unsafe { libc::waitpid(-1, std::ptr::null_mut(), 0) } > 0 {}
    let went_on = std::fs::read_to_string(&went_on).expect("the stand-in went on");
    assert_eq!(
        went_on.trim(),
        format!("1 {}", std::process::id()),
        "the guard's status and the parent it read"
    );
}

/// A stand-in signals the process its case names only while that process is its parent. Under a shell
/// that records a SIGTERM, a stand-in handed that shell's id sends the signal and the shell records
/// it. Handed the id of another process of the case, the stand-in sends nothing: the shell records no
/// signal, the other process lives until the case kills it, and the stand-in runs on. A stand-in whose
/// starter has ended, handed the starter's id, sends nothing either.
#[test]
fn a_stand_in_whose_parent_is_not_the_named_process_sends_no_signal_and_goes_on() {
    if std::env::var_os(WINDOW).is_some() {
        orphaned_stand_in();
        return;
    }
    let fx = Fixture::new();
    assert_eq!(
        under_a_recorder(&fx, |recorder| recorder),
        (true, "0".to_owned()),
        "a stand-in whose parent is the named process signals it"
    );
    let mut command = Command::new("sleep");
    defaults(&mut command);
    command
        .arg("30")
        .env_clear()
        .envs(fx.env.iter().cloned())
        .stdin(Stdio::null());
    let mut other = Held(command.spawn().expect("the other process starts"));
    let other_id = other.0.id();
    assert_eq!(
        under_a_recorder(&fx, |_| other_id),
        (false, "1".to_owned()),
        "a stand-in whose parent is not the named process signals no one"
    );
    other.0.kill().expect("the other process is killed");
    let status = other.0.wait().expect("the other process ends");
    assert_eq!(
        status.signal(),
        Some(libc::SIGKILL),
        "the other process ended with {status} before the case killed it"
    );
    for marker in ["went_on", "started"] {
        let _ = std::fs::remove_file(fx.scratch.join(marker));
    }
    withdraw(&fx.scratch);
    start_window(
        "plant_runner::signals::a_stand_in_whose_parent_is_not_the_named_process_sends_no_signal_and_goes_on",
        &fx.scratch,
        &fx.env,
    );
}
