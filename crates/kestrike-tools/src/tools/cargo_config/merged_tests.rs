//! The cases exercise [`supervised`]'s runtime limit and post-SIGKILL grace period with a
//! scripted child, and the ends of [`printed`] with a child the host's shell runs.

use std::io;
use std::os::unix::process::ExitStatusExt;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::{Duration, Instant};

use super::{Bounds, CEILING, Control, LIMIT, Reading, Unread, printed, reading, supervised};
use crate::json::Object;
use crate::process::{GRACE, Held, Interrupt, Interrupted, held};

const BOUNDS: Bounds = Bounds {
    limit: Duration::from_millis(50),
    grace: Duration::from_millis(50),
};

const WATCH: Duration = Duration::from_secs(10);

const UNREAPED: &str = "it stayed unreaped for 0.05 seconds after SIGKILL";

/// After a kill attempt, `exit = Some(n)` makes `try_wait` return `Ok(None)` on `n` error-free
/// polls, then report SIGKILL. With `exit = None`, every error-free poll returns `Ok(None)`.
#[derive(Default)]
struct Scripted {
    exit: Option<usize>,
    kill: Option<io::Error>,
    poll: Option<io::Error>,
    kills: usize,
    polls: usize,
}

impl Control for &mut Scripted {
    fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.polls += 1;
        if let Some(error) = self.poll.take() {
            return Err(error);
        }
        match self.exit {
            Some(0) if self.kills > 0 => Ok(Some(ExitStatus::from_raw(libc::SIGKILL))),
            Some(left) if self.kills > 0 => {
                self.exit = Some(left - 1);
                Ok(None)
            }
            _ => Ok(None),
        }
    }

    fn kill(&mut self) -> io::Result<()> {
        self.kills += 1;
        self.kill.take().map_or(Ok(()), Err)
    }
}

type Ended = Result<Result<Object, Unread>, Interrupted>;

/// `watched` panics if the receive times out after [`WATCH`] or the worker disconnects before
/// sending a value. The elapsed time includes thread startup and result delivery.
fn watched<T: Send + 'static>(call: impl FnOnce() -> T + Send + 'static) -> (T, Duration) {
    let (send, receive) = mpsc::channel();
    let began = Instant::now();
    thread::spawn(move || send.send(call()));
    let value = receive
        .recv_timeout(WATCH)
        .expect("the call returns within the watch");
    (value, began.elapsed())
}

/// Keeping the sender alive and idle simulates a pending `Reading`.
fn pending() -> (Sender<io::Result<Vec<u8>>>, io::Result<Reading>) {
    let (send, receive) = mpsc::channel();
    (send, Ok(receive))
}

fn interrupted(signal: i32) -> Interrupt {
    let interrupt = Interrupt::new();
    interrupt.record(signal);
    interrupt
}

fn ended(
    mut child: Scripted,
    reading: io::Result<Reading>,
    interrupt: Interrupt,
) -> (Ended, Scripted) {
    let ((ended, child), took) = watched(move || {
        let ended = supervised(&mut child, reading, BOUNDS, &interrupt);
        (ended, child)
    });
    assert!(took < WATCH / 2, "{took:?}");
    (ended, child)
}

fn unstarted() -> io::Result<Reading> {
    Err(io::Error::other("no thread"))
}

#[test]
fn a_child_that_stays_unreaped_behind_sigkill_past_the_limit_is_an_explicit_refusal() {
    let (_idle, reading) = pending();
    let (ended, child) = ended(Scripted::default(), reading, Interrupt::new());
    assert_eq!(
        ended,
        Ok(Err(Unread::Running(format!(
            "did not end within 0.05 seconds; {UNREAPED}"
        ))))
    );
    assert_eq!(child.kills, 1);
}

#[test]
fn a_child_that_stays_unreaped_behind_sigkill_at_a_recorded_signal_is_an_explicit_refusal() {
    let (_idle, reading) = pending();
    let (ended, child) = ended(Scripted::default(), reading, interrupted(libc::SIGTERM));
    assert_eq!(
        ended,
        Ok(Err(Unread::Running(format!(
            "was interrupted by signal 15; {UNREAPED}"
        ))))
    );
    assert_eq!(child.kills, 1);
}

#[test]
fn a_child_that_stays_unreaped_behind_sigkill_at_a_failed_reader_start_is_an_explicit_refusal() {
    for interrupt in [Interrupt::new(), interrupted(libc::SIGINT)] {
        let (ended, child) = ended(Scripted::default(), unstarted(), interrupt);
        assert_eq!(
            ended,
            Ok(Err(Unread::Running(format!(
                "was not captured: no thread; {UNREAPED}"
            ))))
        );
        assert_eq!(child.kills, 1);
    }
}

/// A child that is reaped inside the grace behind its kill at the limit ends the read by its
/// cause alone, and the kind says whether its output ended behind it: an idle sender is an output
/// that a process of the child still holds. An output that no reader took shows no end.
#[test]
fn a_child_reaped_inside_the_grace_ends_each_path_with_its_cause_alone() {
    let leaving = || Scripted {
        exit: Some(2),
        ..Scripted::default()
    };
    let late = || "did not end within 0.05 seconds".to_owned();
    let (idle, reading) = pending();
    let (held_open, child) = ended(leaving(), reading, Interrupt::new());
    assert_eq!(held_open, Ok(Err(Unread::Running(late()))));
    assert_eq!(child.kills, 1);
    drop(idle);
    let (closing, reading) = pending();
    closing.send(Ok(Vec::new())).expect("the reading is held");
    let (ended_late, child) = ended(leaving(), reading, Interrupt::new());
    assert_eq!(ended_late, Ok(Err(Unread::Ended(late()))));
    assert_eq!(child.kills, 1);
    let (_idle, reading) = pending();
    let (stopped, child) = ended(leaving(), reading, interrupted(libc::SIGTERM));
    assert_eq!(stopped, Err(Interrupted(libc::SIGTERM)));
    assert_eq!(child.kills, 1);
    let (unread, child) = ended(leaving(), unstarted(), Interrupt::new());
    assert_eq!(
        unread,
        Ok(Err(Unread::Running(
            "was not captured: no thread".to_owned()
        )))
    );
    assert_eq!(child.kills, 1);
    let (stopped, child) = ended(leaving(), unstarted(), interrupted(libc::SIGHUP));
    assert_eq!(stopped, Err(Interrupted(libc::SIGHUP)));
    assert_eq!(child.kills, 1);
}

/// `sent` is the reading of a reader that gives `read` and ends, or that ends with no result.
fn sent(read: Option<io::Result<Vec<u8>>>) -> io::Result<Reading> {
    let (send, reading) = mpsc::channel();
    if let Some(read) = read {
        send.send(read).expect("the reading is held");
    }
    Ok(reading)
}

/// A reader that stops at the ceiling, that fails or that ends with no result has not seen the
/// output's end, so a process of the child can still hold it: the read then says that one can still
/// run, behind the child's exit and behind its kill at the limit. The control is an output of the
/// ceiling's own length, which was read to its end.
#[test]
fn an_output_that_was_not_read_to_its_end_shows_no_end_of_its_writers() {
    let ceiling = usize::try_from(CEILING).expect("it fits");
    let filled = |bytes| Some(Ok(vec![b' '; bytes]));
    let failed = || Some(Err(io::Error::other("a failed read")));
    let over = format!("printed more than {CEILING} bytes on standard output");
    let lost = "was not captured: the reader of its standard output ended without a result";
    let exited = |read| {
        let (child, read) = (host("exit 0"), sent(read));
        let bounds = Bounds {
            limit: WATCH,
            grace: WATCH,
        };
        watched(move || supervised(child, read, bounds, &Interrupt::new())).0
    };
    for (read, words) in [
        (filled(ceiling + 1), over.as_str()),
        (failed(), "was not captured: a failed read"),
        (None, lost),
    ] {
        assert_eq!(exited(read), Ok(Err(Unread::Running(words.to_owned()))));
    }
    let ends = exited(filled(ceiling));
    assert!(
        matches!(ends, Ok(Err(Unread::Ended(_)))),
        "no table is read"
    );
    let late = || "did not end within 0.05 seconds".to_owned();
    for (read, end) in [
        (filled(ceiling + 1), Unread::Running(late())),
        (failed(), Unread::Running(late())),
        (None, Unread::Running(late())),
        (filled(ceiling), Unread::Ended(late())),
    ] {
        let killed = Scripted {
            exit: Some(2),
            ..Scripted::default()
        };
        let (killed, _) = ended(killed, sent(read), Interrupt::new());
        assert_eq!(killed, Ok(Err(end)));
    }
}

/// A child that a kill ends, and that says so once it is reaped.
struct Leaving {
    killed: bool,
    reaped: Sender<()>,
}

impl Control for Leaving {
    fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        if !self.killed {
            return Ok(None);
        }
        self.reaped.send(()).expect("the case waits for the reap");
        Ok(Some(ExitStatus::from_raw(libc::SIGKILL)))
    }

    fn kill(&mut self) -> io::Result<()> {
        self.killed = true;
        Ok(())
    }
}

/// A signal that arrives in the wait for the output, behind the kill at the limit and the reap, is
/// the end of the read, and the limit is not. The output stays open, so nothing else ends the wait
/// ahead of its grace, and the read returns well ahead of that.
#[test]
fn a_signal_in_the_wait_behind_the_kill_ends_the_read_as_that_signal() {
    let bounds = Bounds {
        limit: Duration::from_millis(50),
        grace: WATCH,
    };
    let interrupt = Arc::new(Interrupt::new());
    let (_idle, reading) = pending();
    let (reaped, reap) = mpsc::channel();
    let child = Leaving {
        killed: false,
        reaped,
    };
    let recorder = Arc::clone(&interrupt);
    let later = thread::spawn(move || {
        reap.recv().expect("the child is reaped");
        recorder.record(libc::SIGTERM);
    });
    let (ended, took) = watched(move || supervised(child, reading, bounds, &interrupt));
    later.join().expect("the recorder ends");
    assert_eq!(ended, Err(Interrupted(libc::SIGTERM)));
    assert!(took < WATCH / 2, "{took:?}");
}

#[test]
fn a_kill_or_a_poll_that_fails_is_named_and_a_failed_poll_ahead_of_the_limit_sends_no_signal() {
    let denied = || io::Error::from_raw_os_error(libc::EPERM);
    let lost = || io::Error::from_raw_os_error(libc::ECHILD);
    let unkilled = Scripted {
        kill: Some(denied()),
        ..Scripted::default()
    };
    let (_idle, reading) = pending();
    let (ended_late, child) = ended(unkilled, reading, Interrupt::new());
    assert_eq!(
        ended_late,
        Ok(Err(Unread::Running(format!(
            "did not end within 0.05 seconds; it could not be sent SIGKILL: {}",
            denied()
        ))))
    );
    assert_eq!(child.kills, 1);
    let unread = Scripted {
        poll: Some(lost()),
        ..Scripted::default()
    };
    let (unstarted_end, child) = ended(unread, unstarted(), interrupted(libc::SIGTERM));
    assert_eq!(
        unstarted_end,
        Ok(Err(Unread::Running(format!(
            "was not captured: no thread; its exit could not be read after SIGKILL: {}",
            lost()
        ))))
    );
    assert_eq!((child.kills, child.polls), (1, 1));
    let unread = Scripted {
        poll: Some(lost()),
        ..Scripted::default()
    };
    let (_idle, reading) = pending();
    let (unpolled, child) = ended(unread, reading, Interrupt::new());
    assert_eq!(
        unpolled,
        Ok(Err(Unread::Running(format!(
            "was not captured: {}",
            lost()
        ))))
    );
    assert_eq!((child.kills, child.polls), (0, 1));
}

fn host(script: &str) -> Child {
    Command::new("sh")
        .args(["-c", script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("the host's shell starts")
}

/// The kernel holds no child of this process at `pid`, as after the child's reap.
fn reaped(pid: u32) -> bool {
    matches!(held(pid), Ok(Held::Gone))
}

#[test]
fn a_host_child_that_runs_past_the_limit_is_killed_and_reaped_inside_the_grace() {
    let child = host("exec sleep 600");
    let pid = child.id();
    let limit = Duration::from_millis(200);
    let (ended, took) = watched(move || printed(child, limit, &Interrupt::new()));
    assert_eq!(
        ended,
        Ok(Err(Unread::Ended(
            "did not end within 0.2 seconds".to_owned()
        )))
    );
    assert!(took >= limit && took < GRACE, "{took:?}");
    assert!(reaped(pid));
}

/// A Cargo on the search path can be a script that waits for a process of its own. The kill at
/// the limit reaches the script alone, and the process that holds its output runs on.
#[test]
fn a_host_child_killed_at_the_limit_ahead_of_its_own_process_reads_as_running() {
    let second = Duration::from_secs(1);
    let bounds = Bounds {
        limit: second,
        grace: second,
    };
    let mut child = host("sleep 8; exit 0");
    let pid = child.id();
    let read = reading(child.stdout.take());
    let (ended, _) = watched(move || supervised(child, read, bounds, &Interrupt::new()));
    assert_eq!(
        ended,
        Ok(Err(Unread::Running(
            "did not end within 1 seconds".to_owned()
        )))
    );
    assert!(reaped(pid));
}

#[test]
fn a_host_child_at_a_recorded_signal_is_killed_and_reaped_and_the_signal_is_the_end() {
    let child = host("exec sleep 600");
    let pid = child.id();
    let (ended, took) = watched(move || printed(child, LIMIT, &interrupted(libc::SIGTERM)));
    assert_eq!(ended, Err(Interrupted(libc::SIGTERM)));
    assert!(took < GRACE, "{took:?}");
    assert!(reaped(pid));
    let child = host("exec sleep 600");
    let pid = child.id();
    let interrupt = Arc::new(Interrupt::new());
    let recorder = Arc::clone(&interrupt);
    let later = thread::spawn(move || {
        thread::sleep(Duration::from_millis(100));
        recorder.record(libc::SIGINT);
    });
    let (ended, took) = watched(move || printed(child, LIMIT, &interrupt));
    later.join().expect("the recorder ends");
    assert_eq!(ended, Err(Interrupted(libc::SIGINT)));
    assert!(took < GRACE, "{took:?}");
    assert!(reaped(pid));
}

#[test]
fn a_host_child_that_exits_gives_its_table_or_its_code_and_a_held_pipe_ends_at_the_limit() {
    let limit = Duration::from_secs(30);
    let printed_by = |script: &str, limit: Duration| {
        let child = host(script);
        watched(move || printed(child, limit, &Interrupt::new())).0
    };
    let table = printed_by(r#"printf '{"build":{"jobs":2}}'"#, limit)
        .expect("no signal is recorded")
        .expect("the table reads");
    assert!(table.get("build").is_some());
    assert_eq!(
        printed_by("printf '{}'; exit 3", limit),
        Ok(Err(Unread::Ended(
            "exited 3; its standard error is withheld, since it can quote a configuration value"
                .to_owned()
        )))
    );
    assert_eq!(
        printed_by("sleep 2 & exit 0", Duration::from_millis(200)),
        Ok(Err(Unread::Running(
            "did not end within 0.2 seconds".to_owned()
        )))
    );
}
