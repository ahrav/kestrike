use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use super::{Launch, execute, stop};
use crate::measurement_frame::test_support::shell_word;
use crate::orderings::verdicts::{Verdict, loom_result};
use crate::paths::tests::Scratch;
use crate::process::tests::{
    Held, Member, WATCH_BEGINS, group_script, open_record, pid_of, released,
};
use crate::process::{
    GroupStopped, INTERRUPT, Interrupt, Leader, install_handlers, leader_left_within,
};
use crate::restart::{Start, started_again};
use crate::tools::weaken_orderings::halt::Halt;

/// `watched` begins the watch of the worker of the [`group`] whose marker directory is `marker`, once
/// the leader has written its pid.
fn watched(marker: &Path, started: Instant) -> Member {
    Member::watch(&read(&marker.join("leader")), &read(&marker.join("worker"))).began(started)
}

fn words(argv: &[&str]) -> Vec<OsString> {
    argv.iter().map(OsString::from).collect()
}

/// `group` is a command whose leader writes `leader` once its same-group worker, which ignores SIGTERM,
/// has written its pid to `worker`. The marker directory is the command's argument. Each loop of the two
/// ends once `marker` is gone or after about 120 seconds, and the leader exits without its marker where
/// the worker's never appears, so a case's group ends with the case's scratch directory, or within that
/// bound where the directory stays, and the teardown signals no process.
fn group(marker: &Path, leader_ignores_term: bool) -> Vec<OsString> {
    let mut argv = words(&["sh", "-c", &group_script(leader_ignores_term), "sh"]);
    argv.push(marker.as_os_str().to_owned());
    argv
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn wait_for(path: &Path) {
    let start = Instant::now();
    while !std::fs::metadata(path).is_ok_and(|status| status.len() > 0) {
        assert!(
            start.elapsed() < WATCH_BEGINS,
            "{} within {WATCH_BEGINS:?}",
            path.display()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

const ROLE: &str = "KESTRIKE_WEAKEN_EXECUTE_ROLE";
const STARTED: &str = "KESTRIKE_WEAKEN_EXECUTE_STARTED";

struct Ended(Child);

/// The drop sends SIGKILL to the role and waits for its end for at most the grace of a stop, so an
/// unwinding case returns where the kill has failed or the role's end is late.
impl Drop for Ended {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = crate::process::exited_within(&mut self.0, crate::process::GRACE, None);
    }
}

/// A run whose handlers stand gets SIGTERM while its test runs; the test's group is stopped before the
/// run ends, so no process of it stays, its worker that ignores SIGTERM included. The run is this test
/// executable started again in that role, with its standard output discarded: the role's test harness
/// prints the start of a result line there and the role exits before the line ends.
#[test]
fn an_interrupted_command_leaves_no_process_behind() {
    if started_again(STARTED).is_some() {
        let marker = std::env::var_os(ROLE).expect("the role is given a directory");
        let marker = PathBuf::from(marker);
        // SAFETY: `signal` accepts `SIG_DFL` as a disposition for `SIGTERM`.
        let previous = unsafe { libc::signal(libc::SIGTERM, libc::SIG_DFL) };
        assert_ne!(previous, libc::SIG_ERR, "SIGTERM takes its default action");
        install_handlers().expect("the handlers stand");
        let argv = group(&marker, false);
        let ran = execute(
            &Launch::new(&INTERRUPT),
            &argv,
            Path::new("."),
            None,
            Duration::from_secs(120),
            &marker.join("out"),
        );
        if !matches!(ran, Err(Halt::Interrupted(libc::SIGTERM))) {
            eprintln!("the role's run returned {ran:?}");
            std::process::exit(3);
        }
        std::process::exit(0);
    }
    let scratch = Scratch::new("weaken-execute");
    let name = module_path!()
        .split_once("::")
        .map_or("", |(_, rest)| rest)
        .to_owned()
        + "::an_interrupted_command_leaves_no_process_behind";
    let started = Instant::now();
    let mut command = Command::new(std::env::current_exe().expect("the test executable"));
    command
        .args([name.as_str(), "--exact", "--nocapture", "--test-threads=1"])
        .env(ROLE, &scratch.0)
        .stdout(Stdio::null());
    let token = Start::of(&mut command, STARTED);
    crate::process::refuse_ignored_sigchld().expect("the role's exit can be read");
    let mut child = Ended(command.spawn().expect("the role starts"));
    wait_for(&scratch.0.join("leader"));
    let pid = read(&scratch.0.join("leader"));
    let (leader, worker) = (
        Member::watch(&pid, &pid).began(started),
        watched(&scratch.0, started),
    );
    let role = libc::pid_t::try_from(child.0.id()).expect("a pid");
    // SAFETY: `kill` takes two integers and touches no memory of the caller.
    assert_eq!(unsafe { libc::kill(role, libc::SIGTERM) }, 0);
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.0.try_wait().expect("the wait runs") {
            break status;
        }
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "the run ends within 30 s"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(
        status.code(),
        Some(0),
        "the run ended by its signal's interruption"
    );
    token.expect_taken();
    leader.assert_gone("the test's leader");
    worker.assert_gone("the test's worker, which ignores SIGTERM,");
}

#[test]
fn the_run_roles_run_only_with_the_token_of_their_start() {
    crate::restart::runs_its_own_rows(
        module_path!(),
        "an_interrupted_command_leaves_no_process_behind",
        STARTED,
        &[ROLE],
        1,
    );
    crate::restart::runs_its_own_rows(
        module_path!(),
        "a_child_takes_sigxfsz_at_its_default_action",
        FSIZE_STARTED,
        &[FSIZE_ROLE],
        1,
    );
}

/// A deadline ends the wait with no exit code, the stop ends the worker that ignores SIGTERM, and the
/// loom judgment of a run with no exit code is a timeout. The group stands before the wait's first poll,
/// and the deadline counts from before the start. The leader takes SIGTERM at its default action,
/// whatever disposition this process inherited, so the stop's first signal ends it.
#[test]
fn a_deadline_ends_the_whole_process_group() {
    let scratch = Scratch::new("weaken-deadline");
    let interrupt = Interrupt::new();
    let leader_file = scratch.0.join("leader");
    let worker = std::cell::RefCell::new(None);
    let started = Instant::now();
    let on_start = |_: &Child| {
        wait_for(&leader_file);
        worker.replace(Some(watched(&scratch.0, started)));
    };
    let mut argv = words(&["/usr/bin/env", "--default-signal=TERM"]);
    argv.extend(group(&scratch.0, false));
    let (code, seconds) = execute(
        &Launch {
            started: &on_start,
            ..Launch::new(&interrupt)
        },
        &argv,
        Path::new("."),
        None,
        Duration::from_secs(2),
        &scratch.0.join("out"),
    )
    .expect("the run ends");
    assert!(scratch.0.join("leader").is_file());
    assert_eq!(code, None);
    assert!(seconds < 30.0, "{seconds}");
    let worker = worker.take().expect("the group stood");
    worker.assert_gone("the worker");
    assert_eq!(
        loom_result(
            "",
            code,
            "a departed record whose owner had not ended",
            true,
            None
        )
        .expect("judged"),
        (Verdict::NoVerdict, "timeout".to_owned())
    );
}

/// `leader` starts the group with a leader that ignores SIGTERM in a session of its own and returns once
/// the leader has written its pid. The leader is [`Held`] from its spawn, so a failure here or in the
/// case, ahead of the stop that reaps the leader, leaves no child unreaped.
fn leader(marker: &Path) -> Held {
    let argv = group(marker, true);
    let mut command = Command::new(&argv[0]);
    command.args(&argv[1..]);
    super::lead_session(&mut command, crate::process::Environment::Inherited)
        .expect("the hooks register");
    crate::process::refuse_ignored_sigchld().expect("SIGCHLD leaves an ended child waitable");
    let child = Held::new(command.spawn().expect("the leader starts"));
    wait_for(&marker.join("leader"));
    child
}

/// A signal delivered half a second into a 30-second grace ends it: the group gets SIGKILL, the leader is
/// reaped and the worker is gone well before the grace would end.
#[test]
fn a_second_signal_during_the_grace_still_kills_the_group() {
    let scratch = Scratch::new("weaken-grace");
    let started = Instant::now();
    let mut child = leader(&scratch.0);
    let worker = watched(&scratch.0, started);
    let interrupt = Interrupt::new();
    let launch = Launch {
        grace: Duration::from_secs(30),
        ..Launch::new(&interrupt)
    };
    let start = Instant::now();
    let stopped = std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(500));
            interrupt.record(libc::SIGTERM);
        });
        stop(&mut child, &launch, 0).expect("the stop runs")
    });
    assert!(
        start.elapsed() < Duration::from_secs(20),
        "{:?}",
        start.elapsed()
    );
    assert!(matches!(stopped, GroupStopped::Reaped(_)), "{stopped:?}");
    assert_eq!(interrupt.recorded(), Some(libc::SIGTERM));
    worker.assert_gone("the worker");
}

/// `execute` stops and reaps the child and returns within 10 seconds of the start hook recording
/// SIGTERM. `execute` releases the interrupt hold and returns `Err(Halt::Interrupted(libc::SIGTERM))`.
/// The start hook records SIGTERM once the child has written its marker, which the shell does after
/// `env` has set SIGTERM to its default action, or once `WATCH_BEGINS` has passed without the
/// marker. After `execute` returns, the test asserts that the start hook observed a nonempty marker
/// before recording SIGTERM.
#[test]
fn a_signal_while_a_child_starts_stops_that_child() {
    let scratch = Scratch::new("weaken-spawn");
    let interrupt = Interrupt::new();
    let started = std::cell::RefCell::new(None);
    let ready = scratch.0.join("ready");
    let written = || std::fs::metadata(&ready).is_ok_and(|status| status.len() > 0);
    let readied = std::cell::Cell::new(false);
    let sent = std::cell::Cell::new(None);
    let on_start = |child: &Child| {
        *started.borrow_mut() = Some(open_record(pid_of(child)));
        let begun = Instant::now();
        while !written() && begun.elapsed() < WATCH_BEGINS {
            std::thread::sleep(Duration::from_millis(10));
        }
        readied.set(written());
        interrupt.record(libc::SIGTERM);
        sent.set(Some(Instant::now()));
    };
    let launch = Launch {
        started: &on_start,
        ..Launch::new(&interrupt)
    };
    let mut argv = words(&["/usr/bin/env", "--default-signal=TERM", "sh", "-c"]);
    argv.extend(words(&["echo ready > \"$1\" && exec sleep 60", "sh"]));
    argv.push(ready.clone().into_os_string());
    let ran = execute(
        &launch,
        &argv,
        Path::new("."),
        None,
        Duration::from_secs(120),
        &scratch.0.join("out"),
    );
    assert!(
        readied.get(),
        "the child wrote its marker within {WATCH_BEGINS:?}"
    );
    assert!(
        matches!(ran, Err(Halt::Interrupted(libc::SIGTERM))),
        "{ran:?}"
    );
    let took = sent.get().expect("the child started").elapsed();
    assert!(
        took < Duration::from_secs(10),
        "the wait ended at once: {took:?}"
    );
    assert!(!interrupt.held());
    let kept = started.take().expect("the child started");
    assert!(released(&kept), "the stop reaped the child");
}

#[test]
fn the_signal_cases_pass_where_the_runner_ignores_sigterm_and_blocks_sigxfsz() {
    for name in [
        "a_signal_while_a_child_starts_stops_that_child",
        "a_deadline_ends_the_whole_process_group",
    ] {
        let options = ["--ignore-signal=TERM", "--block-signal=XFSZ"];
        crate::restart::passes_under(module_path!(), name, &options);
    }
}

/// A signal recorded after a test's group has ended still ends the run, and the hold is released; a
/// command that cannot start releases the hold too.
#[test]
fn a_signal_after_the_stop_is_raised_and_the_hold_is_released() {
    let scratch = Scratch::new("weaken-release");
    let interrupt = Interrupt::new();
    let after = || interrupt.record(libc::SIGTERM);
    let launch = Launch {
        stopped: &after,
        ..Launch::new(&interrupt)
    };
    let ran = execute(
        &launch,
        &words(&["true"]),
        Path::new("."),
        None,
        Duration::from_secs(120),
        &scratch.0.join("out"),
    );
    assert!(
        matches!(ran, Err(Halt::Interrupted(libc::SIGTERM))),
        "{ran:?}"
    );
    assert!(!interrupt.held());
    let quiet = Interrupt::new();
    let absent = scratch.0.join("absent");
    let ran = execute(
        &Launch::new(&quiet),
        &[absent.into_os_string()],
        Path::new("."),
        None,
        Duration::from_secs(120),
        &scratch.0.join("absent.out"),
    );
    assert!(matches!(ran, Err(Halt::Failed(_))), "{ran:?}");
    assert!(!quiet.held());
}

/// A hold records signals: a hold with none releases quietly, a nested hold shares the outer one's record
/// and leaves the report to it, and the outermost release reports the first signal, in place of the
/// block's own failure but after the block's own interruption.
#[test]
fn a_hold_records_signals_and_raises_one_at_its_release() {
    let interrupt = Interrupt::new();
    let quiet: Result<(), Halt> = super::holding(&interrupt, || Ok(()));
    assert!(quiet.is_ok());
    assert!(!interrupt.held());
    let mut reached = Vec::new();
    let failed: Result<(), Halt> = super::holding(&interrupt, || {
        let inner: Result<(), Halt> = super::holding(&interrupt, || {
            interrupt.record(libc::SIGTERM);
            Ok(())
        });
        assert!(
            inner.is_ok(),
            "a nested hold leaves the report to the outer one"
        );
        assert!(interrupt.held());
        interrupt.record(libc::SIGTERM);
        reached.push(interrupt.deliveries());
        Err(Halt::failed("the block's own failure"))
    });
    assert_eq!(reached, [2]);
    assert!(
        matches!(failed, Err(Halt::Interrupted(libc::SIGTERM))),
        "{failed:?}"
    );
    assert!(!interrupt.held());
    let other = Interrupt::new();
    let own: Result<(), Halt> = super::holding(&other, || {
        other.record(libc::SIGHUP);
        Err(Halt::Interrupted(libc::SIGINT))
    });
    assert!(
        matches!(own, Err(Halt::Interrupted(libc::SIGINT))),
        "{own:?}"
    );
}

/// A row of the grace case: its name, the signals delivered as the child starts, a signal delivered a
/// second into the stop, the deadline in seconds and the bounds of the seconds from the start to the end.
type Further = (&'static str, &'static [i32], Option<i32>, u64, f64, f64);

/// With a leader that ignores SIGTERM and a 6-second grace: the signal that ends the wait keeps the
/// grace; a second one ends it, whether both arrive before the wait reads them or the second arrives
/// during the grace; and after a deadline the first signal ends it.
#[test]
fn a_further_signal_ends_the_grace_and_the_one_that_ended_the_wait_keeps_it() {
    #[rustfmt::skip]
    let rows: [Further; 4] = [
        ("one", &[libc::SIGINT], None, 120, 6.0, 12.0),
        ("two at once", &[libc::SIGINT, libc::SIGHUP], None, 120, 0.0, 4.0),
        ("a second later", &[libc::SIGINT], Some(libc::SIGHUP), 120, 0.0, 5.0),
        ("one after a deadline", &[], Some(libc::SIGHUP), 1, 0.0, 5.0),
    ];
    for (name, at_once, later, deadline, least, most) in rows {
        let scratch = Scratch::new("weaken-further");
        let interrupt = Interrupt::new();
        let sent = std::cell::Cell::new(None);
        let worker = std::cell::RefCell::new(None);
        let leader_file = scratch.0.join("leader");
        let started = Instant::now();
        let on_start = |_: &Child| {
            wait_for(&leader_file);
            worker.replace(Some(watched(&scratch.0, started)));
            for &signal in at_once {
                interrupt.record(signal);
            }
            sent.set(Some(Instant::now()));
        };
        std::thread::scope(|scope| {
            let on_stop = || {
                if let Some(signal) = later {
                    let interrupt = &interrupt;
                    scope.spawn(move || {
                        std::thread::sleep(Duration::from_secs(1));
                        interrupt.record(signal);
                    });
                }
            };
            let launch = Launch {
                grace: Duration::from_secs(6),
                started: &on_start,
                stopping: &on_stop,
                ..Launch::new(&interrupt)
            };
            let ran = execute(
                &launch,
                &group(&scratch.0, true),
                Path::new("."),
                None,
                Duration::from_secs(deadline),
                &scratch.0.join("out"),
            );
            let took = sent
                .get()
                .expect("the child started")
                .elapsed()
                .as_secs_f64();
            assert!(matches!(ran, Err(Halt::Interrupted(_))), "{name}: {ran:?}");
            assert!(least <= took && took < most, "{name}: {took}");
        });
        let worker = worker.take().expect("the group stood");
        worker.assert_gone(&format!("{name}: the worker"));
        assert!(!interrupt.held(), "{name}");
    }
}

/// An output name a link already takes is refused before the child starts: the link's target keeps its
/// bytes and the command never runs. The command's text, run through `sh -c` ahead of the call, writes
/// its mark, so the mark's absence behind the refusal shows that the command never ran.
#[test]
fn an_output_name_already_taken_is_refused_before_the_child_starts() {
    let scratch = Scratch::new("weaken-taken");
    let outside = scratch.0.join("outside");
    std::fs::write(&outside, "kept").expect("written");
    std::os::unix::fs::symlink(&outside, scratch.0.join("out")).expect("linked");
    let mark = scratch.0.join("ran");
    let touch = format!("touch {}", shell_word(&mark));
    let control = Command::new("sh")
        .args(["-c", &touch])
        .status()
        .expect("the shell starts");
    assert!(control.success(), "the text ends with status 0: {control}");
    assert!(mark.exists(), "the text writes its mark where it runs");
    std::fs::remove_file(&mark).expect("the mark is removed");
    let interrupt = Interrupt::new();
    let ran = execute(
        &Launch::new(&interrupt),
        &words(&["sh", "-c", &touch]),
        Path::new("."),
        None,
        Duration::from_secs(10),
        &scratch.0.join("out"),
    );
    assert!(
        matches!(&ran, Err(Halt::Failed(message)) if message.contains("exists")),
        "{ran:?}"
    );
    assert_eq!(read(&outside), "kept");
    assert!(!scratch.0.join("ran").exists());
}

/// A test whose exit is first seen after its deadline counts as an exit, not a timeout: the poll reads the
/// leader's state before the clock. The child has exited before the wait starts, with a budget already
/// spent.
#[test]
fn an_exit_first_seen_after_the_deadline_counts_as_an_exit() {
    let scratch = Scratch::new("weaken-late-exit");
    let interrupt = Interrupt::new();
    let exit = std::cell::Cell::new(None);
    let on_start = |child: &Child| {
        exit.set(Some(leader_left_within(
            child.id(),
            Duration::from_secs(30),
            Duration::from_millis(5),
            &|| false,
        )));
        std::thread::sleep(Duration::from_millis(50));
    };
    let launch = Launch {
        started: &on_start,
        ..Launch::new(&interrupt)
    };
    let ran = execute(
        &launch,
        &words(&["sh", "-c", "exit 3"]),
        Path::new("."),
        None,
        Duration::from_millis(10),
        &scratch.0.join("out"),
    );
    let exit = exit.take();
    assert!(
        matches!(exit, Some(Ok(Leader::Exited))),
        "the child had exited and was held unreaped before the wait began: {exit:?}"
    );
    let (code, _) = ran.expect("the run ends");
    assert_eq!(code, Some(3));
}

/// A signal recorded once the deadline has passed but before the wait's poll reads the record is read by
/// that poll, which reads the record before the clock: the delivery is spent, so the stop's grace runs to
/// its end and only a further signal would end it early. The child's start counts in the run's 15 seconds
/// and in the 30 seconds to the watch of its worker.
#[test]
fn a_signal_recorded_by_the_deciding_poll_keeps_the_grace() {
    let scratch = Scratch::new("weaken-after-deadline");
    let interrupt = Interrupt::new();
    let leader_file = scratch.0.join("leader");
    let worker = std::cell::RefCell::new(None);
    let started = Instant::now();
    let on_start = |_: &Child| {
        wait_for(&leader_file);
        worker.replace(Some(watched(&scratch.0, started)));
        std::thread::sleep(Duration::from_millis(1500));
        interrupt.record(libc::SIGHUP);
    };
    let launch = Launch {
        grace: Duration::from_secs(3),
        started: &on_start,
        ..Launch::new(&interrupt)
    };
    let start = Instant::now();
    let ran = execute(
        &launch,
        &group(&scratch.0, true),
        Path::new("."),
        None,
        Duration::from_secs(1),
        &scratch.0.join("out"),
    );
    let took = start.elapsed();
    assert!(
        matches!(ran, Err(Halt::Interrupted(libc::SIGHUP))),
        "{ran:?}"
    );
    assert!(
        took >= Duration::from_millis(4500) && took < Duration::from_secs(15),
        "the 3 s grace ran to its end after the 1.5 s start: {took:?}"
    );
    let worker = worker.take().expect("the group stood");
    worker.assert_gone("the worker");
}

/// A test whose leader ends by its own signal gives the negated signal number as its exit code.
#[test]
fn a_test_that_its_own_signal_ends_gives_the_negated_number() {
    let scratch = Scratch::new("weaken-own-signal");
    let interrupt = Interrupt::new();
    let (code, _) = execute(
        &Launch::new(&interrupt),
        &words(&["sh", "-c", "kill -9 $$"]),
        Path::new("."),
        None,
        Duration::from_secs(60),
        &scratch.0.join("out"),
    )
    .expect("the run ends");
    assert_eq!(code, Some(-libc::SIGKILL));
}

const FSIZE_ROLE: &str = "KESTRIKE_WEAKEN_CHILD_FSIZE_ROLE";
const FSIZE_STARTED: &str = "KESTRIKE_WEAKEN_CHILD_FSIZE_STARTED";

/// A child started through the run's launch hook takes SIGXFSZ at its default action, though the run
/// ignores it: past the soft file size limit the child's write ends it by SIGXFSZ. The run is this test
/// executable started again in that role, with SIGXFSZ ignored and a limit of 100 bytes.
#[test]
fn a_child_takes_sigxfsz_at_its_default_action() {
    use std::os::unix::process::ExitStatusExt;
    if started_again(FSIZE_STARTED).is_some() {
        let at = std::env::var_os(FSIZE_ROLE).expect("the role is given a directory");
        let at = PathBuf::from(at);
        // SAFETY: `signal` takes a signal number and a disposition constant; `getrlimit` and `setrlimit`
        // read and write a local record that outlives the calls.
        let set = unsafe {
            libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
            let core = libc::rlimit {
                rlim_cur: 0,
                rlim_max: 0,
            };
            assert_eq!(libc::setrlimit(libc::RLIMIT_CORE, &core), 0);
            let mut limits: libc::rlimit = std::mem::zeroed();
            libc::getrlimit(libc::RLIMIT_FSIZE, &mut limits);
            limits.rlim_cur = limits.rlim_max.min(100);
            libc::setrlimit(libc::RLIMIT_FSIZE, &limits)
        };
        assert_eq!(set, 0);
        // SAFETY: `sigemptyset` initializes the set before `sigaddset` and `pthread_sigmask` read it.
        let unblocked = unsafe {
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::sigaddset(&mut set, libc::SIGXFSZ);
            libc::pthread_sigmask(libc::SIG_UNBLOCK, &set, std::ptr::null_mut())
        };
        assert_eq!(unblocked, 0, "SIGXFSZ is unblocked");
        let mut command = Command::new("sh");
        command
            .args(["-c", r#"exec head -c 200 /dev/zero > "$1""#, "sh"])
            .arg(at.join("big"));
        super::with_defaults(&mut command, crate::process::Environment::Inherited)
            .expect("the hooks register");
        let status = command.status().expect("the child runs");
        eprintln!("{status:?}");
        std::process::exit(if status.signal() == Some(libc::SIGXFSZ) {
            0
        } else {
            3
        });
    }
    let scratch = Scratch::new("weaken-child-fsize");
    let name = module_path!()
        .split_once("::")
        .map_or("", |(_, rest)| rest)
        .to_owned()
        + "::a_child_takes_sigxfsz_at_its_default_action";
    let mut command = Command::new(std::env::current_exe().expect("the test executable"));
    command
        .args([name.as_str(), "--exact", "--nocapture", "--test-threads=1"])
        .env(FSIZE_ROLE, &scratch.0);
    let token = Start::of(&mut command, FSIZE_STARTED);
    let status = command.output().expect("the role runs");
    assert_eq!(
        status.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&status.stderr)
    );
    token.expect_taken();
}

#[test]
fn a_test_program_without_an_interpreter_line_fails_its_start_and_no_shell_runs_it() {
    let probe = crate::process::tests::probe(crate::process::tests::ambient());
    for (interpreter, cleared) in [(false, true), (false, false), (true, true), (true, false)] {
        let scratch = Scratch::new("execute-refused");
        let bin = scratch.0.join("bin");
        std::fs::create_dir(&bin).expect("the directory is made");
        let line = if interpreter { "#!/bin/sh\n" } else { "" };
        let text = format!(
            "{line}echo ran > \"${{0%/*}}/ran\"\nread -r _ _ _ _ _ session _ < /proc/$$/stat\n\
             [ \"$session\" = \"$$\" ] && echo leads\n\
             {probe}\n"
        );
        crate::fixtures::tests::script(&bin.join("tool"), &text);
        let env = [(
            OsString::from("PATH"),
            std::env::join_paths([bin.as_path(), Path::new("/usr/bin"), Path::new("/bin")])
                .expect("the entries hold no colon"),
        )];
        let program = if cleared {
            OsString::from("tool")
        } else {
            bin.join("tool").into_os_string()
        };
        let output = scratch.0.join("output");
        let ran = execute(
            &Launch::new(&Interrupt::new()),
            &[program],
            &scratch.0,
            cleared.then_some(&env[..]),
            Duration::from_secs(60),
            &output,
        );
        let marker = bin
            .join("ran")
            .try_exists()
            .expect("the marker's entry reads");
        assert_eq!(marker, interpreter, "{cleared}");
        if interpreter {
            let (code, _) = ran.unwrap_or_else(|_| panic!("the program runs: {cleared}"));
            assert_eq!(code, Some(0), "{cleared}");
            let found = if cleared { "absent" } else { "present" };
            assert_eq!(
                std::fs::read_to_string(&output).expect("the output reads"),
                format!("leads\n{found}\n")
            );
        } else {
            let Err(Halt::Failed(message)) = ran else {
                panic!("the start fails: {cleared}");
            };
            let named = if cleared {
                "tool".to_owned()
            } else {
                bin.join("tool").display().to_string()
            };
            assert_eq!(message, format!("{named}: Exec format error (os error 8)"));
        }
    }
}
