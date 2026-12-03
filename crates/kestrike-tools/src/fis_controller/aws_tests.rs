use std::ffi::OsString;
use std::fs::{self, File};
use std::io;
use std::os::fd::AsRawFd;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use super::{Aws, reply, stop};
use crate::host_stop::{CallFailed, Delivered, Ended, Interrupted, Record, Signal};
use crate::json::Value;
use crate::paths::tests::Scratch;
use crate::restart::{rerun, runs_its_own_rows, started_again};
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

const CHILD: &str = "KESTRIKE_TOOLS_FIS_AWS_CHILD";

/// `in_child` runs the case `name` again in a process of its own, started through `env` with the
/// default action for SIGCHLD and waited for under [`rerun`]'s limit.
fn in_child(name: &str) {
    let mut command = Command::new("/usr/bin/env");
    command
        .arg("--default-signal=CHLD")
        .arg(std::env::current_exe().expect("the test executable resolves"));
    rerun(command, module_path!(), name, CHILD);
}

fn writer() -> Child {
    assert!(Path::new(YES).is_file(), "{YES} stands on this host");
    Command::new(YES)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the writer starts")
}

/// `childless` returns `true` when `waitid` over every child fails with `ECHILD`, and `false` when
/// it succeeds. The call leaves each child waitable.
fn childless() -> bool {
    // SAFETY: all-zero bytes are a valid `siginfo_t`, which `waitid` writes into alone.
    let found = unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        let options = libc::WEXITED | libc::WNOWAIT | libc::WNOHANG;
        libc::waitid(libc::P_ALL, 0, &mut info, options)
    };
    if found == 0 {
        return false;
    }
    let error = io::Error::last_os_error();
    assert_eq!(error.raw_os_error(), Some(libc::ECHILD), "{error}");
    true
}

fn refused(_: &mut Child) -> io::Result<()> {
    Err(io::Error::from_raw_os_error(libc::EPERM))
}

fn unreadable(_: &mut Child) -> io::Result<Option<ExitStatus>> {
    Err(io::Error::from_raw_os_error(libc::EPERM))
}

/// `stops` calls [`stop`] with a disarmed `Record`, so stored signals remain pending.
fn stops(
    child: Child,
    look: impl FnMut(&mut Child) -> io::Result<Option<ExitStatus>>,
    kill: impl FnOnce(&mut Child) -> io::Result<()>,
    wait: impl FnOnce(&mut Child) -> io::Result<ExitStatus>,
) -> bool {
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    stop(&mut record, child, look, kill, wait).expect("a disarmed record raises nothing")
}

/// `reap` kills `child` and reaps it through `waitpid` by its process ID, so `child` records no
/// status and its own next wait fails with `ECHILD`.
fn reap(child: &mut Child) -> io::Result<()> {
    child.kill()?;
    let id = libc::pid_t::try_from(child.id()).expect("a process id fits");
    // SAFETY: `waitpid` takes the id by value and a null status pointer, which it leaves
    // unwritten.
    let reaped = unsafe { libc::waitpid(id, std::ptr::null_mut(), 0) };
    assert_eq!(reaped, id, "{}", io::Error::last_os_error());
    Ok(())
}

fn within<T: Send + 'static>(what: &str, run: impl FnOnce() -> T + Send + 'static) -> T {
    let (done, ended) = mpsc::channel();
    let worker = thread::spawn(move || {
        let _ = done.send(run());
    });
    let result = ended
        .recv_timeout(Duration::from_secs(60))
        .unwrap_or_else(|_| panic!("{what} returns within 60 s"));
    worker.join().expect("the worker ends");
    result
}

#[test]
fn a_child_that_outlives_a_failed_kill_ends_on_its_closed_pipes_and_is_reaped() {
    const NAME: &str = "a_child_that_outlives_a_failed_kill_ends_on_its_closed_pipes_and_is_reaped";
    if started_again(CHILD).is_none() {
        return in_child(NAME);
    }
    let mut child = writer();
    thread::sleep(Duration::from_millis(500));
    assert!(
        matches!(child.try_wait(), Ok(None)),
        "with its pipes held open the writer blocks and stays"
    );
    let stopped = within("the stop", move || {
        stops(child, Child::try_wait, refused, Child::wait)
    });
    assert!(!stopped, "a kill that fails is no reply");
    assert!(childless(), "the writer was reaped");

    assert!(stops(writer(), Child::try_wait, Child::kill, Child::wait));
    assert!(childless(), "a writer that the kill ended was reaped");
}

#[test]
fn a_start_whose_kill_fails_is_no_reply_once_its_child_is_reaped() {
    const NAME: &str = "a_start_whose_kill_fails_is_no_reply_once_its_child_is_reaped";
    if started_again(CHILD).is_none() {
        return in_child(NAME);
    }
    assert!(Path::new(YES).is_file(), "{YES} stands on this host");
    let (reply, called) = within("the start", || {
        let aws = Aws::new(&Text::from(YES)).expect("the command splits");
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        let mut called = false;
        let reply = aws.started_by(
            &mut record,
            &[],
            |child| {
                called = true;
                refused(child)
            },
            Child::wait,
        );
        (reply, called)
    });
    assert_eq!(
        reply,
        Ok(false),
        "a child the start could not kill is no reply"
    );
    assert!(called, "the start reached its kill, so a child was started");
    assert!(childless(), "the child was reaped");

    let aws = Aws::new(&Text::from(YES)).expect("the command splits");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let mut called = false;
    let killed = |child: &mut Child| {
        called = true;
        child.kill()
    };
    assert_eq!(
        aws.started_by(&mut record, &[], killed, Child::wait),
        Ok(true)
    );
    assert!(called && childless(), "the child was started and reaped");
}

#[test]
fn a_child_that_has_ended_gets_no_signal_and_counts_as_stopped() {
    const NAME: &str = "a_child_that_has_ended_gets_no_signal_and_counts_as_stopped";
    if started_again(CHILD).is_none() {
        return in_child(NAME);
    }
    let child = Command::new("/usr/bin/true")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the child starts");
    // SAFETY: all-zero bytes are a valid `siginfo_t`, which `waitid` writes into alone.
    let exited = unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        let options = libc::WEXITED | libc::WNOWAIT;
        let found = libc::waitid(libc::P_PID, child.id(), &mut info, options);
        found == 0 && info.si_code == libc::CLD_EXITED
    };
    assert!(exited, "the child has exited and stands unreaped");
    let mut called = false;
    let stopped = stops(
        child,
        Child::try_wait,
        |child| {
            called = true;
            refused(child)
        },
        Child::wait,
    );
    assert!(stopped, "a child that has ended counts as stopped");
    assert!(!called, "a child that has ended gets no signal");
    assert!(childless(), "the child was reaped");

    let running = writer();
    let mut called = false;
    let stopped = within("the stop", move || {
        let stopped = stops(
            running,
            Child::try_wait,
            |child| {
                called = true;
                refused(child)
            },
            Child::wait,
        );
        (stopped, called)
    });
    assert_eq!(stopped, (false, true), "a child that runs gets the kill");
}

#[test]
fn a_failed_wait_or_kill_decides_by_its_error() {
    const NAME: &str = "a_failed_wait_or_kill_decides_by_its_error";
    if started_again(CHILD).is_none() {
        return in_child(NAME);
    }
    assert!(
        stops(writer(), Child::try_wait, reap, Child::wait),
        "a wait that fails with ECHILD behind a kill that succeeded finds the child gone"
    );
    assert!(childless());

    let refused_wait = |child: &mut Child| {
        child.wait()?;
        Err(io::Error::from_raw_os_error(libc::EPERM))
    };
    assert!(
        !stops(writer(), Child::try_wait, Child::kill, refused_wait),
        "any other failed wait is no reply"
    );
    assert!(childless());

    let gone = |child: &mut Child| {
        child.kill()?;
        Err(io::Error::from_raw_os_error(libc::ESRCH))
    };
    assert!(
        stops(writer(), Child::try_wait, gone, Child::wait),
        "a kill that fails with ESRCH finds the child gone"
    );
    assert!(childless());
}

#[test]
fn a_failed_look_is_followed_by_the_kill_unless_it_finds_the_child_gone() {
    const NAME: &str = "a_failed_look_is_followed_by_the_kill_unless_it_finds_the_child_gone";
    if started_again(CHILD).is_none() {
        return in_child(NAME);
    }
    let mut called = false;
    let killed = |child: &mut Child| {
        called = true;
        child.kill()
    };
    assert!(
        stops(writer(), unreadable, killed, Child::wait),
        "the kill behind a look that fails with EPERM stops the child"
    );
    assert!(
        called,
        "a look that fails with EPERM is followed by the kill"
    );
    assert!(childless());

    let mut looks = 0;
    let once = move |child: &mut Child| {
        looks += 1;
        if looks == 1 {
            unreadable(child)
        } else {
            child.try_wait()
        }
    };
    let stopped = within("the stop", move || {
        stops(writer(), once, refused, Child::wait)
    });
    assert!(
        !stopped,
        "a kill that fails behind a failed look is no reply"
    );
    assert!(childless());

    let gone = |child: &mut Child| {
        child.kill()?;
        Err(io::Error::from_raw_os_error(libc::ESRCH))
    };
    assert!(
        stops(writer(), unreadable, gone, Child::wait),
        "a kill that fails with ESRCH behind a failed look finds the child gone"
    );
    assert!(childless());

    let lost = |child: &mut Child| {
        reap(child)?;
        let looked = child.try_wait();
        let number = looked.as_ref().err().and_then(io::Error::raw_os_error);
        assert_eq!(number, Some(libc::ECHILD), "{looked:?}");
        looked
    };
    let mut called = false;
    let spied = |_: &mut Child| {
        called = true;
        Ok(())
    };
    assert!(
        stops(writer(), lost, spied, Child::wait),
        "a look that fails with ECHILD finds the child gone"
    );
    assert!(!called, "a look that fails with ECHILD sends no signal");
    assert!(childless());
}

/// `runs_then_reaped` asserts that `waitid` with `WNOHANG` and `WNOWAIT` reports nothing for the
/// child `id`, then kills that child and reaps it.
fn runs_then_reaped(id: u32) {
    let pid = libc::pid_t::try_from(id).expect("a process id fits");
    // SAFETY: all-zero bytes are a valid `siginfo_t`, which `waitid` writes into alone; with
    // `WNOHANG` it leaves the process id 0 there while the child has nothing to report.
    let (found, reported) = unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        let options = libc::WEXITED | libc::WNOWAIT | libc::WNOHANG;
        let found = libc::waitid(libc::P_PID, id, &mut info, options);
        (found, info.si_pid())
    };
    assert_eq!(
        (found, reported),
        (0, 0),
        "the child runs on as this process's child: {}",
        io::Error::last_os_error()
    );
    // SAFETY: `pid` names this process's unreaped child, and `waitpid` takes a null status
    // pointer, which it leaves unwritten.
    let reaped = unsafe {
        libc::kill(pid, libc::SIGKILL);
        libc::waitpid(pid, std::ptr::null_mut(), 0)
    };
    assert_eq!(reaped, pid, "{}", io::Error::last_os_error());
    assert!(childless());
}

#[test]
fn a_signal_ends_the_wait_for_a_child_that_outlives_a_failed_kill() {
    const NAME: &str = "a_signal_ends_the_wait_for_a_child_that_outlives_a_failed_kill";
    if started_again(CHILD).is_none() {
        return in_child(NAME);
    }
    assert!(
        Path::new("/usr/bin/sleep").is_file(),
        "/usr/bin/sleep stands on this host"
    );
    let aws = Aws::new(&Text::from("/usr/bin/sleep 90")).expect("the command splits");
    let delivered = Delivered::new();
    let mut id = 0;
    let (release, released) = mpsc::channel::<()>();
    let (reply, took) = thread::scope(|scope| {
        let begun = Instant::now();
        let store = &delivered;
        scope.spawn(move || {
            if released.recv().is_ok() {
                store.deliver(Signal::Terminate);
            }
        });
        let mut record = Record::new(&delivered);
        record.arm();
        let unkilled = |child: &mut Child| {
            id = child.id();
            let failed = refused(child);
            assert_eq!(
                delivered.stored(),
                None,
                "no signal stands when the kill fails"
            );
            release.send(()).expect("the sender waits for the kill");
            failed
        };
        let reply = aws.started_by(&mut record, &[], unkilled, Child::wait);
        (reply, begun.elapsed())
    });
    assert_eq!(
        reply,
        Err(Interrupted(Signal::Terminate)),
        "the signal stored behind the failed kill ends the wait"
    );
    assert!(
        took < Duration::from_secs(30),
        "the start returns well ahead of the sleeper's 90 s: {took:?}"
    );
    runs_then_reaped(id);

    let sleeper = Command::new("/usr/bin/sleep")
        .arg("90")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the sleeper starts");
    let id = sleeper.id();
    let delivered = Delivered::new();
    let (release, released) = mpsc::channel::<()>();
    let (outcome, took) = thread::scope(|scope| {
        let begun = Instant::now();
        let store = &delivered;
        scope.spawn(move || {
            if released.recv().is_ok() {
                store.deliver(Signal::Interrupt);
            }
        });
        let mut record = Record::new(&delivered);
        record.arm();
        let mut looks = 0;
        let unseen = |child: &mut Child| {
            looks += 1;
            if looks == 1 {
                child.try_wait()
            } else {
                unreadable(child)
            }
        };
        let unkilled = move |child: &mut Child| {
            let failed = refused(child);
            release.send(()).expect("the sender waits for the kill");
            failed
        };
        let outcome = stop(&mut record, sleeper, unseen, unkilled, Child::wait);
        (outcome, begun.elapsed())
    });
    assert_eq!(
        outcome,
        Err(Interrupted(Signal::Interrupt)),
        "a look that fails with EPERM behind the failed kill keeps reading the record"
    );
    assert!(took < Duration::from_secs(30), "{took:?}");
    runs_then_reaped(id);

    let aws = Aws::new(&Text::from("/usr/bin/sleep 1")).expect("the command splits");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    record.arm();
    let begun = Instant::now();
    assert_eq!(
        aws.started_by(&mut record, &[], refused, Child::wait),
        Ok(false),
        "with no signal the start waits for the child's end"
    );
    assert!(begun.elapsed() >= Duration::from_millis(900));
    assert!(childless(), "the child was reaped at its end");
}

#[test]
fn a_stored_signal_under_an_armed_record_starts_no_child() {
    const NAME: &str = "a_stored_signal_under_an_armed_record_starts_no_child";
    if started_again(CHILD).is_none() {
        return in_child(NAME);
    }
    for stored in [true, false] {
        let aws = Aws::new(&Text::from(YES)).expect("the command splits");
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        record.arm();
        if stored {
            delivered.deliver(Signal::Terminate);
        }
        let mut called = false;
        let killed = |child: &mut Child| {
            called = true;
            child.kill()
        };
        let reply = aws.started_by(&mut record, &[], killed, Child::wait);
        let expected = if stored {
            Err(Interrupted(Signal::Terminate))
        } else {
            Ok(true)
        };
        assert_eq!(reply, expected, "stored {stored}");
        assert_eq!(
            called, !stored,
            "the kill runs for a child that was started alone"
        );
        assert!(childless(), "stored {stored}");
    }
}

const LISTING: &str = r#"/usr/bin/find /proc/$$/fd -mindepth 1 -printf '%f -> %l\n' > "$0.part" && /usr/bin/mv "$0.part" "$0"
if [ "$1" = hang ]; then exec /usr/bin/sleep 30; fi
printf '{}'"#;

fn listed(path: &Path) -> Vec<(String, String)> {
    let begun = Instant::now();
    let text = loop {
        if let Ok(text) = fs::read_to_string(path) {
            break text;
        }
        assert!(
            begun.elapsed() < Duration::from_secs(60),
            "the stand-in listed its descriptors"
        );
        thread::sleep(Duration::from_millis(5));
    };
    text.lines()
        .filter_map(|line| line.split_once(" -> "))
        .map(|(number, target)| {
            let target = if target.starts_with("pipe:") {
                "pipe"
            } else {
                target
            };
            (number.to_owned(), target.to_owned())
        })
        .collect()
}

#[test]
fn the_start_s_child_holds_the_descriptors_a_call_s_child_holds() {
    const NAME: &str = "the_start_s_child_holds_the_descriptors_a_call_s_child_holds";
    if started_again(CHILD).is_none() {
        return in_child(NAME);
    }
    for program in ["/bin/sh", "/usr/bin/find", "/usr/bin/mv", "/usr/bin/sleep"] {
        assert!(
            Path::new(program).is_file(),
            "{program} stands on this host"
        );
    }
    let scratch = Scratch::new("fis-aws-descriptors");
    let made = |name: &str| {
        let path = scratch.0.join(name);
        fs::write(&path, "").expect("the file is written");
        (File::open(&path).expect("the file opens"), path)
    };
    let (input, input_path) = made("input");
    let (inherited, inherited_path) = made("inherited");
    // SAFETY: `dup2` and `fcntl` take integer arguments by value. `input` and `inherited` keep
    // their descriptors open across both calls.
    let prepared = unsafe {
        libc::dup2(input.as_raw_fd(), libc::STDIN_FILENO) == libc::STDIN_FILENO
            && libc::fcntl(inherited.as_raw_fd(), libc::F_SETFD, 0) == 0
    };
    assert!(prepared, "{}", io::Error::last_os_error());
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
        command(&of_start).started_by(&mut record, &hang, held, Child::wait),
        Ok(true)
    );
    let of_call = scratch.0.join("call");
    let reply = command(&of_call).call(&mut record, &[], Duration::from_secs(60));
    assert!(matches!(reply, Ok(Some(Value::Object(_)))), "{reply:?}");

    let (start, call) = (listed(&of_start), listed(&of_call));
    assert_eq!(start, call, "the start's child and the call's child");
    let shown = |path: &Path| path.display().to_string();
    let expected = [
        ("0".to_owned(), shown(&input_path)),
        ("1".to_owned(), "pipe".to_owned()),
        ("2".to_owned(), "pipe".to_owned()),
        (inherited.as_raw_fd().to_string(), shown(&inherited_path)),
    ];
    for entry in &expected {
        assert!(start.contains(entry), "{entry:?}: {start:?}");
    }
}

#[test]
fn a_child_case_runs_only_with_the_token_of_its_start() {
    for name in [
        "a_child_that_outlives_a_failed_kill_ends_on_its_closed_pipes_and_is_reaped",
        "a_start_whose_kill_fails_is_no_reply_once_its_child_is_reaped",
        "a_child_that_has_ended_gets_no_signal_and_counts_as_stopped",
        "a_failed_wait_or_kill_decides_by_its_error",
        "a_failed_look_is_followed_by_the_kill_unless_it_finds_the_child_gone",
        "a_signal_ends_the_wait_for_a_child_that_outlives_a_failed_kill",
        "a_stored_signal_under_an_armed_record_starts_no_child",
        "the_start_s_child_holds_the_descriptors_a_call_s_child_holds",
    ] {
        runs_its_own_rows(module_path!(), name, CHILD, &[], 1);
    }
}

#[test]
fn a_case_started_with_sigchld_ignored_fails_ahead_of_its_restart_and_names_sigchld() {
    for (option, passes) in [
        ("--ignore-signal=CHLD", false),
        ("--default-signal=CHLD", true),
    ] {
        let mut command = Command::new("/usr/bin/env");
        command
            .arg(option)
            .arg(std::env::current_exe().expect("the test executable resolves"))
            .args(["--exact", "--test-threads=1"])
            .arg("fis_controller::aws::tests::a_failed_wait_or_kill_decides_by_its_error")
            .env_remove(CHILD);
        let output = crate::restart::bounded(command, Duration::from_secs(300));
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert_eq!(output.status.success(), passes, "{option}: {stdout}");
        assert_eq!(
            stdout.contains("is not started: SIGCHLD is ignored, so the kernel reaps the child"),
            !passes,
            "{option}: {stdout}"
        );
    }
}
