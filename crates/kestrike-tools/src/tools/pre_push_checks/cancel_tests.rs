use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use super::{RECORD, Unwaited, gone, member, terminal, wait, waited};

static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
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
/// from its own wait status while the leader still runs.
fn pair() -> (Child, Child) {
    let leader = Command::new("sh")
        .args(["-c", "read line; exit 0"])
        .process_group(0)
        .stdin(Stdio::piped())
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

/// `drained` reads every byte `read` holds now, through a nonblocking read end.
fn drained(read: &std::os::fd::OwnedFd) -> usize {
    use std::io::Read;
    nonblocking(read, true);
    let mut file = std::fs::File::from(read.try_clone().expect("the read end is duplicated"));
    let mut total = 0;
    let mut buffer = [0u8; 4096];
    loop {
        match file.read(&mut buffer) {
            Ok(0) => return total,
            Ok(read) => total += read,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => return total,
            Err(error) => panic!("the pipe is read: {error}"),
        }
    }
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
    let mut filled = 0;
    loop {
        match writer.write(&[b'x'; 4096]) {
            Ok(written) => filled += written,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
            Err(error) => panic!("the pipe is filled: {error}"),
        }
    }
    nonblocking(&write, false);
    let mut page = [0u8; 4096];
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
    assert_eq!(
        drained(&read),
        filled - 4096 + super::super::SLICE,
        "the first slice alone is written"
    );
}

#[test]
fn a_stream_with_room_takes_a_line_with_a_record_stored() {
    use std::os::fd::AsFd;
    let _serial = serial();
    let (read, write) = pipe();
    RECORD.store(libc::SIGTERM, Ordering::SeqCst);
    let said = super::super::said(write.as_fd(), &format!("{}\n", "é".repeat(400)));
    RECORD.store(0, Ordering::SeqCst);
    assert_eq!(said, Ok(()), "the line is written");
    assert_eq!(drained(&read), 801, "every byte is written");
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

#[test]
fn a_record_stored_by_the_time_a_failure_line_is_written_outranks_its_code() {
    let _serial = serial();
    RECORD.store(libc::SIGHUP, Ordering::SeqCst);
    let failed = super::super::fail("pre-push: a failure line of a unit row", 2);
    RECORD.store(0, Ordering::SeqCst);
    assert_eq!(failed, 129);
    assert_eq!(
        super::super::fail("pre-push: a failure line of a unit row", 2),
        2
    );
}

#[test]
fn a_failed_batch_read_is_refused_with_exit_1() {
    let _serial = serial();
    let failure = crate::hook::Failure::Git(crate::git::GitError::Io(std::io::Error::other(
        "a batch read of a unit row",
    )));
    assert_eq!(super::super::refused(&failure), 1);
}

/// Git that cannot start for a reason that is no system error, as the standard library reports an
/// argument it refuses, is a refusal of the push and not a failed step of the tool's own.
#[test]
fn a_start_error_with_no_system_code_is_refused_with_exit_2() {
    let _serial = serial();
    let failure = crate::hook::Failure::Git(crate::git::GitError::Start(std::io::Error::new(
        std::io::ErrorKind::InvalidInput,
        "a start error of a unit row",
    )));
    assert_eq!(super::super::refused(&failure), 2);
}

/// A signal recorded by the time the scratch parent's status is read outranks what the read gave: a
/// parent that passes, one that is refused and one whose status cannot be read each end as cancelled
/// with the signal's code, and with no record each gives its own result.
#[test]
fn a_record_outranks_every_result_of_the_scratch_parent_s_read() {
    use std::os::unix::fs::PermissionsExt;

    use super::super::worktree::{Exposure, Mapping, Unusable, judged};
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
    assert_eq!(passed, Ok(private.clone()));
    assert_eq!(
        refused,
        Err(Unusable::Exposed {
            parent: shared.clone(),
            at: shared.clone(),
            exposure: Exposure::Writable
        })
    );
    if !root {
        assert!(matches!(faulted, Err(Unusable::Fault(_))), "{faulted:?}");
    }
    for result in results(true) {
        assert_eq!(result, Err(Unusable::Cancelled(143)));
    }
    std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o700))
        .expect("the mode is restored");
}

/// The scratch check judges the parent's owner and each entry on the way for the user it is given. Read
/// for the user who made them, a private directory and a link to it in a sticky directory that others
/// can write both pass. Read for another user to whom the maker's id is the unmapped overflow id, the
/// directory is refused as another user's, the link is refused first, by its own path, and a
/// directory below is refused for the directory on the way. Read for another user with no unmapped
/// id, the first directory below the trusted one is refused.
#[test]
fn the_scratch_check_judges_the_parent_and_each_link_for_the_user_it_is_given() {
    use std::os::unix::fs::PermissionsExt;

    use super::super::worktree::{Exposure, Mapping, Root, Unusable, judged};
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
        assert_eq!(
            judged(trusted, path.as_os_str(), me, Mapping::Whole, mounts),
            Ok(path.clone())
        );
    }
    if me == 0 {
        return;
    }
    for (path, exposure) in [(&private, Exposure::Owned), (&link, Exposure::Linked)] {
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
        judged(trusted, below.as_os_str(), me + 1, Mapping::Whole, mounts),
        Err(Unusable::Exposed {
            parent: below.clone(),
            at: shared.clone(),
            exposure: Exposure::Planted
        })
    );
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
    let running = gone(leader.id());
    leader.kill().expect("the leader is killed");
    leader.wait().expect("the leader is reaped");
    assert!(!running, "a group with a running process is not gone");
    assert!(gone(leader.id()), "the reaped leader's group is gone");
}

#[test]
fn an_overflow_id_that_root_or_the_user_reads_as_refuses_the_scratch_directory() {
    use std::os::unix::fs::PermissionsExt;

    use super::super::worktree::{Mapping, Root, Unusable, judged, mapping};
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

    use super::super::worktree::{Exposure, Mapping, Root, Unusable, judged};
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
    if me == 0 {
        return;
    }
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
            exposure: Exposure::Owned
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
    assert_eq!(check(None, None), Ok(private.clone()));
    if !listed.is_empty() {
        let unlisted = Err(Unusable::Exposed {
            parent: private.clone(),
            at: private.clone(),
            exposure: super::super::worktree::Exposure::Unlisted,
        });
        assert_eq!(reading(Some(&other), Some(full), None), unlisted);
        assert_eq!(reading(None, None, None), unlisted);
    }
    let mut named = b"4000000000 1 0:1 / /mnt/\xff rw - tmpfs none rw\n".to_vec();
    named.extend(listed.bytes());
    assert_eq!(
        reading(Some(&other), Some(full), Some(&named)),
        Ok(private.clone())
    );
}

/// The procfs link `magic` names `named`, while the kernel follows `magic` to the removed directory
/// `held`; the test trusts `magic` so the walk reaches the comparison.
#[test]
fn a_path_the_kernel_resolves_to_another_directory_than_its_links_name_is_refused() {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{MetadataExt, symlink};

    use super::super::worktree::{Mapping, Root, Unusable, judged, tests::listing};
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
    let top = std::fs::metadata("/")
        .expect("the root's status reads")
        .uid();
    let host = if [0, me].contains(&top) {
        Mapping::Whole
    } else {
        Mapping::Partial {
            overflow: top,
            root: Root::Overflow,
        }
    };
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
}

#[test]
fn a_process_counts_for_its_group_until_it_has_ended() {
    for (stat, expected) in [
        ("41 (cargo) S 7 40 40 0 -1 4194304", Some(true)),
        ("41 (cargo) R 7 40 40 0", Some(true)),
        ("41 (cargo) D 7 40 40 0", Some(true)),
        ("41 (cargo) T 7 40 40 0", Some(true)),
        ("41 (cargo) Z 7 40 40 0", Some(false)),
        ("41 (cargo) X 7 40 40 0", Some(false)),
        ("41 (cargo) S 7 39 40 0", Some(false)),
        ("41 (a) S 7 40) R 7 40 40 0", Some(true)),
        ("41 (a) Z 7 40) S 7 39 39 0", Some(false)),
        ("41 (cargo) S 7", None),
        ("41 (cargo) S 7 x 40", None),
        ("41 cargo S 7 40", None),
        ("", None),
    ] {
        assert_eq!(member(stat, 40), expected, "{stat}");
    }
}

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
    let (mut ended, mut running) = (start(), start());
    ended.kill().expect("the leader is killed");
    ended.wait().expect("the leader is reaped");
    let left = [ended.id(), running.id()]
        .into_iter()
        .find(|group| !gone(*group));
    running.kill().expect("the leader is killed");
    let unreaped = gone(running.id());
    running.wait().expect("the leader is reaped");
    assert_eq!(left, Some(running.id()));
    if cfg!(target_os = "linux") {
        assert!(
            unreaped,
            "a group whose one member has ended and waits for its reap is gone"
        );
    }
}
