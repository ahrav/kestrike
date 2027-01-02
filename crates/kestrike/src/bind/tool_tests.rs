//! Runs of real tools through `SysfsKernel` live in the `kernel_tools` test
//! process. Each case here that ignores `SIGCHLD` or installs a seccomp
//! filter runs in a fresh process so its settings cannot affect other
//! cases.

use std::fs::File;
use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::ops::Range;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::{FileExt, MetadataExt};
use std::os::unix::net::UnixDatagram;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::descriptor;
use super::fixture::answered;
use super::host::{Kernel, SysfsKernel};
use super::lock_directory_tests::body;
use super::tool::{self, Act, Bound, By, Found, LIMITS, Limits, Running, Stopped};
use super::walk::{Directory, shares_leader_table};
use crate::clients_closed_tests::{REACHED, reached, reached_outside, reaching};
use crate::exact_child;
use crate::oracle::guard_tests::{sources, test_source, tokens};
use crate::seccomp_tests::reporting;
use crate::sim::chaos_guard_tests::{
    Function, closing, enclosing, excludes_without_test, functions, left_out,
};

/// Bounds each case's fresh process from its spawn.
const CHILD_DEADLINE: Duration = Duration::from_secs(60);

const RELEASE: Duration = Duration::from_secs(10);

const OPENED: Act = Act::Open { opened: true };
const UNOPENED: Act = Act::Open { opened: false };
const RUNNING: Act = polled(By::Pid, Found::Running);
const ECHILD: Found = Found::Failed(Some(libc::ECHILD));
const BY_DESCRIPTOR: Act = Act::Signal(By::Descriptor);
const BY_PID: Act = Act::Signal(By::Pid);

/// A run with an instant, in one of the kernel's two forms of it.
type Run<'r> = &'r dyn Fn(Instant) -> std::io::Result<String>;

const fn polled(by: By, found: Found) -> Act {
    Act::Wait {
        by,
        block: false,
        found,
    }
}

const fn blocked(by: By, found: Found) -> Act {
    Act::Wait {
        by,
        block: true,
        found,
    }
}

/// The production envelope is 1 MiB of each stream, 30 seconds from spawn
/// and 5 seconds of reaping.
#[test]
fn the_tool_envelope_is_one_mib_streams_thirty_seconds_and_a_five_second_reap() {
    assert_eq!(
        LIMITS,
        Limits {
            stdout: 1 << 20,
            stderr: 1 << 20,
            total: Duration::from_secs(30),
            cleanup: Duration::from_secs(5),
        }
    );
}

/// [`spawn_sh`] for a case that runs in the test process itself: behind the
/// fixture's spawn guard, since a child shares this process's open files
/// until it executes and a lock another test holds would stay locked by it.
fn spawn_sh_quiet(script: &str) -> Child {
    let quiet = super::fixture::spawn_quiet();
    let child = sh(script).spawn();
    drop(quiet);
    child.expect("spawn sh")
}

/// A read of the tool's standard output that fails with an error no retry
/// clears fails the run with that error, since what the run captured ahead
/// of it is no complete output. The tool here exits 0 having written
/// nothing, and the run reads a directory in the place of its output pipe,
/// whose read answers `EISDIR`. The run settles the tool itself, by a
/// stop's kill and bounded reap, so its drop neither signals nor waits.
#[test]
fn a_run_whose_output_read_fails_returns_the_read_s_error_and_no_output() {
    let mut child = spawn_sh_quiet("exit 0");
    let directory: OwnedFd = std::fs::File::open("/").expect("open /").into();
    child.stdout = Some(directory.into());
    let mut running = Running::new(child);
    running.feed("");
    let error = (running.run()).expect_err("a run whose standard output cannot be read");
    assert_eq!(error.raw_os_error(), Some(libc::EISDIR), "{error}");
    let _run = tool::acts();
    drop(running);
    assert_eq!(tool::acts(), [], "the drop acted on a tool the run settled");
}

/// A failed read of the tool's standard error closes that stream and the
/// run goes on: its answer rests on the tool's exit and its standard
/// output. The tool here prints a line and exits 0, and the run reads a
/// directory in the place of its error pipe.
#[test]
fn a_run_whose_error_read_fails_still_returns_the_tool_s_output() {
    let mut child = spawn_sh_quiet("echo listed");
    let directory: OwnedFd = std::fs::File::open("/").expect("open /").into();
    child.stderr = Some(directory.into());
    let mut running = Running::new(child);
    running.feed("");
    let output = running.run().map_err(|error| error.to_string());
    assert_eq!(output.as_deref(), Ok("listed\n"));
}

/// The sentence `ip` prints on its standard error, ahead of an exit with
/// status 0, for a listing in which the kernel flagged a reply as
/// interrupted: what the listing reads changed between two of its replies,
/// and an entry that stood throughout may be missing from it. The words
/// are those of iproute2 from 6.2.0 to 6.10.0.
pub(crate) const DUMP_INTERRUPTED: &str = "Dump was interrupted and may be inconsistent.";

/// The words `ip` prints on its standard error where a listing's dump
/// ended with an error ahead of its last reply. Most of its commands then
/// fail; the link and address listings of iproute2 6.10.0 print the words,
/// print no line of that listing and end with status 0, and a batch goes on
/// to its next command.
const DUMP_TERMINATED: &str = "Dump terminated";

/// The error of a listing run that ended with status 0 beside `stderr` on
/// its standard error: `InvalidData`, with the text it shows of `stderr`.
fn refused(stderr: &str) -> Result<String, (ErrorKind, String)> {
    Err((
        ErrorKind::InvalidData,
        format!("the listing run wrote to its standard error: {stderr:?}"),
    ))
}

/// A listing run is judged by its standard error beside its exit: the tool
/// prints a line and ends with status 0, and the run fails as `InvalidData`
/// with an error that shows the text where the tool's standard error holds
/// any: `ip`'s sentence of an interrupted dump, alone or among other
/// lines, another line, the sentence cut short. The same run succeeds
/// beside an empty standard error, and a run that is no listing run
/// succeeds beside the whole sentence, as a run of `ip` that writes does. A
/// nonzero exit answers as it does for every run, with the tool's standard
/// error. The error shows 240 bytes of a longer text.
#[test]
fn a_listing_run_fails_where_its_standard_error_holds_ip_s_sentence_and_no_other_run_does() {
    let flagged = DUMP_INTERRUPTED;
    let run = |listing: bool, stderr: &str, status: u8| {
        let script = format!("echo listed; printf '%s' '{stderr}' >&2; exit {status}");
        let running = Running::new(spawn_sh_quiet(&script));
        let mut running = match listing {
            true => running.listing(),
            false => running,
        };
        running.feed("");
        (running.run()).map_err(|error| (error.kind(), error.to_string()))
    };
    let listed = Ok("listed\n".to_owned());
    let among = format!("a line ahead\n{flagged}\na line behind\n");
    let short = "Dump was interrupted and may be\n";
    let long = "x".repeat(300);
    assert_eq!(
        [
            run(true, &format!("{flagged}\n"), 0),
            run(true, &among, 0),
            run(true, "a line that flags no listing\n", 0),
            run(true, short, 0),
            run(true, " ", 0),
            run(true, &long, 0),
            run(true, "", 0),
            run(false, &format!("{flagged}\n"), 0),
            run(true, &format!("{flagged}\n"), 1),
        ],
        [
            refused(&format!("{flagged}\n")),
            refused(&among),
            refused("a line that flags no listing\n"),
            refused(short),
            refused(" "),
            refused(&long[..240]),
            listed.clone(),
            listed,
            Err((ErrorKind::Other, format!("{flagged}\n"))),
        ],
        "(a listing run beside the sentence, beside it among other lines, beside another line, beside the \
         sentence cut short, beside one space, beside 300 bytes, beside nothing; a run that is no listing \
         run beside the sentence; a listing run that ends with status 1)"
    );
}

/// `ip` prints `Dump terminated` on its standard error where a listing's
/// dump ended with an error ahead of its last reply, and its link and
/// address listings then end with status 0 and no line of that listing.
/// A listing run that ends with status 0 beside those words fails as
/// `InvalidData` with an error that shows them, alone, behind another
/// line and cut short. A run that is no listing run succeeds beside them.
#[test]
fn a_listing_run_fails_where_its_standard_error_holds_ip_s_words_of_a_dump_it_ended() {
    let run = |listing: bool, stderr: &str| {
        let script = format!("echo listed; printf '%s' '{stderr}' >&2");
        let running = Running::new(spawn_sh_quiet(&script));
        let mut running = match listing {
            true => running.listing(),
            false => running,
        };
        running.feed("");
        (running.run()).map_err(|error| (error.kind(), error.to_string()))
    };
    let ended = format!("{DUMP_TERMINATED}\n");
    let behind = format!("RTNETLINK answers: Operation not permitted\n{DUMP_TERMINATED}\n");
    assert_eq!(
        [
            run(true, &ended),
            run(true, &behind),
            run(true, "Dump term\n"),
            run(false, &ended),
        ],
        [
            refused(&ended),
            refused(&behind),
            refused("Dump term\n"),
            Ok("listed\n".to_owned()),
        ],
        "(a listing run beside the words, beside them behind another line, beside the words cut \
         short; a run that is no listing run beside the words)"
    );
}

/// A listing run whose read of standard error fails cannot tell whether
/// `ip` wrote there, and fails with that read's error, where a run
/// that is no listing run goes on
/// ([`a_run_whose_error_read_fails_still_returns_the_tool_s_output`]). The
/// tool prints a line and exits 0, and the run reads a directory in the
/// place of its error pipe.
#[test]
fn a_listing_run_whose_error_read_fails_returns_the_read_s_error() {
    let mut child = spawn_sh_quiet("echo listed");
    let directory: OwnedFd = std::fs::File::open("/").expect("open /").into();
    child.stderr = Some(directory.into());
    let mut running = Running::new(child).listing();
    running.feed("");
    let error = (running.run()).expect_err("a listing run whose standard error cannot be read");
    assert_eq!(error.raw_os_error(), Some(libc::EISDIR), "{error}");
}

/// A caller may read the standard error of a listing run that ends with a
/// failure as the run's answer to its whole input, as a neighbor read's
/// keyed lookups are read, so a read of that stream that fails comes ahead
/// of the text: what the tool wrote may stand in what the read left
/// unread. The tool exits with a failure and the run reads a directory in
/// the place of its error pipe. The listing run fails with that read's
/// error. The same run that is no listing run answers `Other` with the
/// text it captured, none here, as the other runs' order has it: a
/// nonzero exit ahead of a failure on standard error.
#[test]
fn a_failed_listing_run_whose_error_read_fails_returns_the_read_s_error() {
    let run = |listing: bool| {
        let mut child = spawn_sh_quiet("exit 3");
        let directory: OwnedFd = std::fs::File::open("/").expect("open /").into();
        child.stderr = Some(directory.into());
        let running = Running::new(child);
        let mut running = match listing {
            true => running.listing(),
            false => running,
        };
        running.feed("");
        let error = (running.run()).expect_err("a tool that exits with a failure");
        (error.kind(), error.raw_os_error(), error.to_string())
    };
    let (_, read, said) = run(true);
    assert_eq!(read, Some(libc::EISDIR), "a listing run: {said}");
    assert_eq!(
        run(false),
        (ErrorKind::Other, None, String::new()),
        "a run that is no listing run"
    );
}

/// A run given a standard-output bound of its own captures up to that
/// bound and is stopped at the first byte past it, as a run with none is
/// stopped past the envelope's. The tool prints one byte more than the
/// envelope's bound.
#[test]
fn a_run_within_a_bound_of_its_own_captures_up_to_that_bound_and_no_further() {
    let printed = LIMITS.stdout + 1;
    let script = format!("head -c {printed} /dev/zero");
    let run = |bound: Option<usize>| {
        let running = Running::new(spawn_sh_quiet(&script));
        let mut running = match bound {
            Some(bound) => running.within(bound),
            None => running,
        };
        running.feed("");
        (running.run())
            .map(|output| output.len())
            .map_err(|error| error.kind())
    };
    assert_eq!(
        [
            run(None),
            run(Some(LIMITS.stdout)),
            run(Some(printed)),
            run(Some(2 * LIMITS.stdout)),
            run(Some(usize::MAX)),
        ],
        [
            Err(ErrorKind::FileTooLarge),
            Err(ErrorKind::FileTooLarge),
            Ok(printed),
            Ok(printed),
            Ok(printed),
        ]
    );
}

/// Ignoring `SIGCHLD` makes the kernel release every child of this process
/// at the child's exit.
pub(crate) fn spawn_released_at_exit(script: &str) -> Child {
    crate::exact_child::child_only();
    // SAFETY: `SIG_IGN` is a valid disposition for `SIGCHLD`, and the case's
    // own process confines the change to that case.
    let previous = unsafe { libc::signal(libc::SIGCHLD, libc::SIG_IGN) };
    assert_ne!(
        previous,
        libc::SIG_ERR,
        "{}",
        std::io::Error::last_os_error()
    );
    spawn_sh(script)
}

pub(crate) fn spawn_sh(script: &str) -> Child {
    crate::exact_child::child_only();
    sh(script).spawn().expect("spawn sh")
}

fn sh(script: &str) -> Command {
    let mut command = Command::new("sh");
    command
        .args(["-c", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

/// The count of bytes a case has `child` write to its standard output
/// ahead of the run's first read of it: 20,000, or what that pipe holds
/// where it holds less, by the capacity the kernel reports for it
/// (`F_GETPIPE_SZ`). A tool that writes more than its pipe holds stands
/// in that write until a read makes room, so it does not end while
/// nothing reads. A pipe of the kernel's default size holds 16 pages, and
/// one that the kernel made while its user held more pipe pages than the
/// soft limit (`/proc/sys/fs/pipe-user-pages-soft`) holds a page or two.
fn room(child: &Child) -> usize {
    let pipe = child.stdout.as_ref().expect("the tool's standard output");
    // SAFETY: `fcntl` with `F_GETPIPE_SZ` takes a descriptor and touches no memory of the caller.
    let held = unsafe { libc::fcntl(pipe.as_raw_fd(), libc::F_GETPIPE_SZ) };
    let held = usize::try_from(held)
        .unwrap_or_else(|_| panic!("F_GETPIPE_SZ: {}", std::io::Error::last_os_error()));
    held.min(20_000)
}

/// A missing `/proc/{pid}` entry shows the kernel released the process.
/// `await_release` panics on a lookup error, or where it finds the entry
/// once [`RELEASE`] has passed.
pub(crate) fn await_release(pid: u32) {
    let entry = format!("/proc/{pid}");
    let started = Instant::now();
    loop {
        match Path::new(&entry).try_exists() {
            Ok(false) => return,
            Ok(true) => assert!(
                started.elapsed() < RELEASE,
                "{entry} still stands after {RELEASE:?}"
            ),
            Err(error) => panic!("read {entry}: {error}"),
        }
        thread::sleep(Duration::from_millis(5));
    }
}

/// When `SIGCHLD` is ignored, the kernel releases the tool once it reads its
/// fed line and exits, so the run's wait for the exit fails with `ECHILD`.
#[test]
fn a_released_tool_fails_its_run_with_echild_and_its_drop_neither_signals_nor_waits() {
    exact_child::run(
        "bind::tool_tests::a_released_tool_fails_its_run_with_echild_and_its_drop_neither_signals_nor_waits",
        CHILD_DEADLINE,
        || {
            let child = spawn_released_at_exit("read line");
            let pid = child.id();
            let mut running = Running::new(child);
            assert_eq!(tool::acts(), [OPENED, RUNNING], "new");
            running.feed("go\n");
            await_release(pid);
            forbid(libc::SYS_kill);
            forbid(libc::SYS_pidfd_send_signal);
            forbid(libc::SYS_wait4);
            let error = running.run().expect_err("the run of a released tool");
            assert_eq!(error.raw_os_error(), Some(libc::ECHILD), "{error}");
            assert_eq!(tool::acts(), [polled(By::Descriptor, ECHILD)], "the run");
            forbid(libc::SYS_waitid);
            drop(running);
            assert_eq!(tool::acts(), [], "the drop acted on a released tool");
        },
    );
}

/// When `SIGCHLD` is ignored, the kernel releases a tool that exits at once,
/// while a background child it started holds its output and, once fed,
/// writes one byte past the standard-output bound.
#[test]
fn a_released_tool_past_its_output_bound_stops_unreaped_with_no_signal_by_pid() {
    exact_child::run(
        "bind::tool_tests::a_released_tool_past_its_output_bound_stops_unreaped_with_no_signal_by_pid",
        CHILD_DEADLINE,
        || {
            let child = spawn_released_at_exit(
                "exec 3<&0; { read line <&3; head -c 1048577 /dev/zero; } &",
            );
            let pid = child.id();
            await_release(pid);
            let mut running = Running::new(child);
            assert_eq!(tool::acts(), [UNOPENED, polled(By::Pid, ECHILD)], "new");
            for call in [
                libc::SYS_kill,
                libc::SYS_pidfd_send_signal,
                libc::SYS_waitid,
                libc::SYS_wait4,
            ] {
                forbid(call);
            }
            running.feed("go\n");
            let error = running.run().expect_err("the run past its bound");
            assert_eq!(error.kind(), ErrorKind::FileTooLarge, "{error}");
            assert_eq!(
                stop_record(&error),
                Some(Stopped {
                    pid,
                    bound: Bound::Stdout,
                    reaped: false,
                }),
                "{error}"
            );
            assert_eq!(tool::acts(), [], "the stop acted on a released tool");
            drop(running);
            assert_eq!(tool::acts(), [], "the drop acted on a stopped tool");
        },
    );
}

/// With `SIGCHLD` ignored, the kernel reaps the tool on exit even while
/// `Running` holds its confirmed descriptor. Signaling through that
/// descriptor during drop or stop fails with `ESRCH`.
#[test]
fn a_confirmed_tool_released_before_its_signal_settles_on_the_wait_behind_that_signal() {
    exact_child::run(
        "bind::tool_tests::a_confirmed_tool_released_before_its_signal_settles_on_the_wait_behind_that_signal",
        CHILD_DEADLINE,
        || {
            let released = [BY_DESCRIPTOR, polled(By::Descriptor, ECHILD)];
            let child = spawn_released_at_exit("read line");
            let dropped_pid = child.id();
            let mut dropped = Running::new(child);
            assert_eq!(tool::acts(), [OPENED, RUNNING], "new");
            let child = spawn_released_at_exit("read line; head -c 1048577 /dev/zero &");
            let pid = child.id();
            let mut stopping = Running::new(child);
            assert_eq!(tool::acts(), [OPENED, RUNNING], "new");
            dropped.feed("go\n");
            stopping.feed("go\n");
            await_release(dropped_pid);
            await_release(pid);
            for call in [libc::SYS_kill, libc::SYS_wait4] {
                forbid(call);
            }

            drop(dropped);
            assert_eq!(tool::acts(), released, "the drop");

            let error = stopping.run().expect_err("the run past its bound");
            assert_eq!(
                stop_record(&error),
                Some(Stopped {
                    pid,
                    bound: Bound::Stdout,
                    reaped: false,
                }),
                "{error}"
            );
            assert_eq!(tool::acts(), released, "the stop");
            drop(stopping);
            assert_eq!(tool::acts(), [], "the drop acted on a stopped tool");
        },
    );
}

/// A seccomp filter's error answer can return 0 for `pidfd_open`, and
/// descriptor 0 is the process's standard input. The runner refuses that
/// value before it owns a descriptor: the open fails with `InvalidData`,
/// descriptor 0 stays the open file it was, and the tool is stopped by
/// PID behind a wait.
#[test]
fn a_pidfd_open_answered_with_zero_is_refused_and_leaves_descriptor_zero_open() {
    exact_child::run(
        "bind::tool_tests::a_pidfd_open_answered_with_zero_is_refused_and_leaves_descriptor_zero_open",
        CHILD_DEADLINE,
        || {
            let zero = || std::fs::metadata("/proc/self/fd/0").map(|file| (file.dev(), file.ino()));
            let before = zero().expect("premise: descriptor 0 is open");
            let child = Reaped(spawn_sh("read line"));
            refuse(libc::SYS_pidfd_open, 0);
            let error = tool::pidfd(&child.0).expect_err("a `pidfd_open` that returns 0");
            assert_eq!(error.kind(), ErrorKind::InvalidData, "{error}");
            assert_eq!(error.raw_os_error(), None, "{error}");
            assert_eq!(tool::acts(), [UNOPENED], "the open's record");
            assert_eq!(
                zero().ok(),
                Some(before),
                "the refused open closed or replaced descriptor 0"
            );
            drop(child);

            let tool = spawn_sh("exec sleep 60");
            let pid = tool.id();
            let running = Running::new(tool);
            assert_eq!(tool::acts(), [UNOPENED, RUNNING], "new");
            drop(running);
            assert_eq!(tool::acts(), KILLED_AND_REAPED, "the drop");
            assert!(!is_child(pid), "the drop left {pid} unreaped");
            assert_eq!(
                zero().ok(),
                Some(before),
                "the runner closed or replaced descriptor 0"
            );
        },
    );
}

const EXITED: Act = polled(By::Pid, Found::Exited);
const KILLED_AND_REAPED: [Act; 4] = [UNOPENED, RUNNING, BY_PID, blocked(By::Pid, Found::Exited)];

#[test]
fn a_refused_descriptor_leaves_stop_and_the_drop_one_kill_by_pid_each_behind_a_wait() {
    exact_child::run(
        "bind::tool_tests::a_refused_descriptor_leaves_stop_and_the_drop_one_kill_by_pid_each_behind_a_wait",
        CHILD_DEADLINE,
        || {
            refuse(libc::SYS_pidfd_open, libc::ENOSYS);

            let past = spawn_sh("read line; head -c 1048577 /dev/zero; exec sleep 60");
            let pid = past.id();
            let mut stopping = Running::new(past);
            assert_eq!(tool::acts(), [UNOPENED, RUNNING], "new");
            stopping.feed("go\n");
            let error = stopping.run().expect_err("the run past its bound");
            assert_eq!(error.kind(), ErrorKind::FileTooLarge, "{error}");
            let stopped = tool::acts();
            // The open of the descriptor is refused again behind the kill, and the stop waits on
            // by PID until the exit.
            let [UNOPENED, RUNNING, BY_PID, UNOPENED, running @ .., EXITED] = &stopped[..] else {
                panic!("the stop: {stopped:?}");
            };
            assert!(
                running.iter().all(|act| *act == RUNNING),
                "the stop: {stopped:?}"
            );
            assert_eq!(
                stop_record(&error),
                Some(Stopped {
                    pid,
                    bound: Bound::Stdout,
                    reaped: true,
                }),
                "{error}"
            );
            assert!(!is_child(pid), "the stop left {pid} unreaped");
            drop(stopping);
            assert_eq!(tool::acts(), [], "the drop acted on a stopped tool");

            let held = spawn_sh("exec sleep 60");
            let pid = held.id();
            let held = Running::new(held);
            assert_eq!(tool::acts(), [UNOPENED, RUNNING], "new");
            drop(held);
            assert_eq!(
                tool::acts(),
                KILLED_AND_REAPED,
                "the drop of a runner never run"
            );
            assert!(!is_child(pid), "the drop left {pid} unreaped");

            let quiet = spawn_sh("exec <&- >&- 2>&-; exec sleep 60");
            let pid = quiet.id();
            let mut outlived = Running::new(quiet);
            assert_eq!(tool::acts(), [UNOPENED, RUNNING], "new");
            let refused = outlived
                .run()
                .expect_err("the run of a tool past its pipes");
            assert_eq!(refused.raw_os_error(), Some(libc::ENOSYS), "{refused}");
            // The wait for the exit fails on the refused open, and the run kills the tool by PID
            // behind a wait and waits on by PID until the exit, ahead of its answer.
            let ran = tool::acts();
            let [
                UNOPENED,
                RUNNING,
                UNOPENED,
                RUNNING,
                BY_PID,
                UNOPENED,
                running @ ..,
                EXITED,
            ] = &ran[..]
            else {
                panic!("the run of a tool past its pipes: {ran:?}");
            };
            assert!(
                running.iter().all(|act| *act == RUNNING),
                "the run of a tool past its pipes: {ran:?}"
            );
            assert!(!is_child(pid), "the run left {pid} unreaped");
            drop(outlived);
            assert_eq!(tool::acts(), [], "the drop acted on a tool the run settled");
        },
    );
}

/// A run that fails leaves no live tool to the drop, whose reap has no
/// bound: where the capture of its output fails and where its wait for
/// the exit fails, the run sends the tool its kill and awaits its reap
/// inside the cleanup bound, and answers the error it met first. The tool
/// here sleeps for a minute. A filter answers each `poll` of this thread
/// with `EPERM`, so the capture fails at its first `poll` with the tool
/// alive; the run answers that error with the tool reaped, inside the
/// cleanup bound, and the drop behind it neither signals nor waits.
#[test]
fn a_run_whose_capture_fails_kills_and_reaps_its_live_tool_ahead_of_its_answer() {
    exact_child::run(
        "bind::tool_tests::a_run_whose_capture_fails_kills_and_reaps_its_live_tool_ahead_of_its_answer",
        CHILD_DEADLINE,
        || {
            let child = spawn_sh("exec sleep 60");
            let pid = child.id();
            let mut running = Running::new(child);
            assert_eq!(tool::acts(), [OPENED, RUNNING], "new");
            running.feed("");
            refuse(libc::SYS_ppoll, libc::EPERM);
            let started = Instant::now();
            let error = running.run().expect_err("a run whose capture cannot poll");
            let took = started.elapsed();
            assert_eq!(error.raw_os_error(), Some(libc::EPERM), "{error}");
            let acts = tool::acts();
            assert!(!is_child(pid), "the run left {pid} unreaped: {acts:?}");
            assert!(
                acts.first() == Some(&BY_DESCRIPTOR) && reaped_through_descriptor(&acts[1..]),
                "one signal, then waits through the descriptor alone: {acts:?}"
            );
            assert!(took < LIMITS.cleanup, "the run took {took:?}");
            drop(running);
            assert_eq!(tool::acts(), [], "the drop acted on a tool the run settled");
        },
    );
}

/// A tool that still runs when the read of its standard output fails is
/// killed and reaped by that run, whose answer, the read's error, records
/// no tool for a caller to reap. Each tool here sleeps for a minute, and
/// the run reads a directory in the place of its output pipe, so the read
/// fails with `EISDIR` while the tool is alive; the kernel then lists the
/// tool as no child of this process, asked ahead of any wait of the case's
/// own. With a confirmed descriptor the run signals through it once and
/// reaps through it. Where no descriptor can be opened, the run signals by
/// PID once, behind a wait, and waits on by PID, without blocking, until a
/// wait returns the exit.
///
/// The case's hook ([`tool::hold_behind_signal`]) answers the run's first
/// wait behind its signal as a tool that still runs, whenever the kernel
/// ends the tool, so each run must wait again to reap it: a run that gave
/// the tool up behind one wait that does not block leaves it a child of
/// this process, and its waits end with no exit.
#[test]
fn a_run_whose_output_read_fails_kills_a_live_tool_and_reaps_it_by_descriptor_or_by_pid() {
    exact_child::run(
        "bind::tool_tests::a_run_whose_output_read_fails_kills_a_live_tool_and_reaps_it_by_descriptor_or_by_pid",
        CHILD_DEADLINE,
        || {
            let unread = |descriptor: &str| {
                let mut child = spawn_sh("exec sleep 60");
                let pid = child.id();
                let directory: OwnedFd = std::fs::File::open("/").expect("open /").into();
                child.stdout = Some(directory.into());
                let mut running = Running::new(child);
                let opened = tool::acts();
                running.feed("");
                tool::hold_behind_signal(1);
                let error =
                    (running.run()).expect_err("a run whose standard output cannot be read");
                assert_eq!(error.raw_os_error(), Some(libc::EISDIR), "{error}");
                let acts = tool::acts();
                assert!(
                    !is_child(pid),
                    "the run with {descriptor} left {pid} unreaped: {acts:?}"
                );
                drop(running);
                assert_eq!(tool::acts(), [], "the drop acted on a tool the run settled");
                (opened, acts)
            };

            let held = polled(By::Descriptor, Found::Running);
            let (opened, acts) = unread("a confirmed descriptor");
            assert_eq!(opened, [OPENED, RUNNING], "new");
            assert!(
                acts.starts_with(&[BY_DESCRIPTOR, held]) && reaped_through_descriptor(&acts[1..]),
                "the run with a confirmed descriptor: {acts:?}"
            );

            refuse(libc::SYS_pidfd_open, libc::ENOSYS);
            let (opened, acts) = unread("a refused descriptor");
            assert_eq!(opened, [UNOPENED, RUNNING], "new");
            let [
                UNOPENED,
                RUNNING,
                BY_PID,
                UNOPENED,
                RUNNING,
                running @ ..,
                EXITED,
            ] = &acts[..]
            else {
                panic!("the run with a refused descriptor: {acts:?}");
            };
            assert!(
                running.iter().all(|act| *act == RUNNING),
                "the run with a refused descriptor: {acts:?}"
            );
        },
    );
}

/// Behind a failed read of its standard output the run kills the tool and
/// waits for it in `poll` on its confirmed descriptor. Where that `poll`
/// fails with an error that is no interrupted call, the run waits on
/// through the descriptor, without blocking, until the exit: it reaps the
/// tool inside the cleanup bound, behind its one signal, and makes no wait
/// and no signal by PID while the confirmed descriptor stands. The case's
/// hooks answer the run's first wait behind its signal as a tool that
/// still runs and fail each `poll` behind that signal with `ENOMEM`, so a
/// run that gave the tool up at the failed `poll` leaves it a child of
/// this process.
#[test]
fn a_run_whose_output_read_fails_reaps_a_killed_tool_whose_descriptor_poll_fails() {
    exact_child::run(
        "bind::tool_tests::a_run_whose_output_read_fails_reaps_a_killed_tool_whose_descriptor_poll_fails",
        CHILD_DEADLINE,
        || {
            let mut child = spawn_sh("exec sleep 60");
            let pid = child.id();
            let directory: OwnedFd = std::fs::File::open("/").expect("open /").into();
            child.stdout = Some(directory.into());
            let mut running = Running::new(child);
            assert_eq!(tool::acts(), [OPENED, RUNNING], "new");
            running.feed("");
            tool::hold_behind_signal(1);
            tool::refuse_polls_behind_signal(Some(libc::ENOMEM));
            let started = Instant::now();
            let error = (running.run()).expect_err("a run whose standard output cannot be read");
            let took = started.elapsed();
            tool::refuse_polls_behind_signal(None);
            assert_eq!(error.raw_os_error(), Some(libc::EISDIR), "{error}");
            let acts = tool::acts();
            assert!(!is_child(pid), "the run left {pid} unreaped: {acts:?}");
            let held = polled(By::Descriptor, Found::Running);
            assert!(
                acts.starts_with(&[BY_DESCRIPTOR, held]) && reaped_through_descriptor(&acts[1..]),
                "one signal, then waits through the descriptor alone: {acts:?}"
            );
            assert!(took < LIMITS.cleanup, "the run took {took:?}");
            drop(running);
            assert_eq!(tool::acts(), [], "the drop acted on a tool the run settled");
        },
    );
}

/// Where the run waits on for a killed tool without blocking, it pauses
/// between two waits, and a pause that fails ends at once with no panic:
/// the run waits again, reads its bound behind every pause, and answers
/// the read's error inside the cleanup bound with the tool reaped. The
/// case's hooks answer the run's first four waits behind its signal as a
/// tool that still runs and fail each `poll` behind that signal with
/// `EPERM`, the pause's among them, so the run pauses at least three times
/// and each pause fails. A filter answers the two sleep calls of this
/// thread with `EPERM` as well, as a host's system call policy can: a
/// pause that slept through the standard library panics on that answer,
/// with the tool's handle taken from the runner.
#[test]
fn a_run_whose_output_read_fails_reaps_a_killed_tool_where_each_pause_between_its_waits_fails() {
    exact_child::run(
        "bind::tool_tests::a_run_whose_output_read_fails_reaps_a_killed_tool_where_each_pause_between_its_waits_fails",
        CHILD_DEADLINE,
        || {
            let mut child = spawn_sh("exec sleep 60");
            let pid = child.id();
            let directory: OwnedFd = std::fs::File::open("/").expect("open /").into();
            child.stdout = Some(directory.into());
            let mut running = Running::new(child);
            assert_eq!(tool::acts(), [OPENED, RUNNING], "new");
            running.feed("");
            tool::hold_behind_signal(4);
            tool::refuse_polls_behind_signal(Some(libc::EPERM));
            refuse(libc::SYS_clock_nanosleep, libc::EPERM);
            refuse(libc::SYS_nanosleep, libc::EPERM);
            let _counted = tool::pauses();
            let started = Instant::now();
            let error = (running.run()).expect_err("a run whose standard output cannot be read");
            let took = started.elapsed();
            tool::refuse_polls_behind_signal(None);
            assert_eq!(error.raw_os_error(), Some(libc::EISDIR), "{error}");
            let acts = tool::acts();
            assert!(!is_child(pid), "the run left {pid} unreaped: {acts:?}");
            let held = polled(By::Descriptor, Found::Running);
            assert!(
                acts.starts_with(&[BY_DESCRIPTOR, held, held, held, held])
                    && reaped_through_descriptor(&acts[1..]),
                "one signal, then waits through the descriptor alone, four of them held: {acts:?}"
            );
            // The first wait behind the signal stands ahead of the `poll` that fails, and a pause
            // stands between each two of the waits that follow it: one pause for each of those waits
            // that found the tool running.
            let paused = tool::pauses();
            assert_eq!(
                paused,
                acts.len() - 3,
                "the pauses between the waits of {acts:?}"
            );
            assert!(paused >= 3, "the run paused {paused} times");
            assert!(took < LIMITS.cleanup, "the run took {took:?}");
            drop(running);
            assert_eq!(tool::acts(), [], "the drop acted on a tool the run settled");
        },
    );
}

/// The kernel's wait for an interval, and for the instant of a run that
/// has one, is a `poll` with no descriptor repeated to its end, on no path
/// through the standard library's sleep. A filter answers the two sleep
/// calls of this thread with `EPERM`, as a host's system call policy can,
/// and a sleep through the standard library panics on that answer, here
/// with the run's tool started. Under the filter the wait lasts its
/// interval, and a listing run and a plain run with an instant each give
/// their tool its input no earlier than the instant and return its output.
#[test]
fn a_wait_and_a_run_with_an_instant_take_no_sleep_call_the_host_can_refuse() {
    exact_child::run(
        "bind::tool_tests::a_wait_and_a_run_with_an_instant_take_no_sleep_call_the_host_can_refuse",
        CHILD_DEADLINE,
        || {
            refuse(libc::SYS_clock_nanosleep, libc::EPERM);
            refuse(libc::SYS_nanosleep, libc::EPERM);
            let kernel = SysfsKernel;
            let wait = Duration::from_millis(60);
            let started = Instant::now();
            kernel.settle(wait);
            let settled = started.elapsed();
            assert!(settled >= wait, "the wait took {settled:?}");

            let stamp = [
                "-c",
                "IFS= read -r line; date +%s%N; printf '%s\\n' \"$line\"",
            ];
            let listing = |at: Instant| kernel.list_at("sh", &stamp, "neigh show\n", at);
            let plain = |at: Instant| kernel.run_at("sh", &stamp, "neigh show\n", at);
            let forms: [(&str, Run<'_>); 2] =
                [("a listing run", &listing), ("a plain run", &plain)];
            for (form, run) in forms {
                // The wall-clock sample precedes the monotonic baseline even if the thread pauses
                // between the readings.
                let system = SystemTime::now();
                let instant = Instant::now();
                let output = run(instant + wait).unwrap_or_else(|error| panic!("{form}: {error}"));
                let (received, line) = output.split_once('\n').expect("the stamp's line");
                let received = Duration::from_nanos(received.trim().parse().expect("a stamp"));
                let earliest = (system + wait)
                    .duration_since(UNIX_EPOCH)
                    .expect("the epoch");
                assert!(received >= earliest, "{form}: {received:?} < {earliest:?}");
                assert_eq!(line, "neigh show\n", "{form}");
            }
        },
    );
}

/// A wait whose `poll` fails ends there, ahead of its interval, and is no
/// loop to the interval's end. A filter answers each `poll` of this thread
/// with `EPERM`: the kernel's wait of three seconds returns at once, and a
/// listing run and a plain run with an instant three seconds ahead each
/// fail inside a second with an error that names the wait, with no input
/// given to the tool ahead of the instant and the tool finished.
#[test]
fn a_wait_whose_poll_fails_ends_ahead_of_its_interval_and_fails_a_run_with_an_instant() {
    exact_child::run(
        "bind::tool_tests::a_wait_whose_poll_fails_ends_ahead_of_its_interval_and_fails_a_run_with_an_instant",
        CHILD_DEADLINE,
        || {
            refuse(libc::SYS_ppoll, libc::EPERM);
            let kernel = SysfsKernel;
            let interval = Duration::from_secs(3);
            let brief = Duration::from_secs(1);
            let started = Instant::now();
            kernel.settle(interval);
            let settled = started.elapsed();
            assert!(settled < brief, "the wait went on for {settled:?}");

            let echo = ["-c", "cat; echo fed"];
            let listing = |at: Instant| kernel.list_at("sh", &echo, "neigh flush\n", at);
            let plain = |at: Instant| kernel.run_at("sh", &echo, "neigh flush\n", at);
            let forms: [(&str, Run<'_>); 2] =
                [("a listing run", &listing), ("a plain run", &plain)];
            for (form, run) in forms {
                let started = Instant::now();
                let error = run(started + interval).expect_err(form);
                let took = started.elapsed();
                assert_eq!(error.kind(), ErrorKind::Other, "{form}: {error}");
                assert!(
                    error.to_string().contains("ended ahead of it"),
                    "{form}: {error}"
                );
                assert!(took < brief, "{form} took {took:?}");
            }
        },
    );
}

/// A run with an instant starts its tool ahead of its wait, and the
/// runner counts the tool's deadline from that start. An instant that
/// lies the deadline or further ahead leaves the run no time: it is
/// refused as `InvalidInput` ahead of the wait, inside a few seconds, with
/// no input given to the tool and the tool finished, in a listing run and
/// in a plain run. A run whose instant lies inside the deadline gives its
/// tool the input.
#[test]
fn a_run_whose_instant_lies_its_tool_s_deadline_ahead_is_refused_ahead_of_its_wait() {
    exact_child::run(
        "bind::tool_tests::a_run_whose_instant_lies_its_tool_s_deadline_ahead_is_refused_ahead_of_its_wait",
        CHILD_DEADLINE,
        || {
            let kernel = SysfsKernel;
            let echo = ["-c", "cat; echo fed"];
            let listing = |at: Instant| kernel.list_at("sh", &echo, "neigh flush\n", at);
            let plain = |at: Instant| kernel.run_at("sh", &echo, "neigh flush\n", at);
            let forms: [(&str, Run<'_>); 2] =
                [("a listing run", &listing), ("a plain run", &plain)];
            for (form, run) in forms {
                let started = Instant::now();
                let error = run(started + LIMITS.total + Duration::from_secs(1)).expect_err(form);
                let took = started.elapsed();
                assert_eq!(error.kind(), ErrorKind::InvalidInput, "{form}: {error}");
                assert!(took < LIMITS.cleanup, "{form} took {took:?}");
                let inside = run(Instant::now() + Duration::from_millis(20));
                assert_eq!(
                    inside.map_err(|error| error.to_string()),
                    Ok("neigh flush\nfed\n".to_owned()),
                    "{form} with an instant inside the deadline"
                );
            }
        },
    );
}

/// A started listing run ends by an instant ahead of the 30 seconds its start gave it, where its caller sets one:
/// a plain listing run, a settled one whose first process its start started, and a settled one that starts each
/// process at its finish. Each tool here sleeps 20 seconds, and each run is stopped as `TimedOut` inside five. A
/// settled run that keeps its first process on the start's deadline, or its later processes, runs on. The fourth run
/// is a batch whose first process prints its listing at once and whose second, which the settled run starts to read
/// the listing again, sleeps; each later one prints it again. A run that gives the instant to its first process alone
/// sleeps on in the second and then returns the listing. A run whose programs end inside the instant prints its
/// listing, so the instant is no end by itself. An instant behind the one the start gave moves nothing.
#[test]
fn a_started_listing_run_ends_by_the_earlier_instant_its_caller_sets() {
    exact_child::run(
        "bind::tool_tests::a_started_listing_run_ends_by_the_earlier_instant_its_caller_sets",
        CHILD_DEADLINE,
        || {
            let kernel = SysfsKernel;
            let settled = |program: &str, args: &[&str]| {
                kernel.start_settled_listing(program, args, None).unwrap()
            };
            let plain = kernel.start_listing("sleep", &["20"], None).unwrap();
            let fixture = super::fixture::Fixture::new(512);
            let [first, second] = ["first", "second"].map(|ran| fixture.root.join(ran));
            let quick_once = format!(
                "if [ -e '{1}' ]; then exec cat; fi; \
                 if [ -e '{0}' ]; then : > '{1}'; exec sleep 20; fi; : > '{0}'; exec cat",
                first.display(),
                second.display()
            );
            let at_once = Duration::from_millis(100);
            let forms = [
                ("a plain listing run", plain, at_once),
                (
                    "a settled run of one process",
                    settled("sh", &["-c", "sleep 20", "-batch", "-"]),
                    at_once,
                ),
                (
                    "a settled run of a process a command",
                    settled("sleep", &[]),
                    at_once,
                ),
                (
                    "a settled run whose second process sleeps",
                    settled("sh", &["-c", &quick_once, "-batch", "-"]),
                    Duration::from_secs(2),
                ),
            ];
            for (form, mut run, ahead) in forms {
                let started = Instant::now();
                run.end_by(started + ahead);
                let error = run.feed("20\n").finish().expect_err(form);
                let took = started.elapsed();
                assert_eq!(error.kind(), ErrorKind::TimedOut, "{form}: {error}");
                assert!(took < LIMITS.cleanup, "{form} took {took:?}");
            }
            assert!(
                second.exists(),
                "premise: the quick process printed its listing and the second one started"
            );
            let mut inside = settled("sh", &["-c", "exec cat", "-batch", "-"]);
            inside.end_by(Instant::now() + LIMITS.total / 2);
            assert_eq!(inside.feed("20\n").finish().unwrap(), "20\n");
            let mut running = Running::new(spawn_sh("exit 0"));
            let given = running.deadline();
            running.end_by(given + Duration::from_secs(1));
            assert_eq!(running.deadline(), given);
        },
    );
}

/// A kernel whose start of a tool takes `starting` on its own clock, and
/// whose tool notes each input it is fed and prints that input.
struct SlowStart {
    clock: std::cell::Cell<Instant>,
    starting: Duration,
    fed: std::cell::RefCell<Vec<String>>,
}

/// A tool of [`SlowStart`], and the input it was fed.
struct Echo<'k>(&'k SlowStart, String);

impl super::host::Started for Echo<'_> {
    /// Has nothing to bound: no process runs, and the finish prints the input
    /// at once.
    fn end_by(&mut self, _deadline: Instant) {}

    fn feed<'s>(self: Box<Self>, input: &str) -> Box<dyn super::host::Fed + 's>
    where
        Self: 's,
    {
        self.0.fed.borrow_mut().push(input.to_owned());
        Box::new(Echo(self.0, input.to_owned()))
    }
}

impl super::host::Fed for Echo<'_> {
    fn finish(self: Box<Self>) -> std::io::Result<String> {
        Ok(self.1)
    }
}

impl Kernel for SlowStart {
    fn write(&self, _: &Path, _: &str) -> std::io::Result<()> {
        unreachable!("a run with an instant writes no file")
    }

    fn start<'k>(
        &'k self,
        _: &str,
        _: &[&str],
    ) -> std::io::Result<Box<dyn super::host::Started + 'k>> {
        self.clock.set(self.clock.get() + self.starting);
        Ok(Box::new(Echo(self, String::new())))
    }

    fn start_settled_listing<'k>(
        &'k self,
        _: &str,
        _: &[&str],
        _: Option<Box<super::host::Census<'k>>>,
    ) -> std::io::Result<Box<dyn super::host::Started + 'k>> {
        unreachable!(
            "Kernel::start_settled_listing: a run with an instant is no settled listing run"
        )
    }

    fn solicit(&self, _: &str, _: std::net::Ipv4Addr) -> std::io::Result<()> {
        unreachable!("a run with an instant solicits no neighbor")
    }

    fn settle(&self, interval: Duration) {
        self.clock.set(self.clock.get() + interval);
    }

    fn now(&self) -> Instant {
        self.clock.get()
    }

    fn open_group(&self, _: &Path) -> std::io::Result<File> {
        unreachable!("a run with an instant opens no group")
    }

    fn group_status(&self, _: &File) -> std::io::Result<u32> {
        unreachable!("a run with an instant queries no group")
    }

    fn open_device(&self, _: &Path, _: bool) -> std::io::Result<File> {
        unreachable!("a run with an instant opens no device")
    }

    fn device_geometry(&self, _: &File) -> std::io::Result<(u32, u64)> {
        unreachable!("a run with an instant reads no geometry")
    }

    fn block_size(&self, _: &File) -> std::io::Result<u32> {
        unreachable!("a run with an instant reads no block size")
    }

    fn set_block_size(&self, _: &File, _: u32) -> std::io::Result<()> {
        unreachable!("a run with an instant sets no block size")
    }

    fn sync_device(&self, _: &File) -> std::io::Result<()> {
        unreachable!("a run with an instant syncs no device")
    }
}

/// A run with an instant counts its tool's deadline from the clock as it
/// reads ahead of the tool's start. The runner counts a tool's deadline
/// from its start, and a start takes time: here two seconds of the
/// kernel's clock. An instant that lies the whole deadline behind the
/// reading ahead of the start leaves the run no time: the run is refused
/// as `InvalidInput`, and its tool read an empty input and nothing else.
/// A guard that read the clock behind the start would find that instant
/// two seconds inside the deadline, wait for it and feed the tool its
/// commands. An instant one millisecond nearer is inside the deadline:
/// the tool is fed the commands, no earlier than the instant.
#[test]
fn a_run_whose_instant_lies_the_deadline_behind_the_clock_ahead_of_its_start_gets_no_input() {
    let commands = "neigh flush dev ens6 \n";
    for listing in [true, false] {
        let run = |behind: Duration| {
            let kernel = SlowStart {
                clock: std::cell::Cell::new(Instant::now()),
                starting: Duration::from_secs(2),
                fed: std::cell::RefCell::default(),
            };
            let at = kernel.now() + behind;
            let answer = match listing {
                true => kernel.list_at("ip", &["-batch", "-"], commands, at),
                false => kernel.run_at("ip", &["-batch", "-"], commands, at),
            };
            let fed_by = kernel.now() >= at;
            (
                answer.map_err(|error| error.kind()),
                kernel.fed.take(),
                fed_by,
            )
        };
        assert_eq!(
            run(LIMITS.total),
            (Err(ErrorKind::InvalidInput), vec![String::new()], false),
            "an instant at the deadline, listing run {listing}: (the answer, what the tool was \
             fed, whether the clock reached the instant)"
        );
        assert_eq!(
            run(LIMITS.total - Duration::from_millis(1)),
            (Ok(commands.to_owned()), vec![commands.to_owned()], true),
            "an instant inside the deadline, listing run {listing}: (the answer, what the tool \
             was fed, whether the clock reached the instant)"
        );
    }
}

/// The run's wait for a tool's exit pauses where the tool's descriptor
/// reads as exited and a wait still finds the tool, as for a traced tool
/// whose tracer holds its status, and waits again behind each pause. The
/// tool here writes past its standard-output bound and is stopped; the
/// case's hook answers the stop's first five waits behind its signal as a
/// tool that still runs, with every `poll` the kernel's. The stop's wait
/// in `poll` finds the descriptor readable and the tool running twice over
/// two waits each, pauses once behind each of the two, and reaps the tool
/// at its sixth wait: the case reads both pauses.
#[test]
fn a_wait_for_an_exit_pauses_where_the_descriptor_reads_as_exited_and_a_wait_finds_the_tool() {
    exact_child::run(
        "bind::tool_tests::a_wait_for_an_exit_pauses_where_the_descriptor_reads_as_exited_and_a_wait_finds_the_tool",
        CHILD_DEADLINE,
        || {
            let past = spawn_sh("head -c 1048577 /dev/zero; exec sleep 60");
            let pid = past.id();
            let mut stopping = Running::new(past);
            assert_eq!(tool::acts(), [OPENED, RUNNING], "new");
            stopping.feed("");
            tool::hold_behind_signal(5);
            let _counted = tool::pauses();
            let error = stopping.run().expect_err("the run past its bound");
            let held = polled(By::Descriptor, Found::Running);
            let mut waits = vec![BY_DESCRIPTOR];
            waits.extend([held; 5]);
            waits.push(polled(By::Descriptor, Found::Exited));
            assert_eq!(
                (tool::acts(), tool::pauses()),
                (waits, 2),
                "(the stop's signal and waits, its pauses)"
            );
            assert_eq!(
                stop_record(&error),
                Some(Stopped {
                    pid,
                    bound: Bound::Stdout,
                    reaped: true,
                }),
                "{error}"
            );
        },
    );
}

/// The run's wait for a tool's exit pauses between two waits where the
/// tool's descriptor reads as exited and a wait still finds the tool, as
/// for a traced tool whose tracer holds its status. A pause that fails
/// ends that wait with its error: the wait does not go on as a loop with
/// no pause between its waits. The tool here writes past its
/// standard-output bound and is stopped; the case's hooks answer the
/// stop's waits behind its signal as a tool that still runs and fail the
/// pause between them with `EPERM`. The stop's wait in `poll` ends at that
/// pause, behind two waits, and the stop waits on with no `poll` on the
/// tool's descriptor, one wait a pause, until the hook lets a wait find
/// the exit: it records the tool as reaped. A wait that went on in `poll`
/// behind the pause that failed would take two waits a pause.
#[test]
fn a_wait_for_a_tool_s_exit_ends_with_the_error_of_a_pause_that_fails() {
    exact_child::run(
        "bind::tool_tests::a_wait_for_a_tool_s_exit_ends_with_the_error_of_a_pause_that_fails",
        CHILD_DEADLINE,
        || {
            let past = spawn_sh("head -c 1048577 /dev/zero; exec sleep 60");
            let pid = past.id();
            let mut stopping = Running::new(past);
            assert_eq!(tool::acts(), [OPENED, RUNNING], "new");
            stopping.feed("");
            tool::hold_behind_signal(8);
            tool::refuse_pauses_behind_signal(Some(libc::EPERM));
            let _counted = tool::pauses();
            let error = stopping.run().expect_err("the run past its bound");
            tool::refuse_pauses_behind_signal(None);
            tool::hold_behind_signal(0);
            let held = polled(By::Descriptor, Found::Running);
            let mut waits = vec![BY_DESCRIPTOR];
            waits.extend([held; 8]);
            waits.push(polled(By::Descriptor, Found::Exited));
            assert_eq!(
                (tool::acts(), tool::pauses()),
                (waits, 7),
                "(the stop's signal and waits, its pauses): two waits ahead of the first pause, then \
                 one wait a pause"
            );
            assert_eq!(
                stop_record(&error),
                Some(Stopped {
                    pid,
                    bound: Bound::Stdout,
                    reaped: true,
                }),
                "{error}"
            );
            assert!(!is_child(pid), "the stop left {pid} unreaped");
        },
    );
}

/// The wait for a tool's exit reads its deadline behind a wait, so a
/// status that arrives inside its last pause, with the deadline passing in
/// that pause, is returned and the tool is not given up. The tool here
/// writes past its standard-output bound and is stopped; the case's hooks
/// answer the stop's first two waits behind its signal as a tool that
/// still runs, and lengthen the pause behind them past the cleanup bound.
/// The wait behind that pause finds the exit, and the stop records the
/// tool as reaped.
#[test]
fn a_status_that_arrives_inside_the_last_pause_of_a_wait_for_an_exit_is_taken() {
    exact_child::run(
        "bind::tool_tests::a_status_that_arrives_inside_the_last_pause_of_a_wait_for_an_exit_is_taken",
        CHILD_DEADLINE,
        || {
            let past = spawn_sh("head -c 1048577 /dev/zero; exec sleep 60");
            let pid = past.id();
            let mut stopping = Running::new(past);
            assert_eq!(tool::acts(), [OPENED, RUNNING], "new");
            stopping.feed("");
            tool::hold_behind_signal(2);
            let longer = LIMITS.cleanup + Duration::from_millis(200);
            tool::lengthen_pauses_behind_signal(Some(longer));
            let _counted = tool::pauses();
            let error = stopping.run().expect_err("the run past its bound");
            tool::lengthen_pauses_behind_signal(None);
            let held = polled(By::Descriptor, Found::Running);
            let exited = polled(By::Descriptor, Found::Exited);
            assert_eq!(
                (tool::acts(), tool::pauses()),
                (vec![BY_DESCRIPTOR, held, held, exited], 1),
                "(the stop's signal and waits, its pauses)"
            );
            assert_eq!(
                stop_record(&error),
                Some(Stopped {
                    pid,
                    bound: Bound::Stdout,
                    reaped: true,
                }),
                "{error}"
            );
            assert!(!is_child(pid), "the stop left {pid} unreaped");
        },
    );
}

/// The run's wait for a tool's exit gives the tool up at its deadline only
/// behind one more wait, and takes what that wait finds: a tool that ended
/// ahead of its deadline, while the runner's thread was held between a
/// wait and the reading of the clock, gives the run its own result. The
/// tool here reads its fed line and ends, and the run's deadline is an
/// instant behind that end, so the wait's first reading of the clock finds
/// the deadline passed. The case's hook answers the run's first wait as a
/// tool that still runs, as a wait made ahead of the tool's end does; the
/// drop of a second runner sends the signal the hook counts from, and its
/// wait, which blocks, takes none of the count. The case holds the tool's
/// output pipes itself, so the capture ends with no reading of the deadline.
/// The run returns the tool's empty output behind the held wait and one
/// wait that found the exit, with no signal. A wait that returned at the
/// passed deadline with no further wait refuses this run as past its
/// deadline, and so does one that makes the further wait and drops its
/// status. A stall of this thread at any place only moves the reading
/// further behind the deadline, so the case rests on no schedule.
#[test]
fn a_tool_that_ended_ahead_of_its_deadline_gives_the_run_its_output_behind_a_wait_held_past_it() {
    exact_child::run(
        "bind::tool_tests::a_tool_that_ended_ahead_of_its_deadline_gives_the_run_its_output_behind_a_wait_held_past_it",
        CHILD_DEADLINE,
        || {
            let mut child = spawn_sh("read line");
            let pid = child.id();
            let _unread = (child.stdout.take(), child.stderr.take());
            let mut running = Running::new(child);
            assert_eq!(tool::acts(), [OPENED, RUNNING], "new");
            running.feed("go\n");
            await_state(pid, None, 'Z');
            tool::hold_behind_signal(1);
            drop(Running::new(spawn_sh("exec sleep 60")));
            assert_eq!(
                tool::acts(),
                [
                    OPENED,
                    RUNNING,
                    BY_DESCRIPTOR,
                    blocked(By::Descriptor, Found::Exited)
                ],
                "premise: the second runner's drop sends the signal and holds no wait"
            );
            let mut running = running.ending_by(Instant::now());
            let output = running
                .run()
                .map_err(|error| (error.kind(), error.to_string()));
            assert_eq!(output, Ok(String::new()), "the run's answer");
            assert_eq!(
                tool::acts(),
                [
                    polled(By::Descriptor, Found::Running),
                    polled(By::Descriptor, Found::Exited)
                ],
                "the run's waits: the held one, and the one behind the passed deadline"
            );
            assert!(!is_child(pid), "the run left {pid} unreaped");
        },
    );
}

/// The stop's wait in `poll` for a killed tool's reap gives the tool up at
/// the cleanup bound only behind one more wait, and records the reap that
/// wait makes. The tool here reads its fed line and ends, and the run's
/// deadline is an instant behind that end. The case puts the read end of a
/// pipe of its own in the place of the tool's standard output and holds
/// the write end through the run, so the capture's last pass, behind its
/// first reading of the clock, finds that pipe open and stops the run, and
/// the stop's signal goes to a tool
/// that has ended. The case's hooks answer the stop's first wait behind
/// that signal as a tool that still runs, and return it 200 ms behind the
/// cleanup bound: the runner's thread is held between that wait and its
/// reading of the clock until the bound has passed. The stop records the
/// tool as reaped, behind its signal, the held wait and one wait that
/// found the exit, and the tool is no child of this process any more. A
/// wait that returned at the passed bound with no further wait records
/// the reap as incomplete and leaves the ended tool unreaped. The case
/// reads as its premise that the run took the cleanup bound at the least:
/// behind a held wait that returned at once, the wait in `poll` finds the
/// exit inside the bound, whatever follows the bound's passing. A stall of
/// this thread at any place only lengthens the hold, so the case rests on
/// no schedule.
#[test]
fn a_tool_that_ended_ahead_of_the_cleanup_bound_is_reaped_behind_a_wait_in_poll_held_past_it() {
    exact_child::run(
        "bind::tool_tests::a_tool_that_ended_ahead_of_the_cleanup_bound_is_reaped_behind_a_wait_in_poll_held_past_it",
        CHILD_DEADLINE,
        || {
            let mut child = spawn_sh("read line");
            let pid = child.id();
            let (open, _held) = std::io::pipe().expect("a pipe");
            child.stdout = Some(OwnedFd::from(open).into());
            let mut running = Running::new(child);
            assert_eq!(tool::acts(), [OPENED, RUNNING], "new");
            running.feed("go\n");
            await_state(pid, None, 'Z');
            tool::hold_behind_signal(1);
            tool::lengthen_last_held_wait(Some(LIMITS.cleanup + Duration::from_millis(200)));
            let mut running = running.ending_by(Instant::now());
            let started = Instant::now();
            let error = running.run().expect_err("the run past its deadline");
            let took = started.elapsed();
            tool::lengthen_last_held_wait(None);
            assert!(
                took >= LIMITS.cleanup,
                "premise: the held wait returns behind the cleanup bound; the run took {took:?}"
            );
            assert_eq!(
                stop_record(&error),
                Some(Stopped {
                    pid,
                    bound: Bound::Deadline,
                    reaped: true,
                }),
                "{error}"
            );
            assert_eq!(
                tool::acts(),
                [
                    BY_DESCRIPTOR,
                    polled(By::Descriptor, Found::Running),
                    polled(By::Descriptor, Found::Exited)
                ],
                "the stop's signal, its held wait and the wait behind the passed bound"
            );
            assert!(!is_child(pid), "the stop left {pid} unreaped");
        },
    );
}

/// The stop's waits that do not block, for a tool it killed by PID, give
/// the tool up at the cleanup bound only behind one more wait by PID, and
/// record the reap that wait makes. The tool here sleeps for a minute
/// under a deadline that has passed, with `pidfd_open` refused, so the
/// capture stops the run, the stop kills the tool by PID and waits for it
/// with no `poll`. The case's hooks answer the stop's first two waits
/// behind that signal as a tool that still runs, the wait of the refused
/// retry and the first of the waits that do not block, and return the
/// second 200 ms behind the cleanup bound: the runner's thread is held
/// between that wait and its reading of the clock until the bound has
/// passed, and the kernel ends the killed tool inside the hold. The stop
/// records the tool as reaped by one more wait by PID, and the tool is no
/// child of this process any more. Waits that ended at the passed bound
/// with no further wait record the reap as incomplete, also where the
/// wait in `poll` makes its further wait. The case reads as its premise
/// that the run took the cleanup bound at the least: behind a held wait
/// that returned at once, a wait inside the bound finds the exit. A stall
/// of this thread at any place only lengthens the hold, so the case rests
/// on no schedule of it: it rests on the kernel's end of a killed tool
/// inside the hold, as each case here that requires a reap behind a kill
/// does.
#[test]
fn a_tool_killed_by_pid_that_ended_ahead_of_the_cleanup_bound_is_reaped_behind_a_held_wait() {
    exact_child::run(
        "bind::tool_tests::a_tool_killed_by_pid_that_ended_ahead_of_the_cleanup_bound_is_reaped_behind_a_held_wait",
        CHILD_DEADLINE,
        || {
            refuse(libc::SYS_pidfd_open, libc::ENOSYS);
            let child = spawn_sh("exec sleep 60");
            let pid = child.id();
            let running = Running::new(child);
            assert_eq!(tool::acts(), [UNOPENED, RUNNING], "new");
            tool::hold_behind_signal(2);
            tool::lengthen_last_held_wait(Some(LIMITS.cleanup + Duration::from_millis(200)));
            let mut running = running.ending_by(Instant::now());
            let started = Instant::now();
            let error = running.run().expect_err("the run past its deadline");
            let took = started.elapsed();
            tool::lengthen_last_held_wait(None);
            assert!(
                took >= LIMITS.cleanup,
                "premise: the held wait returns behind the cleanup bound; the run took {took:?}"
            );
            assert_eq!(
                stop_record(&error),
                Some(Stopped {
                    pid,
                    bound: Bound::Deadline,
                    reaped: true,
                }),
                "{error}"
            );
            assert_eq!(
                tool::acts(),
                [
                    UNOPENED, RUNNING, BY_PID, UNOPENED, RUNNING, RUNNING, EXITED
                ],
                "the stop: its kill by PID behind a wait, the refused retry's held wait, the held wait \
                 with no `poll`, and the wait behind the passed bound"
            );
            assert!(!is_child(pid), "the stop left {pid} unreaped");
        },
    );
}

/// The cleanup bound still ends the stop's waits: a tool that the wait
/// behind the passed bound finds running is given up, and its reap is
/// recorded as incomplete. The tool, its deadline and the refused
/// `pidfd_open` are those of the case above. The case's hooks answer the
/// stop's first four waits behind its signal as a tool that still runs,
/// and lengthen each pause between two waits past the cleanup bound, so
/// the bound passes in the first pause and the hook answers each wait the
/// stop makes inside the bound and at once behind it. The stop records the
/// tool as killed with its reap incomplete, no wait of its log found an
/// exit, and the tool is still a child of this process. Waits that went on
/// behind the passed bound until the tool's end reap the tool once the
/// hook's count is spent, and record it as reaped.
#[test]
fn a_tool_that_the_wait_behind_the_cleanup_bound_finds_running_is_left_with_its_reap_incomplete() {
    exact_child::run(
        "bind::tool_tests::a_tool_that_the_wait_behind_the_cleanup_bound_finds_running_is_left_with_its_reap_incomplete",
        CHILD_DEADLINE,
        || {
            refuse(libc::SYS_pidfd_open, libc::ENOSYS);
            let child = spawn_sh("exec sleep 60");
            let pid = child.id();
            let running = Running::new(child);
            assert_eq!(tool::acts(), [UNOPENED, RUNNING], "new");
            tool::hold_behind_signal(4);
            tool::lengthen_pauses_behind_signal(Some(LIMITS.cleanup + Duration::from_millis(200)));
            let mut running = running.ending_by(Instant::now());
            let error = running.run().expect_err("the run past its deadline");
            tool::lengthen_pauses_behind_signal(None);
            assert_eq!(
                stop_record(&error),
                Some(Stopped {
                    pid,
                    bound: Bound::Deadline,
                    reaped: false,
                }),
                "{error}"
            );
            let text = error.to_string();
            assert!(
                text.ends_with("killed, its reap incomplete; its host effect is unknown"),
                "{text}"
            );
            let acts = tool::acts();
            let exit = |act: &Act| {
                matches!(
                    act,
                    Act::Wait {
                        found: Found::Exited,
                        ..
                    }
                )
            };
            assert!(!acts.iter().any(exit), "a wait found an exit: {acts:?}");
            assert!(is_child(pid), "a wait outside the log reaped {pid}");
        },
    );
}

/// The run's wait for a tool's exit returns the error of the wait it makes
/// behind a deadline that has passed, as it returns each other wait's: the
/// run answers that error in the deadline's place, and the tool gets no
/// signal. The tool, the held wait, the second runner and the deadline are
/// those of the case of the run's own wait above. Behind the second
/// runner's drop a filter answers each wait through a descriptor on this
/// thread with `EINVAL`, so the one wait behind the passed deadline fails.
/// The run returns `EINVAL` behind the held wait and the wait that failed,
/// with no signal, and the tool is still a child of this process. A wait
/// that answered a failed further wait as a tool that still runs refuses
/// this run as past its deadline, with an error that carries no OS code.
#[test]
fn a_wait_behind_a_passed_deadline_that_fails_ends_the_run_with_its_error_and_no_signal() {
    exact_child::run(
        "bind::tool_tests::a_wait_behind_a_passed_deadline_that_fails_ends_the_run_with_its_error_and_no_signal",
        CHILD_DEADLINE,
        || {
            let mut child = spawn_sh("read line");
            let pid = child.id();
            let _unread = (child.stdout.take(), child.stderr.take());
            let mut running = Running::new(child);
            assert_eq!(tool::acts(), [OPENED, RUNNING], "new");
            running.feed("go\n");
            await_state(pid, None, 'Z');
            tool::hold_behind_signal(1);
            drop(Running::new(spawn_sh("exec sleep 60")));
            assert_eq!(
                tool::acts(),
                [
                    OPENED,
                    RUNNING,
                    BY_DESCRIPTOR,
                    blocked(By::Descriptor, Found::Exited)
                ],
                "premise: the second runner's drop sends the signal and holds no wait"
            );
            refuse_first(libc::SYS_waitid, libc::P_PIDFD, libc::EINVAL);
            let mut running = running.ending_by(Instant::now());
            let error = running.run().expect_err("the run whose last wait fails");
            assert_eq!(error.raw_os_error(), Some(libc::EINVAL), "{error}");
            assert_eq!(
                tool::acts(),
                [
                    polled(By::Descriptor, Found::Running),
                    polled(By::Descriptor, EINVAL)
                ],
                "the run's waits: the held one, and the one behind the passed deadline, which failed"
            );
            assert!(is_child(pid), "a wait reaped {pid}");
        },
    );
}

/// The capture of a tool's output gives the run up at its deadline only
/// behind one last pass over the two output pipes, and takes what that
/// pass finds: a tool that wrote its output and ended ahead of a deadline
/// that the capture's first reading of the clock finds passed gives the
/// run its own result. Each tool
/// here reads its fed line, writes and ends, and the run's deadline is an
/// instant behind that end, so the capture makes no turn ahead of its
/// first reading of the clock, which
/// finds the deadline passed with every byte and each stream's end unread
/// in the pipes. The case below holds the pass's place behind a reading
/// for a deadline that lies ahead at the run's start. The first tool
/// writes the count of bytes its fed line names: 20,000, or what its
/// output pipe holds where that is less ([`room`]), since nothing reads
/// that pipe until the tool has ended. The run returns them behind
/// one wait, which found the exit, and the tool is no child of this
/// process any more. A capture that stopped at the passed deadline with
/// no pass refuses this run as past its deadline, and so does a pass of
/// one read of each pipe, which leaves bytes or the stream's end unread,
/// whatever the pipe holds. Where the pipe holds the 20,000 bytes, as a
/// pipe of the kernel's default size does, three reads take them, with
/// the stream's end in a fourth, and the case rejects a pass of two reads
/// of each pipe as well. Where it holds less, fewer reads take them, and
/// where it holds 8,192 bytes or fewer, the size of one read, one read
/// takes them and a second the stream's end, so there a pass of two
/// reads passes the case. The second tool writes a line to its standard error and exits
/// 3: the run fails with that line, as a failed tool's run does ahead of
/// its deadline. The third run is the first again behind a filter that
/// fails each `ppoll` of this thread with `EPERM`: a pass that went
/// through `poll` fails that run with the filter's error. A stall of this
/// thread at any place only moves the reading further behind the
/// deadline, so the case rests on no schedule.
#[test]
fn a_tool_that_wrote_and_ended_ahead_of_its_deadline_gives_the_run_its_result_behind_a_capture_held_past_it()
 {
    exact_child::run(
        "bind::tool_tests::a_tool_that_wrote_and_ended_ahead_of_its_deadline_gives_the_run_its_result_behind_a_capture_held_past_it",
        CHILD_DEADLINE,
        || {
            let held_past = |script: &str, unpolled: bool| {
                let child = spawn_sh(script);
                let pid = child.id();
                let count = room(&child);
                let mut running = Running::new(child);
                running.feed(&format!("{count}\n"));
                await_state(pid, None, 'Z');
                let _new = tool::acts();
                if unpolled {
                    refuse(libc::SYS_ppoll, libc::EPERM);
                }
                let mut running = running.ending_by(Instant::now());
                let answer = running
                    .run()
                    .map(|output| (output.len(), output.bytes().all(|byte| byte == 0)))
                    .map_err(|error| (error.kind(), error.to_string()));
                (answer, tool::acts(), is_child(pid), count)
            };
            let exit = [polled(By::Descriptor, Found::Exited)];
            let wrote = "read count; head -c \"$count\" /dev/zero";
            let (answer, acts, unreaped, count) = held_past(wrote, false);
            assert_eq!(answer, Ok((count, true)), "the run's answer");
            assert_eq!(acts, exit, "the run's one wait, which found the exit");
            assert!(!unreaped, "the run left its tool unreaped");
            let (answer, acts, unreaped, _) =
                held_past("read line; echo refused >&2; exit 3", false);
            assert_eq!(
                answer,
                Err((ErrorKind::Other, "refused\n".to_owned())),
                "the answer of the run whose tool failed"
            );
            assert_eq!(
                acts, exit,
                "the failed tool's one wait, which found the exit"
            );
            assert!(!unreaped, "the run left its failed tool unreaped");
            let (answer, acts, unreaped, count) = held_past(wrote, true);
            assert_eq!(
                answer,
                Ok((count, true)),
                "the run's answer with no `ppoll`"
            );
            assert_eq!(acts, exit, "the run's one wait with no `ppoll`");
            assert!(!unreaped, "the run with no `ppoll` left its tool unreaped");
        },
    );
}

/// The capture's last pass stands behind the reading of the clock that
/// found the deadline reached, and one look ahead of that reading does not
/// stand for it. The tool here reads its fed line, writes the count of
/// bytes that line names and ends, under a deadline that lies five
/// seconds ahead at the run's start: 20,000 bytes, or what its output
/// pipe holds where that is less ([`room`]), since the listener keeps
/// every byte unread until the tool has ended.
/// A listener holds the capture's first read of standard output, which a
/// turn makes ahead of the deadline, until the tool has ended and the
/// deadline has passed, and then answers that read as one that would
/// block: the runner's thread is held between a turn's drains and the
/// reading of the clock behind them, with every byte and the stream's end
/// unread in the pipe. The run returns the tool's whole output behind one
/// wait, which found the exit, and the tool is no child of this process
/// any more. A capture that stopped at the passed deadline with no pass
/// refuses this run as past its deadline, and so does one that drains the
/// pipes at the head of each turn and reads the clock behind that drain:
/// each of the two stops the run with the held read's bytes unread,
/// whatever their count, so the case rejects both on a pipe that holds
/// less than the 20,000 bytes as well.
/// A form with two looks ahead of the reading passes the case, since no
/// call shows where the clock is read. The case reads as its premise that
/// the held read stood ahead of the deadline: a stall of this thread of
/// five seconds ahead of that read fails the premise, and a stall at any
/// other place only moves the reading further behind the deadline.
#[test]
fn a_tool_that_ended_in_a_hold_behind_a_turn_s_read_gives_the_run_its_output_at_the_last_pass() {
    exact_child::run(
        "bind::tool_tests::a_tool_that_ended_in_a_hold_behind_a_turn_s_read_gives_the_run_its_output_at_the_last_pass",
        CHILD_DEADLINE,
        || {
            let child = spawn_sh("read count; head -c \"$count\" /dev/zero");
            let pid = child.id();
            let count = room(&child);
            let output = child.stdout.as_ref().map(AsRawFd::as_raw_fd);
            let output = output.and_then(|output| u32::try_from(output).ok());
            let output = output.expect("the tool's standard output");
            let mut running = Running::new(child);
            running.feed(&format!("{count}\n"));
            let deadline = Instant::now() + Duration::from_secs(5);
            // Whether the capture's first read of standard output came ahead of the deadline.
            let mut ahead = None;
            let (answer, acts) = answered(
                &statements(
                    libc::SYS_read,
                    Some((0, output)),
                    libc::SECCOMP_RET_USER_NOTIF,
                ),
                move || {
                    let mut running = running.ending_by(deadline);
                    let answer = running
                        .run()
                        .map(|output| (output.len(), output.bytes().all(|byte| byte == 0)))
                        .map_err(|error| (error.kind(), error.to_string()));
                    (answer, tool::acts())
                },
                |_| {
                    if ahead.is_some() {
                        return None;
                    }
                    ahead = Some(Instant::now() < deadline);
                    if ahead == Some(false) {
                        return None;
                    }
                    await_state(pid, None, 'Z');
                    let left = deadline.saturating_duration_since(Instant::now());
                    tool::idle(left).expect("premise: the listener waits the deadline out");
                    Some(Err(libc::EAGAIN))
                },
            );
            assert_eq!(
                ahead,
                Some(true),
                "premise: the capture's first read of standard output stood ahead of the deadline"
            );
            assert_eq!(answer, Ok((count, true)), "the run's answer");
            assert_eq!(
                acts,
                [polled(By::Descriptor, Found::Exited)],
                "the run's one wait, which found the exit"
            );
            assert!(!is_child(pid), "the run left {pid} unreaped");
        },
    );
}

/// A tool whose output pipe stands open at the capture's last pass is
/// still stopped for its deadline, with the record and the words of a
/// stop: the pass ends the capture with what it took only where it left
/// every pipe closed. The tool here reads its fed line, writes a line and
/// sleeps for a minute with its pipes open, under a deadline that has
/// passed. The pass takes the line, and its next read would block, so the
/// capture stops the run: the run's first act is the stop's signal, and
/// the stop records the deadline and the tool's reap. A pass that
/// returned what it took with a pipe open sends this run on to its wait
/// for the exit, whose waits then stand ahead of that signal.
#[test]
fn a_tool_whose_output_pipe_stands_open_at_the_capture_s_last_pass_is_stopped_at_its_deadline() {
    exact_child::run(
        "bind::tool_tests::a_tool_whose_output_pipe_stands_open_at_the_capture_s_last_pass_is_stopped_at_its_deadline",
        CHILD_DEADLINE,
        || {
            let child = spawn_sh("read line; echo part; exec sleep 60");
            let pid = child.id();
            let mut running = Running::new(child);
            running.feed("go\n");
            await_state(pid, Some("sleep"), 'S');
            let _new = tool::acts();
            let mut running = running.ending_by(Instant::now());
            let error = running.run().expect_err("the run past its deadline");
            assert_eq!(error.kind(), ErrorKind::TimedOut, "{error}");
            assert_eq!(
                stop_record(&error),
                Some(Stopped {
                    pid,
                    bound: Bound::Deadline,
                    reaped: true,
                }),
                "{error}"
            );
            assert_eq!(
                error.to_string(),
                format!(
                    "tool {pid} passed its deadline: killed and reaped; its host effect is unknown"
                )
            );
            let acts = tool::acts();
            assert!(
                acts.first() == Some(&BY_DESCRIPTOR) && reaped_through_descriptor(&acts[1..]),
                "the capture stops the run, so the stop's signal stands ahead of each wait: {acts:?}"
            );
            assert!(!is_child(pid), "the stop left {pid} unreaped");
        },
    );
}

/// What the capture's last pass finds is honored as at every other turn:
/// a stream past its byte bound stops the run for that bound, and a failed
/// read of standard output ends the run with the read's error. Both runs
/// stand under a deadline that has passed. The first tool reads its fed
/// line, writes 2,000 bytes and ends, under a standard-output bound of
/// 1,000 bytes: the stop records that bound and the reap of the ended
/// tool. The second tool sleeps for a minute, and the run reads a
/// directory in the place of its output pipe, whose read answers
/// `EISDIR`: the run answers that error with the tool killed and reaped.
/// The third tool reads its fed line, writes a line of eight bytes to its
/// standard error and exits 3, under a standard-output bound of 4 bytes:
/// the run fails with the whole line, since the pass holds standard error
/// to that stream's own bound. The case reads its three runs ahead of its
/// first assertion. A pass that dropped what a read of it returned stops
/// the first two runs for the deadline, as a capture with no pass does,
/// and a pass that read standard error under the run's bound of standard
/// output stops the third for a bound.
#[test]
fn a_bound_passed_and_a_read_that_fails_in_the_capture_s_last_pass_end_the_run_as_at_each_turn() {
    exact_child::run(
        "bind::tool_tests::a_bound_passed_and_a_read_that_fails_in_the_capture_s_last_pass_end_the_run_as_at_each_turn",
        CHILD_DEADLINE,
        || {
            let child = spawn_sh("read line; head -c 2000 /dev/zero");
            let wrote = child.id();
            let mut running = Running::new(child);
            running.feed("go\n");
            await_state(wrote, None, 'Z');
            let mut running = running.within(1000).ending_by(Instant::now());
            let bounded = running.run().expect_err("the run past its output bound");

            let mut child = spawn_sh("exec sleep 60");
            let slept = child.id();
            let directory: OwnedFd = std::fs::File::open("/").expect("open /").into();
            child.stdout = Some(directory.into());
            let mut running = Running::new(child).ending_by(Instant::now());
            running.feed("");
            let unread = (running.run()).expect_err("a run whose standard output cannot be read");

            let child = spawn_sh("read line; echo refused >&2; exit 3");
            let failed = child.id();
            let mut running = Running::new(child);
            running.feed("go\n");
            await_state(failed, None, 'Z');
            let mut running = running.within(4).ending_by(Instant::now());
            let refused = running.run().expect_err("the run of a tool that failed");

            let ended = |error: &std::io::Error| {
                let bound = stop_record(error).map(|stopped| stopped.bound);
                (bound, error.raw_os_error())
            };
            assert_eq!(
                [ended(&bounded), ended(&unread), ended(&refused)],
                [
                    (Some(Bound::Stdout), None),
                    (None, Some(libc::EISDIR)),
                    (None, None)
                ],
                "the bound each run's stop records and each run's OS code: {bounded}; {unread}; {refused}"
            );
            assert_eq!(
                stop_record(&bounded),
                Some(Stopped {
                    pid: wrote,
                    bound: Bound::Stdout,
                    reaped: true,
                }),
                "{bounded}"
            );
            assert_eq!(
                (refused.kind(), refused.to_string()),
                (ErrorKind::Other, "refused\n".to_owned()),
                "the answer of the run whose tool failed"
            );
            assert!(
                !is_child(wrote) && !is_child(slept) && !is_child(failed),
                "a run left its tool, {wrote}, {slept} or {failed}, unreaped"
            );
        },
    );
}

/// The capture's last pass writes no input: a run with input left
/// unwritten at its deadline is stopped for the deadline, also where its
/// tool has ended, so no tool is given the rest of its input, or its end,
/// just ahead of its kill. The tool here reads one line and ends, and the
/// case feeds it that line ahead of 4 MiB, more than a pipe takes at once,
/// under a deadline that has passed. The stop records the deadline and the
/// reap of the ended tool. A pass that also wrote the input meets the
/// error of a pipe with no reader, and this run answers that error in the
/// deadline's place.
#[test]
fn a_run_with_input_left_unwritten_at_its_deadline_is_stopped_though_its_tool_has_ended() {
    exact_child::run(
        "bind::tool_tests::a_run_with_input_left_unwritten_at_its_deadline_is_stopped_though_its_tool_has_ended",
        CHILD_DEADLINE,
        || {
            let child = spawn_sh("read line");
            let pid = child.id();
            let mut running = Running::new(child);
            running.feed(&format!("go\n{}", "x".repeat(4 << 20)));
            await_state(pid, None, 'Z');
            let mut running = running.ending_by(Instant::now());
            let error = running.run().expect_err("the run past its deadline");
            assert_eq!(
                stop_record(&error),
                Some(Stopped {
                    pid,
                    bound: Bound::Deadline,
                    reaped: true,
                }),
                "{error}"
            );
            assert!(!is_child(pid), "the stop left {pid} unreaped");
        },
    );
}

/// A call that sleeps or yields stands between each two of the waits that
/// a run makes a millisecond apart once `poll` on the tool's descriptor
/// has failed or none opens, but for the one wait behind a bound that has
/// passed, which follows at once and is the last. Where the `poll` of the pause between two of
/// them fails, the pause sleeps its millisecond in `nanosleep` in its
/// place, so a run that waits on for a killed tool behind a `poll` that
/// keeps failing does not spin through its cleanup bound. The case's
/// hooks answer the run's first 200 waits behind its signal as a tool that
/// still runs and fail each `poll` behind that signal with `EPERM`: 199
/// pauses stand between those waits, and the run takes 150 ms at the
/// least, where a loop with no sleep makes its 200 waits within a few
/// milliseconds. The run answers the read's error with the tool reaped.
#[test]
fn the_waits_that_do_not_block_sleep_between_two_of_them_where_the_pause_s_poll_fails() {
    exact_child::run(
        "bind::tool_tests::the_waits_that_do_not_block_sleep_between_two_of_them_where_the_pause_s_poll_fails",
        CHILD_DEADLINE,
        || {
            let mut child = spawn_sh("exec sleep 60");
            let pid = child.id();
            let directory: OwnedFd = std::fs::File::open("/").expect("open /").into();
            child.stdout = Some(directory.into());
            let mut running = Running::new(child);
            assert_eq!(tool::acts(), [OPENED, RUNNING], "new");
            running.feed("");
            tool::hold_behind_signal(200);
            tool::refuse_polls_behind_signal(Some(libc::EPERM));
            let _counted = tool::pauses();
            let started = Instant::now();
            let error = (running.run()).expect_err("a run whose standard output cannot be read");
            let took = started.elapsed();
            tool::refuse_polls_behind_signal(None);
            assert_eq!(error.raw_os_error(), Some(libc::EISDIR), "{error}");
            let acts = tool::acts();
            assert!(!is_child(pid), "the run left {pid} unreaped");
            assert!(
                acts.first() == Some(&BY_DESCRIPTOR) && reaped_through_descriptor(&acts[1..]),
                "one signal, then waits through the descriptor alone"
            );
            let paused = tool::pauses();
            assert!(paused >= 199, "the run paused {paused} times");
            assert!(
                took >= Duration::from_millis(150) && took < LIMITS.cleanup,
                "the run's {paused} pauses took {took:?}"
            );
        },
    );
}

fn assert_unstopped(error: &std::io::Error, pid: u32, stream: &str, errno: libc::c_int) {
    let cause = std::io::Error::from_raw_os_error(errno);
    assert_eq!(error.kind(), cause.kind(), "{error}");
    assert_eq!(stop_record(error), None, "{error}");
    assert_eq!(
        error.to_string(),
        format!("tool {pid} passed its {stream} bound: {cause}; its host effect is unknown")
    );
}

pub(super) fn stop_record(error: &std::io::Error) -> Option<Stopped> {
    error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<Stopped>())
        .copied()
}

/// The largest error number a filter's errno action carries: Linux lowers a
/// larger value in the action's 16 data bits to it.
const ERRNO_MAX: u32 = 4095;

/// The filter action that answers a call with `errno`, where 0 makes the
/// call return 0.
///
/// # Panics
///
/// If `errno` is negative or above [`ERRNO_MAX`]: such a value would answer
/// with another error number or change the action's kind.
pub(crate) fn errno_action(errno: libc::c_int) -> u32 {
    let data = u32::try_from(errno)
        .ok()
        .filter(|data| *data <= ERRNO_MAX)
        .unwrap_or_else(|| panic!("a filter's errno action carries 0 to {ERRNO_MAX}, not {errno}"));
    libc::SECCOMP_RET_ERRNO | data
}

/// `refuse` makes each later invocation of the system call `call` on this
/// thread fail with `errno`.
pub(crate) fn refuse(call: libc::c_long, errno: libc::c_int) {
    filter(call, None, errno_action(errno));
}

/// `refuse_first` makes each later invocation of `call` on this thread
/// fail with `errno` when the low 32 bits of its first argument equal
/// `first`.
fn refuse_first(call: libc::c_long, first: u32, errno: libc::c_int) {
    refuse_argument(call, (0, first), errno);
}

/// `refuse_argument` makes each later invocation of `call` on this thread
/// return with `errno` when the low 32 bits of its argument `index`, counted
/// from 0, equal `value`. An `errno` of 0 makes the call return 0 with
/// nothing done.
pub(super) fn refuse_argument(call: libc::c_long, (index, value): (u32, u32), errno: libc::c_int) {
    filter(call, Some((index, value)), errno_action(errno));
}

/// `forbid` makes the next invocation of `call` on this thread end the
/// process with `SIGSYS`, before the kernel runs the call.
pub(crate) fn forbid(call: libc::c_long) {
    filter(call, None, libc::SECCOMP_RET_KILL_PROCESS);
}

fn filter(call: libc::c_long, argument: Option<(u32, u32)>, action: u32) {
    crate::seccomp::install(&statements(call, argument, action), 0);
}

/// The statements of a filter that gives `action` to each invocation of
/// `call`, or, with `argument` as an index counted from 0 and a value, to
/// each whose argument at that index holds the value in its low 32 bits, and
/// allows every other call.
fn statements(
    call: libc::c_long,
    argument: Option<(u32, u32)>,
    action: u32,
) -> Vec<libc::sock_filter> {
    let statement = |code: u32, k: u32| libc::sock_filter {
        code: u16::try_from(code).expect("a BPF code fits 16 bits"),
        jt: 0,
        jf: 0,
        k,
    };
    let load = |offset: u32| statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, offset);
    let unless = |k: u32, jf: u8| libc::sock_filter {
        jf,
        ..statement(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, k)
    };
    let number = u32::try_from(call).expect("a system call number");
    // The system call's number is the first word of `seccomp_data`, and its
    // arguments are 64-bit fields from byte 16 on. A load reads the 32 bits at
    // its offset in native order.
    let low_word = if cfg!(target_endian = "big") { 4 } else { 0 };
    let mut statements = vec![load(0)];
    match argument {
        None => statements.push(unless(number, 1)),
        Some((index, value)) => statements.extend([
            unless(number, 3),
            load(16 + 8 * index + low_word),
            unless(value, 1),
        ]),
    }
    statements.extend([
        statement(libc::BPF_RET, action),
        statement(libc::BPF_RET, libc::SECCOMP_RET_ALLOW),
    ]);
    statements
}

/// A filter's errno action carries 0, which answers a call with success, and
/// each error number up to 4095 in the action's data bits. A negative
/// number, 4096 and a number with a bit of the action's kind set are each
/// refused, so no filter answers with another number or another action.
#[test]
fn an_errno_action_carries_zero_to_4095_and_refuses_every_other_number() {
    for errno in [0, MATCHED, UNMATCHED, 4095] {
        let data = u32::try_from(errno).expect("a number of the range");
        assert_eq!(errno_action(errno), libc::SECCOMP_RET_ERRNO | data);
        assert_eq!(errno_action(errno) & libc::SECCOMP_RET_DATA, data);
    }
    for errno in [-1, 4096, 0x7fff_0000, libc::c_int::MAX] {
        let refused = std::panic::catch_unwind(|| errno_action(errno));
        assert!(refused.is_err(), "{errno:#x} was given {refused:?}");
    }
}

#[test]
fn a_match_answer_of_unmatched_is_refused_and_installs_no_filter() {
    let (before, refused, after) = thread::spawn(|| {
        let before = thread_filters();
        let refused = std::panic::catch_unwind(|| {
            answer_compared_words(libc::SYS_getppid, [None; 6], UNMATCHED);
        });
        (before, refused.is_err(), thread_filters())
    })
    .join()
    .expect("the case's thread");
    assert!(refused, "a match answer of UNMATCHED was accepted");
    assert_eq!(after, before, "the refusal leaves the thread's filters");
}

/// Each production call meets an [`answer_words`] filter that tests the
/// system call number and all six argument words for equality, and its
/// match answer (errno [`MATCHED`], or 0 for `kcmp`) shows that every
/// unused word is 0. A filter belongs to its installing thread, so each row
/// runs on its own thread.
#[test]
fn each_raw_call_reaches_the_kernel_with_its_number_and_six_words_unused_ones_zero() {
    exact_child::run(
        "bind::tool_tests::each_raw_call_reaches_the_kernel_with_its_number_and_six_words_unused_ones_zero",
        CHILD_DEADLINE,
        || {
            let before = thread_filters();
            on_own_thread("six words", six_words_row);
            on_own_thread("a nonzero word", nonzero_word_row);
            on_own_thread("pidfd_open", pidfd_open_row);
            on_own_thread("pidfd_send_signal", pidfd_send_signal_row);
            on_own_thread("waitid", waitid_row);
            on_own_thread("ppoll", ppoll_row);
            on_own_thread("getdents64", getdents64_row);
            on_own_thread("kcmp", kcmp_row);
            assert_eq!(
                thread_filters(),
                before,
                "the rows add no filter to the case's thread"
            );
        },
    );
}

/// The calling thread's count of seccomp filters, the `Seccomp_filters`
/// field of `/proc/thread-self/status`.
pub(crate) fn thread_filters() -> u64 {
    let status = std::fs::read("/proc/thread-self/status").expect("read the status");
    crate::seccomp::filter_count(&status).expect("the filter count")
}

/// The [`answer_compared_words`] filter reports this errno on a match when
/// the caller passes it as `matched`, which tells a match from
/// [`UNMATCHED`]. The binder's `kcmp` row passes 0 instead.
pub(crate) const MATCHED: libc::c_int = libc::EDOM;

/// The [`answer_compared_words`] filter reports this errno for a call of its
/// number when a `Some` word differs or a `None` slot holds 0.
pub(crate) const UNMATCHED: libc::c_int = libc::ERANGE;

/// `answer_words` applies [`answer_compared_words`]'s matching and return
/// rules to all six argument words.
///
/// # Panics
///
/// As [`answer_compared_words`].
pub(crate) fn answer_words(call: libc::c_long, words: [tool::Word; 6], matched: libc::c_int) {
    answer_compared_words(call, words.map(Some), matched);
}

/// `answer_compared_words` installs on this thread a filter that answers
/// each later invocation of `call` ahead of its handler. On an exact match
/// of both 32-bit halves of each `Some` argument word of `words`, with a
/// word other than 0 in each `None` slot, the filter reports errno
/// `matched`, where 0 makes the call return 0. On any other words it
/// reports errno [`UNMATCHED`]. The filter returns `SECCOMP_RET_ALLOW` for other system
/// call numbers.
///
/// # Panics
///
/// `answer_compared_words` panics before installing its filter if
/// `matched` equals [`UNMATCHED`] or [`errno_action`] panics for `matched`.
/// It also propagates panics from [`crate::seccomp::install`] with flags
/// `0`.
pub(crate) fn answer_compared_words(
    call: libc::c_long,
    words: [Option<tool::Word>; 6],
    matched: libc::c_int,
) {
    assert_ne!(
        matched, UNMATCHED,
        "a filter's match answer differs from its mismatch answer"
    );
    let statement = |code: u32, k: u32| libc::sock_filter {
        code: u16::try_from(code).expect("a BPF code fits 16 bits"),
        jt: 0,
        jf: 0,
        k,
    };
    let load = |offset: u32| statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, offset);
    let jump = |distance: usize| u8::try_from(distance).expect("a jump fits 8 bits");
    let equal = |k: u32| statement(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, k);
    let unless = |k: u32, jf: usize| libc::sock_filter {
        jf: jump(jf),
        ..equal(k)
    };
    let answers = [errno_action(matched), errno_action(UNMATCHED)]
        .map(|action| statement(libc::BPF_RET, action));
    // Statements 0 and 1 load and compare the number, each word takes two
    // loads and two compares, and the three returns follow: match,
    // mismatch, allow.
    let unmatched_at = 2 + 4 * words.len() + 1;
    let allowed_at = unmatched_at + 1;
    let number = u32::try_from(call).expect("a system call number");
    let mut statements = vec![load(0), unless(number, allowed_at - 2)];
    // The arguments are the six 64-bit fields of `seccomp_data` from byte
    // 16, and a BPF load reads the 32 bits at its offset in native order.
    for (offset, word) in (16_u32..).step_by(8).zip(words) {
        let Some(word) = word else {
            // A nonzero first half skips the second-half test. A zero first
            // half falls through to the second half, where zero jumps to
            // the mismatch return.
            statements.extend([load(offset), unless(0, 2), load(offset + 4)]);
            let at = statements.len();
            statements.push(libc::sock_filter {
                jt: jump(unmatched_at - at - 1),
                ..equal(0)
            });
            continue;
        };
        let [a, b, c, d, e, f, g, h] = word.to_ne_bytes();
        let halves = [
            (offset, u32::from_ne_bytes([a, b, c, d])),
            (offset + 4, u32::from_ne_bytes([e, f, g, h])),
        ];
        for (offset, half) in halves {
            statements.push(load(offset));
            let at = statements.len();
            statements.push(unless(half, unmatched_at - at - 1));
        }
    }
    statements.extend(answers);
    statements.push(statement(libc::BPF_RET, libc::SECCOMP_RET_ALLOW));
    crate::seccomp::install(&statements, 0);
}

/// Changing only the sixth word tests whether the filter distinguishes
/// argument mismatches on the same system call number. The control holds
/// where the thread's filter for `call` compares the sixth word against a
/// value other than 1, its match answer differs from [`UNMATCHED`], and
/// every other compared word of `words` equals the filter's.
/// When several filters on the calling thread return `SECCOMP_RET_ERRNO`
/// for `call`, the kernel returns the errno from the newest of those
/// filters.
///
/// # Safety
///
/// `call` with `words` and a sixth word of 1 meets [`tool::raw`]'s contract
/// as if its handler ran.
pub(crate) unsafe fn assert_unmatched(call: libc::c_long, mut words: [tool::Word; 6]) {
    words[5] = 1;
    // SAFETY: the caller's contract covers the call with these words.
    let answer = unsafe { tool::raw(call, words) };
    let error = std::io::Error::last_os_error();
    assert_eq!(answer, -1, "call {call} with a sixth word of 1");
    assert_eq!(error.raw_os_error(), Some(UNMATCHED), "{error}");
}

pub(crate) fn on_own_thread(name: &str, row: fn()) {
    thread::Builder::new()
        .name(name.to_owned())
        .spawn(row)
        .expect("spawn a row's thread")
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
}

struct Reaped(Child);

impl Drop for Reaped {
    fn drop(&mut self) {
        let killed = self.0.kill();
        let waited = self.0.wait();
        if !thread::panicking() {
            killed.expect("kill the row's child");
            waited.expect("reap the row's child");
        }
    }
}

/// `raw` passes each of its six words to the kernel in that word's slot.
/// The filter matches six words whose twelve halves all differ, and it
/// returns [`UNMATCHED`] when bit 0 or bit 32 of any single word changes,
/// so the filter compares both halves of every word.
fn six_words_row() {
    let words: [tool::Word; 6] = [
        0x0101_0101_0202_0202,
        0x0303_0303_0404_0404,
        0x0505_0505_0606_0606,
        0x0707_0707_0808_0808,
        0x0909_0909_0a0a_0a0a,
        -0x0b0b_0b0b_0c0c_0c0c,
    ];
    answer_words(libc::SYS_getppid, words, MATCHED);
    let answered = |words| {
        // SAFETY: `getppid` takes no argument, accesses no user memory and
        // changes no state for any six words.
        let answer = unsafe { tool::raw(libc::SYS_getppid, words) };
        (answer, std::io::Error::last_os_error().raw_os_error())
    };
    assert_eq!(answered(words), (-1, Some(MATCHED)), "six distinct words");
    for slot in 0..words.len() {
        for bit in [0, 32] {
            let mut changed = words;
            changed[slot] ^= 1 << bit;
            assert_eq!(
                answered(changed),
                (-1, Some(UNMATCHED)),
                "word {slot} with bit {bit} changed"
            );
        }
    }
}

/// A `None` slot of an [`answer_compared_words`] filter matches a word with
/// either half nonzero and returns [`UNMATCHED`] for 0, in the first slot
/// and in the last. A changed `Some` word behind a matching `None` slot
/// returns [`UNMATCHED`].
fn nonzero_word_row() {
    let fixed: [tool::Word; 4] = [
        0x0101_0101_0202_0202,
        0x0303_0303_0404_0404,
        0x0505_0505_0606_0606,
        0x0707_0707_0808_0808,
    ];
    let [second, third, fourth, fifth] = fixed.map(Some);
    answer_compared_words(
        libc::SYS_getppid,
        [None, second, third, fourth, fifth, None],
        MATCHED,
    );
    let answered = |first: tool::Word, second: tool::Word, sixth: tool::Word| {
        let words = [first, second, fixed[1], fixed[2], fixed[3], sixth];
        // SAFETY: `getppid` takes no argument, accesses no user memory and
        // changes no state for any six words.
        let answer = unsafe { tool::raw(libc::SYS_getppid, words) };
        (answer, std::io::Error::last_os_error().raw_os_error())
    };
    let (low, high): (tool::Word, tool::Word) = (1, 1 << 32);
    for (first, sixth) in [(low, high), (high, low)] {
        assert_eq!(
            answered(first, fixed[0], sixth),
            (-1, Some(MATCHED)),
            "first word {first:#x}, sixth word {sixth:#x}"
        );
        assert_eq!(
            answered(first, fixed[0] ^ 1, sixth),
            (-1, Some(UNMATCHED)),
            "first word {first:#x} with the second word changed"
        );
    }
    for (first, sixth) in [(0, low), (0, high), (low, 0), (high, 0)] {
        assert_eq!(
            answered(first, fixed[0], sixth),
            (-1, Some(UNMATCHED)),
            "first word {first:#x}, sixth word {sixth:#x}"
        );
    }
}

fn pidfd_open_row() {
    let child = Reaped(spawn_sh("read line"));
    let pid = libc::pid_t::try_from(child.0.id()).expect("a PID");
    let words = [tool::Word::from(pid), 0, 0, 0, 0, 0];
    answer_words(libc::SYS_pidfd_open, words, MATCHED);
    let error = tool::pidfd(&child.0).expect_err("pidfd_open under the filter");
    assert_eq!(error.raw_os_error(), Some(MATCHED), "{error}");
    assert_eq!(tool::acts(), [UNOPENED], "the open's record");
    // SAFETY: `pidfd_open` takes each word by value, and a descriptor it
    // returns is a new one that no Rust owner holds.
    unsafe { assert_unmatched(libc::SYS_pidfd_open, words) };
}

fn pidfd_send_signal_row() {
    let descriptor = OwnedFd::from(UnixDatagram::unbound().expect("an unbound datagram socket"));
    let words = [
        tool::Word::from(descriptor.as_raw_fd()),
        tool::Word::from(libc::SIGKILL),
        0,
        0,
        0,
        0,
    ];
    answer_words(libc::SYS_pidfd_send_signal, words, MATCHED);
    let error = tool::signal(&descriptor).expect_err("pidfd_send_signal under the filter");
    assert_eq!(error.raw_os_error(), Some(MATCHED), "{error}");
    assert_eq!(tool::acts(), [BY_DESCRIPTOR], "the signal's record");
    // SAFETY: the third word is a null `info` pointer, and `descriptor`
    // stays open across the call. It names the socket the row created, and
    // `pidfd_send_signal` rejects that descriptor as an invalid pidfd.
    unsafe { assert_unmatched(libc::SYS_pidfd_send_signal, words) };
}

fn waitid_row() {
    let child = spawn_sh("read line");
    let pid = libc::pid_t::try_from(child.id()).expect("a PID");
    let options = tool::Word::from(libc::WEXITED | libc::WNOHANG);
    let by_pid = tool::Word::from(libc::P_PID);
    answer_compared_words(
        libc::SYS_waitid,
        [
            Some(by_pid),
            Some(tool::Word::from(pid)),
            None,
            Some(options),
            Some(0),
            Some(0),
        ],
        MATCHED,
    );
    let running = Running::new(child);
    assert_eq!(
        tool::acts(),
        [OPENED, polled(By::Pid, Found::Failed(Some(MATCHED)))],
        "the wait's record"
    );
    drop(running);
    let mut info = std::mem::MaybeUninit::<libc::siginfo_t>::zeroed();
    let record = info.as_mut_ptr().expose_provenance() as tool::Word;
    let words = [by_pid, tool::Word::from(pid), record, options, 0, 0];
    // SAFETY: the third word is the address of `info`, storage for one
    // `siginfo_t` that outlives the call, and the fifth is a null usage
    // record. `waitid` takes the other words by value.
    unsafe { assert_unmatched(libc::SYS_waitid, words) };
    // SAFETY: `kill` and `waitpid` take the PID by value, and `waitpid`
    // reads a null status pointer as absent.
    let reaped = unsafe {
        libc::kill(pid, libc::SIGKILL);
        libc::waitpid(pid, std::ptr::null_mut(), 0)
    };
    assert_eq!(reaped, pid, "reap the row's child");
}

fn ppoll_row() {
    answer_compared_words(
        libc::SYS_ppoll,
        [None, Some(0), None, Some(0), Some(0), Some(0)],
        MATCHED,
    );
    let error = tool::idle(CHILD_DEADLINE).expect_err("ppoll under the filter");
    assert_eq!(error.raw_os_error(), Some(MATCHED), "{error}");
    let mut none: [libc::pollfd; 0] = [];
    let mut timeout = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    let words = [
        none.as_mut_ptr().expose_provenance() as tool::Word,
        0,
        (&raw mut timeout).expose_provenance() as tool::Word,
        0,
        0,
        0,
    ];
    // SAFETY: the second word gives `ppoll` no record to read through the
    // first, the third is the address of `timeout`, which outlives the
    // call, and the fourth is a null signal mask.
    unsafe { assert_unmatched(libc::SYS_ppoll, words) };
}

fn getdents64_row() {
    let directory = Directory::open(libc::AT_FDCWD, c"/").expect("open /");
    let mut records = vec![0_u8; 4096];
    let words = [
        tool::Word::from(directory.as_raw_fd()),
        records.as_mut_ptr().expose_provenance() as tool::Word,
        tool::Word::from(libc::c_int::try_from(records.len()).expect("a length")),
        0,
        0,
        0,
    ];
    answer_words(libc::SYS_getdents64, words, MATCHED);
    let error = directory
        .rest(&mut records, |name| {
            panic!("listed {name:?} under the filter")
        })
        .expect_err("getdents64 under the filter");
    assert_eq!(error.raw_os_error(), Some(MATCHED), "{error}");
    let address = records.as_mut_ptr().expose_provenance() as tool::Word;
    assert_eq!(address, words[1], "the buffer's address");
    let mut control = words;
    control[1] = address;
    // SAFETY: `directory` stays open across the call. The second word is
    // the address just exposed from the pointer of `records`, which lives
    // across the call with no borrow and is writable for the third word's
    // count of bytes, and `getdents64` accesses it only during the call.
    unsafe { assert_unmatched(libc::SYS_getdents64, control) };
}

fn kcmp_row() {
    // `linux/kcmp.h` defines `KCMP_FILES` as 2.
    const KCMP_FILES: tool::Word = 2;
    let pid = std::process::id();
    // SAFETY: `gettid` takes no argument and returns the calling thread's ID.
    let tid = u32::try_from(unsafe { libc::gettid() }).expect("a thread ID");
    let words = [
        tool::Word::from(pid),
        tool::Word::from(tid),
        KCMP_FILES,
        0,
        0,
        0,
    ];
    // Both filters answer `kcmp` ahead of its handler. Where two filters
    // return `SECCOMP_RET_ERRNO`, the kernel takes the data of the newer
    // one, so the refusal decides the first answer and the match the
    // second.
    refuse(libc::SYS_kcmp, libc::EPERM);
    assert!(
        !shares_leader_table(pid, tid),
        "a refused kcmp reports another table"
    );
    answer_words(libc::SYS_kcmp, words, 0);
    assert!(
        shares_leader_table(pid, tid),
        "the match answers kcmp with 0"
    );
    // SAFETY: for `KCMP_FILES`, `kcmp` uses the two IDs to compare kernel
    // file descriptor tables and treats no argument as a userspace pointer.
    unsafe { assert_unmatched(libc::SYS_kcmp, words) };
}

fn wrapper_tokens(sources: &[(String, String)]) -> Vec<(&str, usize)> {
    sources
        .iter()
        .filter(|(path, _)| !test_source(path))
        .map(|(path, text)| (path.as_str(), wrapper_count(&tokens(text))))
        .filter(|(_, count)| *count > 0)
        .collect()
}

fn wrapper_count(tokens: &[&str]) -> usize {
    tokens.iter().filter(|token| **token == "syscall").count()
}

#[test]
fn the_binder_sources_outside_tests_name_the_syscall_wrapper_in_raw_alone() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut scanned = Vec::new();
    sources(&root, &root.join("bind"), &mut scanned);
    assert_eq!(wrapper_tokens(&scanned), [("bind/tool.rs", 1)]);
    let (_, text) = scanned
        .iter()
        .find(|(path, _)| path == "bind/tool.rs")
        .expect("the scanned source");
    let raw = body(&tokens(text), "raw").expect("the body of raw");
    assert_eq!(wrapper_count(&raw), 1, "the body of raw names the wrapper");
    for (path, text) in [
        (
            "bind/planted_call.rs",
            "fn planted() { unsafe { libc::syscall(libc::SYS_getppid) }; }",
        ),
        ("bind/planted_alias.rs", "use libc::syscall as wrapper;"),
        (
            "bind/planted_text.rs",
            "const TEXT: &str = \"syscall\"; // syscall\n/* syscall */ fn syscalls() {}",
        ),
    ] {
        scanned.push((path.to_owned(), text.to_owned()));
    }
    assert_eq!(
        wrapper_tokens(&scanned),
        [
            ("bind/tool.rs", 1),
            ("bind/planted_call.rs", 1),
            ("bind/planted_alias.rs", 1)
        ],
        "a planted call and a planted alias, and no planted text"
    );
}

/// `inline_test_modules` returns token ranges for test-only inline
/// modules, each from its first attribute to its closing brace.
fn inline_test_modules(source: &str, tokens: &[&str]) -> Vec<Range<usize>> {
    let (gated, _) = left_out(source, tokens, excludes_without_test);
    let module = |range: &Range<usize>| {
        let mut at = range.start;
        while tokens.get(at) == Some(&"#") {
            at = closing(tokens, at + 1) + 1;
        }
        if tokens.get(at) == Some(&"pub") {
            at += 1;
            if tokens.get(at) == Some(&"(") {
                at = closing(tokens, at) + 1;
            }
        }
        tokens.get(at) == Some(&"mod") && tokens.get(at + 2) == Some(&"{")
    };
    gated.into_iter().filter(module).collect()
}

/// `wrapper_sites` reports the file and qualified enclosing function for
/// each `syscall` token outside test modules, with `""` for a token
/// outside every function. A test module is a source [`test_source`]
/// names or a range of [`inline_test_modules`].
fn wrapper_sites(sources: &[(String, String)]) -> Vec<(&str, String)> {
    let mut sites = Vec::new();
    for (path, text) in sources.iter().filter(|(path, _)| !test_source(path)) {
        let tokens = tokens(text);
        let skipped = inline_test_modules(text, &tokens);
        let functions = functions(text, &tokens);
        for (at, token) in tokens.iter().enumerate() {
            if *token != "syscall" || skipped.iter().any(|range| range.contains(&at)) {
                continue;
            }
            let holder = enclosing(&functions, at).map_or_else(String::new, Function::qualified);
            sites.push((path.as_str(), holder));
        }
    }
    sites
}

/// `tokens` must be slices of `source` and contain a `mod name;` declaration.
fn declared_under_test(source: &str, tokens: &[&str], name: &str) -> bool {
    let declared = tokens
        .windows(3)
        .position(|window| window == ["mod", name, ";"])
        .expect("the module's declaration");
    let (gated, _) = left_out(source, tokens, excludes_without_test);
    gated.iter().any(|range| range.contains(&declared))
}

/// [`wrapper_sites`] over the crate's sources and over `outside`, the files
/// that a binary takes from outside the `src` trees by a followed `path`
/// attribute (`clients_closed_tests::reached`), each under its path from
/// the workspace's root.
fn sites_with<'a>(
    scanned: &'a [(String, String)],
    outside: &'a [(String, String)],
) -> Vec<(&'a str, String)> {
    [wrapper_sites(scanned), wrapper_sites(outside)].concat()
}

/// The cases' seccomp filter installer, whose module `mod.rs` declares
/// under `cfg(test)`, calls the `syscall` wrapper.
const INSTALLER: (&str, &str) = ("seccomp.rs", "install");

#[test]
fn the_crate_sources_outside_test_modules_name_the_syscall_wrapper_in_raw_and_the_installer_alone()
{
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut scanned = Vec::new();
    sources(&root, &root, &mut scanned);
    scanned.sort();
    let site = |(path, holder): (&'static str, &str)| (path, holder.to_owned());
    let standing = [site(("bind/tool.rs", "raw")), site(INSTALLER)];
    assert_eq!(sites_with(&scanned, reached()), standing);
    let (_, tree) = scanned
        .iter()
        .find(|(path, _)| path == "mod.rs")
        .expect("the module tree");
    let tree_tokens = tokens(tree);
    assert!(
        declared_under_test(tree, &tree_tokens, "seccomp"),
        "mod.rs declares the installer's module outside `cfg(test)`"
    );
    for (gate, test_alone) in [
        ("test", true),
        ("all(test, unix)", true),
        ("any(test, feature = \"measure\")", false),
        ("feature = \"measure\"", false),
        ("not(any(test, feature = \"measure\"))", false),
        ("not(test)", false),
    ] {
        let planted = format!("#[cfg({gate})]\nmod seccomp;\n");
        assert_eq!(
            declared_under_test(&planted, &tokens(&planted), "seccomp"),
            test_alone,
            "{gate}"
        );
    }
    const CALL: &str = "fn planted() { unsafe { libc::syscall(libc::SYS_getppid) }; }";
    let planted = [
        ("storage/planted_call.rs", CALL.to_owned(), Some("planted")),
        ("sim/planted_worker.rs", CALL.to_owned(), Some("planted")),
        (
            "storage/planted_alias.rs",
            "use libc::syscall as wrapper;".to_owned(),
            Some(""),
        ),
        (
            "storage/planted_gated.rs",
            format!("#[cfg(test)]\n{CALL}"),
            Some("planted"),
        ),
        (
            "storage/planted_live.rs",
            format!("#[cfg(not(test))]\nmod live {{ {CALL} }}"),
            Some("planted"),
        ),
        (
            "storage/planted_inline.rs",
            format!("#[cfg(all(test, unix))]\npub(crate) mod tests {{ {CALL} }}"),
            None,
        ),
        (
            "storage/planted_measure.rs",
            format!("#[cfg(any(test, feature = \"measure\"))]\nmod measured {{ {CALL} }}"),
            Some("planted"),
        ),
        (
            "storage/planted_feature.rs",
            format!("#[cfg(feature = \"measure\")]\nmod measured {{ {CALL} }}"),
            Some("planted"),
        ),
        ("storage/planted_tests.rs", CALL.to_owned(), None),
        ("storage/planted_tests/case.rs", CALL.to_owned(), None),
        (
            "storage/planted_text.rs",
            "const TEXT: &str = \"syscall\"; // syscall\n/* syscall */ fn syscalls() {}".to_owned(),
            None,
        ),
    ];
    let mut expected = standing.to_vec();
    for (path, text, holder) in planted {
        scanned.push((path.to_owned(), text));
        expected.extend(holder.map(|holder| (path, holder.to_owned())));
    }
    let taken = reached_outside(&reaching(CALL));
    expected.push((REACHED, "planted".to_owned()));
    assert_eq!(
        sites_with(&scanned, &taken),
        expected,
        "each planted site outside a test module, the one in a file that a binary takes from outside `src` \
         among them, which a scan of the crate's `src` alone passes, and none inside one or in text"
    );
}

/// `is_child` returns true for a running child of this process and for an
/// exited one that still awaits its reap.
fn is_child(pid: u32) -> bool {
    let id = libc::id_t::from(pid);
    // SAFETY: `info` is a zeroed `siginfo_t` that outlives the call, and
    // `waitid` writes only to `info`; `WNOWAIT` keeps the child's status for
    // a later wait.
    let waited = unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        libc::waitid(
            libc::P_PID,
            id,
            &raw mut info,
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        )
    };
    if waited == 0 {
        return true;
    }
    let error = std::io::Error::last_os_error();
    assert_eq!(
        error.raw_os_error(),
        Some(libc::ECHILD),
        "waitid {pid}: {error}"
    );
    false
}

fn await_state(pid: u32, name: Option<&str>, state: char) {
    let path = format!("/proc/{pid}/stat");
    let started = Instant::now();
    loop {
        let stat = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"));
        let (head, tail) = stat.rsplit_once(") ").expect("a stat line");
        let comm = head.split_once(" (").map(|(_, comm)| comm);
        if tail.starts_with(state) && (name.is_none() || comm == name) {
            return;
        }
        assert!(started.elapsed() < RELEASE, "{path}: {stat}");
        thread::sleep(Duration::from_millis(5));
    }
}

fn spawn_traced(script: &str) -> Child {
    use std::os::unix::process::CommandExt;
    crate::exact_child::child_only();
    let mut command = Command::new("sh");
    command
        .args(["-c", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // SAFETY: the closure runs in the forked child ahead of `exec` and makes
    // one `ptrace` call, which ignores its PID, `addr` and `data` for
    // `PTRACE_TRACEME`.
    unsafe {
        command.pre_exec(|| {
            let traced = libc::ptrace(
                libc::PTRACE_TRACEME,
                0_i32,
                std::ptr::null_mut::<libc::c_void>(),
                std::ptr::null_mut::<libc::c_void>(),
            );
            if traced < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    command.spawn().expect("spawn a traced sh")
}

fn resume(pid: u32) {
    let pid = libc::pid_t::try_from(pid).expect("a PID");
    // SAFETY: `PTRACE_CONT` ignores `addr` and reads a null `data` as
    // signal 0.
    let resumed = unsafe {
        libc::ptrace(
            libc::PTRACE_CONT,
            pid,
            std::ptr::null_mut::<libc::c_void>(),
            std::ptr::null_mut::<libc::c_void>(),
        )
    };
    assert_eq!(resumed, 0, "{}", std::io::Error::last_os_error());
}

fn reaped_through_descriptor(waits: &[Act]) -> bool {
    let [running @ .., last] = waits else {
        return false;
    };
    *last == polled(By::Descriptor, Found::Exited)
        && running
            .iter()
            .all(|act| *act == polled(By::Descriptor, Found::Running))
}

#[test]
fn a_live_confirmed_tool_is_signalled_through_its_descriptor_alone_and_reaped() {
    exact_child::run(
        "bind::tool_tests::a_live_confirmed_tool_is_signalled_through_its_descriptor_alone_and_reaped",
        CHILD_DEADLINE,
        || {
            let mut sibling = spawn_sh("exec cat");

            let mut killed = Running::new(spawn_sh("kill -9 $$"));
            let error = killed.run().expect_err("the run of a tool a signal killed");
            assert_eq!(error.kind(), ErrorKind::Other, "{error}");
            assert_eq!(error.to_string(), "");
            drop(killed);
            tool::acts();

            let held = spawn_sh("exec sleep 60");
            let pid = held.id();
            let held = Running::new(held);
            assert_eq!(tool::acts(), [OPENED, RUNNING], "new");
            forbid(libc::SYS_kill);
            drop(held);
            assert_eq!(
                tool::acts(),
                [BY_DESCRIPTOR, blocked(By::Descriptor, Found::Exited)],
                "the drop"
            );
            assert!(!is_child(pid), "the drop left {pid} unreaped");

            // A listing run that is dropped unfinished is killed as every run is, and reaped in waits that
            // do not block where its tool exits on the kill.
            let listed = spawn_sh("exec sleep 60");
            let pid = listed.id();
            let listed = Running::new(listed).listing();
            assert_eq!(tool::acts(), [OPENED, RUNNING], "new");
            drop(listed);
            let dropped = tool::acts();
            assert!(
                dropped.first() == Some(&BY_DESCRIPTOR) && reaped_through_descriptor(&dropped[1..]),
                "the drop of a listing run: {dropped:?}"
            );
            assert!(
                !is_child(pid),
                "the drop of a listing run left {pid} unreaped"
            );

            let past = spawn_sh("read line; head -c 1048577 /dev/zero; exec sleep 60");
            let pid = past.id();
            let mut stopping = Running::new(past);
            assert_eq!(tool::acts(), [OPENED, RUNNING], "new");
            stopping.feed("go\n");
            let error = stopping.run().expect_err("the run past its bound");
            assert_eq!(
                stop_record(&error),
                Some(Stopped {
                    pid,
                    bound: Bound::Stdout,
                    reaped: true,
                }),
                "{error}"
            );
            let stopped = tool::acts();
            assert!(
                stopped.first() == Some(&BY_DESCRIPTOR) && reaped_through_descriptor(&stopped[1..]),
                "the stop: {stopped:?}"
            );
            assert!(!is_child(pid), "the stop left {pid} unreaped");
            drop(stopping);
            assert_eq!(tool::acts(), [], "the drop acted on a stopped tool");

            let mut input = sibling.stdin.take().expect("the sibling's input");
            input.write_all(b"alive\n").expect("write to the sibling");
            let mut line = String::new();
            BufReader::new(sibling.stdout.take().expect("the sibling's output"))
                .read_line(&mut line)
                .expect("read from the sibling");
            assert_eq!(line, "alive\n");
            drop(input);
            assert!(sibling.wait().expect("reap the sibling").success());
        },
    );
}

#[test]
fn a_released_tool_whose_descriptor_was_refused_gets_no_signal() {
    exact_child::run(
        "bind::tool_tests::a_released_tool_whose_descriptor_was_refused_gets_no_signal",
        CHILD_DEADLINE,
        || {
            refuse(libc::SYS_pidfd_open, libc::ENOSYS);

            let child = spawn_released_at_exit("read line");
            let pid = child.id();
            let mut running = Running::new(child);
            assert_eq!(tool::acts(), [UNOPENED, RUNNING], "new");
            running.feed("go\n");
            await_release(pid);
            forbid(libc::SYS_kill);
            forbid(libc::SYS_wait4);
            drop(running);
            assert_eq!(
                tool::acts(),
                [UNOPENED, polled(By::Pid, ECHILD)],
                "the drop"
            );

            let child = spawn_released_at_exit("read line; head -c 1048577 /dev/zero &");
            let pid = child.id();
            let mut running = Running::new(child);
            assert_eq!(tool::acts(), [UNOPENED, RUNNING], "new");
            running.feed("go\n");
            await_release(pid);
            let error = running.run().expect_err("the run past its bound");
            assert_eq!(
                stop_record(&error),
                Some(Stopped {
                    pid,
                    bound: Bound::Stdout,
                    reaped: false,
                }),
                "{error}"
            );
            assert_eq!(
                tool::acts(),
                [UNOPENED, polled(By::Pid, ECHILD)],
                "the stop"
            );
            drop(running);
            assert_eq!(tool::acts(), [], "the drop acted on a stopped tool");
        },
    );
}

#[test]
fn a_tool_settled_before_its_stop_or_its_drop_gets_no_signal_and_no_further_wait() {
    exact_child::run(
        "bind::tool_tests::a_tool_settled_before_its_stop_or_its_drop_gets_no_signal_and_no_further_wait",
        CHILD_DEADLINE,
        || {
            forbid(libc::SYS_kill);
            forbid(libc::SYS_pidfd_send_signal);
            let child = spawn_sh("exec 3<&0; { read line <&3; head -c 1048577 /dev/zero; } &");
            forbid(libc::SYS_wait4);

            let finished = spawn_sh("exec cat");
            let pid = finished.id();
            let mut running = Running::new(finished);
            assert_eq!(tool::acts(), [OPENED, RUNNING], "new");
            running.feed("done\n");
            assert_eq!(running.run().expect("the run of cat"), "done\n");
            assert!(!is_child(pid), "the run left {pid} unreaped");
            let ran = tool::acts();
            assert_eq!(
                ran.last(),
                Some(&polled(By::Descriptor, Found::Exited)),
                "the run: {ran:?}"
            );
            drop(running);
            assert_eq!(tool::acts(), [], "the drop acted on a finished run");

            let pid = child.id();
            await_state(pid, None, 'Z');
            let mut reaped = Running::new(child);
            assert_eq!(tool::acts(), [OPENED, EXITED], "new");
            assert!(!is_child(pid), "new left {pid} unreaped");
            let child = spawn_released_at_exit("exit 0");
            await_release(child.id());
            let mut released = Running::new(child);
            assert_eq!(tool::acts(), [UNOPENED, polled(By::Pid, ECHILD)], "new");
            forbid(libc::SYS_waitid);

            reaped.feed("go\n");
            let error = reaped.run().expect_err("the run past its bound");
            assert_eq!(
                stop_record(&error),
                Some(Stopped {
                    pid,
                    bound: Bound::Stdout,
                    reaped: true,
                }),
                "{error}"
            );
            drop(reaped);
            assert_eq!(
                tool::acts(),
                [],
                "the stop or the drop acted on a reaped tool"
            );

            let error = released.run().expect_err("the run of a released tool");
            assert_eq!(error.raw_os_error(), Some(libc::ECHILD), "{error}");
            drop(released);
            assert_eq!(
                tool::acts(),
                [],
                "the run or the drop acted on a released tool"
            );
        },
    );
}

/// While `SIGCHLD` is ignored the kernel releases an exited tool at once,
/// so its PID can name another process, and the runner sends no signal by
/// PID. Behind an open refused at its read of `/proc`, a stop and a drop
/// confirm the refusal behind a wait and then return, with the tool left
/// running and no `kill` made: the filter ends the process at one.
#[test]
fn a_tool_whose_open_is_refused_gets_no_signal_by_pid_while_sigchld_is_ignored() {
    exact_child::run(
        "bind::tool_tests::a_tool_whose_open_is_refused_gets_no_signal_by_pid_while_sigchld_is_ignored",
        CHILD_DEADLINE,
        || {
            refuse(libc::SYS_openat2, libc::ENOSYS);
            forbid(libc::SYS_kill);

            let past =
                spawn_released_at_exit("read line; head -c 1048577 /dev/zero; exec sleep 20");
            let pid = past.id();
            let mut stopping = Running::new(past);
            assert_eq!(tool::acts(), [UNOPENED, RUNNING], "new");
            stopping.feed("go\n");
            let error = stopping.run().expect_err("the run past its bound");
            assert_eq!(error.kind(), ErrorKind::Unsupported, "{error}");
            assert_eq!(stop_record(&error), None, "{error}");
            assert!(
                error.to_string().contains("no signal is sent by PID"),
                "{error}"
            );
            assert_eq!(tool::acts(), [UNOPENED, RUNNING], "the stop");
            await_state(pid, Some("sleep"), 'S');
            drop(stopping);
            assert_eq!(tool::acts(), [], "the drop acted on a stopped tool");

            let held = spawn_sh("exec sleep 20");
            let pid = held.id();
            let held = Running::new(held);
            assert_eq!(tool::acts(), [UNOPENED, RUNNING], "new");
            drop(held);
            assert_eq!(tool::acts(), [UNOPENED, RUNNING], "the drop");
            await_state(pid, Some("sleep"), 'S');
        },
    );
}

/// The same rule holds behind a signal through the descriptor that the
/// kernel refuses: a wait then finds a running child at the tool's PID, and the
/// runner sends no signal by PID while `SIGCHLD` is ignored.
#[test]
fn a_tool_whose_descriptor_signal_is_refused_gets_no_signal_by_pid_while_sigchld_is_ignored() {
    exact_child::run(
        "bind::tool_tests::a_tool_whose_descriptor_signal_is_refused_gets_no_signal_by_pid_while_sigchld_is_ignored",
        CHILD_DEADLINE,
        || {
            refuse(libc::SYS_pidfd_send_signal, libc::EPERM);
            forbid(libc::SYS_kill);
            let refused = [BY_DESCRIPTOR, polled(By::Descriptor, Found::Running)];

            let past =
                spawn_released_at_exit("read line; head -c 1048577 /dev/zero; exec sleep 20");
            let pid = past.id();
            let mut stopping = Running::new(past);
            assert_eq!(tool::acts(), [OPENED, RUNNING], "new");
            stopping.feed("go\n");
            let error = stopping.run().expect_err("the run past its bound");
            assert_eq!(error.kind(), ErrorKind::Unsupported, "{error}");
            assert_eq!(stop_record(&error), None, "{error}");
            assert_eq!(tool::acts(), refused, "the stop");
            await_state(pid, Some("sleep"), 'S');

            let held = spawn_sh("exec sleep 20");
            let pid = held.id();
            let held = Running::new(held);
            assert_eq!(tool::acts(), [OPENED, RUNNING], "new");
            drop(held);
            assert_eq!(tool::acts(), refused, "the drop");
            await_state(pid, Some("sleep"), 'S');
        },
    );
}

const REFUSED_SIGNAL: [Act; 3] = [
    BY_DESCRIPTOR,
    polled(By::Descriptor, Found::Running),
    BY_PID,
];

#[test]
fn a_tool_whose_descriptor_signal_is_refused_is_killed_by_pid_behind_a_wait_and_reaped() {
    exact_child::run(
        "bind::tool_tests::a_tool_whose_descriptor_signal_is_refused_is_killed_by_pid_behind_a_wait_and_reaped",
        CHILD_DEADLINE,
        || {
            refuse(libc::SYS_pidfd_send_signal, libc::EPERM);

            let past = spawn_sh("read line; head -c 1048577 /dev/zero; exec sleep 60");
            forbid(libc::SYS_wait4);
            let pid = past.id();
            let mut stopping = Running::new(past);
            assert_eq!(tool::acts(), [OPENED, RUNNING], "new");
            stopping.feed("go\n");
            let error = stopping.run().expect_err("the run past its bound");
            assert_eq!(
                stop_record(&error),
                Some(Stopped {
                    pid,
                    bound: Bound::Stdout,
                    reaped: true,
                }),
                "{error}"
            );
            let stopped = tool::acts();
            assert!(
                stopped.starts_with(&REFUSED_SIGNAL) && reaped_through_descriptor(&stopped[3..]),
                "the stop: {stopped:?}"
            );
            assert!(!is_child(pid), "the stop left {pid} unreaped");

            let held = spawn_sh("exec sleep 60");
            let pid = held.id();
            let held = Running::new(held);
            assert_eq!(tool::acts(), [OPENED, RUNNING], "new");
            drop(held);
            assert_eq!(
                tool::acts(),
                [
                    BY_DESCRIPTOR,
                    polled(By::Descriptor, Found::Running),
                    BY_PID,
                    blocked(By::Descriptor, Found::Exited),
                ],
                "the drop"
            );
            assert!(!is_child(pid), "the drop left {pid} unreaped");

            forbid(libc::SYS_kill);
            let exited = spawn_sh("read line");
            let pid = exited.id();
            let mut exited = Running::new(exited);
            assert_eq!(tool::acts(), [OPENED, RUNNING], "new");
            exited.feed("go\n");
            await_state(pid, None, 'Z');
            drop(exited);
            assert_eq!(
                tool::acts(),
                [BY_DESCRIPTOR, polled(By::Descriptor, Found::Exited)],
                "the drop of an exited tool"
            );
            assert!(!is_child(pid), "the drop left {pid} unreaped");

            let released = spawn_released_at_exit("read line");
            let pid = released.id();
            let mut released = Running::new(released);
            assert_eq!(tool::acts(), [OPENED, RUNNING], "new");
            released.feed("go\n");
            await_release(pid);
            drop(released);
            assert_eq!(
                tool::acts(),
                [BY_DESCRIPTOR, polled(By::Descriptor, ECHILD)],
                "the drop of a released tool"
            );
        },
    );
}

#[test]
fn a_tool_no_signal_reaches_ends_its_stop_with_the_signals_error_and_its_drop_with_no_wait() {
    exact_child::run(
        "bind::tool_tests::a_tool_no_signal_reaches_ends_its_stop_with_the_signals_error_and_its_drop_with_no_wait",
        CHILD_DEADLINE,
        || {
            refuse(libc::SYS_pidfd_send_signal, libc::EPERM);
            refuse(libc::SYS_kill, libc::EPERM);

            let past = spawn_sh("read line; head -c 1048577 /dev/zero; exec sleep 20");
            forbid(libc::SYS_wait4);
            let pid = past.id();
            let mut stopping = Running::new(past);
            assert_eq!(tool::acts(), [OPENED, RUNNING], "new");
            stopping.feed("go\n");
            let error = stopping.run().expect_err("the run past its bound");
            assert_unstopped(&error, pid, "standard-output", libc::EPERM);
            assert_eq!(tool::acts(), REFUSED_SIGNAL, "the stop");
            await_state(pid, Some("sleep"), 'S');

            let held = spawn_sh("exec sleep 20");
            let pid = held.id();
            let held = Running::new(held);
            assert_eq!(tool::acts(), [OPENED, RUNNING], "new");
            drop(held);
            assert_eq!(tool::acts(), REFUSED_SIGNAL, "the drop");
            await_state(pid, Some("sleep"), 'S');

            forbid(libc::SYS_waitid);
            drop(stopping);
            assert_eq!(tool::acts(), [], "the drop acted on a stopped tool");
        },
    );
}

#[test]
fn a_tool_whose_descriptor_signal_is_refused_and_whose_wait_fails_gets_no_kill_by_pid() {
    exact_child::run(
        "bind::tool_tests::a_tool_whose_descriptor_signal_is_refused_and_whose_wait_fails_gets_no_kill_by_pid",
        CHILD_DEADLINE,
        || {
            const ESRCH: Found = Found::Failed(Some(libc::ESRCH));
            refuse(libc::SYS_pidfd_send_signal, libc::EPERM);
            refuse_first(libc::SYS_waitid, libc::P_PIDFD, libc::ESRCH);
            forbid(libc::SYS_kill);
            let refused = [BY_DESCRIPTOR, polled(By::Descriptor, ESRCH)];

            let past = spawn_sh("read line; head -c 1048577 /dev/zero >&2; exec sleep 20");
            forbid(libc::SYS_wait4);
            let pid = past.id();
            let mut stopping = Running::new(past);
            assert_eq!(tool::acts(), [OPENED, RUNNING], "new");
            stopping.feed("go\n");
            let error = stopping.run().expect_err("the run past its bound");
            assert_unstopped(&error, pid, "standard-error", libc::ESRCH);
            assert_eq!(tool::acts(), refused, "the stop");
            await_state(pid, Some("sleep"), 'S');
            assert!(is_child(pid), "the stop reaped {pid}");

            let held = spawn_sh("exec sleep 20");
            let pid = held.id();
            let held = Running::new(held);
            assert_eq!(tool::acts(), [OPENED, RUNNING], "new");
            drop(held);
            assert_eq!(tool::acts(), refused, "the drop");
            await_state(pid, Some("sleep"), 'S');
            assert!(is_child(pid), "the drop reaped {pid}");

            forbid(libc::SYS_waitid);
            drop(stopping);
            assert_eq!(tool::acts(), [], "the drop acted on a stopped tool");
        },
    );
}

#[test]
fn a_tool_whose_open_fails_with_esrch_is_settled_as_released_and_gets_no_signal() {
    exact_child::run(
        "bind::tool_tests::a_tool_whose_open_fails_with_esrch_is_settled_as_released_and_gets_no_signal",
        CHILD_DEADLINE,
        || {
            refuse(libc::SYS_pidfd_open, libc::ESRCH);
            let held = spawn_sh("exec sleep 20");
            let pid = held.id();
            let held = Running::new(held);
            assert_eq!(tool::acts(), [UNOPENED, RUNNING], "new");
            let past = spawn_sh("read line; head -c 1048577 /dev/zero; exec sleep 20");
            let past_pid = past.id();
            let mut stopping = Running::new(past);
            assert_eq!(tool::acts(), [UNOPENED, RUNNING], "new");
            for call in [
                libc::SYS_kill,
                libc::SYS_pidfd_send_signal,
                libc::SYS_waitid,
                libc::SYS_wait4,
            ] {
                forbid(call);
            }
            drop(held);
            assert_eq!(tool::acts(), [], "the drop acted on a released tool");
            await_state(pid, Some("sleep"), 'S');

            stopping.feed("go\n");
            let error = stopping.run().expect_err("the run past its bound");
            assert_eq!(error.kind(), ErrorKind::FileTooLarge, "{error}");
            assert_eq!(
                stop_record(&error),
                Some(Stopped {
                    pid: past_pid,
                    bound: Bound::Stdout,
                    reaped: false,
                }),
                "{error}"
            );
            drop(stopping);
            assert_eq!(
                tool::acts(),
                [],
                "the stop or the drop acted on a released tool"
            );
            await_state(past_pid, Some("sleep"), 'S');
        },
    );
}

#[test]
fn an_interrupted_wait_that_does_not_block_ends_the_run_and_the_stop_with_its_error() {
    exact_child::run(
        "bind::tool_tests::an_interrupted_wait_that_does_not_block_ends_the_run_and_the_stop_with_its_error",
        CHILD_DEADLINE,
        || {
            const EINTR: Found = Found::Failed(Some(libc::EINTR));
            refuse_first(libc::SYS_waitid, libc::P_PIDFD, libc::EINTR);
            let past = spawn_sh("read line; head -c 1048577 /dev/zero; exec sleep 60");
            forbid(libc::SYS_wait4);

            let child = spawn_sh("read line");
            let pid = child.id();
            let mut interrupted = Running::new(child);
            assert_eq!(tool::acts(), [OPENED, RUNNING], "new");
            interrupted.feed("go\n");
            await_state(pid, None, 'Z');
            let error = interrupted.run().expect_err("the run of an unwaited tool");
            assert_eq!(error.raw_os_error(), Some(libc::EINTR), "{error}");
            assert_eq!(tool::acts(), [polled(By::Descriptor, EINTR)], "the run");

            let pid = past.id();
            let mut stopping = Running::new(past);
            assert_eq!(tool::acts(), [OPENED, RUNNING], "new");
            stopping.feed("go\n");
            let error = stopping.run().expect_err("the run past its bound");
            assert_unstopped(&error, pid, "standard-output", libc::EINTR);
            assert_eq!(
                tool::acts(),
                [BY_DESCRIPTOR, polled(By::Descriptor, EINTR)],
                "the stop"
            );

            refuse(libc::SYS_waitid, libc::EINTR);
            let mut running = Running::new(spawn_sh("read line"));
            assert_eq!(tool::acts(), [OPENED, polled(By::Pid, EINTR)], "new");
            forbid(libc::SYS_waitid);
            running.feed("go\n");
            let error = running.run().expect_err("the run of an unwaited tool");
            assert_eq!(error.raw_os_error(), Some(libc::EINTR), "{error}");
            drop(running);
            drop(interrupted);
            drop(stopping);
            assert_eq!(
                tool::acts(),
                [],
                "a run or a drop acted on an unwaited tool"
            );
        },
    );
}

const EPERM: Found = Found::Failed(Some(libc::EPERM));
const EINVAL: Found = Found::Failed(Some(libc::EINVAL));

#[test]
fn a_refused_confirming_wait_leaves_the_tool_unsettled_and_returns_its_error() {
    exact_child::run(
        "bind::tool_tests::a_refused_confirming_wait_leaves_the_tool_unsettled_and_returns_its_error",
        CHILD_DEADLINE,
        || {
            refuse(libc::SYS_waitid, libc::EPERM);
            forbid(libc::SYS_kill);
            forbid(libc::SYS_pidfd_send_signal);

            let past = spawn_sh("read line; head -c 1048577 /dev/zero; exec sleep 20");
            forbid(libc::SYS_wait4);
            let pid = past.id();
            let mut stopping = Running::new(past);
            assert_eq!(tool::acts(), [OPENED, polled(By::Pid, EPERM)], "new");
            let mut running = Running::new(spawn_sh("read line"));
            assert_eq!(tool::acts(), [OPENED, polled(By::Pid, EPERM)], "new");
            forbid(libc::SYS_waitid);

            stopping.feed("go\n");
            let error = stopping.run().expect_err("the run past its bound");
            assert_unstopped(&error, pid, "standard-output", libc::EPERM);
            await_state(pid, Some("sleep"), 'S');
            drop(stopping);
            assert_eq!(
                tool::acts(),
                [],
                "the stop or the drop acted on an unwaited tool"
            );

            running.feed("go\n");
            let error = running.run().expect_err("the run of an unwaited tool");
            assert_eq!(error.raw_os_error(), Some(libc::EPERM), "{error}");
            drop(running);
            assert_eq!(
                tool::acts(),
                [],
                "the run or the drop acted on an unwaited tool"
            );
        },
    );
}

#[test]
fn a_refused_descriptor_wait_ends_the_run_and_the_stop_with_its_error_and_no_wait_by_pid() {
    exact_child::run(
        "bind::tool_tests::a_refused_descriptor_wait_ends_the_run_and_the_stop_with_its_error_and_no_wait_by_pid",
        CHILD_DEADLINE,
        || {
            refuse_first(libc::SYS_waitid, libc::P_PIDFD, libc::EINVAL);
            let past = spawn_sh("read line; head -c 1048577 /dev/zero; exec sleep 60");
            forbid(libc::SYS_wait4);

            let child = spawn_sh("read line");
            let pid = child.id();
            let mut running = Running::new(child);
            assert_eq!(tool::acts(), [OPENED, RUNNING], "new");
            running.feed("go\n");
            await_state(pid, None, 'Z');
            let error = running.run().expect_err("the run of an unwaited tool");
            assert_eq!(error.raw_os_error(), Some(libc::EINVAL), "{error}");
            assert_eq!(tool::acts(), [polled(By::Descriptor, EINVAL)], "the run");
            drop(running);
            assert_eq!(tool::acts(), [], "the drop acted on an unwaited tool");
            assert!(is_child(pid), "a wait by PID reaped {pid}");

            let pid = past.id();
            let mut stopping = Running::new(past);
            assert_eq!(tool::acts(), [OPENED, RUNNING], "new");
            stopping.feed("go\n");
            let error = stopping.run().expect_err("the run past its bound");
            assert_unstopped(&error, pid, "standard-output", libc::EINVAL);
            assert_eq!(
                tool::acts(),
                [BY_DESCRIPTOR, polled(By::Descriptor, EINVAL)],
                "the stop"
            );
            await_state(pid, None, 'Z');
            assert!(is_child(pid), "a wait by PID reaped {pid}");

            let held = spawn_sh("exec sleep 60");
            let pid = held.id();
            let held = Running::new(held);
            assert_eq!(tool::acts(), [OPENED, RUNNING], "new");
            drop(held);
            assert_eq!(
                tool::acts(),
                [BY_DESCRIPTOR, blocked(By::Descriptor, EINVAL)],
                "the drop of a live tool"
            );
            await_state(pid, None, 'Z');
            assert!(is_child(pid), "a wait by PID reaped {pid}");
        },
    );
}

/// The C library's `waitid` returns an `int`: it narrows `NARROWED` to -1
/// and preserves the previous value of `errno`.
const NARROWED: i64 = 0xFFFF_FFFF;

type Reply = Result<i64, libc::c_int>;

type StopRow<'r> = (&'r [(libc::c_long, Reply)], Vec<Act>, (ErrorKind, String));

#[derive(Default)]
struct Replies {
    queued: Vec<(libc::c_long, Reply)>,
    seen: Vec<libc::c_long>,
}

impl Replies {
    fn set(held: &Mutex<Self>, queued: &[(libc::c_long, Reply)]) {
        *held.lock().unwrap_or_else(PoisonError::into_inner) = Self {
            queued: queued.to_vec(),
            seen: Vec::new(),
        };
    }

    fn seen(held: &Mutex<Self>, call: libc::c_long) -> usize {
        let held = held.lock().unwrap_or_else(PoisonError::into_inner);
        held.seen.iter().filter(|seen| **seen == call).count()
    }

    fn take(held: &Mutex<Self>, call: libc::c_long) -> Option<Reply> {
        let mut held = held.lock().unwrap_or_else(PoisonError::into_inner);
        held.seen.push(call);
        let next = held.queued.iter().position(|(queued, _)| *queued == call)?;
        Some(held.queued.remove(next).1)
    }
}

fn scripted<T: Send>(
    replies: &Mutex<Replies>,
    calls: &[libc::c_long],
    body: impl FnOnce() -> T + Send,
) -> T {
    answered(&reporting(calls), body, |call| {
        Replies::take(replies, libc::c_long::from(call.nr))
    })
}

fn stale(errno: libc::c_int) {
    // SAFETY: `__errno_location` returns the address of the calling
    // thread's `errno`, which lives as long as the thread.
    unsafe { *libc::__errno_location() = errno };
}

const POLL: libc::c_long = libc::SYS_ppoll;

/// A wrapper that returns a C `int` narrows `WIDE` to 0, the result of a
/// `waitid` that reported no change and of a `ppoll` that timed out.
const WIDE: i64 = 1 << 32;

#[test]
fn a_wait_and_a_poll_answered_with_a_multiple_of_two_to_the_32_fail() {
    exact_child::run(
        "bind::tool_tests::a_wait_and_a_poll_answered_with_a_multiple_of_two_to_the_32_fail",
        CHILD_DEADLINE,
        || {
            let tool = spawn_sh("read line");
            let replies = Mutex::new(Replies::default());
            let waited = scripted(&replies, &[libc::SYS_waitid], || {
                Replies::set(&replies, &[(libc::SYS_waitid, Ok(WIDE))]);
                let mut running = Running::new(tool);
                let confirmed = tool::acts();
                running.feed("go\n");
                let ran = running.run();
                (
                    confirmed,
                    ran.map_err(|error| (error.kind(), error.to_string())),
                )
            });
            let polled_once = scripted(&replies, &[POLL], || {
                Replies::set(&replies, &[(POLL, Ok(WIDE)), (POLL, Err(libc::EIO))]);
                let idled = tool::idle(CHILD_DEADLINE);
                (
                    idled.map_err(|error| (error.kind(), error.to_string())),
                    Replies::seen(&replies, POLL),
                )
            });
            let unwaited = format!("`waitid` returned {WIDE}, and its one success result is 0");
            let unpolled = format!("`ppoll` returned {WIDE} for 0 descriptors");
            assert_eq!(
                (waited, polled_once),
                (
                    (
                        vec![OPENED, polled(By::Pid, Found::Failed(None))],
                        Err((ErrorKind::InvalidData, unwaited))
                    ),
                    (Err((ErrorKind::InvalidData, unpolled)), 1)
                ),
                "a tool whose confirming wait was answered {WIDE}, which an `int` holds as 0, \
                 with its run, and a wait whose polls were answered {WIDE} and then `EIO`, with \
                 its count of polls"
            );
        },
    );
}

#[test]
fn a_tool_settles_as_released_only_on_an_echild_of_its_own_wait() {
    exact_child::run(
        "bind::tool_tests::a_tool_settles_as_released_only_on_an_echild_of_its_own_wait",
        CHILD_DEADLINE,
        || {
            const EINTR: Found = Found::Failed(Some(libc::EINTR));
            let forged = spawn_sh("read line; echo 123456789; exec sleep 20");
            let interrupted = spawn_sh("read line");
            let reaped = spawn_sh("exit 0");
            // SAFETY: `info` is a zeroed `siginfo_t` that outlives the call,
            // and `waitid` writes only to `info`.
            let waited = unsafe {
                let mut info: libc::siginfo_t = std::mem::zeroed();
                libc::waitid(libc::P_PID, reaped.id(), &raw mut info, libc::WEXITED)
            };
            assert_eq!(waited, 0, "premise: the case reaps one tool itself");
            let replies = Mutex::new(Replies::default());
            scripted(&replies, &[libc::SYS_pidfd_open, libc::SYS_waitid], || {
                let pid = forged.id();
                let answers = [
                    (libc::SYS_pidfd_open, Err(libc::ECHILD)),
                    (libc::SYS_waitid, Ok(NARROWED)),
                ];
                Replies::set(&replies, &answers);
                let mut running = Running::new(forged).within(8);
                let confirmed = tool::acts();
                running.feed("go\n");
                let error = running.run().expect_err("the run past its bound");
                assert_eq!(
                    (
                        confirmed,
                        stop_record(&error),
                        error.kind(),
                        error.to_string()
                    ),
                    (
                        vec![UNOPENED, polled(By::Pid, Found::Failed(None))],
                        None,
                        ErrorKind::InvalidData,
                        format!(
                            "tool {pid} passed its standard-output bound: `waitid` returned \
                             {NARROWED}, and its one success result is 0; its host effect is unknown"
                        ),
                    ),
                    "a running tool whose confirming wait was answered with {NARROWED} beside a \
                     stale `ECHILD`"
                );
                await_state(pid, Some("sleep"), 'S');
                drop(running);
                assert_eq!(
                    tool::acts(),
                    [],
                    "the stop or the drop acted on an unwaited tool"
                );

                let mut running = Running::new(reaped);
                assert_eq!(
                    tool::acts(),
                    [UNOPENED, polled(By::Pid, ECHILD)],
                    "new of a tool another wait reaped"
                );
                let error = running.run().expect_err("the run of a released tool");
                assert_eq!(error.raw_os_error(), Some(libc::ECHILD), "{error}");
                drop(running);
                assert_eq!(
                    tool::acts(),
                    [],
                    "the run or the drop acted on a released tool"
                );

                Replies::set(&replies, &[(libc::SYS_waitid, Err(libc::EINTR))]);
                let mut running = Running::new(interrupted);
                assert_eq!(tool::acts(), [OPENED, polled(By::Pid, EINTR)], "new");
                running.feed("go\n");
                let error = running.run().expect_err("the run of an unwaited tool");
                assert_eq!(error.raw_os_error(), Some(libc::EINTR), "{error}");
                drop(running);
                assert_eq!(
                    tool::acts(),
                    [],
                    "the run or the drop acted on an unwaited tool"
                );
            });
        },
    );
}

#[test]
fn a_blocking_wait_repeats_only_behind_an_eintr_of_its_own() {
    exact_child::run(
        "bind::tool_tests::a_blocking_wait_repeats_only_behind_an_eintr_of_its_own",
        CHILD_DEADLINE,
        || {
            let unsettled = Found::Failed(None);
            let rows: [(&[Reply], Found, usize, bool); 4] = [
                (&[Ok(NARROWED)], unsettled, 1, true),
                (&[Err(libc::EINTR), Ok(NARROWED)], unsettled, 2, true),
                (&[Ok(5)], unsettled, 1, true),
                (&[Err(libc::EINTR)], Found::Exited, 2, false),
            ];
            let tools = rows.map(|row| (spawn_sh("exec sleep 20"), row));
            let replies = Mutex::new(Replies::default());
            scripted(&replies, &[libc::SYS_waitid], || {
                for (tool, (answers, found, waits, unreaped)) in tools {
                    let pid = tool.id();
                    let running = Running::new(tool);
                    assert_eq!(tool::acts(), [OPENED, RUNNING], "new");
                    let queued: Vec<_> = answers
                        .iter()
                        .map(|answer| (libc::SYS_waitid, *answer))
                        .collect();
                    Replies::set(&replies, &queued);
                    stale(libc::EINTR);
                    drop(running);
                    assert_eq!(
                        (tool::acts(), Replies::seen(&replies, libc::SYS_waitid)),
                        (vec![BY_DESCRIPTOR, blocked(By::Descriptor, found)], waits),
                        "the drop's signal and wait, and its count of `waitid` calls, where \
                         the calls were answered {answers:?} in turn beside a stale `EINTR`"
                    );
                    Replies::set(&replies, &[]);
                    assert_eq!(is_child(pid), unreaped, "the waits answered {answers:?}");
                }
            });
        },
    );
}

#[test]
fn a_wait_answered_zero_beside_an_unwritten_record_fails() {
    exact_child::run(
        "bind::tool_tests::a_wait_answered_zero_beside_an_unwritten_record_fails",
        CHILD_DEADLINE,
        || {
            let unconfirmed = spawn_sh("read line");
            let [unsignalled, unreaped] = [(); 2].map(|()| spawn_sh("exec sleep 20"));
            let replies = Mutex::new(Replies::default());
            let reported = [libc::SYS_waitid, libc::SYS_pidfd_send_signal];
            scripted(&replies, &reported, || {
                let silent: (libc::c_long, Reply) = (libc::SYS_waitid, Ok(0));
                let unsettled = Found::Failed(None);
                Replies::set(&replies, &[silent]);
                let mut running = Running::new(unconfirmed);
                let confirmed = tool::acts();
                running.feed("go\n");
                let ran = running
                    .run()
                    .map_err(|error| (error.kind(), error.to_string()));
                drop(running);
                assert_eq!(
                    (
                        confirmed,
                        ran,
                        tool::acts(),
                        Replies::seen(&replies, libc::SYS_waitid)
                    ),
                    (
                        vec![OPENED, polled(By::Pid, unsettled)],
                        Err((
                            ErrorKind::InvalidData,
                            "`waitid` returned 0 and wrote no record".to_owned()
                        )),
                        vec![],
                        1
                    ),
                    "new, the run and the drop of a tool whose confirming wait was answered 0 \
                     with no record written, and the count of `waitid` calls"
                );

                let pid = unsignalled.id();
                let running = Running::new(unsignalled);
                assert_eq!(tool::acts(), [OPENED, RUNNING], "new");
                let refused = (libc::SYS_pidfd_send_signal, Err(libc::EPERM));
                Replies::set(&replies, &[refused, silent]);
                drop(running);
                assert_eq!(
                    (tool::acts(), Replies::seen(&replies, libc::SYS_waitid)),
                    (vec![BY_DESCRIPTOR, polled(By::Descriptor, unsettled)], 1),
                    "the drop of a live tool whose descriptor signal was answered `EPERM` and \
                     whose wait behind it 0 with no record written"
                );
                await_state(pid, Some("sleep"), 'S');

                let pid = unreaped.id();
                let running = Running::new(unreaped);
                assert_eq!(tool::acts(), [OPENED, RUNNING], "new");
                Replies::set(&replies, &[silent]);
                drop(running);
                assert_eq!(
                    (tool::acts(), Replies::seen(&replies, libc::SYS_waitid)),
                    (vec![BY_DESCRIPTOR, blocked(By::Descriptor, unsettled)], 1),
                    "the drop, whose blocking wait was answered 0 with no record written"
                );
                assert!(is_child(pid), "a wait the listener answered reaped {pid}");
            });
        },
    );
}

#[test]
fn a_failed_descriptor_signal_settles_no_tool_and_the_wait_behind_it_does() {
    exact_child::run(
        "bind::tool_tests::a_failed_descriptor_signal_settles_no_tool_and_the_wait_behind_it_does",
        CHILD_DEADLINE,
        || {
            let killed = [
                BY_DESCRIPTOR,
                polled(By::Descriptor, Found::Running),
                BY_PID,
                blocked(By::Descriptor, Found::Exited),
            ];
            let rows: [Reply; 3] = [Ok(-4096), Ok(5), Err(libc::ESRCH)];
            let tools = rows.map(|row| (spawn_sh("exec sleep 20"), row));
            let replies = Mutex::new(Replies::default());
            scripted(&replies, &[libc::SYS_pidfd_send_signal], || {
                for (tool, answer) in tools {
                    let pid = tool.id();
                    let running = Running::new(tool);
                    assert_eq!(tool::acts(), [OPENED, RUNNING], "new");
                    Replies::set(&replies, &[(libc::SYS_pidfd_send_signal, answer)]);
                    stale(libc::ESRCH);
                    drop(running);
                    assert_eq!(
                        (tool::acts(), is_child(pid)),
                        (killed.to_vec(), false),
                        "the drop of a live tool whose signal was answered {answer:?} beside a \
                         stale `ESRCH`"
                    );
                }
            });
        },
    );
}

#[test]
fn a_signal_by_pid_reads_as_sent_only_on_the_kill_s_own_answer() {
    exact_child::run(
        "bind::tool_tests::a_signal_by_pid_reads_as_sent_only_on_the_kill_s_own_answer",
        CHILD_DEADLINE,
        || {
            let refused = [BY_DESCRIPTOR, polled(By::Descriptor, Found::Running)];
            let unsent = std::io::Error::from_raw_os_error(libc::ESRCH);
            let sent = [refused.as_slice(), &[BY_PID]].concat();
            let rewaited = [sent.as_slice(), &refused[1..]].concat();
            let undecoded = "`kill` returned -4096 beside no error number of the kernel's";
            let rows: [StopRow<'_>; 3] = [
                (
                    &[
                        (libc::SYS_pidfd_send_signal, Ok(-4096)),
                        (libc::SYS_kill, Ok(-4096)),
                    ],
                    sent.clone(),
                    (ErrorKind::InvalidData, undecoded.to_owned()),
                ),
                (
                    &[
                        (libc::SYS_pidfd_send_signal, Err(libc::EPERM)),
                        (libc::SYS_rt_sigaction, Err(libc::ESRCH)),
                    ],
                    refused.to_vec(),
                    (
                        unsent.kind(),
                        format!("read the SIGCHLD disposition: {unsent}"),
                    ),
                ),
                (
                    &[
                        (libc::SYS_pidfd_send_signal, Err(libc::EPERM)),
                        (libc::SYS_kill, Err(libc::ESRCH)),
                    ],
                    rewaited,
                    (unsent.kind(), unsent.to_string()),
                ),
            ];
            let script = "read line; echo 123456789; exec sleep 20";
            let tools = rows.map(|row| (spawn_sh(script), row));
            let replies = Mutex::new(Replies::default());
            let reported = [
                libc::SYS_pidfd_send_signal,
                libc::SYS_kill,
                libc::SYS_rt_sigaction,
            ];
            scripted(&replies, &reported, || {
                for (tool, (answers, acts, (kind, cause))) in tools {
                    let pid = tool.id();
                    let mut running = Running::new(tool).within(8);
                    assert_eq!(tool::acts(), [OPENED, RUNNING], "new");
                    Replies::set(&replies, answers);
                    running.feed("go\n");
                    let error = running.run().expect_err("the run past its bound");
                    assert_eq!(
                        (
                            stop_record(&error),
                            error.kind(),
                            error.to_string(),
                            tool::acts()
                        ),
                        (
                            None,
                            kind,
                            format!(
                                "tool {pid} passed its standard-output bound: {cause}; its host \
                                 effect is unknown"
                            ),
                            acts
                        ),
                        "the stop of a live tool whose calls were answered {answers:?}"
                    );
                    await_state(pid, Some("sleep"), 'S');
                }
            });
        },
    );
}

#[test]
fn an_esrch_of_the_signal_by_pid_settles_a_confirmed_tool_only_behind_a_descriptor_wait() {
    exact_child::run(
        "bind::tool_tests::an_esrch_of_the_signal_by_pid_settles_a_confirmed_tool_only_behind_a_descriptor_wait",
        CHILD_DEADLINE,
        || {
            let script = "read line; echo 123456789; exec sleep 20";
            let [unconfirmed, released] = [(); 2].map(|()| spawn_sh(script));
            let replies = Mutex::new(Replies::default());
            let releasing = Mutex::new(false);
            let reported = [
                libc::SYS_pidfd_open,
                libc::SYS_pidfd_send_signal,
                libc::SYS_kill,
            ];
            let judge = |call: &libc::seccomp_data| {
                let number = libc::c_long::from(call.nr);
                let releasing = *releasing.lock().unwrap_or_else(PoisonError::into_inner);
                if releasing && number == libc::SYS_kill {
                    let pid = libc::pid_t::try_from(call.args[0]).expect("the tool's PID");
                    // SAFETY: `SIG_IGN` is a valid disposition for `SIGCHLD`, the case's own
                    // process confines the change to that case, and `kill` takes the PID and
                    // the signal by value.
                    let (ignored, killed) = unsafe {
                        (
                            libc::signal(libc::SIGCHLD, libc::SIG_IGN),
                            libc::kill(pid, libc::SIGKILL),
                        )
                    };
                    assert!(
                        ignored != libc::SIG_ERR && killed == 0,
                        "premise: the case ends tool {pid} with `SIGCHLD` ignored"
                    );
                    await_release(pid.unsigned_abs());
                }
                Replies::take(&replies, number)
            };
            let stopped = |tool: Child| {
                let pid = tool.id();
                let mut running = Running::new(tool).within(8);
                let confirmed = tool::acts();
                running.feed("go\n");
                let error = running.run().expect_err("the run past its bound");
                let unreaped = Stopped {
                    pid,
                    bound: Bound::Stdout,
                    reaped: false,
                };
                assert_eq!(stop_record(&error), Some(unreaped), "{error}");
                (pid, confirmed, tool::acts())
            };
            answered(
                &reporting(&reported),
                || {
                    let refused = (libc::SYS_pidfd_open, Err(libc::EPERM));
                    let unsent = (libc::SYS_kill, Err(libc::ESRCH));
                    Replies::set(&replies, &[refused, refused, unsent]);
                    let (pid, confirmed, acts) = stopped(unconfirmed);
                    assert_eq!(
                        (confirmed, acts),
                        (vec![UNOPENED, RUNNING], vec![UNOPENED, RUNNING, BY_PID]),
                        "new and the stop of a live tool whose opens were answered `EPERM` \
                         and whose signal by PID `ESRCH`"
                    );
                    await_state(pid, Some("sleep"), 'S');

                    let unsignalled = (libc::SYS_pidfd_send_signal, Err(libc::EPERM));
                    Replies::set(&replies, &[unsignalled, unsent]);
                    *releasing.lock().unwrap_or_else(PoisonError::into_inner) = true;
                    let (_, confirmed, acts) = stopped(released);
                    assert_eq!(
                        (confirmed, acts),
                        (
                            vec![OPENED, RUNNING],
                            vec![
                                BY_DESCRIPTOR,
                                polled(By::Descriptor, Found::Running),
                                BY_PID,
                                polled(By::Descriptor, ECHILD),
                            ]
                        ),
                        "new and the stop of a tool whose descriptor signal was answered \
                         `EPERM` and which the kernel released ahead of its signal by PID"
                    );
                },
                judge,
            );
        },
    );
}

#[test]
fn a_run_carries_an_os_code_of_fcntl_only_where_the_call_failed_with_it() {
    exact_child::run(
        "bind::tool_tests::a_run_carries_an_os_code_of_fcntl_only_where_the_call_failed_with_it",
        CHILD_DEADLINE,
        || {
            let failed = std::io::Error::from_raw_os_error(libc::EIO);
            let invalid = |told: String| (ErrorKind::InvalidData, None, told);
            let undecoded = "`fcntl` returned -4096 beside no error number of the kernel's";
            let unread = |result: i64| {
                invalid(format!(
                    "`fcntl` returned {result}, and its one success result is 0"
                ))
            };
            let rows = [
                (libc::F_GETFL, Ok(-4096), invalid(undecoded.to_owned())),
                (libc::F_GETFL, Ok(NARROWED), unread(NARROWED)),
                (libc::F_GETFL, Ok(WIDE), unread(WIDE)),
                (libc::F_SETFL, Ok(-4096), invalid(undecoded.to_owned())),
                (libc::F_SETFL, Ok(5), unread(5)),
                (libc::F_SETFL, Ok(WIDE), unread(WIDE)),
                (
                    libc::F_GETFL,
                    Err(libc::EIO),
                    (failed.kind(), Some(libc::EIO), failed.to_string()),
                ),
            ];
            let tools = rows.map(|row| (spawn_sh("exit 0"), row));
            let queued = Mutex::new(None::<(u64, Reply)>);
            let words = Mutex::new(Vec::new());
            let judge = |call: &libc::seccomp_data| {
                let mut queued = queued.lock().unwrap_or_else(PoisonError::into_inner);
                let (command, reply) = (*queued)?;
                if call.args[1] != command {
                    return None;
                }
                *queued = None;
                let mut words = words.lock().unwrap_or_else(PoisonError::into_inner);
                words.push(call.args);
                Some(reply)
            };
            answered(
                &reporting(&[libc::SYS_fcntl]),
                || {
                    for (tool, (command, answer, error)) in tools {
                        let mut running = Running::new(tool);
                        let command = u64::try_from(command).expect("a command");
                        *queued.lock().unwrap_or_else(PoisonError::into_inner) =
                            Some((command, answer));
                        stale(libc::ECHILD);
                        running.feed("go\n");
                        let ran = running.run().map_err(|error| {
                            (error.kind(), error.raw_os_error(), error.to_string())
                        });
                        let answered = std::mem::take(
                            &mut *words.lock().unwrap_or_else(PoisonError::into_inner),
                        );
                        let unused: Vec<_> = answered
                            .iter()
                            .map(|words| (words[1], words[3], words[4], words[5]))
                            .collect();
                        assert_eq!(
                            (ran, unused),
                            (Err(error), vec![(command, 0, 0, 0)]),
                            "the run of a tool whose `fcntl` with command {command} was \
                             answered {answer:?} beside a stale `ECHILD`, and the words of that \
                             call behind its third"
                        );
                    }
                },
                judge,
            );
        },
    );
}

#[test]
fn a_wait_of_a_second_and_a_fraction_sleeps_in_three_polls_at_most() {
    exact_child::run(
        "bind::tool_tests::a_wait_of_a_second_and_a_fraction_sleeps_in_three_polls_at_most",
        CHILD_DEADLINE,
        || {
            let interval = Duration::from_millis(1200);
            let replies = Mutex::new(Replies::default());
            scripted(&replies, &[POLL], || {
                let started = Instant::now();
                let waited = tool::idle(interval).map_err(|error| error.to_string());
                let took = started.elapsed();
                let polls = Replies::seen(&replies, POLL);
                assert!(
                    waited == Ok(()) && took >= interval && (1..=3).contains(&polls),
                    "a wait of {interval:?} answered {waited:?} after {took:?} and {polls} \
                     polls, each answered by the kernel"
                );
            });
        },
    );
}

fn asked(memory: &File, call: &libc::seccomp_data) -> Option<(i64, i64)> {
    let mut words = [0; 16];
    if call.args[2] == 0 || memory.read_exact_at(&mut words, call.args[2]).is_err() {
        return None;
    }
    let (seconds, nanos) = words.split_at(8);
    Some((
        i64::from_ne_bytes(seconds.try_into().ok()?),
        i64::from_ne_bytes(nanos.try_into().ok()?),
    ))
}

#[test]
fn a_poll_asks_for_the_whole_milliseconds_left_one_at_the_least_and_a_second_at_the_most() {
    exact_child::run(
        "bind::tool_tests::a_poll_asks_for_the_whole_milliseconds_left_one_at_the_least_and_a_second_at_the_most",
        CHILD_DEADLINE,
        || {
            let rows = [
                (Duration::ZERO, (0, 1_000_000)),
                (Duration::from_nanos(1), (0, 1_000_000)),
                (Duration::from_micros(999), (0, 1_000_000)),
                (Duration::from_millis(1), (0, 1_000_000)),
                (Duration::from_micros(1999), (0, 1_000_000)),
                (Duration::from_millis(250), (0, 250_000_000)),
                (Duration::from_micros(999_999), (0, 999_000_000)),
                (Duration::from_secs(1), (1, 0)),
                (Duration::new(1, 1), (1, 0)),
                (Duration::from_millis(1001), (1, 0)),
                (Duration::from_millis(5500), (1, 0)),
                (Duration::MAX, (1, 0)),
            ];
            let memory = File::open("/proc/self/mem").expect("this process's memory");
            let mut timeouts = Vec::new();
            let polled = answered(
                &reporting(&[POLL]),
                || {
                    rows.map(|(left, _)| {
                        descriptor::poll::<0>([], left).map_err(|error| error.to_string())
                    })
                },
                |call| {
                    timeouts.push(asked(&memory, call));
                    Some(Ok(0))
                },
            );
            assert_eq!(
                (polled, timeouts),
                (
                    rows.map(|_| Ok([])),
                    rows.map(|(_, timeout)| Some(timeout)).to_vec()
                ),
                "(each poll's answer, the timeout each `ppoll` asked for) over the times left \
                 {:?}",
                rows.map(|(left, _)| left)
            );
        },
    );
}

#[test]
fn a_run_whose_tool_is_silent_past_a_second_asks_each_poll_for_a_second_at_the_most() {
    exact_child::run(
        "bind::tool_tests::a_run_whose_tool_is_silent_past_a_second_asks_each_poll_for_a_second_at_the_most",
        CHILD_DEADLINE,
        || {
            let silent = Duration::from_millis(1500);
            let rows = [
                ("open", spawn_sh("read line; exec sleep 1.5")),
                (
                    "closed",
                    spawn_sh("read line; exec >&- 2>&-; exec sleep 1.5"),
                ),
            ];
            let memory = File::open("/proc/self/mem").expect("this process's memory");
            let timeouts = Mutex::new(Vec::new());
            let seen = answered(
                &reporting(&[POLL]),
                || {
                    rows.map(|(pipes, tool)| {
                        let pid = tool.id();
                        let mut running = Running::new(tool);
                        let fed = Instant::now();
                        running.feed("go\n");
                        await_state(pid, Some("sleep"), 'S');
                        let ran = running.run().map_err(|error| error.to_string());
                        let asked = std::mem::take(
                            &mut *timeouts.lock().unwrap_or_else(PoisonError::into_inner),
                        );
                        (pipes, ran, fed.elapsed(), asked)
                    })
                },
                |call| {
                    (timeouts.lock().unwrap_or_else(PoisonError::into_inner))
                        .push(asked(&memory, call));
                    None
                },
            );
            let sliced = |timeout: &Option<(i64, i64)>| {
                matches!(timeout, Some((0, 1..=999_999_999) | (1, 0)))
            };
            let wrong: Vec<_> = (seen.iter())
                .filter(|(_, ran, took, asked)| {
                    ran.as_deref() != Ok("")
                        || *took < silent
                        || asked.is_empty()
                        || !asked.iter().all(sliced)
                })
                .collect();
            assert!(
                wrong.is_empty(),
                "(the output pipes, the run's answer, its time from the input, the timeout each \
                 `ppoll` asked for): a run whose tool stays silent for {silent:?} polls once or \
                 more and asks each poll for a positive time of a second at the most: {wrong:?}"
            );
        },
    );
}

/// `tool::idle` counts time spent stopped toward its deadline.
#[test]
fn a_wait_stopped_past_its_bound_returns_within_a_second_of_the_resume() {
    exact_child::run(
        "bind::tool_tests::a_wait_stopped_past_its_bound_returns_within_a_second_of_the_resume",
        CHILD_DEADLINE,
        || {
            let bound = Duration::from_secs(3);
            let script = r#"read line; kill -STOP "$1"; sleep 4; echo resumed; kill -CONT "$1""#;
            let mut stopper = Reaped(
                Command::new("sh")
                    .args(["-c", script, "sh", &std::process::id().to_string()])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .spawn()
                    .expect("spawn sh"),
            );
            let mut stop = stopper.0.stdin.take().expect("a piped input");
            let mut marks = BufReader::new(stopper.0.stdout.take().expect("a piped output"));
            let started = Instant::now();
            let (mark, resumed, waited, returned) = thread::scope(|scope| {
                let resumed = scope.spawn(move || {
                    thread::sleep(Duration::from_millis(500));
                    stop.write_all(b"stop\n").expect("the stopper's line");
                    let mut mark = String::new();
                    marks.read_line(&mut mark).expect("the stopper's mark");
                    (mark, Instant::now())
                });
                let waited = tool::idle(bound).map_err(|error| error.to_string());
                let returned = Instant::now();
                let (mark, resumed) = resumed.join().expect("the thread that reads the mark");
                (mark, resumed, waited, returned)
            });
            assert!(
                mark == "resumed\n" && started + bound < resumed && resumed <= returned,
                "premise: the process stops inside the wait and resumes behind its bound: the \
                 mark {mark:?} came {:?} into a wait of {bound:?} that returned {:?} into it",
                resumed - started,
                returned - started
            );
            let behind = returned - resumed;
            assert!(
                waited == Ok(()) && behind <= Duration::from_secs(1),
                "a wait of {bound:?} whose process stopped inside it answered {waited:?} \
                 {behind:?} behind the resume"
            );
        },
    );
}

#[test]
fn a_poll_repeats_only_behind_an_eintr_of_its_own() {
    exact_child::run(
        "bind::tool_tests::a_poll_repeats_only_behind_an_eintr_of_its_own",
        CHILD_DEADLINE,
        || {
            let ended = std::io::Error::from_raw_os_error(libc::EIO);
            let undecoded = "`ppoll` returned -4096 beside no error number of the kernel's";
            let counted = "`ppoll` returned 1 for 0 descriptors";
            let rows = [
                (
                    Ok(-4096),
                    (ErrorKind::InvalidData, None, undecoded.to_owned()),
                    1,
                ),
                (Ok(1), (ErrorKind::InvalidData, None, counted.to_owned()), 1),
                (
                    Err(libc::EINTR),
                    (ended.kind(), Some(libc::EIO), ended.to_string()),
                    2,
                ),
            ];
            let replies = Mutex::new(Replies::default());
            scripted(&replies, &[POLL], || {
                for (answer, error, polls) in rows {
                    Replies::set(&replies, &[(POLL, answer), (POLL, Err(libc::EIO))]);
                    stale(libc::EINTR);
                    let waited = tool::idle(CHILD_DEADLINE)
                        .map_err(|error| (error.kind(), error.raw_os_error(), error.to_string()));
                    assert_eq!(
                        (waited, Replies::seen(&replies, POLL)),
                        (Err(error), polls),
                        "a wait whose polls were answered {answer:?} and then `EIO`, beside a \
                         stale `EINTR`, and its count of polls"
                    );
                }
            });
        },
    );
}

#[test]
fn a_tool_in_a_trace_stop_is_killed_through_its_descriptor_and_reaped() {
    exact_child::run(
        "bind::tool_tests::a_tool_in_a_trace_stop_is_killed_through_its_descriptor_and_reaped",
        CHILD_DEADLINE,
        || {
            let held = spawn_traced("exec sleep 60");
            let pid = held.id();
            await_state(pid, Some("sh"), 't');
            let held = Running::new(held);
            assert_eq!(tool::acts(), [OPENED, RUNNING], "new");
            drop(held);
            assert_eq!(
                tool::acts(),
                [BY_DESCRIPTOR, blocked(By::Descriptor, Found::Exited)],
                "the drop"
            );
            assert!(!is_child(pid), "the drop left {pid} unreaped");

            let past = spawn_traced(
                "exec 3<&0; { read line <&3; head -c 1048577 /dev/zero; } & exec sleep 60",
            );
            let pid = past.id();
            await_state(pid, Some("sh"), 't');
            let mut stopping = Running::new(past);
            resume(pid);
            await_state(pid, Some("sleep"), 't');
            stopping.feed("go\n");
            let error = stopping.run().expect_err("the run past its bound");
            drop(stopping);
            assert_eq!(
                stop_record(&error),
                Some(Stopped {
                    pid,
                    bound: Bound::Stdout,
                    reaped: true,
                }),
                "{error}"
            );
            assert!(!is_child(pid), "the stop left {pid} unreaped");
        },
    );
}

fn late_run(script: &str) -> Vec<Act> {
    let child = spawn_sh(script);
    let pid = child.id();
    let before = Instant::now();
    let mut running = Running::new(child);
    assert_eq!(tool::acts(), [OPENED, RUNNING], "new");
    let late = Duration::from_secs(8);
    assert!(LIMITS.cleanup < late && late < LIMITS.total, "{late:?}");
    thread::sleep(late);
    await_state(pid, Some("sleep"), 'S');
    let error = running.run().expect_err("the run past its deadline");
    let elapsed = before.elapsed();
    assert_eq!(error.kind(), ErrorKind::TimedOut, "{error}");
    assert_eq!(
        stop_record(&error),
        Some(Stopped {
            pid,
            bound: Bound::Deadline,
            reaped: true,
        }),
        "{error}"
    );
    assert!(
        elapsed >= LIMITS.total && elapsed < LIMITS.total + LIMITS.cleanup,
        "{elapsed:?}"
    );
    tool::acts()
}

#[test]
fn a_run_begun_eight_seconds_after_new_ends_inside_the_deadline_and_the_cleanup_bound_from_new() {
    exact_child::run(
        "bind::tool_tests::a_run_begun_eight_seconds_after_new_ends_inside_the_deadline_and_the_cleanup_bound_from_new",
        CHILD_DEADLINE,
        || {
            let ran = late_run("exec <&- >&- 2>&-; exec sleep 60");
            let signal = ran.iter().position(|act| *act == BY_DESCRIPTOR);
            let (waits, stopped) = ran.split_at(signal.unwrap_or(0));
            assert!(
                !waits.is_empty()
                    && waits
                        .iter()
                        .all(|act| *act == polled(By::Descriptor, Found::Running))
                    && reaped_through_descriptor(&stopped[1..]),
                "the run: {ran:?}"
            );
        },
    );
}

#[test]
fn a_run_begun_eight_seconds_after_new_ends_its_capture_at_the_deadline_from_new() {
    exact_child::run(
        "bind::tool_tests::a_run_begun_eight_seconds_after_new_ends_its_capture_at_the_deadline_from_new",
        CHILD_DEADLINE,
        || {
            let ran = late_run("exec sleep 60");
            assert!(
                ran.first() == Some(&BY_DESCRIPTOR) && reaped_through_descriptor(&ran[1..]),
                "the run: {ran:?}"
            );
        },
    );
}

#[test]
fn a_released_spawn_outside_a_one_case_child_panics_and_leaves_sigchld_as_it_stood() {
    const ID: &str = "bind::tool_tests::a_released_spawn_outside_a_one_case_child_panics_and_leaves_sigchld_as_it_stood";
    const UNMARKED: &str = "KESTRIKE_TOOL_TESTS_UNMARKED";
    if std::env::var_os(UNMARKED).is_none() {
        let env = [(UNMARKED, std::ffi::OsStr::new("1"))];
        let child = exact_child::ExactChild::spawn_under("env", &["-u", "EXACT_CHILD"], ID, &env);
        let child = child.expect("the unmarked process starts");
        let outcome = child.finish(Instant::now() + CHILD_DEADLINE);
        assert!(exact_child::credited(ID, &outcome), "{outcome:?}");
        return;
    }
    exact_child::report(&exact_child::entered(ID));
    let action = || super::lock_state_path_tests::sigchld(None).expect("SIGCHLD's action reads");
    let before = action();
    assert!(
        super::lock_state_path_tests::keeps_ended_children(&before),
        "premise: an ended child stays until a wait"
    );
    let refused = std::panic::catch_unwind(|| drop(spawn_released_at_exit("exit 0"))).err();
    let text = refused.and_then(|refused| {
        let text = refused
            .downcast_ref::<&str>()
            .map(|text| (*text).to_owned());
        text.or_else(|| refused.downcast_ref::<String>().cloned())
    });
    let refused = text.is_some_and(|text| text.contains("belongs in a one-case child"));
    assert!(refused, "the call panics with no marker");
    let after = action();
    assert_eq!(
        (after.sa_sigaction, after.sa_flags),
        (before.sa_sigaction, before.sa_flags),
        "SIGCHLD's handler and flags"
    );
}
