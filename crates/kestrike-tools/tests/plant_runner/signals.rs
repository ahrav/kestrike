//! The cases of the signal record that no run of the fixture can place: the stop a recorded signal
//! reads, a signal while a child is being started, and a signal once the score is written. A case that
//! installs the handlers starts this test executable again for its own test with a role in [`WINDOW`],
//! so the handlers stand in a process of the case's own.
//!
//! The last two cases hold the stand-ins' guard to its rule: a stand-in signals the process its case
//! names only while that process is its parent and leads its process group, and no shell text of the
//! directory sends a signal to the parent a shell read at its start. The case of the guard starts this
//! test executable again too, with no handlers, as the process that adopts an orphaned stand-in.
//!
//! The guard reads and then sends by number: two steps. Every stand-in of this file that sends runs in
//! a process group led by the process it is handed, so that id goes to no other process while the
//! stand-in lives. Beside that, the test of the spawn window waits for its role only once the stand-in
//! has marked its send ([`start_signalled`]), a recording shell ends after the stand-in it runs, and the
//! ended starter of an orphaned stand-in stays unreaped until the stand-in is reaped.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::plants::{
    Halt, Logged, Outcome, Run, Stopped, conclude, logged, prepare, publish, score, umask,
};
use kestrike_tools::process::{INTERRUPT, Interrupt, install_handlers};

use super::fixture::{Fixture, Held, defaults, hand_over, signal_guard};
use super::repository::Repository;
use super::standins::FAILED;
use crate::restart::{Start, started_again, without_token, without_token_with};

const WINDOW: &str = "PLANT_RUNNER_WINDOW";
const ARGS: &str = "PLANT_RUNNER_ARGS";
const STARTED: &str = "PLANT_RUNNER_STARTED";
const PASSED: &str = "the role passed\n";
const SPAWN_CASE: &str =
    "plant_runner::signals::a_signal_in_the_spawn_window_terminates_and_reaps_the_child";
const SCORE_CASE: &str = "plant_runner::signals::a_signal_that_lands_once_the_score_is_written_leaves_the_run_its_own_exit";

fn raise(signal: i32) {
    // SAFETY: `raise` takes an integer; the handlers record the signal and return.
    assert_eq!(unsafe { libc::raise(signal) }, 0);
}

/// The file a stand-in makes in its directory once its `kill` has returned 0.
const SENT: &str = "sent";

/// `role` is this test executable started again for the test `name` alone, with [`WINDOW`] holding the
/// name, in `cwd` with `env` as its whole environment.
/// The caller adds the start token with `Start::of` before it starts the command.
fn role(name: &str, cwd: &Path, env: &[(OsString, OsString)]) -> Command {
    let mut command = Command::new(std::env::current_exe().expect("the test executable is known"));
    defaults(&mut command);
    command
        .args(["--exact", name, "--nocapture", "--test-threads", "1"])
        .current_dir(cwd)
        .env_clear()
        .envs(env.iter().cloned())
        .env(WINDOW, name);
    command
}

/// `passed` fails the case unless a role's run ended with success and one passed test.
fn passed(status: ExitStatus, stdout: &str, stderr: &str) {
    let shown = format!("{status}\n{stdout}{stderr}");
    assert!(status.success(), "{shown}");
    assert!(stdout.contains("1 passed"), "{shown}");
    print!("{PASSED}");
}

/// `start_window` starts this test executable again for the test `name` with its role set, in `cwd`
/// with `env`, and fails the case unless that run passes; it returns the run's standard output.
fn start_window(name: &str, cwd: &Path, env: &[(OsString, OsString)]) -> String {
    start_role(name, cwd, env, false)
}

/// `start_role` is [`start_window`]; with `group` the run leads a process group of its own, so a signal
/// sent to its group reaches no process outside the run. Both of the run's streams are captured.
/// The case fails unless the run claimed the token that `Start::of` made for it.
fn start_role(name: &str, cwd: &Path, env: &[(OsString, OsString)], group: bool) -> String {
    let mut command = role(name, cwd, env);
    if group {
        command.process_group(0);
    }
    let token = Start::of(&mut command, STARTED);
    let output = command.output().expect("the test executable starts");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(token.taken(), "the role left its token\n{stdout}{stderr}");
    passed(output.status, &stdout, &stderr);
    stdout
}

/// `start_signalled` is [`start_window`] for a role that a stand-in of its own signals by number. The
/// run leads a process group of its own, which its stand-in stays in, and writes both streams to new
/// files of `cwd`.
///
/// Only the test process can reap the run. It waits for the run once the stand-in has made [`SENT`],
/// which follows its send, or [`FAILED`], which follows its refusal, so the run stays unreaped across
/// the send. Where neither file stands after 30 s it waits for the run all the same; the run's id is
/// then still the id of the stand-in's process group. The run has 60 s more to end. The case fails
/// unless the stand-in made [`SENT`] and the run passes.
fn start_signalled(name: &str, cwd: &Path, env: &[(OsString, OsString)]) -> String {
    let (out, err) = (cwd.join("role.out"), cwd.join("role.err"));
    let mut command = role(name, cwd, env);
    command
        .stdin(Stdio::null())
        .stdout(File::create_new(&out).expect("the role's output file is new"))
        .stderr(File::create_new(&err).expect("the role's error file is new"));
    let token = Start::of(&mut command, STARTED);
    let mut run = Held::leader(&mut command);
    let (sent, refused) = (cwd.join(SENT), cwd.join(FAILED));
    let read = |path: &Path| std::fs::read_to_string(path).unwrap_or_default();
    let start = Instant::now();
    while !sent.exists() && !refused.exists() && start.elapsed() < Duration::from_secs(30) {
        std::thread::sleep(Duration::from_millis(20));
    }
    let announced = Instant::now();
    let status = loop {
        if let Some(status) = run.ended() {
            break status;
        }
        assert!(
            announced.elapsed() < Duration::from_secs(60),
            "the role ends within 60 s\n{}{}",
            read(&out),
            read(&err)
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    let (stdout, stderr) = (read(&out), read(&err));
    assert!(
        sent.exists(),
        "the stand-in sent no signal: {}\n{stdout}{stderr}",
        read(&refused)
    );
    assert!(token.taken(), "the role left its token\n{stdout}{stderr}");
    passed(status, &stdout, &stderr);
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
///
/// The child makes [`SENT`] once its `kill` has returned 0. Until then a SIGTERM only sets a variable,
/// so the file follows every send; from then on the child answers a SIGTERM, one that came early
/// included, by writing `terminated` after half a second and ending with status 4.
fn spawn_window() {
    let place = std::env::current_dir().expect("the case's directory is known");
    install_handlers().expect("the handlers install");
    hand_over(&place, std::process::id()).expect("this process's id is handed over");
    let script = format!(
        "{}ended() {{ sleep 0.5; echo 15 > terminated; exit 4; }}; early=; trap 'early=1' TERM; \
         must_signal_tool TERM; : > {SENT}; trap ended TERM; [ -z \"$early\" ] || ended; \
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
    if plays(SPAWN_CASE) {
        spawn_window();
        return;
    }
    let fx = Fixture::new();
    start_signalled(SPAWN_CASE, &fx.scratch, &fx.env);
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
        .filter(|(name, _)| {
            [WINDOW, ARGS, STARTED]
                .iter()
                .all(|own| name != OsStr::new(own))
        })
        .collect();
    let Outcome::Run(inputs) = prepare(Path::new("/"), &args, env, std::env::current_dir()) else {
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
    assert_eq!(code, 3);
}

/// A signal that lands once the score is written ends nothing: the run prints its score's lines and
/// keeps its own exit.
#[test]
fn a_signal_that_lands_once_the_score_is_written_leaves_the_run_its_own_exit() {
    if plays(SCORE_CASE) {
        score_window();
        return;
    }
    let mut fx = Fixture::new();
    // The role runs in this test executable, which a proof rerun would start again as its image;
    // the patch of `p-stale` settles as `does not apply`, so the run goes from its check to the score.
    let args = fx.args(&["p-stale"], &[], None);
    let joined: Vec<String> = args
        .iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let mut env = fx.environment(&[]);
    env.push((ARGS.into(), joined.join("\n").into()));
    let repo = fx.repo.clone();
    let stdout = start_window(SCORE_CASE, &repo, &env);
    fx.no_stand_in_failed();
    let sentence = fx.sentence();
    assert!(stdout.contains(&sentence), "{stdout}");
    fx.verdict("p-stale", "does not apply", "");
}

const GUARD_CASE: &str = "plant_runner::signals::a_stand_in_whose_parent_is_not_the_named_process_sends_no_signal_and_goes_on";

/// The shell text of a stand-in that calls the guard, makes [`SENT`] where the guard sent, and then
/// writes what [`report`] gives to `went_on`.
const REPORTS: &str = "signal_tool TERM && : > sent; \
                       echo \"$? [$guard_tool] [$guard_parent] [$guard_group]\" > went_on";

/// `report` is the line a stand-in writes once its guard has returned: the guard's status, the id the
/// guard read from the file, the parent it read and the leader of the process group it read.
fn report(status: u8, tool: u32, parent: u32, group: u32) -> String {
    format!("{status} [{tool}] [{parent}] [{group}]")
}

/// `row` makes the new directory `name` under `base`, for one start of a stand-in. The guard's text
/// names its files under that directory, so a name with an apostrophe shows that the text quotes the
/// path.
fn row(base: &Path, name: &str) -> PathBuf {
    let place = base.join(name);
    std::fs::create_dir(&place).expect("the row's directory is new");
    place
}

/// What [`under_a_recorder`] saw: the recording shell's id, the leader of its process group, whether a
/// SIGTERM reached that shell, whether the stand-in made [`SENT`], and the line the stand-in wrote.
struct Recorded {
    recorder: u32,
    leader: u32,
    signalled: bool,
    sent: bool,
    went_on: String,
}

/// `under_a_recorder` starts a shell in `place` with `env` that writes `signalled` once a SIGTERM
/// reaches it and that runs a stand-in as its child: the stand-in runs `first`, calls the guard and
/// writes its report. With `leads` the shell leads a process group of its own; without, a shell that
/// does nothing else starts it and leads the group. Either way a signal a stand-in sends to its group
/// stays with the processes of this start. The id handed over is what `names` gives for the recording
/// shell's id, and none where it gives none.
///
/// The recording shell runs the stand-in in the foreground, so it ends after the stand-in, and this
/// function reaps the group's leader after that. The leader has 30 s to end.
fn under_a_recorder(
    env: &[(OsString, OsString)],
    place: &Path,
    leads: bool,
    first: &str,
    names: impl FnOnce(u32) -> Option<u32>,
) -> Recorded {
    let stand_in = format!("{}{first}{REPORTS}", signal_guard(place));
    let record = "trap 'echo 15 > signalled' TERM; echo $$ > recorder.new; mv recorder.new recorder; \
                  sh -c \"$1\"; exit 0";
    let mut command = Command::new("sh");
    defaults(&mut command);
    if !leads {
        command.args(["-c", "sh \"$@\"; exit $?", "sh"]);
    }
    command
        .args(["-c", record, "sh", &stand_in])
        .current_dir(place)
        .env_clear()
        .envs(env.iter().cloned())
        .stdin(Stdio::null());
    let mut leader = Held::leader(&mut command);
    let mut recorder = None;
    within("the recording shell names itself", || {
        recorder = std::fs::read_to_string(place.join("recorder"))
            .ok()
            .and_then(|id| id.trim().parse::<u32>().ok());
        recorder.is_some()
    });
    let recorder = recorder.expect("the recording shell named itself");
    assert_eq!(
        recorder == leader.id(),
        leads,
        "which shell leads the group"
    );
    if let Some(named) = names(recorder) {
        hand_over(place, named).expect("the id is handed over");
    }
    let mut status = None;
    within("the recording shell ends", || {
        status = leader.ended();
        status.is_some()
    });
    assert_eq!(status.and_then(|status| status.code()), Some(0));
    let went_on = std::fs::read_to_string(place.join("went_on")).expect("the stand-in went on");
    Recorded {
        recorder,
        leader: leader.id(),
        signalled: place.join("signalled").exists(),
        sent: place.join(SENT).exists(),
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

/// `started` reads the two ids a stand-in wrote to `started` in `place` as it started: its parent's,
/// read by its shell at its start, and its own.
fn started(place: &Path) -> Option<(u32, libc::pid_t)> {
    let line = std::fs::read_to_string(place.join("started")).ok()?;
    let (parent, own) = line.strip_suffix('\n')?.split_once(' ')?;
    Some((parent.parse().ok()?, own.parse().ok()?))
}

/// `orphaned` starts a shell in `place` that starts a stand-in and ends. It hands the shell's id over
/// once the shell has ended and reaps the shell only after the stand-in, so the id names a process that
/// can take no signal and that no other process can replace. The stand-in, a child of this process by
/// then, sends nothing: its guard returns 1 with the shell's id read from the file and this process
/// read as the parent, and a SIGTERM sent to this process would end it. Reaping the stand-in by its id
/// shows that this process adopted it.
///
/// Without `late` the stand-in starts under the shell and the shell ends once it runs, so the parent
/// its shell read at its start is the one the file names. With `late` the stand-in starts once the
/// shell has ended and its id is handed over, with this process as its parent from its start.
fn orphaned(place: &Path, late: bool) {
    let stand_in = format!(
        "{}echo \"$PPID $$\" > started; {REPORTS}",
        signal_guard(place)
    );
    let start = if late {
        "sh -c 'i=0; while [ ! -e go ]; do [ $i -lt 200 ] || exit 1; sleep 0.05; i=$((i + 1)); done; \
         exec sh -c \"$1\"' sh \"$1\" & exit 0"
    } else {
        "sh -c \"$1\" & i=0; while [ ! -s started ] && [ $i -lt 200 ]; do sleep 0.05; \
         i=$((i + 1)); done; exit 0"
    };
    let mut command = Command::new("sh");
    command
        .args(["-c", start, "sh", &stand_in])
        .current_dir(place)
        .stdin(Stdio::null());
    let mut starter = Held::leader(&mut command);
    let (id, adopter) = (starter.id(), std::process::id());
    within("the starting shell ends", || ended(id));
    if late {
        hand_over(place, id).expect("the id is handed over");
        File::create_new(place.join("go")).expect("the stand-in is let start");
        within("the stand-in starts", || started(place).is_some());
    }
    let (parent, stand_in) = started(place).expect("the stand-in started");
    assert_eq!(
        parent,
        if late { adopter } else { id },
        "the parent the stand-in's shell read at its start"
    );
    if !late {
        hand_over(place, id).expect("the id is handed over");
    }
    within("the adopted stand-in ends", || reaped(stand_in));
    let status = starter.ended().expect("the starting shell had ended");
    assert_eq!(
        status.code(),
        Some(0),
        "the starting shell ended with {status}"
    );
    assert!(!place.join(SENT).exists(), "the stand-in sent a signal");
    let went_on = std::fs::read_to_string(place.join("went_on")).expect("the stand-in went on");
    assert_eq!(went_on.trim(), report(1, id, adopter, id));
}

/// `orphaned_stand_ins` makes this process the one that adopts its orphans and runs three rows under
/// it, each in a new directory. The first is the control: a stand-in whose named parent lives sends
/// its signal, and that parent records it. The other two are [`orphaned`], for a starter that ends once
/// its stand-in runs and for one that has ended before its stand-in starts. This process signals none
/// but children of its own, and those only where a row fails.
fn orphaned_stand_ins() {
    let place = std::env::current_dir().expect("the case's directory is known");
    let (on, unused): (libc::c_ulong, libc::c_ulong) = (1, 0);
    // SAFETY: `prctl` with `PR_SET_CHILD_SUBREAPER` reads its four variadic operands as `unsigned long`
    // values, which these are, touches no memory of the caller and sets one flag of this process.
    let adopts = unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, on, unused, unused, unused) };
    assert_eq!(adopts, 0, "{}", std::io::Error::last_os_error());
    let env: Vec<(OsString, OsString)> = std::env::vars_os().collect();
    let alive = under_a_recorder(&env, &row(&place, "alive"), true, "", Some);
    assert!(alive.signalled, "the living parent took no signal");
    assert!(alive.sent, "the stand-in marked no send");
    assert_eq!(
        alive.went_on,
        report(0, alive.recorder, alive.recorder, alive.recorder)
    );
    orphaned(&row(&place, "running"), false);
    orphaned(&row(&place, "late"), true);
}

/// Whether this process claimed the start token that [`STARTED`] names.
/// A claiming process panics unless [`WINDOW`] holds `name` and its arguments hold `--exact` and `name`.
fn plays(name: &str) -> bool {
    if started_again(STARTED).is_none() {
        return false;
    }
    let args: Vec<String> = std::env::args().collect();
    assert_eq!(std::env::var(WINDOW).as_deref(), Ok(name), "{args:?}");
    assert!(
        args.iter().any(|arg| arg == "--exact") && args.iter().any(|arg| arg == name),
        "{args:?}"
    );
    true
}

/// A stand-in signals the process its case names only while that process is its parent and leads its
/// process group. Each row starts a stand-in that calls the guard, makes a file where the guard sent,
/// and reports the guard's status and the three ids it read.
///
/// Under a shell that records a SIGTERM, a stand-in handed that shell's id sends the signal and the
/// shell records it. Handed the id of another process of the case, the stand-in sends nothing: the shell
/// records no signal, the other process lives until the case kills it, and the stand-in runs on. Handed
/// the id of a parent that leads no group of the stand-in's, it sends nothing. Handed no id, it sends
/// nothing once its wait for one is over. A stand-in whose starter has ended, handed the starter's id,
/// sends nothing either, whether it started before that end or after it; those two rows run beside a
/// control row under a process of the case that adopts them.
#[test]
fn a_stand_in_whose_parent_is_not_the_named_process_sends_no_signal_and_goes_on() {
    if plays(GUARD_CASE) {
        orphaned_stand_ins();
        return;
    }
    let fx = Fixture::new();
    let (env, base) = (&fx.env, &fx.scratch);
    let named = under_a_recorder(env, &row(base, "the parent's"), true, "", Some);
    assert!(named.signalled, "the named parent took no signal");
    assert!(named.sent, "the stand-in marked no send");
    assert_eq!(
        named.went_on,
        report(0, named.recorder, named.recorder, named.recorder)
    );

    let mut command = Command::new("sleep");
    defaults(&mut command);
    command
        .arg("30")
        .env_clear()
        .envs(env.iter().cloned())
        .stdin(Stdio::null());
    let mut other = Held::leader(&mut command);
    let other_id = other.id();
    let refused = under_a_recorder(env, &row(base, "other"), true, "", |_| Some(other_id));
    assert!(!refused.signalled, "the parent took a signal");
    assert!(!refused.sent, "the stand-in marked a send");
    assert_eq!(
        refused.went_on,
        report(1, other_id, refused.recorder, refused.recorder)
    );
    let status = other.kill();
    assert_eq!(
        status.signal(),
        Some(libc::SIGKILL),
        "the other process ended with {status} before the case killed it"
    );

    let apart = under_a_recorder(env, &row(base, "apart"), false, "", Some);
    assert!(!apart.signalled, "the parent took a signal");
    assert!(!apart.sent, "the stand-in marked a send");
    assert_eq!(
        apart.went_on,
        report(3, apart.recorder, apart.recorder, apart.leader)
    );

    let absent = under_a_recorder(env, &row(base, "absent"), true, "sleep() { :; }; ", |_| {
        None
    });
    assert!(!absent.signalled, "the parent took a signal");
    assert!(!absent.sent, "the stand-in marked a send");
    assert_eq!(absent.went_on, "1 [] [] []");

    start_role(GUARD_CASE, &row(base, "orphans"), env, true);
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

#[test]
fn the_window_variables_over_an_empty_directory_still_start_each_role() {
    for case in [SPAWN_CASE, SCORE_CASE, GUARD_CASE] {
        let ran = without_token(case, &[WINDOW, STARTED]);
        let stdout = ran.passed();
        assert_eq!(stdout.matches(PASSED).count(), 1, "{}", ran.shown);
        let named = without_token_with(case, &[STARTED], &[(WINDOW, case)]);
        let stdout = named.passed();
        assert_eq!(stdout.matches(PASSED).count(), 1, "{}", named.shown);
    }
}
