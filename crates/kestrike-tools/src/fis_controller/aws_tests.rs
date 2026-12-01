use std::io;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use super::{reply, stop};
use crate::host_stop::{CallFailed, Delivered, Ended, Interrupted, Record, Signal};
use crate::json::Value;

#[test]
fn a_signal_stored_when_the_child_has_ended_takes_the_place_of_its_result() {
    let failed = || Err(Ended::Failed(CallFailed::no_answer(&[], "timed out")));
    for (armed, stored, ended, want) in [
        (true, true, Ok("null".to_owned()), None),
        (true, true, failed(), None),
        (true, false, Ok("null".to_owned()), Some(Some(Value::Null))),
        (false, true, Ok("null".to_owned()), Some(Some(Value::Null))),
        (false, true, failed(), Some(None)),
        (true, false, failed(), Some(None)),
    ] {
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        if armed {
            record.arm();
        }
        if stored {
            delivered.deliver(Signal::Terminate);
        }
        let want = want.ok_or(Interrupted(Signal::Terminate));
        assert_eq!(reply(&mut record, ended), want, "{armed} {stored}");
    }
}

const YES: &str = "/usr/bin/yes";

/// `yes` with both output pipes held by the case: it writes until the pipe is full and then blocks.
fn writer() -> Child {
    assert!(Path::new(YES).is_file(), "{YES} stands on this host");
    Command::new(YES)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the writer starts")
}

fn gone(pid: u32) -> bool {
    !Path::new("/proc").join(pid.to_string()).exists()
}

/// A child whose kill fails still ends and is reaped: the stop closes its pipes ahead of the wait,
/// and the child ends at its next write. The case starts the child itself, so it holds the process
/// ID of an unreaped child and ends it where the stop has not returned within the bound. Control
/// arm: while the case holds the pipes open, the same child stays.
#[test]
fn a_child_that_outlives_a_failed_kill_ends_on_its_closed_pipes_and_is_reaped() {
    let mut child = writer();
    let pid = child.id();
    thread::sleep(Duration::from_millis(500));
    assert!(
        matches!(child.try_wait(), Ok(None)),
        "with its pipes held open the writer blocks and stays"
    );
    let (done, ended) = mpsc::channel();
    let stopper = thread::spawn(move || {
        let refused = |_: &mut Child| Err(io::Error::from_raw_os_error(libc::EPERM));
        let _ = done.send(stop(child, refused));
    });
    let stopped = ended.recv_timeout(Duration::from_secs(20));
    if stopped.is_err() {
        let pid = libc::pid_t::try_from(pid).expect("a process ID fits");
        // SAFETY: `kill` takes both integers by value. The stop that has not returned holds the
        // child unreaped, so the process ID still names it.
        unsafe { libc::kill(pid, libc::SIGKILL) };
    }
    stopper.join().expect("the stop returns");
    let stopped = stopped.expect("the stop returns within 20 s of the pipes closing");
    assert_eq!(
        stopped.map_err(|error| error.raw_os_error()),
        Err(Some(libc::EPERM)),
        "the kill's error is the stop's"
    );
    assert!(gone(pid), "the writer was reaped");

    let killed = writer();
    let pid = killed.id();
    assert!(stop(killed, Child::kill).is_ok());
    assert!(gone(pid), "a writer that the kill ended was reaped");
}
