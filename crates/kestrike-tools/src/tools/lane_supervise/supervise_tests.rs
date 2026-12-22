use std::cell::{Cell, OnceCell, RefCell};
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use super::{
    Cleared, End, Grace, Kernel, Mark, REAP, Request, TIMED_OUT, UNREAD, cleared, pinned, piped,
    piped_through, probed, reporting, run, settled, stated, stopped, supervised,
};
use crate::paths::tests::Scratch;
use crate::process::{self, Environment, Held, Interrupt};

const HANG: Duration = Duration::from_secs(60);

type Reading<'a> = &'a dyn Fn(u32) -> io::Result<Held>;

fn leader(program: &str, arguments: &[&str]) -> Child {
    let mut command = Command::new(program);
    command
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    process::session(&mut command);
    process::exec_last(&mut command, Environment::Inherited)
        .and_then(|()| command.spawn())
        .expect("the leader starts")
}

fn ended(pid: u32) -> Held {
    let began = Instant::now();
    loop {
        let read = process::held(pid).expect("the child's state reads");
        if read != Held::Running {
            return read;
        }
        assert!(began.elapsed() < HANG, "the child {pid} runs on");
        thread::sleep(Duration::from_millis(5));
    }
}

/// `left` reads the state of the child at `id`. An `id` of 0 stands for a run in which the tool
/// signalled no group and reads as `None`: `waitid` answers `EINVAL` for the process ID 0.
fn left(id: u32) -> Option<Held> {
    (id != 0).then(|| process::held(id).expect("the child's state reads"))
}

fn words(words: &[&str]) -> Vec<OsString> {
    words.iter().map(OsString::from).collect()
}

fn requested<'a>(limit: Duration, shown: &str, command: &'a [OsString]) -> Request<'a> {
    Request {
        drain: false,
        end: None,
        stated: super::STATED,
        launch: super::LAUNCH,
        limit,
        shown: shown.to_owned(),
        program: &command[0],
        arguments: &command[1..],
    }
}

/// `behind_the_probe` treats the first PID as the probe and uses `process::held` for every read of
/// that PID. `script` receives each non-probe PID and the total number of prior calls to `script`.
fn behind_the_probe<'a>(
    script: impl Fn(u32, usize) -> io::Result<Held> + 'a,
) -> impl Fn(u32) -> io::Result<Held> + 'a {
    let (probe, given) = (Cell::new(None), Cell::new(0));
    move |pid| {
        if probe.get().unwrap_or(pid) == pid {
            probe.set(Some(pid));
            return process::held(pid);
        }
        script(pid, given.replace(given.get() + 1))
    }
}

/// With `Duration::ZERO`, the wait's single command read returns the scripted `Held::Running`. The
/// script records SIGTERM inside the last read. SIGTERM takes precedence over the last read's
/// result for both commands.
#[test]
fn a_signal_recorded_during_the_last_reading_stops_the_group_with_the_signal_s_code() {
    let rows: [&[&str]; 2] = [&["sh", "-c", "exit 5"], &["sleep", "600"]];
    let ends = rows.map(|command| {
        let interrupt = Interrupt::new();
        let (sends, lines) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
        let held = behind_the_probe(|pid, given| match (given, command[0]) {
            (0, _) => Ok(Held::Running),
            (1, "sh") => {
                interrupt.record(libc::SIGTERM);
                Ok(ended(pid))
            }
            (1, _) => {
                interrupt.record(libc::SIGTERM);
                process::held(pid)
            }
            _ => process::held(pid),
        });
        let signal = |group: libc::pid_t, signal: libc::c_int| {
            sends.borrow_mut().push(signal);
            (Kernel::REAL.signal)(group, signal)
        };
        let kernel = Kernel {
            held: &held,
            signal: &signal,
            say: &|line| lines.borrow_mut().push(line),
            ..Kernel::REAL
        };
        let command = words(command);
        let request = requested(Duration::ZERO, "0", &command);
        let code = supervised(&request, &kernel, &interrupt);
        (code, sends.into_inner(), lines.into_inner())
    });
    let stopped = (
        143,
        vec![libc::SIGTERM, libc::SIGKILL],
        Vec::<String>::new(),
    );
    assert_eq!(ends, [stopped.clone(), stopped]);
}

#[test]
fn a_signal_recorded_as_the_wait_reads_the_leader_s_end_stops_the_group() {
    let interrupt = Interrupt::new();
    let (sends, lines) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
    let held = behind_the_probe(|pid, given| {
        if given > 0 {
            return process::held(pid);
        }
        interrupt.record(libc::SIGTERM);
        Ok(ended(pid))
    });
    let signal = |group: libc::pid_t, signal: libc::c_int| {
        sends.borrow_mut().push(signal);
        (Kernel::REAL.signal)(group, signal)
    };
    let kernel = Kernel {
        held: &held,
        signal: &signal,
        say: &|line| lines.borrow_mut().push(line),
        ..Kernel::REAL
    };
    let command = words(&["sh", "-c", "exit 5"]);
    let request = requested(Duration::from_secs(30), "30", &command);
    assert_eq!(supervised(&request, &kernel, &interrupt), 143);
    assert_eq!(*sends.borrow(), [libc::SIGTERM, libc::SIGKILL]);
    assert_eq!(*lines.borrow(), [] as [String; 0]);
}

/// The drain and deadline cases inject `EPERM` when `supervised` sends `SIGKILL`. The SIGTERM case
/// injects `EPERM` into each state reading after `SIGKILL`. Each case returns `UNREAD`.
#[test]
fn a_clearing_or_a_reap_that_fails_gives_the_code_of_an_unread_exit() {
    let rows: [(&[&str], bool, u64, bool); 3] = [
        (&["sh", "-c", "exit 5"], true, 30, false),
        (&["sleep", "600"], false, 0, false),
        (&["sleep", "600"], false, 30, true),
    ];
    let refusal = || io::Error::from_raw_os_error(libc::EPERM);
    let ends = rows.map(|(command, drain, limit, unread)| {
        let interrupt = Interrupt::new();
        let (sends, lines) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
        let group = Cell::new(0);
        let held = behind_the_probe(|pid, given| match (given, unread) {
            (0, true) => {
                interrupt.record(libc::SIGTERM);
                Ok(Held::Running)
            }
            (0, false) if limit == 0 => Ok(Held::Running),
            (_, true) if sends.borrow().contains(&libc::SIGKILL) => Err(refusal()),
            _ => process::held(pid),
        });
        let signal = |to: libc::pid_t, signal: libc::c_int| {
            group.set(to);
            sends.borrow_mut().push(signal);
            if signal == libc::SIGKILL && !unread {
                return Err(refusal());
            }
            (Kernel::REAL.signal)(to, signal)
        };
        let kernel = Kernel {
            held: &held,
            signal: &signal,
            say: &|line| lines.borrow_mut().push(line),
            ..Kernel::REAL
        };
        let command = words(command);
        let request = Request {
            drain,
            ..requested(Duration::from_secs(limit), "0", &command)
        };
        let code = supervised(&request, &kernel, &interrupt);
        // The row knows the command by the group the tool signalled, so it reaps one only behind
        // a signal.
        if unread && group.get() != 0 {
            assert!(matches!(ended(group.get().unsigned_abs()), Held::Ended(_)));
            // SAFETY: a null status pointer makes `waitpid` store nothing, and `group` holds the
            // ID of the command, which the row leaves unreaped.
            unsafe { libc::waitpid(group.get(), std::ptr::null_mut(), libc::WNOHANG) };
        }
        let named = format!("({})", group.get());
        let lines = lines.into_inner();
        let lines: Vec<String> = lines
            .iter()
            .map(|line| line.replace(&named, "(ID)"))
            .collect();
        (code, lines)
    });
    let refused = "Operation not permitted (os error 1)";
    let said = [
        vec![format!(
            "deadline: the group of sh (ID) was not cleared: {refused}"
        )],
        vec![
            "deadline: sleep passed 0; stopping it".to_owned(),
            format!("deadline: the group of sleep (ID) was not cleared: {refused}"),
        ],
        vec![format!(
            "deadline: the state of sleep (ID) cannot be read: {refused}"
        )],
    ];
    assert_eq!(ends, said.map(|lines| (UNREAD, lines)));
}

type Pass = fn() -> io::Result<bool>;

/// `Outlasted` holds the exit code, the attempted signals in order, the normalized lines, the two
/// spans [`outlasted`] measures, and whether `left` read the command as `Held::Gone`.
type Outlasted = (
    u8,
    Vec<libc::c_int>,
    Vec<String>,
    (Duration, Duration),
    bool,
);

/// Before the first `SIGKILL`, `live` reports `Ok(false)` so the grace period ends when the
/// command exits. `pass` controls the post-`SIGKILL` liveness check.
///
/// The first span of [`Outlasted`] runs from the first `SIGTERM` attempt to the last `SIGKILL`
/// attempt, and the second from that `SIGKILL` attempt to a clock reading taken after
/// `supervised` returns. A missing attempt takes the clock reading `began` in its place. Beside
/// [`Outlasted`], `outlasted` returns the time from the first line that ends in `; stopping it`
/// to the first `SIGTERM` attempt when both events occur, and `None` otherwise.
fn outlasted(
    command: &[&str],
    drain: bool,
    refused: bool,
    pass: Pass,
) -> (Outlasted, Option<Duration>) {
    let (sends, lines) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
    let (group, termed, killed) = (Cell::new(0), Cell::new(None), Cell::new(None));
    let stopping = Cell::new(None);
    let signal = |to: libc::pid_t, signal: libc::c_int| {
        group.set(to);
        sends.borrow_mut().push(signal);
        match signal {
            libc::SIGTERM => termed.set(termed.get().or_else(|| Some(Instant::now()))),
            libc::SIGKILL => killed.set(Some(Instant::now())),
            _ => {}
        }
        if refused && signal == libc::SIGTERM {
            return Err(io::Error::from_raw_os_error(libc::EPERM));
        }
        (Kernel::REAL.signal)(to, signal)
    };
    let live = |_| {
        if sends.borrow().contains(&libc::SIGKILL) {
            pass()
        } else {
            Ok(false)
        }
    };
    let say = |line: String| {
        if line.ends_with("; stopping it") {
            stopping.set(stopping.get().or_else(|| Some(Instant::now())));
        }
        lines.borrow_mut().push(line);
    };
    let kernel = Kernel {
        signal: &signal,
        live: &live,
        say: &say,
        ..Kernel::REAL
    };
    let command = words(command);
    let limit = Duration::from_secs(if drain { 30 } else { 0 });
    let request = Request {
        drain,
        ..requested(limit, "0", &command)
    };
    let began = Instant::now();
    let code = supervised(&request, &kernel, &Interrupt::new());
    let killed = killed.get().unwrap_or(began);
    let stop = stopping.get().zip(termed.get());
    let stop = stop.map(|(said, termed)| termed.duration_since(said));
    let termed = termed.get().unwrap_or(began);
    let spans = (killed.duration_since(termed), killed.elapsed());
    let reaped = left(group.get().unsigned_abs()) == Some(Held::Gone);
    let named = format!("({})", group.get());
    let lines = lines.into_inner();
    let lines = lines
        .iter()
        .map(|line| line.replace(&named, "(ID)"))
        .collect();
    ((code, sends.into_inner(), lines, spans, reaped), stop)
}

/// A stop and a drain return `UNREAD` where each pass behind the SIGKILL, up to `REAP`, reads a
/// running member or fails. The stop returns `TIMED_OUT` when the pass behind the SIGKILL returns
/// `Ok(false)`.
#[test]
fn a_member_that_a_pass_reads_behind_the_kill_gives_the_code_of_an_unread_exit() {
    let rows: [(&[&str], bool, bool, Pass); 4] = [
        (&["sleep", "600"], false, false, || Ok(true)),
        (&["sleep", "600"], false, true, || {
            Err(io::Error::from_raw_os_error(libc::EACCES))
        }),
        (&["sh", "-c", "exit 5"], true, false, || Ok(true)),
        (&["sleep", "600"], false, false, || Ok(false)),
    ];
    let ends = thread::scope(|scope| {
        let runs = rows.map(|(command, drain, refused, pass)| {
            scope.spawn(move || outlasted(command, drain, refused, pass))
        });
        runs.map(|run| run.join().expect("the row returns"))
    });
    let limit = "deadline: sleep passed 0; stopping it".to_owned();
    let behind = format!("{} seconds behind its KILL", REAP.as_secs());
    let said = [
        (
            UNREAD,
            vec![
                limit.clone(),
                format!("deadline: a member of the group of sleep (ID) runs {behind}"),
            ],
        ),
        (
            UNREAD,
            vec![
                limit.clone(),
                "deadline: the TERM to the group of sleep (ID) was refused: Operation not \
                 permitted (os error 1); the group got its KILL"
                    .to_owned(),
                format!(
                    "deadline: the members of the group of sleep (ID) stay unread {behind}: \
                     Permission denied (os error 13)"
                ),
            ],
        ),
        (
            UNREAD,
            vec![format!(
                "deadline: a member of the group of sh (ID) runs {behind}"
            )],
        ),
        (TIMED_OUT, vec![limit]),
    ];
    let read: Vec<_> = ends
        .iter()
        .map(|((code, _, lines, ..), _)| (*code, lines.clone()))
        .collect();
    assert_eq!(read, said);
    let rows = ends.into_iter().zip(said).zip(rows);
    for (((end, stop), (wanted, said)), (_, drain, ..)) in rows {
        let (_, sends, _, (between, behind), reaped) = end;
        assert_eq!(sends, [libc::SIGTERM, libc::SIGKILL], "{said:?}");
        let prompt = stop.map(|stop| stop < REAP);
        let late = "from the line of the stop to the first SIGTERM";
        assert_eq!(
            prompt,
            (!drain).then_some(true),
            "{late}, {stop:?}: {said:?}"
        );
        assert!(between < REAP, "{between:?}: {said:?}");
        assert_eq!(behind >= REAP, wanted == UNREAD, "{behind:?}: {said:?}");
        assert!(behind < REAP + REAP, "{behind:?}: {said:?}");
        assert!(reaped, "the command stays unreaped: {said:?}");
    }
}

#[test]
fn a_signal_comes_ahead_of_an_ended_child_and_a_last_reading_decides_an_expired_clock() {
    let never = || -> io::Result<Held> { panic!("the last reading is taken") };
    let shown = |end: End| format!("{end:?}");
    let (none, term) = (|| None, || Some(15));
    assert_eq!(
        shown(settled(&none, Ok(Some(Held::Ended(7))), never)),
        "Exited"
    );
    assert_eq!(shown(settled(&none, Ok(Some(Held::Gone)), never)), "Gone");
    assert_eq!(
        shown(settled(&term, Ok(Some(Held::Ended(0))), never)),
        "Signal(15)"
    );
    assert_eq!(shown(settled(&term, Ok(None), never)), "Signal(15)");
    assert_eq!(shown(settled(&term, Ok(Some(Held::Gone)), never)), "Gone");
    assert_eq!(
        shown(settled(&none, Ok(None), || Ok(Held::Ended(7)))),
        "Exited"
    );
    assert_eq!(
        shown(settled(&none, Ok(None), || Ok(Held::Running))),
        "Limit"
    );
    assert_eq!(shown(settled(&none, Ok(None), || Ok(Held::Gone))), "Gone");
    for read in [Held::Ended(5), Held::Running] {
        let record = Cell::new(None);
        let last = || {
            record.set(Some(15));
            Ok(read)
        };
        assert_eq!(
            shown(settled(&|| record.get(), Ok(None), last)),
            "Signal(15)",
            "{read:?}"
        );
    }
    let refused = || io::Error::from_raw_os_error(libc::EPERM);
    assert!(matches!(
        settled(&none, Ok(None), || Err(refused())),
        End::Unread(_)
    ));
    assert!(matches!(
        settled(&term, Err(refused()), never),
        End::Unread(_)
    ));
}

#[test]
fn a_command_that_ends_between_the_last_reading_and_the_expired_clock_returns_its_own_status() {
    let rows: [(&[&str], u8, &[&str]); 2] = [
        (&["sh", "-c", "exit 7"], 7, &[]),
        (
            &["sleep", "600"],
            TIMED_OUT,
            &["deadline: sleep passed 0; stopping it"],
        ),
    ];
    for (command, code, said) in rows {
        let (taken, lines) = (Cell::new(0), RefCell::new(Vec::new()));
        let held = behind_the_probe(|pid, given| {
            taken.set(given + 1);
            match (given, code) {
                (0, _) => Ok(Held::Running),
                (1, 7) => Ok(ended(pid)),
                _ => process::held(pid),
            }
        });
        let kernel = Kernel {
            held: &held,
            say: &|line| lines.borrow_mut().push(line),
            ..Kernel::REAL
        };
        let command = words(command);
        let request = requested(Duration::ZERO, "0", &command);
        assert_eq!(supervised(&request, &kernel, &Interrupt::new()), code);
        assert_eq!(*lines.borrow(), said, "{command:?}");
        assert!(taken.get() >= 2, "{command:?}: the last reading was taken");
    }
}

#[test]
fn a_probe_whose_child_reads_as_running_is_refused_at_its_patience() {
    let kernel = Kernel {
        held: &|_| Ok(Held::Running),
        ..Kernel::REAL
    };
    let began = Instant::now();
    let refused = probed(&kernel, Duration::from_secs(1));
    assert_eq!(
        refused,
        Err("the state reading shows a child that exited as running 1s on".to_owned())
    );
    assert!(began.elapsed() < HANG, "{:?}", began.elapsed());
}

#[test]
fn a_refused_state_reading_starts_no_command() {
    let scratch = Scratch::new("lane-supervise");
    let mark = scratch.0.join("ran");
    let command = words(&[
        "sh",
        "-c",
        ": > \"$1\"",
        "sh",
        mark.to_str().expect("UTF-8"),
    ]);
    let absent = scratch.0.join("absent");
    let unstarted = words(&[absent.to_str().expect("UTF-8")]);
    let rows: [(Reading<'_>, &str); 2] = [
        (
            &|_| Err(io::Error::from_raw_os_error(libc::EPERM)),
            "the kernel refused the state reading of a child: Operation not permitted (os error 1)",
        ),
        (
            &|_| Ok(Held::Gone),
            "the state reading answered that an unreaped child of this process is gone",
        ),
    ];
    for (held, reason) in rows {
        let lines = RefCell::new(Vec::new());
        let kernel = Kernel {
            held,
            say: &|line| lines.borrow_mut().push(line),
            ..Kernel::REAL
        };
        let request = requested(Duration::from_secs(30), "30", &unstarted);
        assert_eq!(supervised(&request, &kernel, &Interrupt::new()), UNREAD);
        let said = format!("deadline: {reason}; {} is not started", absent.display());
        assert_eq!(*lines.borrow(), [said]);
    }
    let request = requested(Duration::from_secs(30), "30", &command);
    assert_eq!(supervised(&request, &Kernel::REAL, &Interrupt::new()), 0);
    assert!(mark.exists(), "the command of the control ran");
}

#[test]
fn a_refused_term_still_sends_the_kill_and_the_leader_is_reaped() {
    for refusal in [libc::EPERM, libc::ECHILD, libc::ESRCH] {
        let mut child = leader("sleep", &["600"]);
        let (sends, lines) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
        let signal = |group: libc::pid_t, signal: libc::c_int| {
            sends.borrow_mut().push(signal);
            if signal == libc::SIGTERM {
                return Err(io::Error::from_raw_os_error(refusal));
            }
            (Kernel::REAL.signal)(group, signal)
        };
        let kernel = Kernel {
            signal: &signal,
            say: &|line| lines.borrow_mut().push(line),
            ..Kernel::REAL
        };
        let began = Instant::now();
        let reaped = stopped(&kernel, None, &mut child, "sleep");
        let took = began.elapsed();
        assert_eq!(*sends.borrow(), [libc::SIGTERM, libc::SIGKILL], "{refusal}");
        assert!(took < super::GRACE, "a refused TERM holds no grace");
        let said = format!(
            "deadline: the TERM to the group of sleep ({}) was refused: {}; the group got its KILL",
            child.id(),
            io::Error::from_raw_os_error(refusal)
        );
        assert_eq!(*lines.borrow(), [said]);
        assert!(
            reaped,
            "the stop reports the group signalled and the leader reaped"
        );
        let left = process::held(child.id()).expect("the leader's state reads");
        assert_eq!(
            left,
            Held::Gone,
            "the stop left the leader to the case's wait"
        );
        let status = child.try_wait().expect("the leader's status reads");
        assert_eq!(
            status.and_then(|status| status.signal()),
            Some(libc::SIGKILL)
        );
    }
}

/// `cleared` requires a successful state reading before each signal, even when the leader remains
/// unreaped.
#[test]
fn a_state_reading_that_fails_at_both_signals_sends_neither_and_names_the_failed_reading() {
    let mut child = leader("sleep", &["600"]);
    let sends = RefCell::new(Vec::new());
    let signal = |group: libc::pid_t, signal: libc::c_int| {
        sends.borrow_mut().push(signal);
        (Kernel::REAL.signal)(group, signal)
    };
    let kernel = Kernel {
        held: &|_| Err(io::Error::from_raw_os_error(libc::EIO)),
        signal: &signal,
        ..Kernel::REAL
    };
    let unsent = cleared(&kernel, child.id(), Grace::Behind(super::GRACE), &|| false)
        .map_err(|error| error.to_string());
    child.kill().expect("the leader takes its KILL");
    child.wait().expect("the leader is reaped");
    let failed = "Input/output error (os error 5)";
    assert_eq!(
        unsent.map(|cleared| format!("{cleared:?}")),
        Err(format!(
            "the state reading ahead of the TERM failed: {failed}; the KILL was not sent: {failed}"
        ))
    );
    assert_eq!(*sends.borrow(), [] as [libc::c_int; 0]);
}

/// The leader remains unreaped through both signal attempts, so `cleared` counts `ESRCH` for its
/// group as a refusal: after `SIGTERM` returns `ESRCH`, `cleared` attempts `SIGKILL`; if `SIGKILL`
/// returns `ESRCH`, `cleared` propagates the error.
#[test]
fn an_esrch_for_a_held_leader_s_group_is_a_signal_not_sent_and_a_reaped_leader_gets_none() {
    let rows = [
        (
            libc::SIGTERM,
            "the KILL behind a refused TERM",
            libc::SIGKILL,
        ),
        (libc::SIGKILL, "a KILL that was not sent", libc::SIGTERM),
    ];
    for (answered, outcome, ending) in rows {
        let mut child = leader("sleep", &["600"]);
        let pid = child.id();
        let sends = RefCell::new(Vec::new());
        let signal = |group: libc::pid_t, signal: libc::c_int| {
            sends.borrow_mut().push(signal);
            if signal == answered {
                return Err(io::Error::from_raw_os_error(libc::ESRCH));
            }
            (Kernel::REAL.signal)(group, signal)
        };
        let kernel = Kernel {
            signal: &signal,
            ..Kernel::REAL
        };
        let read = match cleared(&kernel, pid, Grace::Behind(super::GRACE), &|| false) {
            Ok(Cleared::TermRefused(error)) => {
                ("the KILL behind a refused TERM", error.raw_os_error())
            }
            Err(error) => ("a KILL that was not sent", error.raw_os_error()),
            other => panic!("signal {answered} answered with ESRCH: {other:?}"),
        };
        assert_eq!(read, (outcome, Some(libc::ESRCH)), "signal {answered}");
        assert_eq!(
            *sends.borrow(),
            [libc::SIGTERM, libc::SIGKILL],
            "signal {answered}"
        );
        assert_eq!(ended(pid), Held::Ended(-ending), "signal {answered}");
        let status = child.try_wait().expect("the leader's status reads");
        assert_eq!(status.and_then(|status| status.signal()), Some(ending));

        sends.borrow_mut().clear();
        let gone = cleared(&kernel, pid, Grace::Behind(super::GRACE), &|| false);
        assert!(matches!(gone, Ok(Cleared::Gone)), "{gone:?}");
        assert_eq!(*sends.borrow(), [], "a reading of Gone ends the signals");
    }
}

const INTERRUPTED: &str = "KESTRIKE_LANE_SUPERVISE_INTERRUPTED";

/// The thread's filter answers `waitid` with `EINTR`, so the case runs in a process of its own.
/// The request names a program that no file holds, so a start that is tried prints its own line.
#[test]
fn a_state_reading_interrupted_at_every_call_starts_no_command() {
    const NAME: &str = "a_state_reading_interrupted_at_every_call_starts_no_command";
    if crate::restart::started_again(INTERRUPTED).is_none() {
        let executable = Command::new(std::env::current_exe().expect("the test executable"));
        crate::restart::rerun(executable, module_path!(), NAME, INTERRUPTED);
        return;
    }
    let scratch = Scratch::new("lane-supervise");
    let absent = scratch.0.join("absent");
    let command = words(&[absent.to_str().expect("UTF-8")]);
    crate::process_support::call_answered(libc::SYS_waitid, libc::EINTR);
    let lines = RefCell::new(Vec::new());
    let kernel = Kernel {
        say: &|line| lines.borrow_mut().push(line),
        ..Kernel::REAL
    };
    let request = requested(Duration::from_secs(30), "30", &command);
    assert_eq!(supervised(&request, &kernel, &Interrupt::new()), UNREAD);
    let said = format!(
        "deadline: the kernel refused the state reading of a child: waitid was interrupted 32 \
         times in a row; {} is not started",
        absent.display()
    );
    assert_eq!(*lines.borrow(), [said]);
}

const UNIGNORED: &str = "KESTRIKE_LANE_SUPERVISE_UNIGNORED";

/// The thread's filter answers `rt_sigaction` with `EPERM`, so the case runs in a process of its
/// own. Standard error is a file at its soft size limit of 4096 bytes, with SIGXFSZ at its default
/// action.
#[test]
fn a_refused_ignore_of_sigxfsz_is_reported_without_a_signal_from_the_full_standard_error() {
    const NAME: &str =
        "a_refused_ignore_of_sigxfsz_is_reported_without_a_signal_from_the_full_standard_error";
    if crate::restart::started_again(UNIGNORED).is_none() {
        let executable = Command::new(std::env::current_exe().expect("the test executable"));
        crate::restart::rerun(executable, module_path!(), NAME, UNIGNORED);
        return;
    }
    let scratch = Scratch::new("lane-supervise");
    let log = scratch.0.join("stderr");
    std::fs::write(&log, vec![b'x'; 4096]).expect("the file is written");
    let full = std::fs::OpenOptions::new().append(true).open(&log);
    let full = full.expect("the file opens");
    process::file_size_signal_default().expect("SIGXFSZ takes its default action");
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` writes `limit`, `setrlimit` reads it, and `dup2` takes two open
    // descriptors of this process, whose standard error the rerun's harness reads no further.
    let placed = unsafe {
        let read = libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit);
        limit.rlim_cur = 4096;
        let set = libc::setrlimit(libc::RLIMIT_FSIZE, &limit);
        (read, set, libc::dup2(full.as_raw_fd(), 2))
    };
    assert_eq!(placed, (0, 0, 2), "{}", io::Error::last_os_error());
    crate::process_support::call_answered(libc::SYS_rt_sigaction, libc::EPERM);
    let code = run(Path::new("."), &words(&["30", "sh", "-c", "exit 0"]));
    assert_eq!(code, UNREAD);
    let held = std::fs::metadata(&log).expect("the file stands").len();
    assert_eq!(held, 4096, "the file took a byte past its limit");
}

/// Each `Guard` variant identifies a path to the same failing read before `SIGTERM`.
#[derive(Clone, Copy)]
enum Guard {
    /// With a zero limit, the wait reads the state once and the timeout path reads it again before
    /// the third read reaches the guard.
    Limit,
    /// The first reading records SIGTERM, and the guard follows it.
    Signal,
    /// The guard follows the first reading that finds the command ended.
    Drain,
}

/// The state reading ahead of the TERM fails with `EIO`, and every other reading is the kernel's
/// own.
#[test]
fn a_failed_reading_ahead_of_the_term_sends_the_kill_alone_and_gives_the_code_of_an_unread_exit() {
    let rows: [(&[&str], Guard); 3] = [
        (&["sleep", "600"], Guard::Limit),
        (&["sleep", "600"], Guard::Signal),
        (&["sh", "-c", "exit 5"], Guard::Drain),
    ];
    let ends = rows.map(|(command, guard)| {
        let interrupt = Interrupt::new();
        let (sends, lines) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
        let (group, armed, ended) = (Cell::new(0), Cell::new(false), Cell::new(false));
        let passed_behind_the_kill = Cell::new(false);
        let held = behind_the_probe(|pid, given| {
            let fails = match guard {
                Guard::Limit => given == 2,
                Guard::Signal => given == 1,
                Guard::Drain => armed.replace(false),
            };
            if fails {
                return Err(io::Error::from_raw_os_error(libc::EIO));
            }
            if matches!(guard, Guard::Signal) && given == 0 {
                interrupt.record(libc::SIGTERM);
            }
            let read = process::held(pid)?;
            if matches!(guard, Guard::Drain) && read != Held::Running && !ended.replace(true) {
                armed.set(true);
            }
            Ok(read)
        });
        let signal = |to: libc::pid_t, signal: libc::c_int| {
            group.set(to);
            sends.borrow_mut().push(signal);
            (Kernel::REAL.signal)(to, signal)
        };
        let live = |leader: u32| {
            if sends.borrow().contains(&libc::SIGKILL) {
                passed_behind_the_kill.set(true);
            }
            (Kernel::REAL.live)(leader)
        };
        let kernel = Kernel {
            held: &held,
            signal: &signal,
            live: &live,
            say: &|line| lines.borrow_mut().push(line),
            ..Kernel::REAL
        };
        let command = words(command);
        let (drain, limit) = match guard {
            Guard::Limit => (false, 0),
            Guard::Signal => (false, 30),
            Guard::Drain => (true, 30),
        };
        let request = Request {
            drain,
            ..requested(Duration::from_secs(limit), "0", &command)
        };
        let code = supervised(&request, &kernel, &interrupt);
        let reaped = left(group.get().unsigned_abs()) == Some(Held::Gone);
        let named = format!("({})", group.get());
        let lines: Vec<String> = lines
            .into_inner()
            .iter()
            .map(|line| line.replace(&named, "(ID)"))
            .collect();
        let passed = passed_behind_the_kill.get();
        (code, sends.into_inner(), lines, passed, reaped)
    });
    let unread = |name: &str| {
        format!(
            "deadline: the state of {name} (ID) was not read ahead of its TERM: Input/output \
             error (os error 5); the group got its KILL and no TERM"
        )
    };
    let limit = "deadline: sleep passed 0; stopping it".to_owned();
    let said = [
        vec![limit, unread("sleep")],
        vec![unread("sleep")],
        vec![unread("sh")],
    ];
    assert_eq!(
        ends,
        said.map(|lines| (UNREAD, vec![libc::SIGKILL], lines, true, true))
    );
}

/// The probe's pauses are the tool's own. The first reading of the command answers that it runs,
/// so the wait pauses, and each pause from then on fails with `EPERM`. The tool says so, stops the
/// group with both signals, reaps the command and returns `UNREAD`, inside the grace.
#[test]
fn a_failed_pause_of_the_wait_stops_the_command_and_gives_the_code_of_an_unread_exit() {
    let (sends, lines) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
    let (group, owned) = (Cell::new(0), Cell::new(false));
    let held = behind_the_probe(|pid, given| {
        owned.set(true);
        match given {
            0 => Ok(Held::Running),
            _ => process::held(pid),
        }
    });
    let pause = |time: Duration| {
        if owned.get() {
            return Err(io::Error::from_raw_os_error(libc::EPERM));
        }
        (Kernel::REAL.pause)(time)
    };
    let signal = |to: libc::pid_t, signal: libc::c_int| {
        group.set(to);
        sends.borrow_mut().push(signal);
        (Kernel::REAL.signal)(to, signal)
    };
    let kernel = Kernel {
        held: &held,
        signal: &signal,
        pause: &pause,
        say: &|line| lines.borrow_mut().push(line),
        ..Kernel::REAL
    };
    let command = words(&["sleep", "600"]);
    let request = requested(Duration::from_secs(600), "600", &command);
    let began = Instant::now();
    let code = supervised(&request, &kernel, &Interrupt::new());
    let took = began.elapsed();
    let left = left(group.get().unsigned_abs());
    let named = format!("({})", group.get());
    let lines: Vec<String> = lines
        .into_inner()
        .iter()
        .map(|line| line.replace(&named, "(ID)"))
        .collect();
    let said = "deadline: the state of sleep (ID) cannot be read: the pause between two readings \
                failed: Operation not permitted (os error 1); stopping it";
    assert_eq!((code, lines), (UNREAD, vec![said.to_owned()]));
    assert_eq!(*sends.borrow(), [libc::SIGTERM, libc::SIGKILL]);
    assert_eq!(left, Some(Held::Gone), "the command stays unreaped");
    assert!(took < super::GRACE, "{took:?}");
}

/// The first reading of the probe's child answers that it runs, so the probe pauses, and the
/// pause fails with `EPERM`. The probe refuses the start and still reaps its child.
#[test]
fn a_failed_pause_of_the_probe_refuses_the_start_and_reaps_the_probe_s_child() {
    let (child, given) = (Cell::new(0), Cell::new(0));
    let held = |pid: u32| {
        child.set(pid);
        if given.replace(given.get() + 1) == 0 {
            return Ok(Held::Running);
        }
        process::held(pid)
    };
    let kernel = Kernel {
        held: &held,
        pause: &|_| Err(io::Error::from_raw_os_error(libc::EPERM)),
        ..Kernel::REAL
    };
    let refused = probed(&kernel, HANG).expect_err("the probe refuses");
    assert_eq!(
        refused,
        "the kernel refused the state reading of a child: the pause between two readings failed: \
         Operation not permitted (os error 1)"
    );
    assert_eq!(given.get(), 1, "one reading ahead of the failed pause");
    assert_eq!(
        process::held(child.get()).expect("the state reads"),
        Held::Gone
    );
}

/// The thread's filter answers each `clock_nanosleep` with `EINTR`, for the tool and for the
/// command it starts. The probe admits the start, the wait ends at its limit of one second and the
/// stop completes: `TIMED_OUT`, well inside the grace.
#[test]
fn a_pause_interrupted_at_every_call_holds_neither_the_probe_nor_the_limit() {
    let filtered = thread::spawn(|| {
        crate::process_support::call_answered(libc::SYS_clock_nanosleep, libc::EINTR);
        let lines = RefCell::new(Vec::new());
        let kernel = Kernel {
            say: &|line| lines.borrow_mut().push(line),
            ..Kernel::REAL
        };
        let command = words(&["sleep", "600"]);
        let request = requested(Duration::from_secs(1), "1", &command);
        let began = Instant::now();
        let code = supervised(&request, &kernel, &Interrupt::new());
        (code, lines.into_inner(), began.elapsed())
    });
    let (code, lines, took) = filtered.join().expect("the filtered thread returns");
    assert_eq!(
        (code, lines),
        (
            TIMED_OUT,
            vec!["deadline: sleep passed 1; stopping it".to_owned()]
        )
    );
    assert!(took >= Duration::from_secs(1), "{took:?}");
    assert!(took < super::GRACE, "{took:?}");
}

/// `stalled` adds a hook that never returns, so the child stays ahead of its `execve` until a
/// signal ends it and the start of the command does not return.
fn stalled(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: the hook runs in the forked child and calls `pause` alone, which is
    // async-signal-safe.
    unsafe {
        command.pre_exec(|| {
            loop {
                libc::pause();
            }
        });
    }
}

/// `reported` reads the process ID that a child wrote from the hook of [`reporting`], and `None`
/// where the pipe holds none.
fn reported(mut report: &File) -> Option<u32> {
    let mut id = [0; size_of::<libc::pid_t>()];
    let whole = report.read(&mut id).ok()? == id.len();
    whole.then(|| libc::pid_t::from_ne_bytes(id).unsigned_abs())
}

/// Where [`cut`] records its SIGTERM. `cut` makes the record inside a call of the tool, so the
/// record's place in the tool's run follows the run's own events.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stop {
    /// Inside each state reading, the first of which is the reading of the probe's child. The
    /// record stands when the tool reads it ahead of the command's start.
    AheadOfTheStart,
    /// Inside the first pause of the tool that finds the ID the child reported to the case. The
    /// child reports from the hook ahead of the one that stalls, so from then on it stays ahead
    /// of its `execve` and the tool waits for the start's return.
    AtTheStall,
}

/// What a run of [`cut`] left: the tool's code, the signals the tool sent, the lines with the
/// child's ID replaced, the duration of the `supervised` call, the time from the run's cut to
/// the tool's first signal, whether the child is reaped, with `None` for a run that showed no
/// child, whether the command's program ran, and the end file's UTF-8 text. The cut is the earlier
/// of the record of SIGTERM at [`Stop::AtTheStall`] and the tool's first line, and the start of
/// the `supervised` call for a run with neither. A run that sends no signal takes the return of
/// `supervised` in the first signal's place.
type Cut = (
    u8,
    Vec<libc::c_int>,
    Vec<String>,
    Duration,
    Duration,
    Option<bool>,
    bool,
    String,
);

/// `cut` runs a command under a launch bound of `launch` and records SIGTERM at `stop` where one
/// is given. A child of the command reports its ID to the case and then stalls ahead of its
/// `execve`. The child of a run is the one that reported, or the leader of the group the tool
/// signalled where no report arrived, and a run with neither showed no child.
///
/// The returned `Duration` measures the interval from the tool's first signal attempt to the
/// clock reading `returned`, taken after `supervised` returns. A run with no signal attempt
/// takes `returned` in the attempt's place, so its interval is zero.
fn cut(launch: Duration, stop: Option<Stop>) -> (Cut, Duration) {
    let scratch = Scratch::new("lane-supervise");
    let (mark, end) = (scratch.0.join("ran"), scratch.0.join("end"));
    let command = words(&[
        "sh",
        "-c",
        ": > \"$1\"",
        "sh",
        mark.to_str().expect("UTF-8"),
    ]);
    let interrupt = Interrupt::new();
    let (sends, lines) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
    let (group, report, child) = (Cell::new(0), OnceCell::new(), Cell::new(None));
    let (at, sent) = (Cell::new(None), Cell::new(None));
    let held = |pid: u32| {
        if stop == Some(Stop::AheadOfTheStart) {
            interrupt.record(libc::SIGTERM);
        }
        (Kernel::REAL.held)(pid)
    };
    let signal = |to: libc::pid_t, signal: libc::c_int| {
        group.set(to);
        sent.set(sent.get().or_else(|| Some(Instant::now())));
        sends.borrow_mut().push(signal);
        (Kernel::REAL.signal)(to, signal)
    };
    let pause = |time: Duration| {
        if child.get().is_none() {
            child.set(report.get().and_then(reported));
            if stop == Some(Stop::AtTheStall) && child.get().is_some() {
                interrupt.record(libc::SIGTERM);
                at.set(at.get().or_else(|| Some(Instant::now())));
            }
        }
        (Kernel::REAL.pause)(time)
    };
    let prepare = |command: &mut Command| {
        let read = reporting(command).expect("the pipe of the child's report opens");
        report.set(read).expect("the tool prepares one command");
        stalled(command);
    };
    let said = |line: String| {
        at.set(at.get().or_else(|| Some(Instant::now())));
        lines.borrow_mut().push(line);
    };
    let kernel = Kernel {
        held: &held,
        signal: &signal,
        pause: &pause,
        prepare: &prepare,
        say: &said,
        ..Kernel::REAL
    };
    let request = Request {
        end: Some(&end),
        launch,
        ..requested(Duration::from_secs(600), "600", &command)
    };
    let began = Instant::now();
    let code = supervised(&request, &kernel, &interrupt);
    let returned = Instant::now();
    let took = returned.duration_since(began);
    let signalled = sent.get().unwrap_or(returned);
    let behind = signalled.duration_since(at.get().unwrap_or(began));
    let after = returned.duration_since(signalled);
    // A report that arrived behind the tool's last pause is read here.
    let arrived = child.get().or_else(|| report.get().and_then(reported));
    let child = arrived.unwrap_or(group.get().unsigned_abs());
    let reaped = left(child).map(|left| left == Held::Gone);
    let named = format!("({child})");
    let lines = lines
        .into_inner()
        .iter()
        .map(|line| line.replace(&named, "(ID)"))
        .collect();
    let ran = mark.exists();
    let stated = end_text(&end);
    let run = (
        code,
        sends.into_inner(),
        lines,
        took,
        behind,
        reaped,
        ran,
        stated,
    );
    (run, after)
}

/// The first pause that finds the child's report records SIGTERM while the child stalls ahead of
/// its `execve`. The tool attempts its first signal less than `REAP` after that record and
/// returns 143 less than `REAP` after that attempt and less than `GRACE` after its start. The
/// child ends by `SIGKILL` ahead of its `execve`, so the end file reads `signal 9` while the
/// code 143 is that of the recorded SIGTERM.
#[test]
fn a_stop_while_the_exec_stalls_ends_the_child_and_gives_the_signal_s_code() {
    let ((code, sends, lines, took, behind, reaped, ran, stated), after) =
        cut(HANG, Some(Stop::AtTheStall));
    assert_eq!((code, lines), (143, Vec::new()));
    assert_eq!(sends, [libc::SIGTERM, libc::SIGKILL]);
    assert!(behind < REAP && took < super::GRACE, "{behind:?} {took:?}");
    assert!(
        after < REAP,
        "{after:?} from the first signal to the return"
    );
    assert_eq!(reaped, Some(true), "the child stays unreaped");
    assert!(!ran, "the command's program ran");
    assert_eq!(stated, "signal 9\n");
}

/// A SIGTERM recorded inside the probe's state reading stands when the tool reads the record
/// ahead of the start. The tool returns 143 with no line and prepares no command: no child
/// reports to the case, and no group gets a signal.
#[test]
fn a_stop_recorded_ahead_of_the_start_starts_no_command_and_sends_no_signal() {
    let ((code, sends, lines, _, _, reaped, ran, stated), _) =
        cut(HANG, Some(Stop::AheadOfTheStart));
    assert_eq!((code, lines), (143, Vec::new()));
    assert_eq!(sends, [] as [libc::c_int; 0]);
    assert_eq!(reaped, None, "the tool forked a child for the command");
    assert!(!ran, "the command's program ran");
    assert_eq!(stated, "");
}

/// The child stalls ahead of its `execve` under a launch bound of 300 milliseconds. At the bound
/// the tool says so, the child gets its KILL, the tool reaps it and returns `UNREAD`, and the
/// command's program never ran.
#[test]
fn a_start_that_outlasts_its_launch_bound_ends_the_child_and_gives_the_code_of_an_unread_exit() {
    let launch = Duration::from_millis(300);
    let ((code, sends, lines, took, behind, reaped, ran, stated), after) = cut(launch, None);
    let said = "deadline: the start of sh passed its 300ms; stopping it".to_owned();
    assert_eq!((code, lines), (UNREAD, vec![said]));
    assert_eq!(sends, [libc::SIGTERM, libc::SIGKILL]);
    assert!(took >= launch && took < super::GRACE, "{took:?}");
    assert!(behind < REAP, "{behind:?}");
    assert!(
        after < REAP,
        "{after:?} from the first signal to the return"
    );
    assert_eq!(reaped, Some(true), "the child stays unreaped");
    assert!(!ran, "the command's program ran");
    assert_eq!(stated, "signal 9\n");
}

/// Releases [`held_start`] and [`late_start`].
static RELEASED: AtomicBool = AtomicBool::new(false);

/// [`held_start`] sets this once its spawn attempt has returned.
static RETURNED: AtomicBool = AtomicBool::new(false);

fn released() {
    let began = Instant::now();
    while !RELEASED.load(Ordering::SeqCst) && began.elapsed() < HANG {
        thread::sleep(Duration::from_millis(1));
    }
}

/// `held_start` waits for [`RELEASED`] or [`HANG`] after the spawn attempt, even if `spawn`
/// fails.
fn held_start(command: &mut Command) -> io::Result<Child> {
    let started = command.spawn();
    RETURNED.store(true, Ordering::SeqCst);
    released();
    started
}

/// `late_start` waits for [`RELEASED`] or [`HANG`] before the spawn attempt.
fn late_start(command: &mut Command) -> io::Result<Child> {
    released();
    command.spawn()
}

const ALONE: &str = "KESTRIKE_LANE_SUPERVISE_ALONE";

/// `alone` returns true in a process that `rerun` started for the case `name` alone. In any
/// other process it reruns the case and returns false.
fn alone(name: &str) -> bool {
    let test = crate::restart::case_id(module_path!(), name);
    if crate::restart::started_alone(ALONE, &test).is_some() {
        return true;
    }
    let executable = Command::new(std::env::current_exe().expect("the test executable"));
    crate::restart::rerun(executable, module_path!(), name, ALONE);
    false
}

/// How a run of [`overtaken`] cuts the launch.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Cause {
    /// The first pause that finds the mark file records SIGTERM.
    Signal,
    /// The first pause that finds the mark file records SIGTERM and fails with `EPERM`.
    Pause,
    /// The launch bound [`SHORT`] passes with no signal recorded.
    Bound,
}

/// The launch bound of a [`Cause::Bound`] run.
const SHORT: Duration = Duration::from_secs(2);

/// [`overtaken`] waits up to `DIES` after `supervised` returns for the child's state to leave
/// [`Held::Running`] and for the group's other members to end.
const DIES: Duration = Duration::from_secs(5);

/// `LATE` is the timing tolerance of a case's assertion on a deadline.
const LATE: Duration = Duration::from_secs(3);

struct Overtaken {
    code: u8,
    /// Each signal passed to `Kernel::signal`, with its time since the cut.
    sends: Vec<(libc::c_int, Duration)>,
    lines: Vec<String>,
    /// When the start stays held, `before` records the child's state at the last pause of the
    /// wait for the start's return.
    before: Option<Held>,
    /// The time from the cut to the tool's return.
    took: Duration,
    /// The child's state after the run, read while the start is still held.
    state: Held,
    /// Whether a scan after the run still found a running member of the child's group.
    member: bool,
    trapped: bool,
    stated: String,
    /// The signal recorded in the run's `Interrupt`.
    recorded: Option<i32>,
}

#[derive(Clone, Copy)]
struct Placed {
    trap: &'static str,
    cause: Cause,
    /// A pause sets [`RELEASED`] once `release` has passed since the cut. `None` holds the start
    /// until `overtaken` has read the child's state after the tool returns.
    release: Option<Duration>,
    peek: fn(&File) -> io::Result<usize>,
    /// `say` sleeps for `line` after it records the line of a [`Cause::Bound`] cut.
    line: Duration,
    /// `signal` sleeps for `term` before it sends the group's SIGTERM.
    term: Duration,
}

const PLAIN: Placed = Placed {
    trap: EXITS,
    cause: Cause::Signal,
    release: Some(Duration::ZERO),
    peek: Kernel::REAL.peek,
    line: Duration::ZERO,
    term: Duration::ZERO,
};

/// `overtaken` tests a launch that is cut after the child runs `trap <trap> TERM` but before
/// `held_start` returns. The cut is the pause that records SIGTERM; for [`Cause::Bound`] it is
/// the `say` call with the bound's line. The shell starts `sleep 40` as a member of its group
/// before it creates its mark file.
fn overtaken(placed: Placed) -> Overtaken {
    let scratch = Scratch::new("lane-supervise");
    let path = |name: &str| scratch.0.join(name);
    let (mark, trapped, end) = (path("ran"), path("trapped"), path("end"));
    let trap = placed.trap;
    let script = format!("trap {trap} TERM; sleep 40 & : > \"$1\"; while :; do sleep 0.05; done");
    let command = words(&[
        "sh",
        "-c",
        &script,
        "sh",
        mark.to_str().expect("UTF-8"),
        trapped.to_str().expect("UTF-8"),
    ]);
    let interrupt = Interrupt::new();
    let (sends, lines) = (RefCell::new(Vec::new()), RefCell::new(Vec::<String>::new()));
    let (report, child) = (OnceCell::new(), Cell::new(None));
    let (cut, before) = (Cell::new(None::<Instant>), Cell::new(None));
    // The tool says `said` lines at the cut, before it waits for the start's return.
    let said = usize::from(placed.cause != Cause::Signal);
    let begin = || {
        assert!(mark.exists(), "premise: the program made its mark");
        let released = RELEASED.load(Ordering::SeqCst);
        assert!(!released, "premise: the start is held at the cut");
        cut.set(Some(Instant::now()));
    };
    let signal = |to: libc::pid_t, signal: libc::c_int| {
        let behind = cut.get().map_or(Duration::ZERO, |cut| cut.elapsed());
        sends.borrow_mut().push((signal, behind));
        if signal == libc::SIGTERM {
            thread::sleep(placed.term);
        }
        (Kernel::REAL.signal)(to, signal)
    };
    let pause = |time: Duration| {
        if child.get().is_none() {
            child.set(report.get().and_then(reported));
        }
        let Some(began) = cut.get() else {
            if placed.cause == Cause::Bound {
                let held_for_the_mark = Instant::now();
                let prepared = report.get().is_some();
                while prepared && !mark.exists() && held_for_the_mark.elapsed() < HANG {
                    thread::sleep(Duration::from_millis(1));
                }
            } else if mark.exists() {
                begin();
                interrupt.record(libc::SIGTERM);
                if placed.cause == Cause::Pause {
                    return Err(io::Error::from_raw_os_error(libc::EPERM));
                }
            }
            return (Kernel::REAL.pause)(time);
        };
        match (placed.release, child.get()) {
            (Some(held), _) if began.elapsed() >= held => RELEASED.store(true, Ordering::SeqCst),
            // The tool blocks in this pause, so the read precedes the tool's next signal.
            (None, Some(child)) if lines.borrow().len() == said => {
                before.set(Some(process::held(child).expect("the child's state reads")));
            }
            _ => {}
        }
        (Kernel::REAL.pause)(time)
    };
    let say = |line: String| {
        let cuts = placed.cause == Cause::Bound && cut.get().is_none();
        if cuts {
            begin();
        }
        lines.borrow_mut().push(line);
        if cuts {
            thread::sleep(placed.line);
        }
    };
    let prepare = |command: &mut Command| {
        let read = reporting(command).expect("the pipe of the child's report opens");
        report.set(read).expect("the tool prepares one command");
    };
    let kernel = Kernel {
        signal: &signal,
        pause: &pause,
        prepare: &prepare,
        start: held_start,
        peek: placed.peek,
        say: &say,
        ..Kernel::REAL
    };
    let launch = if placed.cause == Cause::Bound {
        SHORT
    } else {
        super::LAUNCH
    };
    let request = Request {
        end: Some(&end),
        launch,
        ..requested(Duration::from_secs(600), "600", &command)
    };
    let code = supervised(&request, &kernel, &interrupt);
    let took = cut.get().expect("the launch was cut").elapsed();
    let child: u32 = child.get().expect("the child reported");
    // The test executable's fork handler requests SIGKILL as the child's parent-death signal.
    // Holding the start keeps the forking thread alive while `overtaken` polls the child's state.
    let behind = Instant::now();
    let (state, member) = loop {
        let state = process::held(child).expect("the child's state reads");
        // A process group outlives its reaped leader while a member runs, so the scan covers a
        // reaped leader's group.
        let member = (Kernel::REAL.live)(child).expect("the group's members read");
        if (state != Held::Running && !member) || behind.elapsed() >= DIES {
            break (state, member);
        }
        thread::sleep(Duration::from_millis(5));
    };
    if state == Held::Running {
        let ended = process::pidfd(child).and_then(|child| process::killed_through(&child));
        ended.expect("the running child gets its KILL");
    }
    RELEASED.store(true, Ordering::SeqCst);
    Overtaken {
        code,
        sends: sends.into_inner(),
        lines: lines.into_inner(),
        before: before.get(),
        took,
        state,
        member,
        trapped: trapped.try_exists().expect("the trap file's entry reads"),
        stated: end_text(&end),
        recorded: interrupt.recorded(),
    }
}

/// In [`overtaken`], the TERM trap creates the trap file and exits with status 7.
const EXITS: &str = "': > \"$2\"; exit 7'";

fn kernel_takes_the_group_flag() -> bool {
    let mut child = leader("sleep", &["600"]);
    let descriptor = process::pidfd(child.id()).expect("premise: the probe's descriptor opens");
    // SAFETY: `pidfd_send_signal` takes the descriptor, the signal and the flag word by value and
    // a zero word for the null `siginfo_t` pointer. `descriptor` stays open across the call.
    let sent = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            libc::c_long::from(descriptor.as_raw_fd()),
            libc::c_long::from(libc::SIGKILL),
            0 as libc::c_long,
            libc::PIDFD_SIGNAL_PROCESS_GROUP as libc::c_long,
            0 as libc::c_long,
            0 as libc::c_long,
        )
    };
    let refused = io::Error::last_os_error();
    child.kill().expect("the probe's child gets its KILL");
    child.wait().expect("the probe's child is reaped");
    match (sent, refused.raw_os_error()) {
        (0, _) => true,
        (_, Some(libc::EINVAL)) => false,
        _ => panic!("premise: the kernel takes the flagged call or answers EINVAL: {refused}"),
    }
}

fn signals(left: &Overtaken) -> Vec<libc::c_int> {
    left.sends.iter().map(|send| send.0).collect()
}

#[test]
fn a_stop_recorded_while_the_program_runs_ahead_of_the_start_s_return_gives_the_group_its_term() {
    if !alone(
        "a_stop_recorded_while_the_program_runs_ahead_of_the_start_s_return_gives_the_group_its_term",
    ) {
        return;
    }
    let left = overtaken(PLAIN);
    assert_eq!((left.code, &left.lines), (143, &Vec::new()));
    assert_eq!(signals(&left), [libc::SIGTERM, libc::SIGKILL]);
    assert!(left.trapped, "the program's TERM trap did not run");
    assert_eq!(left.stated, "exit 7\n");
    assert_eq!(left.state, Held::Gone, "the child stays unreaped");
    assert!(!left.member, "a member of the group runs on");
}

#[test]
fn a_mark_whose_read_fails_sends_no_kill_ahead_of_the_start_s_return() {
    if !alone("a_mark_whose_read_fails_sends_no_kill_ahead_of_the_start_s_return") {
        return;
    }
    let unread = |_: &File| Err(io::Error::from_raw_os_error(libc::EIO));
    let left = overtaken(Placed {
        peek: unread,
        ..PLAIN
    });
    assert_eq!((left.code, &left.lines), (143, &Vec::new()));
    assert_eq!(signals(&left), [libc::SIGTERM, libc::SIGKILL]);
    assert!(left.trapped, "the program's TERM trap did not run");
    assert_eq!(left.stated, "exit 7\n");
    assert_eq!(left.state, Held::Gone, "the child stays unreaped");
}

#[test]
fn a_start_that_stays_out_behind_such_a_stop_ends_the_running_program_and_its_group_by_kill() {
    if !alone(
        "a_start_that_stays_out_behind_such_a_stop_ends_the_running_program_and_its_group_by_kill",
    ) {
        return;
    }
    let left = overtaken(Placed {
        release: None,
        ..PLAIN
    });
    let said = "deadline: the start of sh did not return 10 seconds behind its stop; sh may run";
    assert_eq!((left.code, &left.lines), (UNREAD, &vec![said.to_owned()]));
    assert_eq!(left.sends, []);
    let early = "the child ended ahead of the reap's bound";
    assert_eq!(left.before, Some(Held::Running), "{early}");
    assert!(
        left.took >= REAP && left.took < REAP + LATE,
        "{:?}",
        left.took
    );
    assert_eq!(left.state, Held::Ended(-libc::SIGKILL));
    assert!(!left.trapped, "the program's TERM trap ran");
    assert_eq!(left.stated, "");
    if kernel_takes_the_group_flag() {
        assert!(!left.member, "a member of the group runs on");
    }
}

const HOLD: Duration = Duration::from_secs(6);

/// The cut starts [`super::GRACE`], so the [`HOLD`] before the start returns consumes part of the
/// grace period.
#[test]
fn the_grace_of_a_child_handed_back_behind_a_cut_counts_from_the_cut() {
    if !alone("the_grace_of_a_child_handed_back_behind_a_cut_counts_from_the_cut") {
        return;
    }
    let left = overtaken(Placed {
        trap: "''",
        release: Some(HOLD),
        term: HOLD,
        ..PLAIN
    });
    assert_eq!((left.code, &left.lines), (143, &Vec::new()));
    let [(libc::SIGTERM, term), (libc::SIGKILL, kill)] = left.sends[..] else {
        panic!("the group gets one TERM and one KILL: {:?}", left.sends);
    };
    assert!(term >= HOLD, "{term:?}");
    assert!(
        kill >= super::GRACE && kill < super::GRACE + HOLD,
        "{kill:?}"
    );
    assert_eq!(left.stated, "signal 9\n");
    assert_eq!(left.state, Held::Gone, "the child stays unreaped");
    assert!(!left.member, "a member of the group runs on");
}

#[test]
fn a_launch_cut_by_a_failed_pause_stops_a_running_program_by_term_and_gives_an_unread_exit() {
    if !alone(
        "a_launch_cut_by_a_failed_pause_stops_a_running_program_by_term_and_gives_an_unread_exit",
    ) {
        return;
    }
    let left = overtaken(Placed {
        cause: Cause::Pause,
        ..PLAIN
    });
    let said = "deadline: the start of sh cannot be awaited: the pause between two readings \
                failed: Operation not permitted (os error 1); stopping it";
    assert_eq!((left.code, &left.lines), (UNREAD, &vec![said.to_owned()]));
    assert_eq!(left.recorded, Some(libc::SIGTERM));
    assert_eq!(signals(&left), [libc::SIGTERM, libc::SIGKILL]);
    assert!(left.trapped, "the program's TERM trap did not run");
    assert_eq!(left.stated, "exit 7\n");
    assert_eq!(left.state, Held::Gone, "the child stays unreaped");
}

#[test]
fn a_launch_cut_at_its_bound_stops_a_running_program_by_term_and_gives_an_unread_exit() {
    if !alone("a_launch_cut_at_its_bound_stops_a_running_program_by_term_and_gives_an_unread_exit")
    {
        return;
    }
    let left = overtaken(Placed {
        cause: Cause::Bound,
        ..PLAIN
    });
    let said = "deadline: the start of sh passed its 2s; stopping it";
    assert_eq!((left.code, &left.lines), (UNREAD, &vec![said.to_owned()]));
    assert_eq!(left.recorded, None);
    assert_eq!(signals(&left), [libc::SIGTERM, libc::SIGKILL]);
    assert!(left.trapped, "the program's TERM trap did not run");
    assert_eq!(left.stated, "exit 7\n");
    assert_eq!(left.state, Held::Gone, "the child stays unreaped");
}

/// The cut starts the [`REAP`] wait for the start to return, so the [`LATE`] delay in `say`
/// consumes part of that wait.
#[test]
fn a_cut_whose_line_is_held_ends_its_wait_for_the_start_at_the_reap_s_bound_behind_the_cut() {
    if !alone(
        "a_cut_whose_line_is_held_ends_its_wait_for_the_start_at_the_reap_s_bound_behind_the_cut",
    ) {
        return;
    }
    let left = overtaken(Placed {
        cause: Cause::Bound,
        release: None,
        line: LATE,
        ..PLAIN
    });
    let said = [
        "deadline: the start of sh passed its 2s; stopping it",
        "deadline: the start of sh did not return 10 seconds behind its stop; sh may run",
    ];
    assert_eq!(
        (left.code, &left.lines),
        (UNREAD, &said.map(str::to_owned).to_vec())
    );
    let early = "the child ended ahead of the reap's bound";
    assert_eq!(left.before, Some(Held::Running), "{early}");
    assert!(left.took < REAP + LATE, "{:?}", left.took);
    assert_eq!(left.state, Held::Ended(-libc::SIGKILL));
}

#[test]
fn a_launch_cut_by_a_signal_gives_the_signal_s_code_where_the_start_then_fails() {
    if !alone("a_launch_cut_by_a_signal_gives_the_signal_s_code_where_the_start_then_fails") {
        return;
    }
    let interrupt = Interrupt::new();
    let (sends, lines) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
    let signal = |to: libc::pid_t, signal: libc::c_int| {
        sends.borrow_mut().push(signal);
        (Kernel::REAL.signal)(to, signal)
    };
    let pause = |time: Duration| {
        if interrupt.recorded().is_some() {
            RELEASED.store(true, Ordering::SeqCst);
        } else if RETURNED.load(Ordering::SeqCst) {
            interrupt.record(libc::SIGTERM);
        }
        (Kernel::REAL.pause)(time)
    };
    let kernel = Kernel {
        signal: &signal,
        pause: &pause,
        start: held_start,
        say: &|line| lines.borrow_mut().push(line),
        ..Kernel::REAL
    };
    let command = words(&[ABSENT]);
    let request = requested(Duration::from_secs(600), "600", &command);
    let code = supervised(&request, &kernel, &interrupt);
    assert_eq!((code, lines.into_inner()), (143, Vec::new()));
    assert_eq!(sends.into_inner(), []);
}

#[test]
fn a_child_forked_behind_the_cut_and_stalled_ahead_of_its_exec_gets_its_kill_inside_the_reap() {
    if !alone(
        "a_child_forked_behind_the_cut_and_stalled_ahead_of_its_exec_gets_its_kill_inside_the_reap",
    ) {
        return;
    }
    let scratch = Scratch::new("lane-supervise");
    let (mark, end) = (scratch.0.join("ran"), scratch.0.join("end"));
    let command = words(&[
        "sh",
        "-c",
        ": > \"$1\"",
        "sh",
        mark.to_str().expect("UTF-8"),
    ]);
    let interrupt = Interrupt::new();
    let (sends, lines) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
    let (group, prepared) = (Cell::new(0), Cell::new(false));
    let signal = |to: libc::pid_t, signal: libc::c_int| {
        group.set(to);
        sends.borrow_mut().push(signal);
        (Kernel::REAL.signal)(to, signal)
    };
    let pause = |time: Duration| {
        if interrupt.recorded().is_some() {
            RELEASED.store(true, Ordering::SeqCst);
        } else if prepared.get() {
            interrupt.record(libc::SIGTERM);
        }
        (Kernel::REAL.pause)(time)
    };
    let prepare = |command: &mut Command| {
        prepared.set(true);
        stalled(command);
    };
    let kernel = Kernel {
        signal: &signal,
        pause: &pause,
        prepare: &prepare,
        start: late_start,
        say: &|line| lines.borrow_mut().push(line),
        ..Kernel::REAL
    };
    let request = Request {
        end: Some(&end),
        ..requested(Duration::from_secs(600), "600", &command)
    };
    let began = Instant::now();
    let code = supervised(&request, &kernel, &interrupt);
    let took = began.elapsed();
    assert_eq!((code, lines.into_inner()), (143, Vec::new()));
    assert_eq!(sends.into_inner(), [libc::SIGTERM, libc::SIGKILL]);
    assert!(took < REAP, "{took:?}");
    let left = left(group.get().unsigned_abs());
    assert_eq!(left, Some(Held::Gone), "the child stays unreaped");
    assert!(!mark.exists(), "the command's program ran");
    let stated = end_text(&end);
    assert_eq!(stated, "signal 9\n");
}

#[test]
fn a_mark_reads_as_ended_only_at_the_end_of_a_pipe_with_no_writer() {
    if !alone("a_mark_reads_as_ended_only_at_the_end_of_a_pipe_with_no_writer") {
        return;
    }
    let read = |mark: &File| Mark::of(&(Kernel::REAL.peek)(mark));
    let (mark, kept) = piped().expect("premise: a pipe");
    assert_eq!(read(&mark), Mark::Held);
    let unreadable = File::from(kept.try_clone().expect("premise: a second writer"));
    assert_eq!(read(&unreadable), Mark::Unread);
    drop(kept);
    assert_eq!(read(&mark), Mark::Held, "one of two writers is left");
    drop(unreadable);
    assert_eq!(read(&mark), Mark::Ended);
    assert_eq!(Mark::of(&Ok(1)), Mark::Unread);
}

#[test]
fn a_pipe2_that_returns_0_and_writes_no_descriptor_is_refused_and_owns_nothing() {
    if !alone("a_pipe2_that_returns_0_and_writes_no_descriptor_is_refused_and_owns_nothing") {
        return;
    }
    crate::process_support::call_answered(libc::SYS_pipe2, 0);
    let refused = piped().expect_err("a pipe with no descriptor");
    assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
    // SAFETY: `fcntl` with `F_GETFD` takes a descriptor number and reads no memory.
    let flags = unsafe { libc::fcntl(0, libc::F_GETFD) };
    assert_ne!(flags, -1, "descriptor 0 is closed");
}

#[test]
fn a_pipe_that_lacks_a_flag_the_tool_asked_is_refused_and_both_its_ends_are_closed() {
    if !alone("a_pipe_that_lacks_a_flag_the_tool_asked_is_refused_and_both_its_ends_are_closed") {
        return;
    }
    let both = libc::O_CLOEXEC | libc::O_NONBLOCK;
    for flags in [0, libc::O_NONBLOCK, libc::O_CLOEXEC, both] {
        let numbers = Cell::new([-1; 2]);
        let made = piped_through(|ends| {
            // SAFETY: `pipe2` writes two descriptors into `ends`, which lives through the call.
            let answer = unsafe { libc::pipe2(ends.as_mut_ptr(), flags) };
            numbers.set(*ends);
            answer
        });
        // SAFETY: `fcntl` with `F_GETFD` needs only the descriptor number, passed by value.
        let open =
            |descriptor: libc::c_int| unsafe { libc::fcntl(descriptor, libc::F_GETFD) } != -1;
        let [read, write] = numbers.get();
        assert!(
            read >= 0 && write >= 0,
            "premise: a pipe under flags {flags:#x}"
        );
        match made {
            Ok(_) => {
                assert_eq!(flags, both, "a pipe under flags {flags:#x} is taken");
                assert!(
                    open(read) && open(write),
                    "an end of the taken pipe is closed"
                );
            }
            Err(refused) => {
                assert_ne!(
                    flags, both,
                    "the pipe with both flags is refused: {refused}"
                );
                assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
                let closed = !open(read) && !open(write);
                assert!(
                    closed,
                    "an end of the pipe under flags {flags:#x} stays open"
                );
            }
        }
    }
    crate::process_support::call_answered(libc::SYS_fcntl, libc::EPERM);
    let unread = piped().expect_err("a pipe whose flags cannot be read");
    assert_eq!(unread.raw_os_error(), Some(libc::EPERM), "{unread}");
}

#[test]
fn a_grace_shorter_than_the_tool_s_own_bounds_the_wait_and_reports_unread_members() {
    let grace = Duration::from_secs(1);
    for anchored in [false, true] {
        let mut child = leader("sleep", &["600"]);
        let sends = RefCell::new(Vec::new());
        let signal = |to: libc::pid_t, signal: libc::c_int| {
            sends.borrow_mut().push(signal);
            (Kernel::REAL.signal)(to, signal)
        };
        let kernel = Kernel {
            signal: &signal,
            live: &|_| Err(io::Error::from_raw_os_error(libc::EIO)),
            ..Kernel::REAL
        };
        let began = Instant::now();
        let bound = if anchored {
            Grace::From(began, grace)
        } else {
            Grace::Behind(grace)
        };
        let read = cleared(&kernel, child.id(), bound, &|| false);
        let took = began.elapsed();
        let Ok(Cleared::Unread(error, waited)) = &read else {
            panic!("the grace ran to its bound with its members unread: {read:?}");
        };
        assert!(error.contains("os error 5"), "{error}");
        assert!(
            *waited <= took && (anchored || *waited >= grace),
            "{waited:?} of {took:?}"
        );
        assert_eq!(*sends.borrow(), [libc::SIGTERM, libc::SIGKILL]);
        assert!(took >= grace && took < super::GRACE, "{took:?}");
        child.wait().expect("the leader is reaped");
    }
}

#[test]
fn a_run_states_the_status_of_the_command_it_reaped_once() {
    let scratch = Scratch::new("lane-supervise");
    let rows = [
        (&["sh", "-c", "exit 5"][..], 30, 5, "exit 5\n"),
        (&["sh", "-c", "kill -KILL $$"][..], 30, 137, "signal 9\n"),
        (&["sleep", "600"][..], 0, TIMED_OUT, "signal 15\n"),
    ];
    for (index, (command, limit, code, line)) in rows.into_iter().enumerate() {
        let end = scratch.0.join(format!("end-{index}"));
        let kernel = Kernel {
            say: &|_| {},
            ..Kernel::REAL
        };
        let command = words(command);
        let request = Request {
            end: Some(&end),
            ..requested(Duration::from_secs(limit), "0", &command)
        };
        assert_eq!(
            supervised(&request, &kernel, &Interrupt::new()),
            code,
            "{command:?}"
        );
        let stated = end_text(&end);
        assert_eq!(stated, line, "{command:?}");
    }
}

#[test]
fn a_status_that_was_not_stated_gives_the_code_of_an_unread_exit() {
    let scratch = Scratch::new("lane-supervise");
    let rows: [(&[&str], u64, usize); 2] =
        [(&["sh", "-c", "exit 5"], 30, 1), (&["sleep", "600"], 0, 2)];
    for (index, (command, limit, said)) in rows.into_iter().enumerate() {
        let end = scratch.0.join(format!("end-{index}"));
        let lines = RefCell::new(Vec::new());
        let kernel = Kernel {
            ended: |_, _| Err(io::Error::from_raw_os_error(libc::ENOSPC)),
            say: &|line| lines.borrow_mut().push(line),
            ..Kernel::REAL
        };
        let command = words(command);
        let request = Request {
            end: Some(&end),
            ..requested(Duration::from_secs(limit), "0", &command)
        };
        let code = supervised(&request, &kernel, &Interrupt::new());
        let lines = lines.into_inner();
        assert_eq!((code, lines.len()), (UNREAD, said), "{lines:?}");
        let last = lines.last().expect("the run says a line");
        let name = command[0].to_string_lossy();
        assert!(
            last.starts_with(&format!("deadline: the end of {name} ("))
                && last.ends_with(
                    ") was not written to its end file: No space left on device (os error 28)"
                ),
            "{lines:?}"
        );
    }
}

/// `BOUND` sets the deadline for end-file operations in these tests.
const BOUND: Duration = Duration::from_secs(5);

const STALL: Duration = Duration::from_secs(90);

/// A run that waits the full `GRACE` takes at least `PROMPT`.
const PROMPT: Duration = Duration::from_secs(30);

const _: () =
    assert!(PROMPT.as_nanos() <= super::GRACE.as_nanos() && PROMPT.as_nanos() < STALL.as_nanos());

struct Spans {
    began: Instant,
    read: Cell<Instant>,
}

impl Spans {
    fn new() -> Self {
        let began = Instant::now();
        Self {
            began,
            read: Cell::new(began),
        }
    }

    fn held(&self, pid: u32) -> io::Result<Held> {
        self.read.set(Instant::now());
        (Kernel::REAL.held)(pid)
    }

    /// The final `held` call precedes the end-file write and close.
    fn split(&self) -> (Duration, Duration) {
        let read = self.read.get();
        (read.duration_since(self.began), read.elapsed())
    }
}

/// `at_the_bound` accepts a [`Spans::split`] pair when `ahead < PROMPT` and
/// `BOUND <= behind < PROMPT`.
fn at_the_bound((ahead, behind): (Duration, Duration)) -> bool {
    ahead < PROMPT && behind >= BOUND && behind < PROMPT
}

/// `STALL` exceeds `PROMPT`, so a run that waits for the scripted write fails the timing
/// assertion.
#[test]
fn a_write_of_the_end_that_outlasts_its_bound_gives_the_code_of_an_unread_exit_at_the_bound() {
    let scratch = Scratch::new("lane-supervise");
    let rows: [(&[&str], u64, usize); 2] =
        [(&["sh", "-c", "exit 5"], 30, 1), (&["sleep", "600"], 0, 2)];
    for (index, (command, limit, said)) in rows.into_iter().enumerate() {
        let end = scratch.0.join(format!("end-{index}"));
        let (lines, spans) = (RefCell::new(Vec::new()), Spans::new());
        let kernel = Kernel {
            held: &|pid| spans.held(pid),
            ended: |_, _| {
                thread::sleep(STALL);
                Ok(())
            },
            say: &|line| lines.borrow_mut().push(line),
            ..Kernel::REAL
        };
        let command = words(command);
        let request = Request {
            end: Some(&end),
            stated: BOUND,
            ..requested(Duration::from_secs(limit), "0", &command)
        };
        let code = supervised(&request, &kernel, &Interrupt::new());
        let spans = spans.split();
        let lines = lines.into_inner();
        assert_eq!((code, lines.len()), (UNREAD, said), "{lines:?}");
        let last = lines.last().expect("the run says a line");
        let name = command[0].to_string_lossy();
        assert!(
            last.starts_with(&format!("deadline: the end of {name} ("))
                && last.ends_with(
                    ") was not written to its end file: the call did not return within 5s"
                ),
            "{lines:?}"
        );
        assert!(at_the_bound(spans), "{command:?}: {spans:?}");
        let id = last
            .split_once('(')
            .and_then(|(_, rest)| rest.split_once(')'));
        let pid = id
            .and_then(|(id, _)| id.parse().ok())
            .expect("the line names the ID");
        let left = process::held(pid).expect("the child's state reads");
        assert_eq!(left, Held::Gone, "{command:?} stays unreaped");
        assert_eq!(end_text(&end), "", "{command:?}");
    }
}

/// [`held_text`] reads at most `MOST` bytes.
const MOST: usize = 64;

/// `O_NOFOLLOW` rejects a symbolic link in the final component of `path`, and with `O_NONBLOCK`
/// the open of a FIFO returns while the FIFO has no writer.
///
/// # Errors
///
/// `end_file` propagates open and metadata errors and returns `InvalidData` if the descriptor
/// refers to a nonregular file.
fn end_file(path: &Path) -> io::Result<File> {
    let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY;
    let mut options = std::fs::OpenOptions::new();
    let file = options.read(true).custom_flags(flags).open(path)?;
    if file.metadata()?.is_file() {
        return Ok(file);
    }
    let text = "the end file is no regular file";
    Err(io::Error::new(io::ErrorKind::InvalidData, text))
}

/// `held_text` reads up to [`MOST`] bytes from offset zero on each call.
fn held_text(end: &File) -> String {
    let (mut bytes, mut held) = (vec![0; MOST], 0);
    while held < MOST {
        let at = u64::try_from(held).expect("an offset fits 64 bits");
        match end.read_at(&mut bytes[held..], at) {
            Ok(0) => break,
            Ok(read) => held += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => panic!("the end file reads: {error}"),
        }
    }
    bytes.truncate(held);
    String::from_utf8(bytes).expect("the end file holds UTF-8")
}

fn end_text(path: &Path) -> String {
    held_text(&end_file(path).expect("the end file opens"))
}

#[test]
fn a_read_of_an_end_file_keeps_to_the_opened_file_and_to_its_first_bytes() {
    let scratch = Scratch::new("lane-supervise");
    let (end, other) = (scratch.0.join("end"), scratch.0.join("other"));
    std::fs::write(&end, "exit 5\n").expect("the end file is written");
    let held = end_file(&end).expect("the end file opens");
    let mut copy = held
        .try_clone()
        .expect("a second descriptor of the end file");
    copy.seek(SeekFrom::Start(1))
        .expect("the copy's cursor moves");
    assert_eq!(held_text(&held), "exit 5\n");
    let cursor = copy.stream_position().expect("the copy's cursor reads");
    assert_eq!(cursor, 1, "the read moved the descriptors' cursor");
    std::fs::write(&other, "exit 7\n").expect("the other file is written");
    std::fs::rename(&other, &end).expect("the other file takes the name");
    assert_eq!(
        held_text(&held),
        "exit 5\n",
        "the read left the opened file"
    );
    assert_eq!(end_text(&end), "exit 7\n");
    let long = "x".repeat(MOST + 100);
    std::fs::write(&end, &long).expect("the long file is written");
    assert_eq!(end_text(&end), long[..MOST]);
    let link = scratch.0.join("link");
    std::os::unix::fs::symlink(&end, &link).expect("the link is made");
    let refused = end_file(&link).expect_err("a symbolic link opens");
    assert_eq!(refused.raw_os_error(), Some(libc::ELOOP), "{refused}");
    let refused = end_file(&scratch.0).expect_err("a directory opens");
    assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
    let fifo = scratch.0.join("fifo");
    let made = Command::new("mkfifo").arg(&fifo).status();
    assert!(made.is_ok_and(|status| status.success()), "premise: a FIFO");
    let refused = end_file(&fifo).expect_err("a FIFO with no writer opens");
    assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
}

fn closed(
    command: &[&str],
    close: fn(File) -> io::Result<()>,
    line: &str,
) -> (u8, Vec<String>, (Duration, Duration), String) {
    let scratch = Scratch::new("lane-supervise");
    let end = scratch.0.join("end");
    let (lines, spans) = (RefCell::new(Vec::new()), Spans::new());
    let kernel = Kernel {
        held: &|pid| spans.held(pid),
        close,
        say: &|line| lines.borrow_mut().push(line),
        ..Kernel::REAL
    };
    let command = words(command);
    let request = Request {
        end: Some(&end),
        stated: BOUND,
        ..requested(Duration::from_secs(30), "30", &command)
    };
    let code = supervised(&request, &kernel, &Interrupt::new());
    let spans = spans.split();
    let began = Instant::now();
    let held = end_file(&end).expect("the end file opens");
    let stated = read_until(line, || began.elapsed() >= PROMPT, || held_text(&held));
    (code, lines.into_inner(), spans, stated)
}

fn read_until(
    line: &str,
    mut late: impl FnMut() -> bool,
    mut read: impl FnMut() -> String,
) -> String {
    loop {
        let stated = read();
        if stated == line || late() {
            return stated;
        }
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_bounded_read_returns_the_line_of_a_later_read_and_its_last_text_at_the_bound() {
    let reads = Cell::new(0);
    let late = read_until(
        "exit 5\n",
        || false,
        || {
            let line = if reads.get() == 0 { "" } else { "exit 5\n" };
            reads.set(reads.get() + 1);
            line.to_owned()
        },
    );
    assert_eq!((late.as_str(), reads.get()), ("exit 5\n", 2));
    let reads = Cell::new(0);
    let last = read_until(
        "exit 5\n",
        || reads.get() == 3,
        || {
            reads.set(reads.get() + 1);
            format!("exit {}\n", reads.get() + 5)
        },
    );
    assert_eq!((last.as_str(), reads.get()), ("exit 8\n", 3));
}

/// The write returns, so the end file holds its line, and the scripted close then sleeps `STALL`.
/// The timing assertion detects a wait for `close` if `STALL >= PROMPT`.
#[test]
fn a_close_of_the_end_file_that_outlasts_the_write_s_bound_gives_the_code_of_an_unread_exit() {
    let (code, lines, spans, stated) = closed(
        &["sh", "-c", "exit 5"],
        |file| {
            thread::sleep(STALL);
            drop(file);
            Ok(())
        },
        "exit 5\n",
    );
    assert_eq!((code, lines.len()), (UNREAD, 1), "{lines:?}");
    assert!(
        lines[0].starts_with("deadline: the end of sh (")
            && lines[0]
                .ends_with(") was not written to its end file: the call did not return within 5s"),
        "{lines:?}"
    );
    assert!(at_the_bound(spans), "{spans:?}");
    assert_eq!(stated, "exit 5\n");
}

#[test]
fn a_close_of_the_end_file_that_fails_gives_the_code_of_an_unread_exit() {
    let (code, lines, _, stated) = closed(
        &["sh", "-c", "exit 5"],
        |_| Err(io::Error::from_raw_os_error(libc::EIO)),
        "exit 5\n",
    );
    assert_eq!((code, lines.len()), (UNREAD, 1), "{lines:?}");
    assert!(
        lines[0].starts_with("deadline: the end of sh (")
            && lines[0]
                .ends_with(") was not written to its end file: Input/output error (os error 5)"),
        "{lines:?}"
    );
    assert_eq!(stated, "exit 5\n");
}

const ABSENT: &str = "/kestrike-absent/program";

const PART: Duration = Duration::from_secs(3);

const BOTH: Duration = Duration::from_secs(2 * PART.as_secs());

const _: () = assert!(PART.as_nanos() < BOUND.as_nanos() && BOUND.as_nanos() < BOTH.as_nanos());

/// The scripted clock of the combined case reads `PACE` microseconds past its origin.
static PACE: AtomicU64 = AtomicU64::new(0);

/// `STAGE` tracks the writer: 0 before the write signals, 1 during the write's delay, 2 from the
/// entry of the close, and 3 after the file drops.
static STAGE: AtomicU8 = AtomicU8::new(0);

/// `paced` sets `STOOD` when it gives up at `HANG` on the real clock.
static STOOD: AtomicBool = AtomicBool::new(false);

fn micros(time: Duration) -> u64 {
    u64::try_from(time.as_micros()).expect("a scripted time fits 64 bits")
}

/// `paced` succeeds when the scripted clock reads at least `time` past its origin.
///
/// # Errors
///
/// `paced` returns an error when `HANG` passes on the real clock first.
fn paced(time: Duration) -> io::Result<()> {
    let began = Instant::now();
    while PACE.load(Ordering::SeqCst) < micros(time) {
        if began.elapsed() >= HANG {
            STOOD.store(true, Ordering::SeqCst);
            return Err(io::Error::other("the scripted clock stood"));
        }
        thread::sleep(Duration::from_millis(1));
    }
    Ok(())
}

/// The write targets `PART` and the close targets `BOTH` on the scripted clock, so `BOUND` falls
/// between the two. `pause` advances that clock when it observes a nonzero `STAGE` or `HANG` has
/// elapsed since `origin`, and holds it at the target of stage 1 or 2 until `STAGE` changes. The
/// wait for the two calls ends at `BOUND` on the scripted clock with `STAGE` at 2: the write and
/// close share one deadline.
#[test]
fn a_write_and_a_close_that_together_outlast_the_bound_give_the_code_of_an_unread_exit() {
    if !alone("a_write_and_a_close_that_together_outlast_the_bound_give_the_code_of_an_unread_exit")
    {
        return;
    }
    let scratch = Scratch::new("lane-supervise");
    let end = scratch.0.join("end");
    let (lines, origin) = (RefCell::new(Vec::new()), Instant::now());
    let now = || origin + Duration::from_micros(PACE.load(Ordering::SeqCst));
    let pause = |time: Duration| {
        let stage = STAGE.load(Ordering::SeqCst);
        if stage == 0 {
            (Kernel::REAL.pause)(time)?;
            if origin.elapsed() < HANG {
                return Ok(());
            }
        }
        let target = match stage {
            1 => micros(PART),
            2 => micros(BOTH),
            _ => u64::MAX,
        };
        let read = PACE.load(Ordering::SeqCst).saturating_add(micros(time));
        PACE.store(read.min(target), Ordering::SeqCst);
        if read >= target {
            thread::sleep(Duration::from_millis(1));
        }
        Ok(())
    };
    let kernel = Kernel {
        pause: &pause,
        ended: |file, status| {
            let wrote = stated(file, status);
            STAGE.store(1, Ordering::SeqCst);
            paced(PART)?;
            wrote
        },
        close: |file| {
            STAGE.store(2, Ordering::SeqCst);
            paced(BOTH)?;
            drop(file);
            STAGE.store(3, Ordering::SeqCst);
            Ok(())
        },
        now: &now,
        say: &|line| lines.borrow_mut().push(line),
        ..Kernel::REAL
    };
    let command = words(&["sh", "-c", "exit 5"]);
    let request = Request {
        end: Some(&end),
        stated: BOUND,
        ..requested(Duration::from_secs(30), "30", &command)
    };
    let code = supervised(&request, &kernel, &Interrupt::new());
    let ended = (PACE.load(Ordering::SeqCst), STAGE.load(Ordering::SeqCst));
    PACE.store(micros(BOTH), Ordering::SeqCst);
    let released = Instant::now();
    while STAGE.load(Ordering::SeqCst) != 3 && released.elapsed() < HANG {
        thread::sleep(Duration::from_millis(1));
    }
    let closed = STAGE.load(Ordering::SeqCst) == 3;
    let lines = lines.into_inner();
    assert_eq!((code, lines.len()), (UNREAD, 1), "{lines:?}");
    assert!(
        lines[0].starts_with("deadline: the end of sh (")
            && lines[0]
                .ends_with(") was not written to its end file: the call did not return within 5s"),
        "{lines:?}"
    );
    let read = "the scripted clock and the writer's stage at the end of the wait";
    assert_eq!(ended, (micros(BOUND), 2), "{read}");
    let stood = STOOD.load(Ordering::SeqCst);
    assert!(closed && !stood, "closed {closed}, stood {stood}");
    let stated = end_text(&end);
    assert_eq!(stated, "exit 5\n");
}

fn unclosed(lines: &[String], error: &str) -> bool {
    lines.len() == 2
        && lines[0].starts_with(&format!("deadline: {ABSENT} is not started: "))
        && lines[1].starts_with("deadline: the end file ")
        && lines[1].ends_with(&format!(" of {ABSENT} was not closed: {error}"))
}

/// Because `ABSENT` fails to start, `ran` leaves the empty end file for `supervised` to close.
/// The timing assertion detects a wait for `close` if `STALL >= PROMPT`.
#[test]
fn a_close_of_an_end_file_with_no_line_that_outlasts_its_bound_gives_the_code_of_an_unread_exit() {
    let (code, lines, spans, stated) = closed(
        &[ABSENT],
        |file| {
            thread::sleep(STALL);
            drop(file);
            Ok(())
        },
        "",
    );
    assert_eq!(code, UNREAD, "{lines:?}");
    assert!(
        unclosed(&lines, "the call did not return within 5s"),
        "{lines:?}"
    );
    assert!(at_the_bound(spans), "{spans:?}");
    assert_eq!(stated, "");
}

#[test]
fn a_close_of_an_end_file_with_no_line_keeps_the_run_s_code_and_its_failure_gives_an_unread_exit() {
    let (code, lines, _, stated) = closed(&[ABSENT], Kernel::REAL.close, "");
    assert_eq!((code, lines.len()), (127, 1), "{lines:?}");
    assert_eq!(stated, "");
    let (code, lines, _, stated) = closed(
        &[ABSENT],
        |_| Err(io::Error::from_raw_os_error(libc::EIO)),
        "",
    );
    assert_eq!(code, UNREAD, "{lines:?}");
    assert!(
        unclosed(&lines, "Input/output error (os error 5)"),
        "{lines:?}"
    );
    assert_eq!(stated, "");
}

/// `STALL` exceeds `PROMPT`, so a run that waits for the scripted create fails the timing
/// assertion.
#[test]
fn a_create_of_the_end_file_that_outlasts_its_bound_starts_no_command() {
    let scratch = Scratch::new("lane-supervise");
    let (end, mark) = (scratch.0.join("end"), scratch.0.join("ran"));
    let (lines, prepared) = (RefCell::new(Vec::new()), Cell::new(false));
    let kernel = Kernel {
        prepare: &|_| prepared.set(true),
        create: |path| {
            thread::sleep(STALL);
            File::create_new(path)
        },
        say: &|line| lines.borrow_mut().push(line),
        ..Kernel::REAL
    };
    let command = words(&[
        "sh",
        "-c",
        ": > \"$1\"",
        "sh",
        mark.to_str().expect("UTF-8"),
    ]);
    let request = Request {
        end: Some(&end),
        stated: BOUND,
        ..requested(Duration::from_secs(30), "30", &command)
    };
    let began = Instant::now();
    let code = supervised(&request, &kernel, &Interrupt::new());
    let took = began.elapsed();
    let said = format!(
        "deadline: the end file {} of sh was not created: the call did not return within 5s; sh is not started",
        end.display()
    );
    assert_eq!((code, lines.into_inner()), (UNREAD, vec![said]));
    assert!(at_the_bound((Duration::ZERO, took)), "{took:?}");
    assert!(!prepared.get(), "the run prepared a launch");
    assert!(!mark.exists(), "the command's program ran");
}

#[test]
fn an_end_file_holds_one_line_of_the_exit_code_or_of_the_signal() {
    let scratch = Scratch::new("lane-supervise");
    let rows = [
        (0, Some("exit 0\n")),
        (7 << 8, Some("exit 7\n")),
        (255 << 8, Some("exit 255\n")),
        (libc::SIGKILL, Some("signal 9\n")),
        (libc::SIGSEGV | 0x80, Some("signal 11\n")),
        (0x7f | (libc::SIGSTOP << 8), None),
    ];
    for (index, (raw, line)) in rows.into_iter().enumerate() {
        let path = scratch.0.join(format!("end-{index}"));
        let file = File::create_new(&path).expect("the end file is made");
        let wrote = stated(&file, ExitStatus::from_raw(raw));
        assert_eq!(wrote.is_ok(), line.is_some(), "{raw:#x}: {wrote:?}");
        assert_eq!(end_text(&path), line.unwrap_or(""), "{raw:#x}");
    }
}

#[test]
fn a_reported_id_of_a_process_that_is_no_child_is_refused_at_the_first_open_and_each_retry() {
    use std::io::Write;
    let (read, mut write) = std::io::pipe().expect("premise: a pipe");
    let report = File::from(std::os::fd::OwnedFd::from(read));
    let parent = std::os::unix::process::parent_id();
    let id = libc::pid_t::try_from(parent).expect("a process id fits pid_t");
    write
        .write_all(&id.to_ne_bytes())
        .expect("premise: the report is written");
    drop(write);
    let mut kept = None;
    for call in 0..3 {
        let descriptor = pinned(&report, &mut kept);
        assert!(
            descriptor.is_none(),
            "call {call}: the parent {parent} is pinned"
        );
        assert_eq!(kept, Some(parent), "call {call}: the kept ID");
    }
}

#[test]
fn a_pidfd_open_that_returns_0_and_opens_no_descriptor_is_refused_and_closes_nothing() {
    use std::io::Write;
    if !alone("a_pidfd_open_that_returns_0_and_opens_no_descriptor_is_refused_and_closes_nothing") {
        return;
    }
    // SAFETY: `fcntl` with `F_GETFD` needs only the descriptor number, passed by value.
    let open = || unsafe { libc::fcntl(0, libc::F_GETFD) } != -1;
    assert!(open(), "premise: descriptor 0 is open");
    let mut child = leader("sleep", &["600"]);
    let (read, mut write) = std::io::pipe().expect("premise: a pipe");
    let report = File::from(std::os::fd::OwnedFd::from(read));
    let id = libc::pid_t::try_from(child.id()).expect("a process id fits pid_t");
    write
        .write_all(&id.to_ne_bytes())
        .expect("premise: the report is written");
    drop(write);
    let mut kept = None;
    let pin = pinned(&report, &mut kept).expect("premise: the child is pinned with no filter");
    drop(pin);
    crate::process_support::call_answered(libc::SYS_pidfd_open, 0);
    for call in 0..2 {
        let descriptor = pinned(&report, &mut kept);
        assert!(descriptor.is_none(), "call {call}: descriptor 0 is pinned");
        assert!(open(), "call {call}: descriptor 0 is closed");
    }
    child.kill().expect("the child gets its KILL");
    child.wait().expect("the child is reaped");
}
