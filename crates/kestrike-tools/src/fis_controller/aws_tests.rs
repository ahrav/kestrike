use std::ffi::OsString;
use std::fs::{self, File};
use std::io;
use std::os::fd::AsRawFd;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use super::{Aws, reply, stop};
use crate::host_stop::{CallFailed, Delivered, Ended, Interrupted, Record, Signal};
use crate::json::Value;
use crate::paths::tests::Scratch;
use crate::restart::{Start, runs_its_own_rows, started_again};
use crate::shell;
use crate::text::Text;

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
const CHILD: &str = "KESTRIKE_TOOLS_FIS_AWS_CHILD";

/// `in_child` runs the case `name` of this file again under `env --default-signal=CHLD`, so the
/// case's children are waitable whatever SIGCHLD action the test process inherited.
fn in_child(name: &str) {
    let exe = std::env::current_exe().expect("the test executable resolves");
    let mut command = Command::new("/usr/bin/env");
    command
        .arg("--default-signal=CHLD")
        .arg(exe)
        .args(["--exact", "--test-threads=1"])
        .arg(format!("fis_controller::aws::tests::{name}"))
        .stdin(Stdio::null());
    let start = Start::of(&mut command, CHILD);
    let output = command.output().expect("the child runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "the child's case passes: {stdout}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        stdout.contains("test result: ok. 1 passed"),
        "the child ran its one case: {stdout}"
    );
    start.expect_taken();
}

#[test]
fn a_child_that_outlives_a_failed_kill_ends_on_its_closed_pipes_and_is_reaped() {
    if started_again(CHILD).is_none() {
        return in_child(
            "a_child_that_outlives_a_failed_kill_ends_on_its_closed_pipes_and_is_reaped",
        );
    }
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

/// `Aws::started` returns `Ok(false)` after the child exits on its closed pipes and the parent
/// reaps it. When the kill succeeds, `Aws::started` returns `Ok(true)` after reaping the child.
#[test]
fn a_start_whose_kill_fails_is_no_reply_once_its_child_is_reaped() {
    if started_again(CHILD).is_none() {
        return in_child("a_start_whose_kill_fails_is_no_reply_once_its_child_is_reaped");
    }
    assert!(Path::new(YES).is_file(), "{YES} stands on this host");
    let aws = Aws::new(&Text::from(YES)).expect("the command splits");
    let (done, ended) = mpsc::channel();
    let starter = thread::spawn(move || {
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        let mut started = None;
        let refused = |child: &mut Child| {
            started = Some(child.id());
            Err(io::Error::from_raw_os_error(libc::EPERM))
        };
        let reply = aws.started(&mut record, &[], refused);
        let _ = done.send((reply, started));
    });
    let (reply, started) = ended
        .recv_timeout(Duration::from_secs(60))
        .expect("the start returns once its child ends on its closed pipes");
    starter.join().expect("the starter ends");
    assert_eq!(
        reply,
        Ok(false),
        "a child the start could not kill is no reply"
    );
    let pid = started.expect("the start reached its kill, so a child was started");
    assert!(gone(pid), "the child was reaped");

    let aws = Aws::new(&Text::from(YES)).expect("the command splits");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let mut started = None;
    let killed = |child: &mut Child| {
        started = Some(child.id());
        child.kill()
    };
    assert_eq!(aws.started(&mut record, &[], killed), Ok(true));
    assert!(
        gone(started.expect("a child was started")),
        "the child was reaped"
    );
}

const LISTING: &str = r#"/usr/bin/ls /proc/$$/fd > "$0.part" && /usr/bin/mv "$0.part" "$0"
if [ "$1" = hang ]; then exec /usr/bin/sleep 30; fi
printf '{}'"#;

fn listed(path: &Path) -> Vec<String> {
    let begun = Instant::now();
    loop {
        if let Ok(text) = fs::read_to_string(path) {
            return text.lines().map(str::to_owned).collect();
        }
        assert!(
            begun.elapsed() < Duration::from_secs(60),
            "the stand-in listed its descriptors"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

/// The child of [`Aws::started`] and the child of [`Aws::call`] list the same descriptors: 0, 1 and
/// 2, and a descriptor the caller holds open across exec. The start's kill waits for the
/// listing, so the child lives long enough to write it. The case runs in a child process of its
/// own, so both launches inherit a descriptor table isolated from concurrent tests.
#[test]
fn the_start_s_child_holds_the_descriptors_a_call_s_child_holds() {
    if started_again(CHILD).is_none() {
        return in_child("the_start_s_child_holds_the_descriptors_a_call_s_child_holds");
    }
    for program in ["/bin/sh", "/usr/bin/ls", "/usr/bin/mv", "/usr/bin/sleep"] {
        assert!(
            Path::new(program).is_file(),
            "{program} stands on this host"
        );
    }
    let scratch = Scratch::new("fis-aws-descriptors");
    let inherited = File::open("/dev/null").expect("the null device opens");
    // SAFETY: `fcntl` takes the descriptor and its two integers by value, and `inherited` holds
    // the descriptor open across the call.
    let cleared = unsafe { libc::fcntl(inherited.as_raw_fd(), libc::F_SETFD, 0) };
    assert_eq!(cleared, 0, "{}", io::Error::last_os_error());
    let command = |listing: &Path| {
        let words = ["/bin/sh", "-c", LISTING].map(Text::from);
        let listing = Text::from_os(listing.as_os_str());
        let words = [&words[0], &words[1], &words[2], &listing];
        Aws::new(&shell::join(words)).expect("the command splits")
    };
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);

    let of_start = scratch.0.join("start");
    let held = |child: &mut Child| {
        listed(&of_start);
        child.kill()
    };
    let hang = [OsString::from("hang")];
    assert_eq!(
        command(&of_start).started(&mut record, &hang, held),
        Ok(true)
    );
    let of_call = scratch.0.join("call");
    let reply = command(&of_call).call(&mut record, &[], Duration::from_secs(60));
    assert!(matches!(reply, Ok(Some(Value::Object(_)))), "{reply:?}");

    let (start, call) = (listed(&of_start), listed(&of_call));
    assert_eq!(start, call, "the start's child and the call's child");
    let passed = inherited.as_raw_fd().to_string();
    for fd in ["0", "1", "2", passed.as_str()] {
        assert!(start.iter().any(|listed| listed == fd), "{fd}: {start:?}");
    }
}

#[test]
fn a_child_case_runs_only_with_the_token_of_its_start() {
    for name in [
        "a_child_that_outlives_a_failed_kill_ends_on_its_closed_pipes_and_is_reaped",
        "a_start_whose_kill_fails_is_no_reply_once_its_child_is_reaped",
        "the_start_s_child_holds_the_descriptors_a_call_s_child_holds",
    ] {
        runs_its_own_rows(module_path!(), name, CHILD, &[], 1);
    }
}
