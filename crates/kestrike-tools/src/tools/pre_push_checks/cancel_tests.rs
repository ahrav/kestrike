use std::cell::{Cell, RefCell};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use super::super::clock::Clock;
use super::{
    FIRST_PAUSE, GROUP_WAIT, KILL_WAIT, LONGEST_PAUSE, RECORD, Target, Unwaited, absent,
    comparison_by, kept_by, killed, lingering_by, probed, state, status, terminal, wait, waited,
};

static SERIAL: Mutex<()> = Mutex::new(());

/// `serial` returns the guard of the cases that store a signal in the record, behind an empty
/// record. A case of another module that reads the record through the scratch rule holds it too.
pub(crate) fn serial() -> MutexGuard<'static, ()> {
    let guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    RECORD.store(0, Ordering::SeqCst);
    guard
}

/// The longest a row waits for [`wait`] to return.
const LIMIT: Duration = Duration::from_secs(10);

/// `bounded` runs `waiting` on `child` on a thread of its own and returns the child and the result. Where
/// `waiting` has not returned within [`LIMIT`], `bounded` stores a record and closes `stdin`, the leader's
/// standard input that the row took, so a wait that reads the record or the leader's exit can return, and
/// then fails the row; a wait still running [`LIMIT`] later is left on its thread.
fn bounded(
    mut child: Child,
    stdin: Option<ChildStdin>,
    waiting: impl FnOnce(&mut Child) -> Result<ExitStatus, Unwaited> + Send + 'static,
) -> (Child, Result<ExitStatus, Unwaited>) {
    let (sent, received) = mpsc::channel();
    thread::spawn(move || {
        let result = waiting(&mut child);
        let _ = sent.send((child, result));
    });
    match received.recv_timeout(LIMIT) {
        Ok(returned) => returned,
        Err(RecvTimeoutError::Timeout) => {
            RECORD.store(libc::SIGTERM, Ordering::SeqCst);
            drop(stdin);
            let released = received.recv_timeout(LIMIT).is_ok();
            panic!(
                "the wait did not return within {LIMIT:?}; it returned once released: {released}"
            );
        }
        Err(RecvTimeoutError::Disconnected) => panic!("the wait panicked"),
    }
}

/// `pair` starts a leader that reads one line of its standard input and exits 0, in a process group of
/// its own, and then a `sleep 600` in that group as this process's own child, so the sleeper's end reads
/// from its own wait status while the leader still runs. Both write to the null device.
fn pair() -> (Child, Child) {
    let leader = Command::new("sh")
        .args(["-c", "read line; exit 0"])
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the leader starts");
    let group = libc::pid_t::try_from(leader.id()).expect("a process id fits pid_t");
    let sleeper = Command::new("sleep")
        .arg("600")
        .process_group(group)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the sleeper joins the leader's group");
    (leader, sleeper)
}

/// `end` closes the leader's standard input and returns once the leader has exited, leaving it unreaped.
fn end(leader: &mut Child) {
    drop(leader.stdin.take());
    exited(leader);
}

/// `exited` returns once `leader` has ended, leaving it unreaped.
fn exited(leader: &Child) {
    let pid = libc::id_t::from(leader.id());
    // SAFETY: `info` is a zeroed `siginfo_t` that outlives the call, and `waitid` without `WNOHANG` returns
    // once the leader has exited.
    let status = unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        libc::waitid(libc::P_PID, pid, &mut info, libc::WEXITED | libc::WNOWAIT)
    };
    assert_eq!(status, 0, "{}", std::io::Error::last_os_error());
}

/// `terminated` sends SIGTERM to `sleeper`, reaps it and returns the signal its status names. A sleeper
/// that an earlier SIGKILL ended names SIGKILL.
fn terminated(mut sleeper: Child) -> Option<i32> {
    let pid = libc::pid_t::try_from(sleeper.id()).expect("a process id fits pid_t");
    // SAFETY: `kill` takes only scalar arguments, and `sleeper` is this process's unreaped child.
    unsafe { libc::kill(pid, libc::SIGTERM) };
    sleeper.wait().expect("the sleeper is reaped").signal()
}

/// `stopped` waits up to ten seconds for `sleeper` to end and returns the signal its status names. A
/// sleeper still running then is killed and reaped, and `stopped` returns `None`.
fn stopped(mut sleeper: Child) -> Option<i32> {
    let start = Instant::now();
    loop {
        if let Some(status) = sleeper.try_wait().expect("the sleeper is polled") {
            return status.signal();
        }
        if start.elapsed() >= Duration::from_secs(10) {
            let _ = sleeper.kill();
            let _ = sleeper.wait();
            return None;
        }
        thread::sleep(Duration::from_millis(5));
    }
}

/// The order of the group's SIGKILL before the leader's reap is held by `stop`'s code; this row observes
/// that the group of an ended, unreaped leader gets SIGKILL on a record.
#[test]
fn an_ended_unreaped_leader_with_a_record_has_its_group_stopped() {
    let _serial = serial();
    let (mut child, sleeper) = pair();
    end(&mut child);
    RECORD.store(libc::SIGTERM, Ordering::SeqCst);
    let (_child, waited) = bounded(child, None, |child| wait(child, || true));
    RECORD.store(0, Ordering::SeqCst);
    let ended = stopped(sleeper);
    assert!(
        matches!(waited, Err(Unwaited::Cancelled(143))),
        "the wait is cancelled"
    );
    assert_eq!(
        ended,
        Some(libc::SIGKILL),
        "the sleeper the leader left ends"
    );
}

#[test]
fn an_ended_leader_without_a_record_is_reaped_and_its_group_left_running() {
    let _serial = serial();
    let (mut child, sleeper) = pair();
    end(&mut child);
    let (_child, waited) = bounded(child, None, |child| wait(child, || true));
    let ended = terminated(sleeper);
    assert!(
        waited.is_ok_and(|status| status.success()),
        "the leader's status is read"
    );
    assert_eq!(ended, Some(libc::SIGTERM), "wait sent the group no signal");
}

#[test]
fn a_leader_another_reaper_took_fails_the_wait_and_its_group_gets_no_signal() {
    let _serial = serial();
    let (mut child, sleeper) = pair();
    drop(child.stdin.take());
    let pid = libc::pid_t::try_from(child.id()).expect("a process id fits pid_t");
    // SAFETY: `waitpid` accepts a null status pointer to discard the status.
    assert_eq!(unsafe { libc::waitpid(pid, std::ptr::null_mut(), 0) }, pid);
    RECORD.store(libc::SIGTERM, Ordering::SeqCst);
    let (_child, waited) = bounded(child, None, |child| wait(child, || true));
    RECORD.store(0, Ordering::SeqCst);
    let ended = terminated(sleeper);
    assert!(
        matches!(&waited, Err(Unwaited::Failed(error)) if error.raw_os_error() == Some(libc::ECHILD)),
        "the poll fails with ECHILD"
    );
    assert_eq!(ended, Some(libc::SIGTERM), "wait sent the group no signal");
}

#[test]
fn a_running_leader_with_a_record_has_its_group_stopped() {
    let _serial = serial();
    let (mut child, sleeper) = pair();
    let stdin = child.stdin.take();
    RECORD.store(libc::SIGTERM, Ordering::SeqCst);
    let (_child, waited) = bounded(child, stdin, |child| wait(child, || true));
    RECORD.store(0, Ordering::SeqCst);
    let ended = stopped(sleeper);
    assert!(
        matches!(waited, Err(Unwaited::Cancelled(143))),
        "the wait is cancelled"
    );
    assert_eq!(ended, Some(libc::SIGKILL), "the leader's sleeper ends");
}

#[test]
fn a_failed_probe_other_than_echild_stops_the_group_and_reaps_the_leader() {
    let _serial = serial();
    let (child, sleeper) = pair();
    let stdin = None::<ChildStdin>;
    let (mut child, waited) = bounded(child, stdin, |child| {
        waited(
            child,
            |_| Err(std::io::Error::from_raw_os_error(libc::EPERM)),
            || true,
        )
    });
    let ended = stopped(sleeper);
    assert!(
        matches!(&waited, Err(Unwaited::Failed(error)) if error.raw_os_error() == Some(libc::EPERM)),
        "the probe's error is the wait's"
    );
    assert_eq!(ended, Some(libc::SIGKILL), "the leader's sleeper ends");
    assert!(
        child.try_wait().is_ok_and(|status| status.is_some()),
        "the leader is reaped"
    );
}

#[test]
fn a_failed_probe_with_a_record_is_cancelled() {
    let _serial = serial();
    let (child, sleeper) = pair();
    RECORD.store(libc::SIGTERM, Ordering::SeqCst);
    let (_child, waited) = bounded(child, None, |child| {
        waited(
            child,
            |_| Err(std::io::Error::from_raw_os_error(libc::EINVAL)),
            || true,
        )
    });
    RECORD.store(0, Ordering::SeqCst);
    let ended = stopped(sleeper);
    assert!(
        matches!(waited, Err(Unwaited::Cancelled(143))),
        "the wait is cancelled"
    );
    assert_eq!(ended, Some(libc::SIGKILL), "the leader's sleeper ends");
}

#[test]
fn an_ended_leader_is_reaped_only_once_its_predicate_holds() {
    let _serial = serial();
    let (mut child, sleeper) = pair();
    end(&mut child);
    let (_child, waited) = bounded(child, None, |child| {
        let mut asked = 0;
        let status = wait(child, || {
            asked += 1;
            asked == 3
        });
        assert_eq!(asked, 3, "the predicate is asked until it holds");
        status
    });
    let ended = terminated(sleeper);
    assert!(
        waited.is_ok_and(|status| status.success()),
        "the leader's status is read"
    );
    assert_eq!(ended, Some(libc::SIGTERM), "wait sent the group no signal");
}

#[test]
fn a_record_while_the_predicate_does_not_hold_stops_the_group() {
    let _serial = serial();
    let (mut child, sleeper) = pair();
    end(&mut child);
    let (_child, waited) = bounded(child, None, |child| {
        let mut asked = 0;
        wait(child, || {
            asked += 1;
            if asked == 2 {
                RECORD.store(libc::SIGTERM, Ordering::SeqCst);
            }
            false
        })
    });
    RECORD.store(0, Ordering::SeqCst);
    let ended = stopped(sleeper);
    assert!(
        matches!(waited, Err(Unwaited::Cancelled(143))),
        "the wait is cancelled"
    );
    assert_eq!(ended, Some(libc::SIGKILL), "the leader's sleeper ends");
}

#[test]
fn a_leader_killed_by_a_signal_without_a_record_is_reaped_and_its_group_left_running() {
    let _serial = serial();
    let (child, sleeper) = pair();
    let pid = libc::pid_t::try_from(child.id()).expect("a process id fits pid_t");
    // SAFETY: `kill` takes only scalar arguments, and the leader is this process's unreaped child.
    assert_eq!(unsafe { libc::kill(pid, libc::SIGUSR1) }, 0);
    let (_child, waited) = bounded(child, None, |child| wait(child, || true));
    let ended = terminated(sleeper);
    assert_eq!(
        waited.ok().and_then(|status| status.signal()),
        Some(libc::SIGUSR1),
        "the leader's status names its signal"
    );
    assert_eq!(ended, Some(libc::SIGTERM), "wait sent the group no signal");
}

#[test]
fn only_an_exit_or_a_death_by_signal_ends_a_leader() {
    for (code, ends) in [
        (libc::CLD_EXITED, true),
        (libc::CLD_KILLED, true),
        (libc::CLD_DUMPED, true),
        (libc::CLD_STOPPED, false),
        (libc::CLD_TRAPPED, false),
        (libc::CLD_CONTINUED, false),
    ] {
        assert_eq!(terminal(code), ends, "si_code {code}");
    }
}

fn pipe() -> (std::os::fd::OwnedFd, std::os::fd::OwnedFd) {
    let (reader, writer) = std::io::pipe().expect("the pipe is made");
    (reader.into(), writer.into())
}

fn unread(write: &std::os::fd::OwnedFd) -> bool {
    use std::os::fd::AsRawFd;
    let start = Instant::now();
    loop {
        let mut polled = libc::pollfd {
            fd: write.as_raw_fd(),
            events: libc::POLLOUT,
            revents: 0,
        };
        // SAFETY: `polled` is one initialized `pollfd` that outlives the call, and the count is 1.
        let ready = unsafe { libc::poll(&mut polled, 1, 0) };
        if ready > 0 && polled.revents & (libc::POLLERR | libc::POLLHUP) != 0 {
            return true;
        }
        if start.elapsed() >= LIMIT {
            return false;
        }
        thread::sleep(Duration::from_millis(1));
    }
}

/// `nonblocking` sets or clears `O_NONBLOCK` on the row's own descriptor `fd`.
fn nonblocking(fd: &std::os::fd::OwnedFd, set: bool) {
    use std::os::fd::AsRawFd;
    // SAFETY: `fcntl` takes the open descriptor and integer flags.
    unsafe {
        let flags = libc::fcntl(fd.as_raw_fd(), libc::F_GETFL);
        let flags = if set {
            flags | libc::O_NONBLOCK
        } else {
            flags & !libc::O_NONBLOCK
        };
        assert_eq!(libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags), 0);
    }
}

/// `drained` reads every byte `read` holds now, through a nonblocking read end, and returns them.
fn drained(read: &std::os::fd::OwnedFd) -> Vec<u8> {
    use std::io::Read;
    nonblocking(read, true);
    let mut file = std::fs::File::from(read.try_clone().expect("the read end is duplicated"));
    let mut bytes = Vec::new();
    match file.read_to_end(&mut bytes) {
        Ok(_) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => bytes,
        Err(error) => panic!("the pipe is read: {error}"),
    }
}

/// The size of one buffer slot of a pipe: the kernel's page size.
#[cfg(target_os = "linux")]
fn slot() -> usize {
    // SAFETY: `sysconf` takes a name by value and touches no memory of the caller.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    usize::try_from(page).expect("the page size is positive")
}

/// On Linux a pipe takes a write while one of its buffer slots is free. The row fills every slot, frees
/// one, and writes a line of three slices with a record stored: the first slice takes the free slot, and
/// the wait before the second ends on the record while the pipe's reader stays open and unread.
#[cfg(target_os = "linux")]
#[test]
fn a_recorded_signal_ends_the_wait_for_room_between_slices_of_a_line() {
    use std::io::{Read, Write};
    use std::os::fd::AsFd;
    let _serial = serial();
    let (read, write) = pipe();
    nonblocking(&write, true);
    let mut writer = std::fs::File::from(write.try_clone().expect("the write end is duplicated"));
    let slot = slot();
    let mut filled = 0;
    loop {
        match writer.write(&vec![b'x'; slot]) {
            Ok(written) => filled += written,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
            Err(error) => panic!("the pipe is filled: {error}"),
        }
    }
    nonblocking(&write, false);
    let mut page = vec![0u8; slot];
    std::fs::File::from(read.try_clone().expect("the read end is duplicated"))
        .read_exact(&mut page)
        .expect("one slot is freed");
    RECORD.store(libc::SIGTERM, Ordering::SeqCst);
    let line = "y".repeat(1200);
    let (sent, received) = mpsc::channel();
    let stream = write.try_clone().expect("the write end is duplicated");
    thread::spawn(move || {
        let _ = sent.send(super::super::said(stream.as_fd(), &line));
    });
    let said = received.recv_timeout(LIMIT);
    RECORD.store(0, Ordering::SeqCst);
    assert_eq!(said, Ok(Err(143)), "the wait for the second slice ends");
    let mut expected = vec![b'x'; filled - slot];
    expected.extend(std::iter::repeat_n(b'y', super::super::SLICE));
    assert!(
        drained(&read) == expected,
        "the pipe holds the rest of the fill and the first slice alone"
    );
}

/// The stream is a regular file, which takes every write, so the row holds whatever a pipe's slots are.
#[test]
fn a_stream_with_room_takes_a_line_with_a_record_stored() {
    use std::os::fd::AsFd;
    let _serial = serial();
    let scratch = crate::paths::tests::Scratch::new("line-room");
    let path = scratch.0.join("line");
    let file = std::fs::File::create_new(&path).expect("the file is made");
    let line = format!("{}\n", "é".repeat(400));
    RECORD.store(libc::SIGTERM, Ordering::SeqCst);
    let said = super::super::said(file.as_fd(), &line);
    RECORD.store(0, Ordering::SeqCst);
    assert_eq!(said, Ok(()), "the line is written");
    assert!(
        line.len() > super::super::SLICE,
        "the line takes two slices"
    );
    assert_eq!(
        std::fs::read(&path).expect("the file reads"),
        line.as_bytes(),
        "every byte is written"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_line_is_written_whole_beside_another_writer_that_fills_the_nonblocking_stream() {
    use std::io::{ErrorKind, Read, Write};
    use std::os::fd::{AsFd, AsRawFd};
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;
    let _serial = serial();
    let (read, write) = pipe();
    let slot = slot();
    let capacity = libc::c_int::try_from(slot).expect("the page size fits c_int");
    // SAFETY: `fcntl` takes the open descriptor and an integer.
    let sized = unsafe { libc::fcntl(write.as_raw_fd(), libc::F_SETPIPE_SZ, capacity) };
    assert_eq!(sized, capacity, "the pipe holds one slot");
    nonblocking(&write, true);
    let mut other = std::fs::File::from(write.try_clone().expect("the write end is duplicated"));
    let ends = Instant::now() + LIMIT;
    let left = || ends.saturating_duration_since(Instant::now());
    let written = Arc::new(AtomicBool::new(false));
    let (full, filled) = mpsc::channel();
    let stop = Arc::clone(&written);
    thread::spawn(move || {
        let page = vec![b'x'; slot];
        let mut pages = 0;
        while pages < 100_000 && !stop.load(Ordering::Relaxed) {
            match other.write(&page) {
                Ok(_) => pages += 1,
                Err(error) if error.kind() == ErrorKind::WouldBlock => std::hint::spin_loop(),
                Err(error) => panic!("the pipe is filled: {error}"),
            }
        }
        let _ = full.send(());
    });
    let (count, counted) = mpsc::channel();
    thread::spawn(move || {
        let (mut read, mut taken) = (std::fs::File::from(read), vec![0; slot]);
        let mut whole = 0;
        loop {
            match read.read(&mut taken).expect("the pipe is read") {
                0 => break,
                got => whole += taken[..got].iter().filter(|&&byte| byte == b'y').count(),
            }
        }
        let _ = count.send(whole);
    });
    let line = "y".repeat(1 << 18);
    let (sent, received) = mpsc::channel();
    let whole = line.len();
    thread::spawn(move || {
        let _ = sent.send(super::super::said(write.as_fd(), &line));
    });
    let said = received.recv_timeout(left());
    written.store(true, Ordering::Relaxed);
    assert_eq!(said, Ok(Ok(())), "the line is written");
    assert_eq!(filled.recv_timeout(left()), Ok(()), "the other writer ends");
    assert_eq!(counted.recv_timeout(left()), Ok(whole), "the reader ends");
}

#[test]
fn a_stream_without_a_reader_fails_the_line_with_120() {
    use std::os::fd::AsFd;
    let _serial = serial();
    let (read, write) = pipe();
    drop(read);
    assert!(unread(&write), "the pipe has no reader");
    assert_eq!(super::super::said(write.as_fd(), "line\n"), Err(120));
}

/// A failure line of the unit rows, as [`super::super::say`] writes it.
const FAILURE_LINE: &str = "pre-push: a failure line of a unit row\n";

/// A signal recorded by the time the write returns outranks the line's code and the 120 of a write
/// that failed, and with no record each stands.
#[test]
fn a_record_stored_by_the_time_a_failure_line_is_written_outranks_its_code() {
    use std::os::fd::AsFd;

    use super::super::{failed, said};
    let _serial = serial();
    let (read, write) = pipe();
    RECORD.store(libc::SIGHUP, Ordering::SeqCst);
    let written = failed(said(write.as_fd(), FAILURE_LINE), 2);
    let unwritten = failed(Err(120), 2);
    RECORD.store(0, Ordering::SeqCst);
    assert_eq!(written, 129, "the record outranks the line's code");
    assert_eq!(unwritten, 129, "the record outranks a failed write");
    assert_eq!(
        drained(&read),
        FAILURE_LINE.as_bytes(),
        "the line is written with the record stored"
    );
    assert_eq!(failed(said(write.as_fd(), FAILURE_LINE), 2), 2);
    assert_eq!(drained(&read), FAILURE_LINE.as_bytes());
    assert_eq!(failed(Err(120), 2), 120);
}

/// `LINE_ROLE` identifies the child role when the test executable restarts to run one case; the
/// role's standard error is a pipe that the starting case reads. `fail` and `refused` write by
/// descriptor to the calling process's standard error, which libtest leaves uncaptured, so a case
/// calls them in its role alone.
const LINE_ROLE: &str = "KESTRIKE_PRE_PUSH_LINE_ROLE";

/// On Linux, `role_output` uses this timeout for roles identified by [`LINE_ROLE`].
#[cfg(target_os = "linux")]
const ROLE_LIMIT: Duration = Duration::from_secs(120);

/// `role_output` starts `role` through [`crate::restart::bounded`], with the null device as standard
/// input and both output streams piped, and returns its output after exit. If `role` is still running
/// after [`ROLE_LIMIT`], `role_output` kills it, and the case fails.
#[cfg(target_os = "linux")]
fn role_output(role: Command) -> std::process::Output {
    crate::restart::bounded(role, ROLE_LIMIT)
}

/// `role_output` sets `role`'s standard input to the null device and returns the output of
/// `Command::output`, which captures each output stream that `role` leaves at its default.
#[cfg(not(target_os = "linux"))]
fn role_output(mut role: Command) -> std::process::Output {
    role.stdin(Stdio::null()).output().expect("the role starts")
}

/// `alone` is the command that runs this module's `name` test case alone in this test executable.
fn alone(name: &str) -> Command {
    let (_, module) = module_path!()
        .split_once("::")
        .expect("the module lies under the crate");
    let mut command =
        Command::new(std::env::current_exe().expect("the test executable has a path"));
    command
        .args(["--exact", "--test-threads=1"])
        .arg(format!("{module}::{name}"));
    command
}

/// `written_by` reruns only this module's `name` test case with [`LINE_ROLE`] marking the restart and
/// returns the child's standard error.
///
/// # Panics
///
/// The role's case fails, the role claims no start, or its standard error is not UTF-8.
fn written_by(name: &str) -> String {
    let mut role = alone(name);
    let start = crate::restart::Start::of(&mut role, LINE_ROLE);
    let output = role_output(role);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8(output.stderr).expect("the role writes UTF-8");
    assert!(
        output.status.success() && stdout.contains("test result: ok. 1 passed"),
        "the role's case passes: {}\n{stdout}{stderr}",
        output.status
    );
    start.expect_taken();
    stderr
}

/// `fail` writes its line and a line feed to standard error and returns what [`super::super::failed`]
/// gives for that write. The pipe write supplies a reference for both the exit code and the bytes on
/// standard error.
#[test]
fn a_failure_line_reaches_standard_error_with_the_code_of_the_same_write_to_a_pipe() {
    use std::os::fd::AsFd;

    use super::super::{fail, failed, said};
    let name = "a_failure_line_reaches_standard_error_with_the_code_of_the_same_write_to_a_pipe";
    let line = FAILURE_LINE
        .strip_suffix('\n')
        .expect("the line ends in a line feed");
    if crate::restart::started_again(LINE_ROLE).is_some() {
        let (read, write) = pipe();
        for (signal, code) in [(libc::SIGHUP, 129), (0, 2)] {
            RECORD.store(signal, Ordering::SeqCst);
            let composed = failed(said(write.as_fd(), FAILURE_LINE), 2);
            let returned = fail(line, 2);
            RECORD.store(0, Ordering::SeqCst);
            assert_eq!((returned, composed), (code, code), "signal {signal}");
            assert_eq!(drained(&read), FAILURE_LINE.as_bytes(), "signal {signal}");
        }
        return;
    }
    assert_eq!(written_by(name), FAILURE_LINE.repeat(2));
}

/// The probe returns `Err(143)` on call `at` (counting from 1). When `at` exceeds the malformed
/// line's position, `formed` returns the refusal before the probe reaches call `at`.
#[test]
fn a_record_read_behind_a_line_s_form_check_outranks_that_line_s_refusal() {
    use super::super::formed;
    use crate::hook::Failure;
    use crate::text::Text;

    let valid = format!(
        "refs/heads/x {} refs/heads/x {}",
        "1".repeat(40),
        "2".repeat(40)
    );
    let checked = |lines: &[&str], at: Option<usize>| {
        let lines: Vec<Text> = lines.iter().map(|line| Text::from(*line)).collect();
        let calls = Cell::new(0_usize);
        let result = formed(&lines, || {
            calls.set(calls.get() + 1);
            if Some(calls.get()) == at {
                Err(143)
            } else {
                Ok(())
            }
        });
        let shown = match result {
            Ok(()) => "formed".to_owned(),
            Err(Failure::Cancelled(code)) => format!("cancelled {code}"),
            Err(failure) => failure.to_string(),
        };
        (shown, calls.get())
    };
    let refusal = "malformed ref line: 'ref-update'".to_owned();
    let cancelled = "cancelled 143".to_owned();
    let mixed = [valid.as_str(), "ref-update", valid.as_str()];
    assert_eq!(checked(&mixed, Some(2)), (cancelled.clone(), 2));
    assert_eq!(checked(&mixed, Some(3)), (refusal.clone(), 2));
    assert_eq!(checked(&mixed, None), (refusal, 2));
    let whole = [valid.as_str(); 4];
    assert_eq!(checked(&whole, Some(3)), (cancelled, 3));
    assert_eq!(checked(&whole, None), ("formed".to_owned(), 4));
}

#[test]
fn a_failed_batch_read_is_refused_with_exit_1() {
    if crate::restart::started_again(LINE_ROLE).is_some() {
        let failure = crate::hook::Failure::Git(crate::git::GitError::Io(std::io::Error::other(
            "a batch read of a unit row",
        )));
        assert_eq!(super::super::refused(&failure), 1);
        return;
    }
    assert_eq!(
        written_by("a_failed_batch_read_is_refused_with_exit_1"),
        "pre-push-checks: git cat-file --batch: a batch read of a unit row\n"
    );
}

/// Git that cannot start for a reason that is no system error, as the standard library reports an
/// argument it refuses, is a refusal of the push and not a failed step of the tool's own.
#[test]
fn a_start_error_with_no_system_code_is_refused_with_exit_2() {
    if crate::restart::started_again(LINE_ROLE).is_some() {
        let failure = crate::hook::Failure::Git(crate::git::GitError::Start(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "a start error of a unit row",
        )));
        assert_eq!(super::super::refused(&failure), 2);
        return;
    }
    assert_eq!(
        written_by("a_start_error_with_no_system_code_is_refused_with_exit_2"),
        "pre-push: git: a start error of a unit row\n"
    );
}

/// Each case of [`LINE_ROLE`], started where the variable names a directory without a token, runs its
/// own rows and starts its role once. Started with the variable unset and libtest's capture on, its
/// process leaves its standard error empty. Each role writes to its own standard error pipe.
#[cfg(target_os = "linux")]
#[test]
fn each_line_role_runs_only_with_the_token_of_its_start() {
    for name in [
        "a_failure_line_reaches_standard_error_with_the_code_of_the_same_write_to_a_pipe",
        "a_failed_batch_read_is_refused_with_exit_1",
        "a_start_error_with_no_system_code_is_refused_with_exit_2",
    ] {
        crate::restart::runs_its_own_rows(module_path!(), name, LINE_ROLE, &[], 1);
        let mut starter = alone(name);
        starter.env_remove(LINE_ROLE);
        let output = role_output(starter);
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("test result: ok. 1 passed"),
            "{name}: {}\n{stdout}",
            output.status
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stderr),
            "",
            "{name}: the starting process writes to its own standard error"
        );
    }
}

/// A signal recorded by the time the scratch parent's status is read outranks what the read gave: a
/// parent that passes, one that is refused and one whose status cannot be read each end as cancelled
/// with the signal's code, and with no record each gives its own result.
#[test]
fn a_record_outranks_every_result_of_the_scratch_parent_s_read() {
    use std::os::unix::fs::PermissionsExt;

    use super::super::worktree::tests::{foreign_entry, judged};
    use super::super::worktree::{Exposure, Mapping, Unusable, Walk, judged_by};
    use crate::ownership::status;
    let _serial = serial();
    let scratch = crate::paths::tests::Scratch::new("scratch-parent");
    let me = crate::ownership::real_uid();
    let mounts = super::super::worktree::tests::listing(&scratch.0);
    let mounts = Some(mounts.as_bytes());
    let (private, shared, closed) = (
        scratch.0.join("private"),
        scratch.0.join("shared"),
        scratch.0.join("closed"),
    );
    for (directory, mode) in [(&private, 0o700), (&shared, 0o777), (&closed, 0o000)] {
        std::fs::create_dir(directory).expect("the directory is made");
        std::fs::set_permissions(directory, std::fs::Permissions::from_mode(mode))
            .expect("the mode is set");
    }
    let unread = closed.join("below");
    // SAFETY: `geteuid` takes no argument and touches no memory.
    let root = unsafe { libc::geteuid() } == 0;
    let results = |recorded: bool| {
        RECORD.store(if recorded { libc::SIGTERM } else { 0 }, Ordering::SeqCst);
        let results = [&private, &shared, &unread].map(|path| {
            judged(
                Some(&scratch.0),
                path.as_os_str(),
                me,
                Mapping::Whole,
                mounts,
            )
        });
        RECORD.store(0, Ordering::SeqCst);
        results
    };
    let [passed, refused, faulted] = results(false);
    let cancelled = results(true);
    std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o700))
        .expect("the mode is restored");
    assert_eq!(passed, Ok(private.clone()));
    assert_eq!(
        refused,
        Err(Unusable::Exposed {
            parent: shared.clone(),
            at: shared.clone(),
            exposure: Exposure::Writable
        })
    );
    if root {
        eprintln!("skipped: id 0 searches a directory of mode 0000, so no status read fails");
    } else {
        assert!(matches!(faulted, Err(Unusable::Fault(_))), "{faulted:?}");
    }
    for result in cancelled {
        assert_eq!(result, Err(Unusable::Cancelled(143)));
    }
    let during = |recorded: bool, walked: Result<Walk, Unusable>| {
        let walk = |_: &std::path::Path| {
            RECORD.store(if recorded { libc::SIGTERM } else { 0 }, Ordering::SeqCst);
            walked
        };
        let read = judged_by(private.as_os_str(), me, Mapping::Whole, walk, status);
        RECORD.store(0, Ordering::SeqCst);
        read
    };
    let foreign = || Walk::Foreign(shared.clone(), Exposure::Writable);
    let fault = || Unusable::Fault("a failed read".to_owned());
    assert_eq!(
        during(false, Ok(foreign())),
        Err(Unusable::Exposed {
            parent: private.clone(),
            at: shared.clone(),
            exposure: Exposure::Writable
        })
    );
    assert_eq!(during(false, Err(fault())), Err(fault()));
    for walked in [Ok(foreign()), Err(fault())] {
        assert_eq!(during(true, walked), Err(Unusable::Cancelled(143)));
    }
    let reached = super::super::worktree::tests::reached(&private);
    let finally = |recorded: bool, fails: bool| {
        let walk = |_: &std::path::Path| Ok(reached.clone());
        let last = |path: &std::path::Path| {
            RECORD.store(if recorded { libc::SIGTERM } else { 0 }, Ordering::SeqCst);
            if fails {
                let failed = std::io::Error::other("a failed status");
                Err(crate::ownership::PathError::new(path, failed))
            } else {
                status(path)
            }
        };
        let read = judged_by(private.as_os_str(), me, Mapping::Whole, walk, last);
        RECORD.store(0, Ordering::SeqCst);
        read
    };
    assert_eq!(finally(false, false), Ok(private.clone()));
    let failed = finally(false, true);
    assert!(matches!(failed, Err(Unusable::Fault(_))), "{failed:?}");
    for fails in [false, true] {
        assert_eq!(finally(true, fails), Err(Unusable::Cancelled(143)));
    }
    let limit = usize::try_from(libc::PATH_MAX).expect("the limit is positive");
    let sized = |length: usize| sized(&scratch.0, length);
    let walks = std::cell::Cell::new(0);
    let long = |length: usize, recorded: bool| {
        RECORD.store(if recorded { libc::SIGTERM } else { 0 }, Ordering::SeqCst);
        walks.set(0);
        let walk = |parent: &std::path::Path| {
            walks.set(walks.get() + 1);
            foreign_entry(Some(&scratch.0), parent, me, Mapping::Whole, mounts)
        };
        let read = judged_by(&sized(length), me, Mapping::Whole, walk, status);
        RECORD.store(0, Ordering::SeqCst);
        (read, walks.get())
    };
    let named = std::io::Error::from_raw_os_error(libc::ENAMETOOLONG).to_string();
    for length in [limit, 130_000] {
        let (refused, walked) = long(length, false);
        assert_eq!(walked, 0, "{length}: the walk starts for an overlong path");
        let Err(Unusable::Fault(text)) = &refused else {
            panic!("{length}: {refused:?}");
        };
        assert_eq!(text.len(), length + 2 + named.len(), "{length}");
        assert!(text.ends_with(&format!(": {named}")), "{length}");
        assert_eq!(
            long(length, true),
            (Err(Unusable::Cancelled(143)), 0),
            "{length}"
        );
    }
    let (short, walked) = long(limit - 1, false);
    assert!(matches!(short, Err(Unusable::Missing { .. })), "{short:?}");
    assert_eq!(walked, 1, "a path one byte short of the limit is walked");
}

fn sized(base: &std::path::Path, length: usize) -> std::ffi::OsString {
    let mut path = base.join("absent").into_os_string();
    while path.len() + 2 <= length {
        path.push("/a");
    }
    if path.len() < length {
        path.push("b");
    }
    assert_eq!(path.len(), length);
    path
}

/// The scratch check judges the parent's owner and each entry on the way for the user it is given. Read
/// for the user who made them, a private directory and a link to it in a sticky directory that others
/// can write both pass on Linux, where the two directories read one mount id; elsewhere the walk reads
/// none and refuses the private one. Read for another user to whom the maker's id is the unmapped overflow id, the
/// directory is refused as another user's, the link is refused first, by its own path, and a
/// directory below is refused for the directory on the way. Read for another user with no unmapped
/// id, the first directory below the trusted one is refused.
#[test]
fn the_scratch_check_judges_the_parent_and_each_link_for_the_user_it_is_given() {
    use std::os::unix::fs::PermissionsExt;

    use super::super::worktree::tests::{apart, judged};
    use super::super::worktree::{Exposure, Mapping, Root, Unusable};
    let _serial = serial();
    let scratch = crate::paths::tests::Scratch::new("scratch-user");
    let shared = scratch.0.join("shared");
    let (private, link) = (shared.join("private"), shared.join("own"));
    std::fs::create_dir_all(&private).expect("the directories are made");
    std::fs::set_permissions(&private, std::fs::Permissions::from_mode(0o700))
        .expect("the mode is set");
    std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o1777))
        .expect("the mode is set");
    std::os::unix::fs::symlink("private", &link).expect("the link is made");
    let me = crate::ownership::real_uid();
    let mounts = super::super::worktree::tests::listing(&scratch.0);
    let mounts = Some(mounts.as_bytes());
    let below = private.join("below");
    std::fs::create_dir(&below).expect("the directory is made");
    std::fs::set_permissions(&below, std::fs::Permissions::from_mode(0o700))
        .expect("the mode is set");
    let trusted = Some(scratch.0.as_path());
    let root = Mapping::Partial {
        overflow: me,
        root: Root::Overflow,
    };
    for path in [&private, &link, &below] {
        let passed = if cfg!(target_os = "linux") {
            Ok(path.clone())
        } else {
            Err(Unusable::Exposed {
                parent: path.clone(),
                at: private.clone(),
                exposure: Exposure::Crossed,
            })
        };
        assert_eq!(
            judged(trusted, path.as_os_str(), me, Mapping::Whole, mounts),
            passed
        );
    }
    for (path, exposure) in [(&private, Exposure::Owned(me)), (&link, Exposure::Linked)] {
        assert_eq!(
            judged(trusted, path.as_os_str(), me + 1, root, mounts),
            Err(Unusable::Exposed {
                parent: path.clone(),
                at: path.clone(),
                exposure
            })
        );
    }
    assert_eq!(
        judged(trusted, below.as_os_str(), me + 1, root, mounts),
        Err(Unusable::Exposed {
            parent: below.clone(),
            at: private.clone(),
            exposure: Exposure::Planted
        })
    );
    assert_eq!(
        judged(trusted, below.as_os_str(), me + 1, apart(me), mounts),
        Err(Unusable::Exposed {
            parent: below.clone(),
            at: shared.clone(),
            exposure: Exposure::Planted
        })
    );
}

fn leader(script: &str) -> Child {
    Command::new("sh")
        .args(["-c", script])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .expect("the leader starts")
}

fn answers(group: u32) -> bool {
    let group = libc::pid_t::try_from(group).expect("a process id fits pid_t");
    // SAFETY: `killpg` with signal 0 sends nothing and touches no memory of the caller.
    unsafe { libc::killpg(group, 0) == 0 }
}

/// A clock that advances by each pause it is asked for and sleeps through none; `pauses` collects
/// them. A wait that pauses [`PAUSES`] times has lost its bound, and the case fails there.
struct Paced<'a> {
    now: Duration,
    pauses: &'a RefCell<Vec<Duration>>,
}

/// More pauses than a wait of the tool's makes inside its bound: ten seconds on the row's schedule
/// are about 500.
const PAUSES: usize = 10_000;

impl<'a> Paced<'a> {
    fn new(pauses: &'a RefCell<Vec<Duration>>) -> Self {
        Self {
            now: Duration::ZERO,
            pauses,
        }
    }
}

impl Clock for Paced<'_> {
    fn elapsed(&self) -> Duration {
        self.now
    }

    fn pause(&mut self, span: Duration) {
        assert!(
            self.pauses.borrow().len() < PAUSES,
            "the wait paused {PAUSES} times, so it has no bound"
        );
        self.pauses.borrow_mut().push(span);
        self.now += span;
    }
}

/// `gone` reaps `leader` once it has ended and probes its group with the signal 0.
fn gone(leader: &mut Child) -> bool {
    let mut clock = super::super::clock::Monotonic(Instant::now());
    probed(leader, Child::try_wait, absent, &mut clock).expect("the leader is reaped")
}

/// A leader that [`kept`] returned for is still this process's child, so its number names its
/// group until the group's probe reaps it. Behind the SIGKILL of a recorded signal the probe of the
/// third arm reports the leader as running once and as ended at its next reading, which blocks until the
/// killed leader has ended: `kept_by` returns behind that reading and not behind the one before it.
#[test]
fn a_kept_leader_stays_unreaped_until_the_probe_of_its_group() {
    let _serial = serial();
    let waitable = |leader: &Child| super::ended(leader).map_err(|error| error.raw_os_error());
    let (mut passed, mut failed) = (leader("exit 0"), leader("exit 3"));
    let reads = Cell::new(0);
    let read = || {
        reads.set(reads.get() + 1);
        Ok(())
    };
    assert!(matches!(super::kept(&mut passed, read, || true), Ok(true)));
    assert!(reads.get() > 0, "the wait reads the leader's output");
    assert!(matches!(
        super::kept(&mut failed, || Ok(()), || true),
        Ok(false)
    ));
    let mut running = leader("exec sleep 600");
    let readings = Cell::new(0);
    let pauses = RefCell::new(Vec::new());
    let probe = |child: &Child| {
        readings.set(readings.get() + 1);
        if readings.get() <= 2 {
            return Ok(None);
        }
        exited(child);
        state(child)
    };
    RECORD.store(libc::SIGTERM, Ordering::SeqCst);
    let cancelled = kept_by(&mut running, probe, || true, killed, || Paced::new(&pauses));
    RECORD.store(0, Ordering::SeqCst);
    assert!(matches!(cancelled, Err(Unwaited::Cancelled(143))));
    assert_eq!(
        readings.get(),
        3,
        "one reading ahead of the kill, one that reports the killed leader as running and one \
         that reports its end"
    );
    assert_eq!(
        *pauses.borrow(),
        [FIRST_PAUSE],
        "one pause between the two readings behind the kill"
    );
    for leader in [&mut passed, &mut failed, &mut running] {
        assert_eq!(waitable(leader), Ok(true));
        if cfg!(target_os = "linux") {
            assert!(
                answers(leader.id()),
                "the unreaped leader answers for its group"
            );
        }
        assert!(gone(leader));
        assert_eq!(waitable(leader), Err(Some(libc::ECHILD)));
    }
}

/// `kept` asks `done` once its leader has ended. A SIGTERM recorded while `done` returns `false`
/// cancels the wait and sends the leader's group SIGKILL. With `done` returning `true`, `kept`
/// returns the leader's exit status and leaves the sleeper running.
#[test]
fn a_signal_recorded_while_a_kept_leader_s_output_drains_stops_its_group() {
    let _serial = serial();
    let (mut child, sleeper) = pair();
    end(&mut child);
    let asked = Cell::new(0);
    let done = || {
        asked.set(asked.get() + 1);
        if asked.get() == 2 {
            RECORD.store(libc::SIGTERM, Ordering::SeqCst);
        }
        false
    };
    let cancelled = super::kept(&mut child, || Ok(()), done);
    RECORD.store(0, Ordering::SeqCst);
    assert!(matches!(cancelled, Err(Unwaited::Cancelled(143))));
    assert_eq!(asked.get(), 2, "the wait asks until the signal is recorded");
    assert_eq!(
        stopped(sleeper),
        Some(libc::SIGKILL),
        "the sleeper the leader left ends"
    );
    let (mut child, sleeper) = pair();
    end(&mut child);
    let done = || {
        RECORD.store(libc::SIGTERM, Ordering::SeqCst);
        true
    };
    let cancelled = super::kept(&mut child, || Ok(()), done);
    RECORD.store(0, Ordering::SeqCst);
    assert!(
        matches!(cancelled, Err(Unwaited::Cancelled(143))),
        "a signal recorded as the drain ends cancels the wait"
    );
    assert_eq!(
        stopped(sleeper),
        Some(libc::SIGKILL),
        "the sleeper ends where the drain's last turn records the signal"
    );
    let (mut child, sleeper) = pair();
    end(&mut child);
    assert!(matches!(
        super::kept(&mut child, || Ok(()), || true),
        Ok(true)
    ));
    assert_eq!(
        terminated(sleeper),
        Some(libc::SIGTERM),
        "kept sent the group no signal"
    );
}

#[test]
fn a_failed_read_of_a_kept_leader_s_output_ends_the_wait_and_stops_its_group() {
    let _serial = serial();
    let (mut child, sleeper) = pair();
    let _stdin = child.stdin.take();
    let failed = Cell::new(false);
    let read = || match failed.replace(true) {
        false => Err(std::io::Error::other("the pipe gave no byte")),
        true => Ok(()),
    };
    let failed = super::kept(&mut child, read, || true);
    assert!(
        matches!(&failed, Err(Unwaited::Failed(error)) if error.to_string() == "the pipe gave no byte"),
        "the wait ends on the read's error"
    );
    assert_eq!(
        stopped(sleeper),
        Some(libc::SIGKILL),
        "the running leader's sleeper ends"
    );
    assert!(gone(&mut child));
    let (mut child, sleeper) = pair();
    end(&mut child);
    let failed = Cell::new(false);
    let read = || match failed.replace(true) {
        false => Err(std::io::Error::other("the pipe gave no byte")),
        true => Ok(()),
    };
    let failed = super::kept(&mut child, read, || false);
    assert!(matches!(&failed, Err(Unwaited::Failed(_))));
    assert_eq!(
        stopped(sleeper),
        Some(libc::SIGKILL),
        "the sleeper an ended leader left ends"
    );
}

/// A comparison leader of a row that holds the lock stays this process's unreaped child behind
/// `kept_comparison`, with its exit code or negated signal read, so its number names it and its
/// group until the group's probe reaps it. A member of its group that outlived it has its SIGKILL
/// by then. A recorded signal ends the wait on a running leader as cancelled and leaves that leader
/// unreaped too. The control is `comparison`, which reaps its leader: the leader's number is then
/// available for reuse, so a later probe using that number could target a different group.
#[test]
fn a_kept_comparison_leader_stays_unreaped_with_its_code_read_and_its_group_stopped() {
    let _serial = serial();
    let waitable = |leader: &Child| super::ended(leader).map_err(|error| error.raw_os_error());
    let (mut left, member) = pair();
    drop(left.stdin.take());
    let mut failed = leader("exit 101");
    let mut signalled = leader("kill -TERM $$");
    assert!(matches!(super::kept_comparison(&mut left), Ok(0)));
    assert!(matches!(super::kept_comparison(&mut failed), Ok(101)));
    let killed = super::kept_comparison(&mut signalled);
    assert!(matches!(killed, Ok(code) if code == -libc::SIGTERM));
    assert_eq!(
        stopped(member),
        Some(libc::SIGKILL),
        "the member that outlived the leader has the group's SIGKILL"
    );
    let mut running = leader("exec sleep 600");
    RECORD.store(libc::SIGTERM, Ordering::SeqCst);
    let cancelled = super::kept_comparison(&mut running);
    RECORD.store(0, Ordering::SeqCst);
    assert!(matches!(cancelled, Err(Unwaited::Cancelled(143))));
    for leader in [&mut left, &mut failed, &mut signalled, &mut running] {
        assert_eq!(waitable(leader), Ok(true));
        if cfg!(target_os = "linux") {
            assert!(
                answers(leader.id()),
                "the unreaped leader answers for its group"
            );
        }
        assert!(gone(leader));
        assert_eq!(waitable(leader), Err(Some(libc::ECHILD)));
    }
    let mut reaped = leader("exit 3");
    assert!(matches!(super::comparison(&mut reaped), Ok(3)));
    assert_eq!(waitable(&reaped), Err(Some(libc::ECHILD)));
}

#[test]
fn only_the_answer_that_no_such_group_exists_reads_as_a_group_that_is_gone() {
    let mut ended = leader("exit 0");
    end(&mut ended);
    let answer = |code: i32| move |_: libc::pid_t| Err(std::io::Error::from_raw_os_error(code));
    let pauses = RefCell::new(Vec::new());
    let read = |ended: &mut Child, probe: &dyn Fn(libc::pid_t) -> std::io::Result<()>| {
        probed(ended, Child::try_wait, probe, &mut Paced::new(&pauses))
            .expect("the leader is reaped")
    };
    assert!(!read(&mut ended, &answer(libc::EPERM)));
    assert!(!read(&mut ended, &|_| Ok(())));
    assert!(read(&mut ended, &answer(libc::ESRCH)));
}

/// `probed` retries a group that answers every probe on the wait's schedule for [`GROUP_WAIT`]: the
/// last pause is the time left in that bound, so the pauses sum to it, and one probe follows the last
/// pause. The control's group is gone at the first probe, with no pause.
#[test]
fn the_group_probe_cuts_its_last_pause_to_the_time_left_in_its_bound() {
    let mut ended = leader("exit 0");
    end(&mut ended);
    let pauses = RefCell::new(Vec::new());
    let probes = Cell::new(0);
    let read = |ended: &mut Child, answer: std::io::Result<()>| {
        pauses.borrow_mut().clear();
        probes.set(0);
        let answer = RefCell::new(Some(answer));
        let probe = |_: libc::pid_t| {
            probes.set(probes.get() + 1);
            answer.borrow_mut().take().unwrap_or(Ok(()))
        };
        let gone = probed(ended, Child::try_wait, probe, &mut Paced::new(&pauses))
            .expect("the leader is reaped");
        (gone, probes.get(), pauses.borrow().clone())
    };
    let (gone, probes_made, paused) = read(&mut ended, Ok(()));
    assert!(!gone);
    let mut step = FIRST_PAUSE;
    let mut scheduled = Vec::new();
    let mut left = GROUP_WAIT;
    while !left.is_zero() {
        scheduled.push(step.min(left));
        left -= step.min(left);
        step = (step * 2).min(LONGEST_PAUSE);
    }
    assert_eq!(paused, scheduled);
    assert_eq!(paused.iter().sum::<Duration>(), GROUP_WAIT);
    assert!(
        paused.last().is_some_and(|last| *last < LONGEST_PAUSE),
        "the last pause is the time left: {:?}",
        paused.last()
    );
    assert_eq!(probes_made, paused.len() + 1);
    let no_group = std::io::Error::from_raw_os_error(libc::ESRCH);
    assert_eq!(read(&mut ended, Err(no_group)), (true, 1, vec![]));
}

#[test]
fn a_group_is_gone_once_its_last_process_is_reaped() {
    let mut leader = Command::new("sleep")
        .arg("600")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .expect("the leader starts");
    let running = gone(&mut leader);
    leader.kill().expect("the leader is killed");
    end(&mut leader);
    assert!(!running, "a group with a running process is not gone");
    assert!(gone(&mut leader), "the reaped leader's group is gone");
}

#[test]
fn an_overflow_id_that_root_or_the_user_reads_as_refuses_the_scratch_directory() {
    use std::os::unix::fs::PermissionsExt;

    use super::super::worktree::tests::judged;
    use super::super::worktree::{Mapping, Root, Unusable, mapping};
    let _serial = serial();
    let scratch = crate::paths::tests::Scratch::new("scratch-indistinct");
    let private = scratch.0.join("private");
    std::fs::create_dir(&private).expect("the directory is made");
    std::fs::set_permissions(&private, std::fs::Permissions::from_mode(0o700))
        .expect("the mode is set");
    let me = crate::ownership::real_uid();
    let mounts = super::super::worktree::tests::listing(&scratch.0);
    let mounts = Some(mounts.as_bytes());
    let free = [65_534, 65_533, 65_532]
        .into_iter()
        .find(|id| ![0, me].contains(id))
        .expect("one of three ids is neither root's nor the user's");
    let alone = format!("{me} {me} 1\n");
    let rooted = format!("0 0 1\n{alone}");
    let other = format!("{free} {free} 1\n");
    let read = |overflow: u32, map: &str| {
        let mapping = mapping(&format!("{overflow}\n"), Some(map), 0, me);
        (
            mapping,
            judged(Some(&scratch.0), private.as_os_str(), me, mapping, mounts),
        )
    };
    let maps = if me == 0 {
        vec![alone.as_str()]
    } else {
        vec![alone.as_str(), rooted.as_str()]
    };
    for (shape, overflow, map) in maps
        .iter()
        .flat_map(|map| {
            [
                ("an overflow id of 0", 0, *map),
                ("the user's id", me, *map),
            ]
        })
        .chain([
            ("a map with no line", free, ""),
            ("a map without the user", free, other.as_str()),
        ])
    {
        let (mapping, judged) = read(overflow, map);
        let named = Some(overflow);
        assert_eq!(
            mapping,
            Mapping::Indistinct { overflow: named },
            "{shape}: {map:?}"
        );
        let refused = Unusable::Indistinct {
            parent: private.clone(),
            overflow: named,
        };
        let (line, code) = refused.line().expect("the refusal has a line");
        assert!(
            line.contains(&format!("kernel.overflowuid is {overflow},")),
            "{shape}: {line}"
        );
        assert_eq!(code, 2, "{shape}");
        assert_eq!(judged, Err(refused), "{shape}: {map:?}");
    }
    for map in maps {
        let (mapping, judged) = read(free, map);
        let partial = Mapping::Partial {
            overflow: free,
            root: Root::Zero,
        };
        assert_eq!(mapping, partial, "{map:?}");
        assert_eq!(judged, Ok(private.clone()), "{map:?}");
    }
    let full = "0 0 4294967295\n";
    for (overflow, map) in [(0, full), (me, full), (0, "x\n"), (me, "x\n")] {
        let (mapping, judged) = read(overflow, map);
        let overflow = Some(overflow);
        assert_eq!(mapping, Mapping::Indistinct { overflow }, "{map:?}");
        let refused = Unusable::Indistinct {
            parent: private.clone(),
            overflow,
        };
        assert_eq!(judged, Err(refused), "{map:?}");
    }
    for (map, expected) in [(full, Mapping::Whole), ("x\n", Mapping::Unread)] {
        let (mapping, judged) = read(free, map);
        assert_eq!(mapping, expected, "{map:?}");
        assert_eq!(judged, Ok(private.clone()), "{map:?}");
    }
}

/// For a reader who sees the maker's id as the unmapped overflow id, the scratch check treats the
/// maker's directory as another user's.
#[test]
fn the_scratch_directory_s_own_owner_is_judged_once_every_directory_above_it_passes() {
    use std::os::unix::fs::PermissionsExt;

    use super::super::worktree::tests::judged;
    use super::super::worktree::{Exposure, Mapping, Root, Unusable};
    let _serial = serial();
    let scratch = crate::paths::tests::Scratch::new("scratch-owner");
    let closed = scratch.0.join("closed");
    let parent = closed.join("tmp");
    for (directory, mode) in [(&closed, 0o755), (&parent, 0o700)] {
        std::fs::create_dir(directory).expect("the directory is made");
        std::fs::set_permissions(directory, std::fs::Permissions::from_mode(mode))
            .expect("the mode is set");
    }
    let me = crate::ownership::real_uid();
    let mounts = super::super::worktree::tests::listing(&scratch.0);
    let mounts = Some(mounts.as_bytes());
    let trusted = Some(scratch.0.as_path());
    let root = Mapping::Partial {
        overflow: me,
        root: Root::Overflow,
    };
    assert_eq!(
        judged(trusted, parent.as_os_str(), me, Mapping::Whole, mounts),
        Ok(parent.clone())
    );
    assert_eq!(
        judged(
            trusted,
            closed.join("tmp/below").as_os_str(),
            me + 1,
            root,
            mounts
        ),
        Err(Unusable::Missing {
            parent: closed.join("tmp/below"),
            at: closed.join("tmp/below"),
            gap: super::super::worktree::Gap::Absent
        }),
        "the walk passes both directories for this reader"
    );
    assert_eq!(
        judged(trusted, parent.as_os_str(), me + 1, root, mounts),
        Err(Unusable::Exposed {
            parent: parent.clone(),
            at: parent.clone(),
            exposure: Exposure::Owned(me)
        })
    );
}

#[test]
fn the_check_judges_the_path_by_the_mapping_of_the_two_files_its_reader_hands_it() {
    use std::os::unix::fs::PermissionsExt;

    use super::super::worktree::{Unusable, checked_with};
    let _serial = serial();
    let scratch = crate::paths::tests::Scratch::new("scratch-files");
    let private = scratch.0.join("private");
    std::fs::create_dir(&private).expect("the directory is made");
    std::fs::set_permissions(&private, std::fs::Permissions::from_mode(0o700))
        .expect("the mode is set");
    let me = crate::ownership::real_uid();
    let alone = format!("{me} {me} 1\n");
    let listed = super::super::worktree::tests::listing(&scratch.0);
    let reading = |overflow: Option<&str>, map: Option<&str>, mounts: Option<&[u8]>| {
        let file = |name: &str, limit: u64| {
            let bytes = match (name, limit) {
                ("sys/kernel/overflowuid", 16) => overflow.map(str::as_bytes),
                ("self/uid_map", 11_220) => map.map(str::as_bytes),
                ("self/mountinfo", 4_194_304) => mounts,
                _ => None,
            };
            bytes.map(|bytes| (bytes.to_vec(), me))
        };
        checked_with(file, Some(&scratch.0), private.as_os_str())
    };
    let check = |overflow, map| reading(overflow, map, Some(listed.as_bytes()));
    let refused = |overflow: Option<u32>| {
        Err(Unusable::Indistinct {
            parent: private.clone(),
            overflow,
        })
    };
    let own = format!("{me}\n");
    let free = [65_534, 65_533, 65_532]
        .into_iter()
        .find(|id| ![0, me].contains(id))
        .expect("one of three ids is neither root's nor the user's");
    let other = format!("{free}\n");
    let full = "0 0 4294967295\n";
    assert_eq!(check(Some(&own), Some(&alone)), refused(Some(me)));
    assert_eq!(check(Some(&own), Some(full)), refused(Some(me)));
    assert_eq!(check(Some(&own), None), refused(Some(me)));
    assert_eq!(check(Some(&other), Some(&alone)), Ok(private.clone()));
    assert_eq!(check(Some(&other), Some(full)), Ok(private.clone()));
    assert_eq!(check(Some(&other), None), Ok(private.clone()));
    assert_eq!(check(None, Some("")), refused(None));
    assert_eq!(check(None, Some(full)), Ok(private.clone()));
    let permuted = "0 4242 1\n1 1 4241\n4242 0 1\n4243 4243 4294963052\n";
    assert_eq!(check(None, Some(permuted)), refused(None));
    let split = "0 0 1\n1 1 4241\n4242 4242 1\n4243 4243 4294963052\n";
    assert_eq!(check(None, Some(split)), refused(None));
    assert_eq!(check(None, Some(&alone)), refused(None));
    let blind = if cfg!(target_os = "linux") {
        Err(Unusable::Blind {
            parent: private.clone(),
        })
    } else {
        Ok(private.clone())
    };
    assert_eq!(check(None, None), blind);
    assert_eq!(check(Some("none\n"), None), blind);
    if !listed.is_empty() {
        let unlisted = Err(Unusable::Exposed {
            parent: private.clone(),
            at: private.clone(),
            exposure: super::super::worktree::Exposure::Unlisted,
        });
        assert_eq!(reading(Some(&other), Some(full), None), unlisted);
        assert_eq!(reading(Some(&other), None, None), unlisted);
        assert_eq!(reading(None, None, None), blind);
    }
    let mut named = b"4000000000 1 0:1 / /mnt/\xff rw - tmpfs none rw\n".to_vec();
    named.extend(listed.bytes());
    assert_eq!(
        reading(Some(&other), Some(full), Some(&named)),
        Ok(private.clone())
    );
}

/// `checked_with` accepts the directory under its ordinary mount entry. It refuses the directory
/// if the listing assigns its mount ID to another account's FUSE mount or when `reading` is
/// `None`. The walk reads the listing once where it crosses to the directory's mount, on a kernel
/// that reports mount ids, and once after its last open. The walk requires an absolute path, so
/// `count` stays 0 if `TMPDIR` fails to resolve to one.
#[test]
fn a_walk_reads_the_mount_listing_at_a_crossing_and_after_its_last_open_of_a_valid_path() {
    use std::os::unix::fs::PermissionsExt;

    use super::super::worktree::tests::{fuse_listing, listing, mount_of};
    use super::super::worktree::{Exposure, Unusable, checked_with};
    let _serial = serial();
    let scratch = crate::paths::tests::Scratch::new("scratch-listing-read");
    let private = scratch.0.join("private");
    std::fs::create_dir(&private).expect("the directory is made");
    std::fs::set_permissions(&private, std::fs::Permissions::from_mode(0o700))
        .expect("the mode is set");
    let ordinary = listing(&scratch.0);
    let check = |reading: Option<&str>, chosen: &std::ffi::OsStr| {
        let count = std::cell::Cell::new(0);
        let file = |name: &str, limit| match (name, limit) {
            ("self/uid_map", 11_220) => Some((b"0 0 4294967295\n".to_vec(), 0)),
            ("self/mountinfo", 4_194_304) => {
                count.set(count.get() + 1);
                reading.map(|reading| (reading.as_bytes().to_vec(), 0))
            }
            _ => None,
        };
        let judged = checked_with(file, Some(&scratch.0), chosen);
        (judged, count.get())
    };
    let chosen = private.as_os_str();
    let readings = 1 + usize::from(mount_of(&private).is_some());
    assert_eq!(
        check(Some(&ordinary), chosen),
        (Ok(private.clone()), readings)
    );
    let me = crate::ownership::real_uid();
    let other = if me == 4242 { 4243 } else { 4242 };
    let taken = mount_of(&private).map(|id| {
        (
            id,
            fuse_listing(&scratch.0, id, &format!(",user_id={other},allow_other")),
        )
    });
    if let Some((id, listed)) = &taken {
        let refused = |exposure| {
            Err(Unusable::Exposed {
                parent: private.clone(),
                at: private.clone(),
                exposure,
            })
        };
        let served = Exposure::Served {
            mount: *id,
            maker: Some(other),
        };
        assert_eq!(check(Some(listed), chosen), (refused(served), 2));
        assert_eq!(check(None, chosen), (refused(Exposure::Unlisted), 2));
    } else {
        assert_eq!(check(None, chosen), (Ok(private.clone()), 1));
    }
    let (unresolved, unread) = check(Some(&ordinary), "".as_ref());
    assert!(
        matches!(unresolved, Err(Unusable::Fault(_))),
        "{unresolved:?}"
    );
    assert_eq!(unread, 0);
    RECORD.store(libc::SIGTERM, Ordering::SeqCst);
    let recorded = check(
        Some(taken.as_ref().map_or(&ordinary, |(_, listed)| listed)),
        chosen,
    );
    RECORD.store(0, Ordering::SeqCst);
    assert_eq!(recorded, (Err(Unusable::Cancelled(128 + 15)), readings));
}

/// Each arm hands `checked_with` one listing for its first read and one for its second, and
/// counts at each read the process's descriptors that name `mnt` and `leaf`. The first read comes
/// where the walk crosses to the mount of `mnt`: behind the open of `mnt` and ahead of the open of
/// `leaf`. A first listing that marks that mount ID-mapped, or lacks it, ends the walk at `mnt`,
/// ahead of the open of `leaf`, and the ordinary second listing leaves that refusal in force. A
/// first listing that cannot be read ends the walk at `mnt` as one that lacks the mount does. A
/// second listing that marks the mount refuses after the walk opened `leaf`.
#[cfg(target_os = "linux")]
#[test]
fn the_first_listing_stops_the_checked_walk_and_the_second_decides_the_entries_it_opened() {
    use std::os::unix::fs::DirBuilderExt;

    use super::super::worktree::tests::{listing, mount_line, mount_of};
    use super::super::worktree::{Exposure, Unusable, checked_with};
    let _serial = serial();
    let scratch = crate::paths::tests::Scratch::new("scratch-listing-order");
    let mnt = scratch.0.join("mnt");
    let leaf = mnt.join("leaf");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&leaf)
        .expect("the directories are made");
    let Some(id) = mount_of(&mnt) else {
        eprintln!("skipped: the kernel does not report mount ids");
        return;
    };
    let ordinary = listing(&scratch.0);
    let mapped = ordinary.replace(
        &mount_line(id, "rw,relatime"),
        &mount_line(id, "rw,idmapped"),
    );
    assert_ne!(mapped, ordinary);
    let named = |path: &std::path::Path| {
        std::fs::read_dir("/proc/self/fd")
            .expect("the descriptors are listed")
            .filter_map(|entry| std::fs::read_link(entry.ok()?.path()).ok())
            .filter(|target| target == path)
            .count()
    };
    let check_read = |first: Option<&str>, second: &str| {
        let reads = std::cell::Cell::new(0);
        let held = std::cell::Cell::new(None);
        let file = |name: &str, limit| match (name, limit) {
            ("self/uid_map", 11_220) => Some((b"0 0 4294967295\n".to_vec(), 0)),
            ("self/mountinfo", 4_194_304) => {
                reads.set(reads.get() + 1);
                let text = if reads.get() == 1 {
                    assert_eq!((named(&mnt), named(&leaf)), (1, 0));
                    first?
                } else {
                    held.set(Some((named(&mnt), named(&leaf))));
                    second
                };
                Some((text.as_bytes().to_vec(), 0))
            }
            _ => None,
        };
        let judged = checked_with(file, Some(&scratch.0), leaf.as_os_str());
        assert_eq!((reads.get(), named(&mnt), named(&leaf)), (2, 0, 0));
        (judged, held.get())
    };
    let check = |first: &str, second: &str| check_read(Some(first), second);
    let refused = || {
        Err(Unusable::Exposed {
            parent: leaf.clone(),
            at: mnt.clone(),
            exposure: Exposure::Mapped,
        })
    };
    assert_eq!(
        check(&ordinary, &ordinary),
        (Ok(leaf.clone()), Some((1, 1)))
    );
    assert_eq!(check(&mapped, &ordinary), (refused(), Some((1, 0))));
    assert_eq!(check(&ordinary, &mapped), (refused(), Some((1, 1))));
    let lacking = ordinary.replace(&mount_line(id, "rw,relatime"), "");
    assert_ne!(lacking, ordinary);
    let unlisted = || {
        Err(Unusable::Exposed {
            parent: leaf.clone(),
            at: mnt.clone(),
            exposure: Exposure::Unlisted,
        })
    };
    assert_eq!(check(&lacking, &ordinary), (unlisted(), Some((1, 0))));
    assert_eq!(
        check_read(None, &ordinary),
        (unlisted(), Some((1, 0))),
        "a listing that cannot be read at the crossing refuses the mount there"
    );
}

#[test]
fn under_an_unread_map_a_reported_0_is_root_s_only_beside_an_overflow_file_owned_by_0() {
    use super::super::worktree::{Exposure, Unusable, checked_with, tests::listings};
    let _serial = serial();
    let scratch = crate::paths::tests::Scratch::new("scratch-unread-map");
    let (target, link) = (std::path::Path::new("/usr"), scratch.0.join("link"));
    std::os::unix::fs::symlink(target, &link).expect("the link is made");
    let me = crate::ownership::real_uid();
    if !super::super::worktree::tests::usr_is_plain() || me == 0 {
        eprintln!(
            "skipped: the arms need a pusher that is not id 0 and a /usr that reads as a \
             directory of id 0 which only its owner can write"
        );
        return;
    }
    let listed = listings(&[&scratch.0, target]);
    let unmapped = [65_534, 65_533, 65_532]
        .into_iter()
        .find(|id| ![0, me].contains(id))
        .expect("one of three ids is neither root's nor the user's");
    let check = |overflow: Option<u32>, map: Option<&str>| {
        let file = |name: &str, _: u64| match name {
            "sys/kernel/overflowuid" => {
                overflow.map(|owner| (format!("{unmapped}\n").into_bytes(), owner))
            }
            "self/uid_map" => map.map(|map| (map.as_bytes().to_vec(), me)),
            "self/mountinfo" => Some((listed.clone().into_bytes(), me)),
            _ => None,
        };
        checked_with(file, Some(&scratch.0), link.as_os_str())
    };
    let linux = cfg!(target_os = "linux");
    let passed = || Ok(link.clone());
    let foreign = || {
        Err(Unusable::Exposed {
            parent: link.clone(),
            at: target.to_path_buf(),
            exposure: Exposure::Owned(0),
        })
    };
    let blind = || {
        Err(Unusable::Blind {
            parent: link.clone(),
        })
    };
    assert_eq!(check(Some(0), None), passed());
    assert_eq!(
        check(Some(4242), None),
        if linux { foreign() } else { passed() }
    );
    assert_eq!(check(None, None), if linux { blind() } else { passed() });
    assert_eq!(check(Some(4242), Some("x\n")), check(Some(4242), None));
    assert_eq!(check(Some(0), Some("0 0 4294967295\n")), passed());
    assert_eq!(check(None, Some("0 0 4294967295\n")), passed());
}

/// The procfs link `magic` names `named`, while the kernel follows `magic` to the removed directory
/// `held`; the test trusts `magic` so the walk reaches the comparison.
#[test]
fn a_path_the_kernel_resolves_to_another_directory_than_its_links_name_is_refused() {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::symlink;

    use super::super::worktree::Unusable;
    use super::super::worktree::tests::{judged, listing};
    let _serial = serial();
    if !cfg!(target_os = "linux") {
        return;
    }
    let scratch = crate::paths::tests::Scratch::new("scratch-moved");
    let (held, named) = (scratch.0.join("held"), scratch.0.join("held (deleted)"));
    std::fs::create_dir(&held).expect("the directory is made");
    let open = std::fs::File::open(&held).expect("the directory opens");
    std::fs::remove_dir(&held).expect("the directory is removed");
    std::fs::create_dir(&named).expect("the directory is made");
    std::fs::set_permissions(
        &named,
        <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o755),
    )
    .expect("the mode is set");
    let task = std::fs::read_link("/proc/self").expect("the link reads");
    let magic = std::path::Path::new("/proc")
        .join(task)
        .join(format!("fd/{}", open.as_raw_fd()));
    assert_eq!(
        std::fs::read_link(&magic).expect("the link reads"),
        named,
        "the link's text names the second directory"
    );
    let plain = scratch.0.join("plain");
    symlink(&named, &plain).expect("the link is made");
    let me = crate::ownership::real_uid();
    let mounts = listing(&scratch.0);
    let host = super::super::worktree::tests::host_mapping(me);
    let check = |trusted: &std::path::Path, path: &std::path::Path| {
        judged(
            Some(trusted),
            path.as_os_str(),
            me,
            host,
            Some(mounts.as_bytes()),
        )
    };
    assert_eq!(check(&scratch.0, &plain), Ok(plain.clone()));
    let refused = check(&magic, &magic);
    let Err(Unusable::Fault(text)) = &refused else {
        panic!("{refused:?}");
    };
    assert!(
        text.ends_with("resolves to another entry than the directory its names and links give"),
        "{text}"
    );
}

#[test]
fn a_root_that_stands_and_is_no_procfs_root_refuses_the_scratch_directory() {
    use std::os::unix::fs::symlink;

    use super::super::worktree::{Unusable, checked_under, checked_with};
    let _serial = serial();
    if !cfg!(target_os = "linux") {
        return;
    }
    let scratch = crate::paths::tests::Scratch::new("scratch-unmounted");
    let private = scratch.0.join("private");
    let (link, plain, absent) = (
        scratch.0.join("link"),
        scratch.0.join("plain"),
        scratch.0.join("absent"),
    );
    for directory in [&private, &plain] {
        std::fs::create_dir(directory).expect("the directory is made");
        std::fs::set_permissions(
            directory,
            <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o700),
        )
        .expect("the mode is set");
    }
    symlink("/proc", &link).expect("the link is made");
    let check = |root: &std::path::Path| checked_under(root, Some(&scratch.0), private.as_os_str());
    for root in [link.as_path(), plain.as_path(), "/proc/sys".as_ref()] {
        if std::fs::symlink_metadata(root).is_err() {
            continue;
        }
        let refused = Unusable::Unmounted {
            parent: private.clone(),
            root: root.to_path_buf(),
        };
        assert_eq!(check(root), Err(refused), "{}", root.display());
    }
    let unread = checked_with(|_, _| None, Some(&scratch.0), private.as_os_str());
    assert_eq!(check(&absent), unread);
    assert!(!matches!(unread, Err(Unusable::Unmounted { .. })));
    RECORD.store(libc::SIGTERM, Ordering::SeqCst);
    let recorded = check(&link);
    RECORD.store(0, Ordering::SeqCst);
    assert_eq!(recorded, Err(Unusable::Cancelled(143)));
    let blind = |chosen: &std::ffi::OsStr, recorded: bool| {
        let file = |_: &str, _: u64| {
            RECORD.store(if recorded { libc::SIGTERM } else { 0 }, Ordering::SeqCst);
            None
        };
        let read = checked_with(file, Some(&scratch.0), chosen);
        RECORD.store(0, Ordering::SeqCst);
        read
    };
    assert_eq!(
        blind(private.as_os_str(), false),
        Err(Unusable::Blind {
            parent: private.clone()
        })
    );
    assert_eq!(
        blind(private.as_os_str(), true),
        Err(Unusable::Cancelled(143))
    );
    let limit = usize::try_from(libc::PATH_MAX).expect("the limit is positive");
    let named = std::io::Error::from_raw_os_error(libc::ENAMETOOLONG).to_string();
    let (long, short) = (sized(&scratch.0, limit), sized(&scratch.0, limit - 1));
    let unmounted = |chosen: &std::ffi::OsStr| checked_under(&plain, Some(&scratch.0), chosen);
    for refused in [blind(&long, false), unmounted(&long)] {
        let Err(Unusable::Fault(text)) = &refused else {
            panic!("{refused:?}");
        };
        assert!(text.ends_with(&format!(": {named}")), "{text}");
    }
    assert_eq!(
        blind(&short, false),
        Err(Unusable::Blind {
            parent: std::path::PathBuf::from(&short)
        })
    );
    assert_eq!(
        unmounted(&short),
        Err(Unusable::Unmounted {
            parent: std::path::PathBuf::from(&short),
            root: plain.clone()
        })
    );
    assert_eq!(blind(&long, true), Err(Unusable::Cancelled(143)));
    RECORD.store(libc::SIGTERM, Ordering::SeqCst);
    let recorded = unmounted(&long);
    RECORD.store(0, Ordering::SeqCst);
    assert_eq!(recorded, Err(Unusable::Cancelled(143)));
}

#[test]
fn a_signal_recorded_by_the_end_of_the_row_s_cleanup_outranks_each_saved_result() {
    use super::super::worktree::settled;
    let _serial = serial();
    let failures = || vec!["a failed check".to_owned()];
    let rows = [
        (Ok(failures()), Ok(()), Ok(failures())),
        (Err(1), Ok(()), Err(1)),
        (Err(2), Err(1), Err(2)),
        (Ok(failures()), Err(1), Err(1)),
        (Ok(failures()), Err(120), Err(120)),
        (Err(2), Err(120), Err(2)),
        (Err(120), Err(1), Err(120)),
    ];
    for (ran, closed, expected) in rows {
        assert_eq!(settled(ran.clone(), closed), expected);
        RECORD.store(libc::SIGTERM, Ordering::SeqCst);
        let recorded = settled(ran, closed);
        RECORD.store(0, Ordering::SeqCst);
        assert_eq!(recorded, Err(143));
    }
}

/// If `end` records SIGTERM, `swept` returns `Err(143)` for both successful and failed checks and
/// suppresses the pending end line.
#[test]
fn a_signal_recorded_while_the_row_s_hold_ends_outranks_the_row_s_result() {
    use super::super::worktree::swept;
    let _serial = serial();
    let tree = std::path::Path::new("tree");
    let line = "pre-push: 0123456789ab: a row: 0 s";
    let failed = || vec!["a failed check".to_owned()];
    let rows = [
        (vec![], Some(line), 0, Ok(()), vec![line], Ok(vec![])),
        (failed(), Some(line), 0, Ok(()), vec![line], Ok(failed())),
        (vec![], Some(line), 0, Err(120), vec![line], Err(120)),
        (vec![], Some(line), libc::SIGTERM, Ok(()), vec![], Err(143)),
        (
            failed(),
            Some(line),
            libc::SIGTERM,
            Ok(()),
            vec![],
            Err(143),
        ),
        (vec![], None, 0, Err(120), vec![], Ok(vec![])),
        (failed(), None, 0, Ok(()), vec![], Ok(failed())),
        (vec![], None, libc::SIGTERM, Ok(()), vec![], Err(143)),
        (failed(), None, libc::SIGTERM, Ok(()), vec![], Err(143)),
    ];
    for (failures, pending, signal, write, written, expected) in rows {
        let lines = RefCell::new(Vec::new());
        let say = |line: &str| {
            lines.borrow_mut().push(line.to_owned());
            write
        };
        let end = || RECORD.store(signal, Ordering::SeqCst);
        let ran = Ok((failures, pending.map(str::to_owned)));
        let result = swept(ran, tree, &tip(), say, || (true, None), || Ok(()), &end);
        RECORD.store(0, Ordering::SeqCst);
        let written: Vec<String> = written.into_iter().map(str::to_owned).collect();
        assert_eq!((result, lines.into_inner()), (expected, written));
    }
}

/// A group is probed once its leader is reaped, and the leaders are read in order up to the first whose
/// group still holds a process: the leader behind it is reaped and its group gets no probe.
#[test]
fn the_first_group_that_still_holds_a_process_is_found_among_several() {
    let start = || {
        Command::new("sleep")
            .arg("600")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .expect("the leader starts")
    };
    let mut leaders = [(start(), "ended"), (start(), "running"), (start(), "later")];
    for at in [0, 2] {
        leaders[at].0.kill().expect("the leader is killed");
        end(&mut leaders[at].0);
    }
    let groups = leaders
        .each_ref()
        .map(|(leader, _)| libc::pid_t::try_from(leader.id()).expect("a process id fits pid_t"));
    let probes = RefCell::new(Vec::new());
    let pauses = RefCell::new(Vec::new());
    let counted = |group| {
        probes.borrow_mut().push(group);
        absent(group)
    };
    let found = lingering_by(&mut leaders, Child::try_wait, counted, || {
        Paced::new(&pauses)
    });
    let waitable = |leader: &Child| super::ended(leader).map_err(|error| error.raw_os_error());
    assert_eq!(found.left.map(|at| leaders[at].1), Some("running"));
    assert!(found.unreaped.is_empty(), "{:?}", found.unreaped);
    let probes = probes.into_inner();
    assert!(
        !probes.is_empty() && probes.iter().all(|group| *group == groups[0]),
        "the probes go to the group of the first leader, which was reaped, and to no group of a \
         leader that still runs or stands behind it: {probes:?}"
    );
    for at in [0, 2] {
        assert_eq!(
            waitable(&leaders[at].0),
            Err(Some(libc::ECHILD)),
            "the {} leader is reaped",
            leaders[at].1
        );
    }
    let running = &mut leaders[1].0;
    assert_eq!(waitable(running), Ok(false));
    running.kill().expect("the leader is killed");
    end(running);
    assert!(
        gone(running),
        "the probe reaps the ended leader and finds its group gone"
    );
}

/// `sleeper` is a `sleep 600` with no stream of the test's own, to start in a process group.
fn sleeper() -> Command {
    let mut command = Command::new("sleep");
    command
        .arg("600")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

/// `ended_of` kills and reaps `child`, a child of the case's own.
fn ended_of(mut child: Child) {
    let _ = child.kill();
    child.wait().expect("the case's child is reaped");
}

/// `taken` holds while another open file holds the lock of `path`. A probe that took the lock
/// unlocks it before it closes, so a copy of the probe's descriptor in a child that another test
/// thread forked holds no lock. The probe opens `path` for writing, the access a file system that
/// serves `flock` through record locks requires for an exclusive lock.
fn taken(path: &std::path::Path) -> bool {
    let probe = std::fs::OpenOptions::new().write(true).open(path);
    let probe = probe.expect("the lock file opens");
    match probe.try_lock() {
        Ok(()) => {
            probe.unlock().expect("the probe unlocks");
            false
        }
        Err(std::fs::TryLockError::WouldBlock) => true,
        Err(std::fs::TryLockError::Error(error)) => panic!("{}: {error}", path.display()),
    }
}

/// `held_past` holds where another open file holds the lock of `path` at each reading for `limit`.
fn held_past(path: &std::path::Path, limit: Duration) -> bool {
    let start = Instant::now();
    while taken(path) {
        if start.elapsed() >= limit {
            return true;
        }
        thread::sleep(Duration::from_millis(1));
    }
    false
}

fn tip() -> crate::text::Text {
    crate::text::Text::from("0123456789abcdef")
}

/// `ended_state` reads the state of `child`, a leader whose SIGKILL was sent, until the kernel
/// has ended it or [`LIMIT`] has passed since `start`, so a clock that sleeps through no pause
/// can observe the leader's exit. A call that finds `start` empty stores its own reading there,
/// so the bound starts at a row's first poll behind the SIGKILL and every later poll of the row
/// reads the same instant. `ended_state` returns `Ok(None)` if `state` yields `None` and `LIMIT`
/// has passed since that instant.
fn ended_state(child: &Child, start: &Cell<Option<Instant>>) -> std::io::Result<Option<bool>> {
    let start = start.get().unwrap_or_else(|| {
        let now = Instant::now();
        start.set(Some(now));
        now
    });
    loop {
        match state(child)? {
            None if start.elapsed() < LIMIT => thread::sleep(Duration::from_millis(1)),
            read => return Ok(read),
        }
    }
}

fn named(unwaited: &Unwaited) -> String {
    match unwaited {
        Unwaited::Cancelled(code) => format!("cancelled {code}"),
        Unwaited::Unstopped(code, error) => format!("unstopped {code}: {error}"),
        Unwaited::Failed(error) => format!("failed: {error}"),
    }
}

/// What a row's cleanup did: the lines it wrote, the calls of the worktree's removal and of its
/// directory's, and the result.
type Cleared = (Vec<String>, u32, u32, Result<Vec<String>, u8>);

/// `cleared_after` hands [`cleared`] the end `ended` of a row's checks, collects the lines it
/// writes and counts the two removals.
///
/// [`cleared`]: super::super::worktree::cleared
fn cleared_after(tree: &std::path::Path, ended: super::super::worktree::Ended) -> Cleared {
    let (removals, clears) = (Cell::new(0), Cell::new(0));
    let lines = RefCell::new(Vec::new());
    let result = super::super::worktree::cleared(
        Err(ended),
        tree,
        &tip(),
        |line| {
            lines.borrow_mut().push(line.to_owned());
            Ok(())
        },
        || {
            removals.set(removals.get() + 1);
            (true, None)
        },
        || {
            clears.set(clears.get() + 1);
            Ok(())
        },
        || (),
    );
    (lines.into_inner(), removals.get(), clears.get(), result)
}

/// The first arm is a `cargo` held in the kernel: both SIGKILLs are acknowledged and none is sent, so
/// the leader, which holds the lock's descriptor, runs on, and the kernel's own readings and reap
/// report it as running. The row then ends as not stopped once the handed-in clock reads the bound:
/// with the signal's code, the check's line and the kept worktree's line written, neither removal
/// run, and the lock held by the leader alone. The clock starts behind both kills. The control sends
/// both kills and differs in nothing else: the row is cancelled, both removals run, and the lock is
/// unlocked while a second child still holds its descriptor.
#[test]
fn a_leader_that_no_reading_reports_as_ended_leaves_the_row_unstopped_at_the_deadline() {
    use super::super::clock::Monotonic;
    use super::super::lock;
    use super::super::worktree::{ended, finished, kept_line, tracked};
    let _serial = serial();
    let scratch = crate::paths::tests::Scratch::new("row-deadline");
    let tree = scratch.0.join("tree");
    let row = |ends: bool| {
        let path = scratch
            .0
            .join(if ends { "ended.lock" } else { "held.lock" });
        let held = lock::take(&path, || Ok(())).expect("the case takes its own lock");
        let spawn = |held: &lock::Held| {
            let mut command = sleeper();
            command.process_group(0);
            held.spawn(command, false).expect("the sleeper starts")
        };
        let (leader, holder) = (spawn(&held), spawn(&held));
        let start = Cell::new(None);
        let pauses = RefCell::new(Vec::new());
        let kills = Cell::new(0);
        let kill = |target: Target<'_>| {
            kills.set(kills.get() + 1);
            if ends { killed(target) } else { Ok(()) }
        };
        let clock = || {
            assert_eq!(kills.get(), 2, "the clock starts behind both kills");
            Paced::new(&pauses)
        };
        let probe = |child: &Child| {
            if ends && kills.get() == 2 {
                ended_state(child, &start)
            } else {
                state(child)
            }
        };
        let mut groups = Vec::new();
        RECORD.store(libc::SIGTERM, Ordering::SeqCst);
        let unwaited = tracked(&mut groups, leader, path.clone(), |leader| {
            kept_by(leader, probe, || true, kill, clock)
        })
        .expect_err("a recorded signal ends the wait");
        let ended_as = named(&unwaited);
        let runs = state(&groups[0].0).map_err(|error| error.kind());
        let (lines, removals, clears, result) = cleared_after(&tree, ended("cargo", unwaited));
        let notes = RefCell::new(Vec::new());
        let say = |line: &str| {
            notes.borrow_mut().push(line.to_owned());
            Ok(())
        };
        let (lock, tip) = (Ok(held), tip());
        let settled = if ends {
            finished(
                lock,
                &mut groups,
                |_| result,
                &path,
                &tip,
                say,
                |groups| {
                    lingering_by(
                        groups,
                        Child::try_wait,
                        absent,
                        || Monotonic(Instant::now()),
                    )
                },
            )
        } else {
            let probes = RefCell::new(Vec::new());
            finished(
                lock,
                &mut groups,
                |_| result,
                &path,
                &tip,
                say,
                |groups| lingering_by(groups, Child::try_wait, absent, || Paced::new(&probes)),
            )
        };
        RECORD.store(0, Ordering::SeqCst);
        let locked = if ends {
            let locked = taken(&path);
            ended_of(holder);
            locked
        } else {
            ended_of(holder);
            taken(&path)
        };
        for (leader, _) in groups {
            ended_of(leader);
        }
        let waited: Duration = pauses.borrow().iter().sum();
        let longest = pauses.borrow().iter().max().copied();
        (
            (ended_as, runs, waited, longest),
            (lines, removals, clears),
            (settled, locked, notes.into_inner()),
        )
    };
    let ((ended_as, runs, waited, longest), (lines, removals, clears), closed) = row(false);
    assert!(
        ended_as.starts_with("unstopped 143: the process ")
            && ended_as.ends_with(" has not ended 10 seconds after its SIGKILL"),
        "{ended_as}"
    );
    assert_eq!(runs, Ok(None), "the row returned with its leader running");
    assert_eq!(waited, KILL_WAIT);
    assert_eq!(
        longest,
        Some(LONGEST_PAUSE),
        "the pauses are the row's schedule"
    );
    let message = ended_as
        .strip_prefix("unstopped 143: ")
        .expect("the end names its error");
    assert_eq!(
        lines,
        [
            format!("pre-push-checks: cargo: {message}"),
            kept_line(&tree, &tip())
        ]
    );
    assert_eq!((removals, clears), (0, 0), "neither removal runs");
    assert_eq!(
        closed,
        (Err(143), true, vec![]),
        "the row ends with the signal's code, and its leader alone still holds the lock"
    );
    let (ended, cleared, closed) = row(true);
    assert_eq!(ended.0, "cancelled 143");
    assert_eq!(cleared, (vec![], 1, 1), "both removals run");
    assert_eq!(
        closed,
        (Err(143), false, vec![]),
        "the lock is unlocked once the row's group is gone"
    );
}

/// The first arm is a compared command's leader held in the kernel: both SIGKILLs are acknowledged
/// and none is sent, so the kernel's own readings report the leader as running. The wait then ends
/// as not stopped once the handed-in clock reads [`KILL_WAIT`], with the signal's code and the
/// leader still this process's running, unreaped child. The comparison's worktree stays: the
/// command's line and the kept worktree's line are written and neither removal runs. The control
/// sends both kills and differs in nothing else: the wait is cancelled, the leader is reaped and
/// both removals run. The leader is a `sleep 30`, so a stop that blocks in a reap of the running
/// leader returns once that sleep ends and fails the first arm's assertions.
#[test]
fn a_comparison_leader_that_no_reading_reports_as_ended_ends_the_wait_at_the_deadline() {
    use super::super::worktree::{ended, kept_line};
    let _serial = serial();
    let scratch = crate::paths::tests::Scratch::new("comparison-deadline");
    let tree = scratch.0.join("tree");
    let label =
        "bash scripts/tool.sh chaos-validate-contract: refs/heads/topic: remote base 0123456";
    let arm = |ends: bool| {
        let mut held = leader("exec sleep 30");
        let pauses = RefCell::new(Vec::new());
        let kills = Cell::new(0);
        let kill = |target: Target<'_>| {
            kills.set(kills.get() + 1);
            if ends { killed(target) } else { Ok(()) }
        };
        let clock = || {
            assert_eq!(kills.get(), 2, "the clock starts behind both kills");
            Paced::new(&pauses)
        };
        let probe = |child: &Child| {
            if ends && kills.get() == 2 {
                exited(child);
            }
            status(child)
        };
        RECORD.store(libc::SIGTERM, Ordering::SeqCst);
        let unwaited = comparison_by(&mut held, probe, kill, clock)
            .expect_err("a recorded signal ends the wait");
        let ended_as = named(&unwaited);
        let runs = status(&held).map_err(|error| error.raw_os_error());
        let cleared = cleared_after(&tree, ended(label, unwaited));
        RECORD.store(0, Ordering::SeqCst);
        ended_of(held);
        let waited: Duration = pauses.borrow().iter().sum();
        let longest = pauses.borrow().iter().max().copied();
        (ended_as, runs, kills.get(), (waited, longest), cleared)
    };
    let (ended_as, runs, kills, paused, (lines, removals, clears, result)) = arm(false);
    assert!(
        ended_as.starts_with("unstopped 143: the process ")
            && ended_as.ends_with(" has not ended 10 seconds after its SIGKILL"),
        "{ended_as}"
    );
    assert_eq!(
        runs,
        Ok(None),
        "the wait returned with its leader running and unreaped"
    );
    assert_eq!(kills, 2, "the group's SIGKILL and the leader's");
    assert_eq!(
        paused,
        (KILL_WAIT, Some(LONGEST_PAUSE)),
        "the pauses are the row's schedule up to the bound"
    );
    let message = ended_as
        .strip_prefix("unstopped 143: ")
        .expect("the end names its error");
    assert_eq!(
        lines,
        [
            format!("pre-push-checks: {label}: {message}"),
            kept_line(&tree, &tip())
        ]
    );
    assert_eq!((removals, clears), (0, 0), "neither removal runs");
    assert_eq!(result, Err(143), "the push ends with the signal's code");
    let (ended_as, runs, kills, _, (lines, removals, clears, result)) = arm(true);
    assert_eq!(ended_as, "cancelled 143");
    assert_eq!(
        runs,
        Err(Some(libc::ECHILD)),
        "the stop reaped the leader it saw end"
    );
    assert_eq!(kills, 2);
    assert_eq!(
        (lines, removals, clears),
        (vec![], 1, 1),
        "both removals run"
    );
    assert_eq!(result, Err(143));
}

/// Each arm ends a row's `cargo` through `kept_by`: the group's SIGKILL fails, the leader's own
/// SIGKILL fails, the poll behind the leader's SIGKILL fails, or the first probe fails with no
/// signal recorded and the poll behind the
/// stop fails too. The row is then not stopped: the check's line and the kept worktree's line are
/// written and neither removal runs. Behind the failed group kill the leader has ended when
/// `kept_by` returns, so its own SIGKILL was sent. The control is a stop that succeeds, behind which
/// both removals run.
#[test]
fn a_kill_or_a_wait_behind_it_that_fails_leaves_the_worktree_in_place() {
    use super::super::worktree::{Ended, cleared, ended, kept_line, unadded_line, undrained};
    let _serial = serial();
    let scratch = crate::paths::tests::Scratch::new("row-unstopped");
    let tree = scratch.0.join("tree");
    #[derive(Clone, Copy, PartialEq)]
    enum Refused {
        Neither,
        Group,
        Leader,
    }
    let events = RefCell::new(Vec::new());
    let run = |recorded: bool, refused: Refused, failing_from: Option<u32>| {
        let mut leader = leader("exec sleep 600");
        let start = Cell::new(None);
        events.borrow_mut().clear();
        let readings = Cell::new(0);
        let sent = Cell::new(false);
        let probe = |child: &Child| {
            events.borrow_mut().push("probe");
            readings.set(readings.get() + 1);
            match failing_from {
                Some(first) if readings.get() >= first => {
                    Err(std::io::Error::from_raw_os_error(libc::EINVAL))
                }
                _ if sent.get() => ended_state(child, &start),
                _ => state(child),
            }
        };
        let pauses = RefCell::new(Vec::new());
        let kill = |target: Target<'_>| match target {
            Target::Group(group) => {
                events.borrow_mut().push("group");
                if refused == Refused::Group {
                    return Err(std::io::Error::from_raw_os_error(libc::EPERM));
                }
                killed(Target::Group(group))
            }
            Target::Leader(leader) => {
                events.borrow_mut().push("leader");
                if refused == Refused::Leader {
                    return Err(std::io::Error::from_raw_os_error(libc::EACCES));
                }
                sent.set(true);
                killed(Target::Leader(leader))
            }
        };
        RECORD.store(if recorded { libc::SIGTERM } else { 0 }, Ordering::SeqCst);
        let unwaited = kept_by(&mut leader, probe, || true, kill, || Paced::new(&pauses))
            .expect_err("the wait ends without a status");
        RECORD.store(0, Ordering::SeqCst);
        let has_ended = super::ended(&leader).map_err(|error| error.kind());
        let ended_as = named(&unwaited);
        let cleanup = cleared_after(&tree, ended("cargo", unwaited));
        ended_of(leader);
        (ended_as, has_ended, cleanup)
    };
    let (permission, argument) = (
        std::io::Error::from_raw_os_error(libc::EPERM),
        std::io::Error::from_raw_os_error(libc::EINVAL),
    );
    let kept = |error: &str| {
        vec![
            format!("pre-push-checks: cargo: {error}"),
            kept_line(&tree, &tip()),
        ]
    };
    let (ended_as, has_ended, kept_tree) = run(true, Refused::Group, None);
    assert_eq!(ended_as, format!("unstopped 143: {permission}"));
    assert_eq!(
        has_ended,
        Ok(true),
        "the leader's own SIGKILL was sent behind the failed group kill"
    );
    assert_eq!(kept_tree, (kept(&permission.to_string()), 0, 0, Err(143)));
    let (ended_as, _, kept_tree) = run(true, Refused::Leader, None);
    let access = std::io::Error::from_raw_os_error(libc::EACCES);
    assert_eq!(
        ended_as,
        format!("unstopped 143: {access}"),
        "a leader whose own SIGKILL fails is not stopped, though its group's SIGKILL was sent"
    );
    assert_eq!(kept_tree, (kept(&access.to_string()), 0, 0, Err(143)));
    assert_eq!(
        *events.borrow(),
        ["probe", "group", "leader"],
        "the stop sends the group's SIGKILL, then the leader's, and makes no poll behind the refusal"
    );
    let (ended_as, _, kept_tree) = run(true, Refused::Neither, Some(2));
    assert_eq!(ended_as, format!("unstopped 143: {argument}"));
    assert_eq!(kept_tree, (kept(&argument.to_string()), 0, 0, Err(143)));
    let (ended_as, _, kept_tree) = run(false, Refused::Neither, Some(1));
    let both = format!("{argument}; the stop that followed failed: {argument}");
    assert_eq!(ended_as, format!("unstopped 1: {both}"));
    assert_eq!(kept_tree, (kept(&both), 0, 0, Err(1)));
    let (ended_as, has_ended, stopped) = run(true, Refused::Neither, None);
    assert_eq!(ended_as, "cancelled 143");
    assert_eq!(has_ended, Ok(true));
    assert_eq!(stopped, (vec![], 1, 1, Err(143)), "the stop succeeds");
    let unstopped = || Ended::Unstopped(1, "a stop that failed".to_owned());
    RECORD.store(libc::SIGHUP, Ordering::SeqCst);
    let late = cleared_after(&tree, unstopped());
    RECORD.store(0, Ordering::SeqCst);
    assert_eq!(
        (late.1, late.2, late.3),
        (0, 0, Err(129)),
        "a signal recorded by the row's end outranks the exit 1"
    );
    let both = [
        "pre-push-checks: a stop that failed".to_owned(),
        kept_line(&tree, &tip()),
    ];
    for (unwritten, early, late, code) in [
        (0, 0, 0, 120),
        (1, 0, 0, 120),
        (0, libc::SIGHUP, 0, 129),
        (0, 0, libc::SIGHUP, 129),
    ] {
        let lines = RefCell::new(Vec::new());
        let say = |line: &str| {
            lines.borrow_mut().push(line.to_owned());
            let written = lines.borrow().len();
            if written == 2 && late != 0 {
                RECORD.store(late, Ordering::SeqCst);
            }
            if written == unwritten + 1 {
                Err(120)
            } else {
                Ok(())
            }
        };
        let unremoved = || -> (bool, Option<String>) { panic!("the worktree's removal runs") };
        let uncleared = || -> std::io::Result<()> { panic!("the directory's removal runs") };
        let ended = Err(unstopped());
        RECORD.store(early, Ordering::SeqCst);
        let result = cleared(ended, &tree, &tip(), say, unremoved, uncleared, || ());
        RECORD.store(0, Ordering::SeqCst);
        assert_eq!(
            (result, lines.into_inner().as_slice()),
            (Err(code), both.as_slice()),
            "a line that cannot be written is exit 120 behind the code of a signal recorded by \
             the last write's return, and both lines are attempted in order"
        );
    }
    let reader = std::io::Error::other("no thread");
    let stop = || Err(std::io::Error::from_raw_os_error(libc::EPERM));
    let (lines, removals, clears, result) = cleared_after(&tree, undrained(&reader, stop()));
    assert_eq!(
        lines,
        [
            format!("pre-push-checks: git: no thread; the stop that followed failed: {permission}"),
            unadded_line(&tree, &tip()),
        ],
        "an add whose stop failed keeps its worktree and names the guide's paragraph"
    );
    assert_eq!((removals, clears, result), (0, 0, Err(1)));
    let (_, removals, clears, result) = cleared_after(&tree, undrained(&reader, Ok(())));
    assert_eq!(
        (removals, clears, result),
        (1, 1, Err(1)),
        "an add that was stopped has its worktree removed"
    );
}

/// The command of the kept worktree's line carries the path as one word of a POSIX shell, behind `--`.
/// The control is a path of plain letters, which the line writes as it stands.
#[test]
fn the_kept_worktree_s_line_quotes_its_path_for_a_shell() {
    use super::super::worktree::kept_line;
    use crate::text::Text;
    let command = "remove it with git worktree remove --force --force -- ";
    for (path, quoted) in [
        ("/tmp/plain/tree", false),
        ("/tmp/my project/it's here/-tree", true),
    ] {
        let line = kept_line(path.as_ref(), &tip());
        let (stays, argument) = line
            .split_once(command)
            .expect("the line holds the command");
        assert_eq!(
            stays,
            format!(
                "pre-push: 0123456789ab: the worktree {path} stays, since a process of the check may \
                 still run in it; once no process of a check runs in it, nothing is mounted in it or \
                 in the directory that Git keeps for it, both are the directories that were made, \
                 and the worktree's .git and that directory's gitdir lead to each other, "
            )
        );
        let words = crate::shell::split(&Text::from(argument)).expect("the argument splits");
        assert_eq!(words, [Text::from(path)], "{argument}");
        assert_eq!(argument != path, quoted, "{argument}");
    }
    let bytes = <std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(b"/tmp/\xff/tree");
    let line = kept_line(bytes.as_ref(), &tip());
    assert!(
        line.ends_with(
            "remove it with git worktree remove --force --force and the worktree's path as one \
             argument"
        ),
        "{line}"
    );
}

/// A leader whose reap fails may no longer be this process's child: its group gets no probe, the lock is
/// left held with no unlock, the reap's line is written, and the row ends with exit 1. The arms fail
/// the reap of the first leader, that of a leader behind a group that is gone, and that of a leader
/// behind one that still runs. With no other holder of the lock's descriptor, the lock is free when
/// the reap's line is written, so the tool has closed its descriptor by then; that arm reads the lock
/// for [`LIMIT`] at most, since a child that another test thread forked holds a copy of the descriptor
/// until its `execve`. The control reaps both leaders, finds both groups gone and unlocks.
#[test]
fn a_reap_that_fails_is_reported_in_the_row_s_result_and_its_group_gets_no_probe() {
    use super::super::lock;
    use super::super::worktree::finished;
    let _serial = serial();
    let scratch = crate::paths::tests::Scratch::new("row-unreaped");
    let row = |first_runs: bool, failing: Option<usize>, held_elsewhere: bool| {
        let path = scratch
            .0
            .join(format!("{first_runs}-{failing:?}-{held_elsewhere}.lock"));
        let held = lock::take(&path, || Ok(())).expect("the case takes its own lock");
        let holder = held_elsewhere.then(|| {
            let mut holder = sleeper();
            holder.process_group(0);
            held.spawn(holder, false).expect("the holder starts")
        });
        let first = if first_runs {
            "exec sleep 600"
        } else {
            "exit 0"
        };
        let mut groups = vec![
            (leader(first), path.clone()),
            (leader("exit 0"), path.clone()),
        ];
        for (leader, _) in groups.iter_mut().skip(usize::from(first_runs)) {
            end(leader);
        }
        let ids: Vec<u32> = groups.iter().map(|(leader, _)| leader.id()).collect();
        let probes = RefCell::new(Vec::new());
        let pauses = RefCell::new(Vec::new());
        let reap = |leader: &mut Child| {
            if failing.is_some_and(|at| ids[at] == leader.id()) {
                Err(std::io::Error::from_raw_os_error(libc::ECHILD))
            } else {
                leader.try_wait()
            }
        };
        let probe = |group: libc::pid_t| {
            let group = u32::try_from(group).expect("a group id is positive");
            probes.borrow_mut().push(group);
            absent(libc::pid_t::try_from(group).expect("a process id fits pid_t"))
        };
        let lines = RefCell::new(Vec::new());
        let held_now = || {
            if held_elsewhere {
                taken(&path)
            } else {
                held_past(&path, LIMIT)
            }
        };
        let say = |line: &str| {
            lines.borrow_mut().push((line.to_owned(), held_now()));
            Ok(())
        };
        let ran = Ok(vec!["a failed check".to_owned()]);
        let settled = finished(
            Ok(held),
            &mut groups,
            |_| ran,
            &path,
            &tip(),
            say,
            |groups| lingering_by(groups, reap, probe, || Paced::new(&pauses)),
        );
        let locked = held_now();
        if let Some(holder) = holder {
            ended_of(holder);
        }
        let mut probed: Vec<usize> = probes
            .into_inner()
            .iter()
            .filter_map(|group| ids.iter().position(|id| id == group))
            .collect();
        probed.dedup();
        for (leader, _) in groups {
            ended_of(leader);
        }
        (probed, settled, locked, lines.into_inner(), ids, path)
    };
    let reaped = |leader: u32| {
        format!(
            "pre-push-checks: the reap of the row's process {leader} failed: {}",
            std::io::Error::from_raw_os_error(libc::ECHILD)
        )
    };
    let notice = |group: u32, lock: &std::path::Path| {
        format!(
            "pre-push: 0123456789ab: a process of the row's process group {group} may still run, \
             and the lock {} stays held while it or a process it started holds the lock's \
             descriptor; a later push that builds into that directory waits for it",
            lock.display()
        )
    };
    let failed = |first_runs: bool, failing: usize, held: bool, left: usize, probes: Vec<usize>| {
        let (probed, settled, locked, lines, ids, path) = row(first_runs, Some(failing), held);
        let written = vec![
            (reaped(ids[failing]), held),
            (notice(ids[left], &path), held),
        ];
        assert_eq!(
            (probed, settled, locked, lines),
            (probes, Err(1), held, written),
            "the reap of the leader {failing} fails, held elsewhere {held}, the first runs \
             {first_runs}"
        );
    };
    failed(false, 0, true, 0, vec![]);
    failed(false, 0, false, 0, vec![]);
    failed(false, 1, true, 1, vec![0]);
    failed(true, 1, true, 0, vec![]);
    let (probed, settled, locked, lines, ..) = row(false, None, true);
    assert_eq!(
        (probed, settled, locked, lines),
        (
            vec![0, 1],
            Ok(vec!["a failed check".to_owned()]),
            false,
            vec![]
        ),
        "both leaders are reaped"
    );
}

/// The leader has ended and a second child of the case stays in its group with the lock's descriptor.
/// A signal recorded by the group's first probe leaves the probe to its end: the group is found with a
/// process, the lock is left held with no unlock, no line names the group, and the row ends with the
/// signal's code. The control records no signal: the group's line is written and the row ends with its
/// own result, the lock held as well.
#[test]
fn a_signal_recorded_while_the_group_probe_runs_ends_the_row_with_its_code() {
    use super::super::lock;
    use super::super::worktree::finished;
    let _serial = serial();
    let scratch = crate::paths::tests::Scratch::new("row-probe-signal");
    let failures = || vec!["a failed check".to_owned()];
    let row = |recorded: bool| {
        let path = scratch.0.join(format!("{recorded}.lock"));
        let held = lock::take(&path, || Ok(())).expect("the case takes its own lock");
        let mut first = Command::new("sh");
        first
            .args(["-c", "read line; exit 0"])
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut leader = held.spawn(first, false).expect("the leader starts");
        let group = libc::pid_t::try_from(leader.id()).expect("a process id fits pid_t");
        let mut member = sleeper();
        member.process_group(group);
        let member = held
            .spawn(member, false)
            .expect("the member joins the leader's group");
        end(&mut leader);
        let mut groups = vec![(leader, path.clone())];
        let probes = Cell::new(0);
        let pauses = RefCell::new(Vec::new());
        let probe = |group: libc::pid_t| {
            probes.set(probes.get() + 1);
            if recorded {
                RECORD.store(libc::SIGTERM, Ordering::SeqCst);
            }
            absent(group)
        };
        let lines = Cell::new(0);
        let say = |line: &str| {
            assert!(line.contains(&format!("process group {group} may still run")));
            lines.set(lines.get() + 1);
            Ok(())
        };
        let settled = finished(
            Ok(held),
            &mut groups,
            |_| Ok(failures()),
            &path,
            &tip(),
            say,
            |groups| lingering_by(groups, Child::try_wait, probe, || Paced::new(&pauses)),
        );
        RECORD.store(0, Ordering::SeqCst);
        let locked = taken(&path);
        ended_of(member);
        (probes.get() > 0, settled, locked, lines.get())
    };
    assert_eq!(row(true), (true, Err(143), true, 0));
    assert_eq!(row(false), (true, Ok(failures()), true, 1));
}

/// When both reaps fail, the row attempts the two reap diagnostics in leader order before any group
/// diagnostic. If either reap write alone fails, the row returns exit 120 and writes the remaining
/// diagnostics. If the failed write records `SIGTERM`, the row returns exit 143 after the second reap
/// diagnostic. When the group write alone fails, or all writes succeed, the row returns exit 1.
#[test]
fn the_first_reap_line_that_cannot_be_written_decides_the_row_s_exit() {
    use super::super::lock;
    use super::super::worktree::finished;
    let _serial = serial();
    let scratch = crate::paths::tests::Scratch::new("row-unwritten-reap");
    let row = |unwritten: Option<usize>, recorded: bool| {
        let path = scratch.0.join(format!("{unwritten:?}-{recorded}.lock"));
        let held = lock::take(&path, || Ok(())).expect("the case takes its own lock");
        let mut groups = vec![
            (leader("exit 0"), path.clone()),
            (leader("exit 0"), path.clone()),
        ];
        for (leader, _) in &mut groups {
            end(leader);
        }
        let ids: Vec<u32> = groups.iter().map(|(leader, _)| leader.id()).collect();
        let reap = |_: &mut Child| Err(std::io::Error::from_raw_os_error(libc::ECHILD));
        let probe = |group: libc::pid_t| -> std::io::Result<()> {
            panic!("the group {group} of a leader whose reap failed gets a probe")
        };
        let pauses = RefCell::new(Vec::new());
        let lines = RefCell::new(Vec::new());
        let say = |line: &str| {
            let at = lines.borrow().len();
            lines.borrow_mut().push(line.to_owned());
            if unwritten != Some(at) {
                return Ok(());
            }
            if recorded {
                RECORD.store(libc::SIGTERM, Ordering::SeqCst);
            }
            Err(120)
        };
        let ran = Ok(vec!["a failed check".to_owned()]);
        let settled = finished(
            Ok(held),
            &mut groups,
            |_| ran,
            &path,
            &tip(),
            say,
            |groups| lingering_by(groups, reap, probe, || Paced::new(&pauses)),
        );
        RECORD.store(0, Ordering::SeqCst);
        for (leader, _) in groups {
            ended_of(leader);
        }
        let reaped = |leader: u32| {
            format!(
                "pre-push-checks: the reap of the row's process {leader} failed: {}",
                std::io::Error::from_raw_os_error(libc::ECHILD)
            )
        };
        let lock = super::super::shown(&path);
        let expected = vec![
            reaped(ids[0]),
            reaped(ids[1]),
            format!(
                "pre-push: 0123456789ab: a process of the row's process group {} may still \
                 run, and the lock {lock} stays held while it or a process it started holds the \
                 lock's descriptor; a later push that builds into that directory waits for it",
                ids[0]
            ),
        ];
        (settled, lines.into_inner(), expected)
    };
    for (unwritten, exit, what) in [
        (None, 1, "each line is written"),
        (Some(0), 120, "the first reap line alone cannot be written"),
        (Some(1), 120, "the second reap line alone cannot be written"),
        (Some(2), 1, "the group's line alone cannot be written"),
    ] {
        let (settled, lines, expected) = row(unwritten, false);
        assert_eq!((settled, lines), (Err(exit), expected), "{what}");
    }
    let (settled, lines, expected) = row(Some(0), true);
    assert_eq!(
        (settled, lines.as_slice()),
        (Err(143), &expected[..2]),
        "a signal recorded beside the failed write outranks it and leaves the group's line out"
    );
}

/// `closed` reports an unlock failure with the lock file's path and the error. After a successful
/// write, `closed` returns `Err(143)` for a recorded `SIGTERM` and `Err(1)` when no signal was
/// recorded. In the latter case, a write failure yields `Err(120)`.
#[test]
fn an_unlock_that_failed_is_reported_with_the_lock_s_path() {
    use super::super::worktree::{Released, closed};
    let _serial = serial();
    let path = std::path::Path::new("/tmp/plain/pre-push.lock");
    let row = |recorded: bool, unwritten: bool| {
        let ended = Released {
            unlocked: Err(std::io::Error::from_raw_os_error(libc::EIO)),
            left: None,
            unreaped: Vec::new(),
        };
        let lines = RefCell::new(Vec::new());
        let say = |line: &str| {
            lines.borrow_mut().push(line.to_owned());
            if unwritten { Err(120) } else { Ok(()) }
        };
        RECORD.store(if recorded { libc::SIGTERM } else { 0 }, Ordering::SeqCst);
        let result = closed(&ended, path, &tip(), say);
        RECORD.store(0, Ordering::SeqCst);
        (result, lines.into_inner())
    };
    let line = format!(
        "pre-push-checks: /tmp/plain/pre-push.lock: {}",
        std::io::Error::from_raw_os_error(libc::EIO)
    );
    assert_eq!(row(false, false), (Err(1), vec![line.clone()]));
    assert_eq!(row(true, false), (Err(143), vec![line.clone()]));
    assert_eq!(row(false, true), (Err(120), vec![line]));
}

/// When `release` fails with `EIO`, `finished` writes the lock path and error through `say` and
/// returns `Err(1)`. The control's `release` succeeds: the row returns its failures and writes nothing.
#[test]
fn a_release_that_fails_reaches_the_row_s_line_and_exit() {
    use super::super::worktree::{Release, finished};
    struct Lock(bool);
    impl Release for Lock {
        fn release(self) -> std::io::Result<()> {
            if self.0 {
                Ok(())
            } else {
                Err(std::io::Error::from_raw_os_error(libc::EIO))
            }
        }
    }
    let _serial = serial();
    let path = std::path::Path::new("/tmp/plain/pre-push.lock");
    let failures = || vec!["a failed check".to_owned()];
    let row = |releases: bool| {
        let lines = RefCell::new(Vec::new());
        let say = |line: &str| {
            lines.borrow_mut().push(line.to_owned());
            Ok(())
        };
        let mut groups: Vec<(Child, std::path::PathBuf)> = Vec::new();
        let pauses = RefCell::new(Vec::new());
        let lock = Ok(Lock(releases));
        let result = finished(
            lock,
            &mut groups,
            |_| Ok(failures()),
            path,
            &tip(),
            say,
            |groups| lingering_by(groups, Child::try_wait, absent, || Paced::new(&pauses)),
        );
        (result, lines.into_inner())
    };
    let line = format!(
        "pre-push-checks: /tmp/plain/pre-push.lock: {}",
        std::io::Error::from_raw_os_error(libc::EIO)
    );
    assert_eq!(row(false), (Err(1), vec![line]));
    assert_eq!(row(true), (Ok(failures()), vec![]));
}

/// `Stood` kills and reaps the child on drop unless the case calls `ended` first.
struct Stood(RefCell<Option<Child>>);

impl Stood {
    /// `ended` kills and reaps the child and returns whether this call held one.
    fn ended(&self) -> bool {
        self.0.borrow_mut().take().map(ended_of).is_some()
    }
}

impl Drop for Stood {
    fn drop(&mut self) {
        self.ended();
    }
}

/// One arm of the cleanup case.
#[derive(Clone, Copy, Default)]
struct Cleanup {
    /// `Some(answers)` gives the row one tracked leader that has ended; with `answers` a member of
    /// its group still runs and holds the lock's descriptor.
    leader: Option<bool>,
    /// The directory's removal fails with `EBUSY`.
    uncleared: bool,
    /// `Some(started)` makes the Git removal fail and return its warning.
    unremoved: Option<bool>,
    /// The write of the line at this index fails with 120.
    unwritten: Option<usize>,
    /// The first group probe records `SIGTERM`.
    recorded: bool,
}

/// Each arm runs a locked row's cleanup through `finished` and lists what happened in order: each
/// removal with the lock's state, the first group probe, and each line with the lock's state at its
/// write. When `member` is `None`, a holder outside the row's groups keeps a copy of the lock's
/// descriptor, so a free lock at
/// a line shows an unlock. In the arm whose group still answers, the member keeps the lock held at
/// the first line; the case ends the member there and reads the lock again, for [`LIMIT`] at most
/// since a child that another test thread forked can hold a copy of the tool's descriptor until
/// its `execve`.
#[test]
fn a_row_s_cleanup_writes_its_failure_lines_behind_the_end_of_its_hold_of_the_lock() {
    use super::super::lock;
    use super::super::worktree::{Ended, cleared, finished, kept_line, unadded, unadded_line};
    use crate::git::GitError;
    let _serial = serial();
    let scratch = crate::paths::tests::Scratch::new("row-lines-behind-close");
    let tree = scratch.0.join("tree");
    let warning = "pre-push: could not remove worktree TREE: refused";
    let rows = Cell::new(0);
    let row = |ran: Result<Vec<String>, Ended>, arm: Cleanup| {
        rows.set(rows.get() + 1);
        let path = scratch.0.join(format!("{}.lock", rows.get()));
        let held = lock::take(&path, || Ok(())).expect("the case takes its own lock");
        let spawn = |mut command: Command, group: i32| {
            command.process_group(group);
            held.spawn(command, false).expect("the case's child starts")
        };
        let mut groups: Vec<(Child, std::path::PathBuf)> = Vec::new();
        let mut member = None;
        if let Some(answers) = arm.leader {
            let mut first = Command::new("sh");
            first
                .args(["-c", "read line; exit 0"])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            let mut leader = spawn(first, 0);
            let group = i32::try_from(leader.id()).expect("a process id fits pid_t");
            member = answers.then(|| spawn(sleeper(), group));
            end(&mut leader);
            groups.push((leader, path.clone()));
        }
        let holder = Stood(RefCell::new(member.is_none().then(|| spawn(sleeper(), 0))));
        let group = groups.first().map(|(leader, _)| leader.id());
        let member = Stood(RefCell::new(member));
        let events = RefCell::new(Vec::new());
        let held_now = || if taken(&path) { "held" } else { "free" };
        let say = |line: &str| {
            let at = events
                .borrow()
                .iter()
                .filter(|event: &&String| event.starts_with("line "))
                .count();
            let state = match held_now() {
                "held" if member.ended() => {
                    if held_past(&path, LIMIT) {
                        "held"
                    } else {
                        "held by the member alone"
                    }
                }
                state => state,
            };
            events.borrow_mut().push(format!("line {state}: {line}"));
            if arm.unwritten == Some(at) {
                Err(120)
            } else {
                Ok(())
            }
        };
        let cleanup = |end: &dyn Fn()| {
            let remove = || {
                events.borrow_mut().push(format!("remove {}", held_now()));
                match arm.unremoved {
                    Some(started) => (started, Some(warning.to_owned())),
                    None => (true, None),
                }
            };
            let clear = || {
                events.borrow_mut().push(format!("clear {}", held_now()));
                if arm.uncleared {
                    Err(std::io::Error::from_raw_os_error(libc::EBUSY))
                } else {
                    Ok(())
                }
            };
            cleared(ran, &tree, &tip(), say, remove, clear, end)
        };
        let pauses = RefCell::new(Vec::new());
        let probe = |_: libc::pid_t| {
            if events.borrow().last().map(String::as_str) != Some("probe") {
                events.borrow_mut().push("probe".to_owned());
            }
            if arm.recorded {
                RECORD.store(libc::SIGTERM, Ordering::SeqCst);
            }
            match arm.leader {
                Some(true) => Ok(()),
                _ => Err(std::io::Error::from_raw_os_error(libc::ESRCH)),
            }
        };
        let settled = finished(
            Ok(held),
            &mut groups,
            cleanup,
            &path,
            &tip(),
            say,
            |groups| lingering_by(groups, Child::try_wait, probe, || Paced::new(&pauses)),
        );
        RECORD.store(0, Ordering::SeqCst);
        for (leader, _) in groups {
            ended_of(leader);
        }
        drop((holder, member));
        (settled, events.into_inner(), group)
    };
    let free = |lines: &[String]| -> Vec<String> {
        lines
            .iter()
            .map(|line| format!("line free: {line}"))
            .collect()
    };
    let removed = |behind: Vec<String>| -> Vec<String> {
        let removals = ["remove held".to_owned(), "clear held".to_owned()];
        removals.into_iter().chain(behind).collect()
    };
    let plain = Cleanup::default();
    let fault = || Err(Ended::Fault("python3: no start".to_owned()));
    let fault_line = "pre-push-checks: python3: no start".to_owned();
    let failures = || vec!["a failed check".to_owned()];
    let stop = || std::io::Error::from_raw_os_error(libc::EPERM);
    let (result, events, _) = row(fault(), plain);
    assert_eq!(
        (result, events),
        (Err(1), removed(free(std::slice::from_ref(&fault_line))))
    );
    let refused = || GitError::NotUtf8("worktree add".to_owned());
    let (result, events, _) = row(Err(Ended::Git(refused())), plain);
    assert_eq!(
        (result, events),
        (Err(2), removed(free(&[format!("pre-push: {}", refused())])))
    );
    let uncleared = Cleanup {
        uncleared: true,
        ..plain
    };
    let (result, events, _) = row(Ok(vec![]), uncleared);
    let busy = std::io::Error::from_raw_os_error(libc::EBUSY);
    let directory = format!("pre-push-checks: {}: {busy}", super::super::shown(&tree));
    assert_eq!(
        (result, events),
        (Err(1), removed(free(std::slice::from_ref(&directory))))
    );
    let unstopped = || Err(Ended::Unstopped(1, format!("python3: {}", stop())));
    let kept = [
        format!("pre-push-checks: python3: {}", stop()),
        kept_line(&tree, &tip()),
    ];
    let (result, events, _) = row(unstopped(), plain);
    assert_eq!((result, events), (Err(1), free(&kept)));
    let (result, events, _) = row(Err(unadded(Unwaited::Unstopped(1, stop()))), plain);
    let unadded_lines = [
        format!("pre-push-checks: git: {}", stop()),
        unadded_line(&tree, &tip()),
    ];
    assert_eq!((result, events), (Err(1), free(&unadded_lines)));
    let (result, events, _) = row(Ok(failures()), plain);
    assert_eq!(
        (result, events),
        (Ok(failures()), removed(vec![])),
        "a cleanup that writes no line holds the lock through both removals"
    );
    for (started, unwritten, expected) in [
        (true, None, Ok(failures())),
        (false, None, Err(1)),
        (true, Some(0), Err(120)),
    ] {
        let arm = Cleanup {
            unremoved: Some(started),
            unwritten,
            ..plain
        };
        let (result, events, _) = row(Ok(failures()), arm);
        assert_eq!(
            (result, events),
            (expected, removed(free(&[warning.to_owned()]))),
            "the removal's warning is written behind both removals: started {started}"
        );
    }
    let unwritten = Cleanup {
        unwritten: Some(0),
        ..plain
    };
    let (result, events, _) = row(fault(), unwritten);
    assert_eq!(
        (result, events),
        (Err(120), removed(free(std::slice::from_ref(&fault_line)))),
        "a cleanup line that cannot be written is exit 120"
    );
    let gone = Cleanup {
        leader: Some(false),
        ..plain
    };
    let probed = |behind: Vec<String>| -> Vec<String> {
        removed(std::iter::once("probe".to_owned()).chain(behind).collect())
    };
    let (result, events, _) = row(fault(), gone);
    assert_eq!(
        (result, events),
        (Err(1), probed(free(std::slice::from_ref(&fault_line)))),
        "the group probe runs behind both removals and ahead of the first line"
    );
    let answers = Cleanup {
        leader: Some(true),
        ..plain
    };
    let (result, events, group) = row(fault(), answers);
    let group = group.expect("the row tracked a leader");
    assert_eq!(result, Err(1));
    assert_eq!(
        events[..4],
        probed(vec![format!("line held by the member alone: {fault_line}")]),
        "the tool closed its descriptor ahead of the line, with no unlock"
    );
    assert!(
        events.len() == 5
            && events[4].starts_with(&format!(
                "line free: pre-push: 0123456789ab: a process of the row's process group {group} \
                 may still run"
            )),
        "{events:?}"
    );
    let recorded = Cleanup {
        recorded: true,
        ..gone
    };
    let (result, events, _) = row(fault(), recorded);
    assert_eq!(
        (result, events),
        (Err(143), probed(free(std::slice::from_ref(&fault_line)))),
        "a signal recorded by the group probe decides the exit behind the fault's line"
    );
    for (recorded, exit) in [(true, 143), (false, 1)] {
        let arm = Cleanup {
            uncleared: true,
            recorded,
            ..gone
        };
        let (result, events, _) = row(Ok(vec![]), arm);
        assert_eq!(
            (result, events),
            (Err(exit), probed(free(std::slice::from_ref(&directory)))),
            "the directory's line is written behind the probe: a signal recorded there {recorded}"
        );
    }
    let (result, events, _) = row(unstopped(), recorded);
    let kept_behind: Vec<String> = std::iter::once("probe".to_owned())
        .chain(free(&kept))
        .collect();
    assert_eq!(
        (result, events),
        (Err(143), kept_behind),
        "the two lines of a kept worktree are written behind a recorded signal"
    );
}

#[test]
fn the_line_of_an_add_that_could_not_be_stopped_names_the_guide_s_paragraph() {
    use super::super::worktree::unadded_line;
    let tree = std::path::Path::new("/tmp/plain/tree");
    let line = unadded_line(tree, &tip());
    let words = "a git worktree add that could not be stopped";
    assert_eq!(
        line,
        format!(
            "pre-push: 0123456789ab: the worktree /tmp/plain/tree stays, since the git worktree add \
             that could not be stopped may still write it; once that add has ended, clear the \
             worktree as docs/agents/ci.md says under Pre-push checks for {words}"
        )
    );
    let guide = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/agents/ci.md");
    let guide = std::fs::read_to_string(&guide).expect("the guide reads");
    let (_, section) = guide
        .split_once("\n## Pre-push checks\n")
        .expect("the guide holds the section");
    let section = section.split("\n## ").next().expect("the section has text");
    let plain = section.split_whitespace().collect::<Vec<_>>().join(" ");
    let opening = "A `git worktree add` that could not be stopped";
    assert_eq!(opening.to_lowercase().replace('`', ""), words);
    assert!(
        plain.contains(&format!(". {opening}")),
        "a sentence of the section on the pre-push checks opens with {opening:?}"
    );
}

#[test]
fn a_signal_recorded_during_the_walk_ends_the_read_with_no_entry_held() {
    use std::os::unix::fs::PermissionsExt;

    use super::super::worktree::tests::{Counted, listing};
    use super::super::worktree::{Mapping, Unusable, judged_by, walked};
    use crate::ownership::status;
    let _serial = serial();
    let scratch = crate::paths::tests::Scratch::new("scratch-held-record");
    let private = scratch.0.join("private");
    std::fs::create_dir(&private).expect("the directory is made");
    std::fs::set_permissions(&private, std::fs::Permissions::from_mode(0o700))
        .expect("the mode is set");
    let me = crate::ownership::real_uid();
    let mounts = listing(&scratch.0);
    let read = |recorded: bool| {
        let counted = Counted::default();
        let walk = |parent: &std::path::Path| {
            let listing = || {
                RECORD.store(if recorded { libc::SIGTERM } else { 0 }, Ordering::SeqCst);
                Some(mounts.clone().into_bytes())
            };
            let trusted = Some(scratch.0.as_path());
            walked(trusted, parent, me, Mapping::Whole, &&counted, listing)
        };
        let read = judged_by(private.as_os_str(), me, Mapping::Whole, walk, status);
        RECORD.store(0, Ordering::SeqCst);
        (read, counted.held.get(), counted.opened.get())
    };
    let entries = scratch.0.components().count() + 1;
    assert_eq!(read(false), (Ok(private.clone()), 0, entries));
    assert_eq!(read(true), (Err(Unusable::Cancelled(143)), 0, entries));
}

#[test]
fn a_path_that_resolves_to_the_walk_s_inode_on_another_device_is_refused() {
    use std::os::unix::fs::PermissionsExt;

    use super::super::worktree::tests::reached;
    use super::super::worktree::{Mapping, Unusable, Walk, judged_by};
    use crate::ownership::status;
    let _serial = serial();
    let scratch = crate::paths::tests::Scratch::new("scratch-device");
    let private = scratch.0.join("private");
    std::fs::create_dir(&private).expect("the directory is made");
    std::fs::set_permissions(&private, std::fs::Permissions::from_mode(0o700))
        .expect("the mode is set");
    let me = crate::ownership::real_uid();
    let Walk::Reached {
        device,
        inode,
        owner,
        mode,
    } = reached(&private)
    else {
        panic!("the helper returns a reached directory");
    };
    let check = |device: u64, inode: u64| {
        let walk = |_: &std::path::Path| {
            Ok(Walk::Reached {
                device,
                inode,
                owner,
                mode,
            })
        };
        judged_by(private.as_os_str(), me, Mapping::Whole, walk, status)
    };
    assert_eq!(check(device, inode), Ok(private.clone()));
    for (device, inode) in [(device + 1, inode), (device, inode + 1)] {
        let refused = check(device, inode);
        let Err(Unusable::Fault(text)) = &refused else {
            panic!("{refused:?}");
        };
        assert!(
            text.ends_with("resolves to another entry than the directory its names and links give"),
            "{text}"
        );
    }
}

#[test]
fn the_scratch_directory_is_judged_by_the_owner_and_the_mode_the_walk_read() {
    use std::os::unix::fs::PermissionsExt;

    use super::super::worktree::tests::reached;
    use super::super::worktree::{Exposure, Mapping, Unusable, Walk, judged_by};
    use crate::ownership::status;
    let _serial = serial();
    let scratch = crate::paths::tests::Scratch::new("scratch-walk-status");
    let private = scratch.0.join("private");
    std::fs::create_dir(&private).expect("the directory is made");
    std::fs::set_permissions(&private, std::fs::Permissions::from_mode(0o700))
        .expect("the mode is set");
    let me = crate::ownership::real_uid();
    let Walk::Reached {
        device,
        inode,
        owner,
        mode,
    } = reached(&private)
    else {
        panic!("the helper returns a reached directory");
    };
    let other = [4242, 4243]
        .into_iter()
        .find(|id| ![0, me].contains(id))
        .expect("one of two ids is neither root's nor the runner's");
    let check = |owner: u32, mode: u32| {
        let walk = |_: &std::path::Path| {
            Ok(Walk::Reached {
                device,
                inode,
                owner,
                mode,
            })
        };
        judged_by(private.as_os_str(), me, Mapping::Whole, walk, status)
    };
    let refused = |exposure| {
        Err(Unusable::Exposed {
            parent: private.clone(),
            at: private.clone(),
            exposure,
        })
    };
    assert_eq!((owner, mode & 0o7777), (me, 0o700));
    assert_eq!(check(owner, mode), Ok(private.clone()));
    assert_eq!(check(other, mode), refused(Exposure::Owned(other)));
    assert_eq!(check(owner, mode | 0o002), refused(Exposure::Writable));
}

#[test]
fn the_checked_scratch_reader_confirms_the_path_after_reading_the_mount_listing() {
    use super::super::worktree::tests::listing;
    use super::super::worktree::{Exposure, Unusable, checked_with};
    use std::fs;
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let _serial = serial();
    let scratch = crate::paths::tests::Scratch::new("checked-reader-order");
    let (leaf, other, held) = (
        scratch.0.join("leaf"),
        scratch.0.join("other"),
        scratch.0.join("held"),
    );
    for dir in [&leaf, &other] {
        fs::DirBuilder::new()
            .mode(0o700)
            .create(dir)
            .expect("the directory is made");
    }
    let ordinary = listing(&scratch.0);
    let last = 1 + usize::from(super::super::worktree::tests::mount_of(&leaf).is_some());
    let run = |at_listing: &dyn Fn()| {
        let reads = std::cell::Cell::new(0);
        let file = |name: &str, _| match name {
            "self/uid_map" => Some((b"0 0 4294967295\n".to_vec(), 0)),
            "self/mountinfo" => {
                reads.set(reads.get() + 1);
                if reads.get() == last {
                    at_listing();
                }
                Some((ordinary.as_bytes().to_vec(), 0))
            }
            _ => None,
        };
        let result = checked_with(file, Some(&scratch.0), leaf.as_os_str());
        assert_eq!(
            reads.get(),
            last,
            "one read where the walk crosses to the leaf's mount, on a kernel that reports \
             mount ids, and one behind the walk"
        );
        result
    };
    assert_eq!(run(&|| {}), Ok(leaf.clone()));
    assert_eq!(
        run(
            &|| fs::set_permissions(&leaf, fs::Permissions::from_mode(0o777))
                .expect("the mode changes")
        ),
        Err(Unusable::Exposed {
            parent: leaf.clone(),
            at: leaf.clone(),
            exposure: Exposure::Writable
        })
    );
    fs::set_permissions(&leaf, fs::Permissions::from_mode(0o700)).expect("the mode is restored");
    let switched = run(&|| {
        fs::rename(&leaf, &held).expect("the old leaf moves aside");
        fs::rename(&other, &leaf).expect("another directory takes its place");
    });
    assert_eq!(
        switched,
        Err(Unusable::Fault(format!(
            "{}: the path resolves to another entry than the directory its names and links give",
            leaf.display()
        )))
    );
    assert_eq!(run(&|| {}), Ok(leaf.clone()));
}
