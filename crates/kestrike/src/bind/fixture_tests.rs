//! The spawn guard of the fixture module: a child a test starts through
//! [`status_quiet`] or [`output_quiet`] starts only once no fixture and no
//! test that holds a membership lives, and none begins until the child has
//! executed, so the child shares no lock file that one of them has open.
//!
//! The stand-in writer of the fixture module: a file that [`executable_beside`]
//! wrote starts while a copy of this process lives that the call's step forked
//! ahead of the writer's child, and the module's copy of the writer has the
//! text of the measurement cell's. The writer opens no file of the stand-in's
//! directory in this process, and the step runs ahead of the child's start.
//!
//! The `not run` road of the fixture module: a case whose premise the host
//! does not give hands its reason to [`not_run`], which fails the case where
//! [`REQUIRE_BODY`] requires its body, and no source of the binder writes
//! that function's line itself.

use std::any::Any;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Output, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use super::fixture::{
    EXPIRED, LIVE, Live, QUIET, REQUIRE_BODY, body_ran, data_opened, executable_beside,
    inotify_premise, not_run, output_quiet, quiet_noting, quiet_within, run_body, spawn_quiet,
    status_quiet, tools_from, written_by_a_child,
};
use super::lock_directory_tests::body;
use super::lock_state_path_tests::Sleeper;
use crate::exact_child::{self, ExactChild, Outcome};
use crate::oracle::guard_tests::{literal_tokens, sources};

/// How long a test holds its state before it reads what the other thread
/// did. A child started at once makes its directory, and a membership let in
/// at once begins, well inside this time; one held off does neither, however
/// long it is.
const HELD: Duration = Duration::from_millis(200);

/// While a membership lives, the child of a [`status_quiet`] call on another
/// thread has not run. Once the membership ends the call returns, and the
/// child has run to its end.
#[test]
fn a_child_of_status_quiet_starts_only_after_the_last_membership_ends() {
    let scratch = crate::scratch::own_dir(&super::fixture::temp_base(), "status-quiet", 0o700);
    let made = scratch.join("made");
    let live = Live::enter();
    let (calling, called) = mpsc::channel();
    let spawner = thread::spawn({
        let made = made.clone();
        move || {
            calling.send(()).unwrap();
            status_quiet(Command::new("mkdir").arg(made))
        }
    });
    called.recv().unwrap();
    thread::sleep(HELD);
    let early = made.exists();
    drop(live);
    let status = spawner.join().unwrap().unwrap();
    let late = made.exists();
    fs::remove_dir_all(&scratch).unwrap();
    assert!(!early, "the child ran while a membership lived");
    assert!(late, "the child did not run once none lived: {status}");
}

/// How long a test waits for a membership that a helper whose guard ends at
/// the child's exec lets in at once. Such a helper never uses the time up;
/// one that keeps the guard while the child runs lets none in, however long
/// it is.
const LET_IN: Duration = Duration::from_secs(10);

/// Calls `spawn` on a thread of its own with a command whose child stops at a
/// `pre_exec` hook, after its fork and before its exec, and once let go
/// executes `cat` on a pipe the test holds, so it runs until the test closes
/// that pipe. Returns whether a [`Live::enter`] on another thread came back
/// while the child stood at the hook, and whether it came back by the time
/// [`LET_IN`] had passed with the child still running.
///
/// `Command::spawn` returns only when the child has executed, so a helper
/// that holds the spawn guard across it holds the guard for as long as the
/// child stands at the hook, and one that ends the guard there lets the
/// membership in while the child runs.
fn membership_around_a_child_held_before_its_exec(case: &str, spawn: HeldSpawn) -> (bool, bool) {
    let (spawner, pid, mut release) = held_before_its_exec(case, spawn);
    let (entering, entered) = mpsc::channel();
    let member = thread::spawn(move || {
        let live = Live::enter();
        // The test has stopped listening where the membership began late.
        let _ = entering.send(());
        drop(live);
    });
    let early = entered.recv_timeout(HELD).is_ok();
    let written = release.write_all(&[0]);
    let late = early || entered.recv_timeout(LET_IN).is_ok();
    // The child's `cat` reads the gate to its end, which is here.
    drop(release);
    let spawned = spawn_ended(case, spawner, Some(pid), LET_IN);
    let member = joined_within(case, member, LET_IN);
    written.expect("the gate takes its byte");
    spawned
        .unwrap_or_else(|left| panic!("the gate is written and closed, and {left}"))
        .unwrap();
    let Ok(member) = member else {
        panic!("the member's thread still runs {LET_IN:?} after the spawn's end")
    };
    member.unwrap();
    (early, late)
}

/// `one_case_child` requires the process marker to name `case`.
fn one_case_child(case: &str) {
    assert!(
        crate::exact_child::is_child(case),
        "{case}: a held child is settled only in the one-case child of its case"
    );
}

/// `Err` returns `thread` unjoined when it still runs at `bound`.
fn joined_within<T>(
    case: &str,
    thread: thread::JoinHandle<T>,
    bound: Duration,
) -> Result<thread::Result<T>, thread::JoinHandle<T>> {
    one_case_child(case);
    let until = Instant::now() + bound;
    while !thread.is_finished() {
        if Instant::now() >= until {
            return Err(thread);
        }
        thread::sleep(Duration::from_millis(10));
    }
    Ok(thread.join())
}

/// `spawn_ended` joins the spawning thread of a held child within `wait` and returns its spawn's result. If the
/// first join times out, `spawn_ended` attempts to send `SIGKILL` to `pid` and waits another [`GATE_WATCH`] for the
/// spawning thread; `Err` reports the signal and join outcomes. If the join times out with `pid == None`, `Err`
/// reports that the thread still runs.
fn spawn_ended(
    case: &str,
    spawner: thread::JoinHandle<io::Result<()>>,
    pid: Option<libc::pid_t>,
    wait: Duration,
) -> Result<io::Result<()>, String> {
    let spawner = match joined_within(case, spawner, wait) {
        Ok(spawned) => return spawned.map_err(|_| "the spawning thread panicked".to_owned()),
        Err(spawner) => spawner,
    };
    let Some(pid) = pid else {
        return Err(format!(
            "the spawn had not returned after {wait:?}; no process ID was reported, so no signal was sent and the spawning thread still runs"
        ));
    };
    let killed = kill_unreaped_child(case, pid);
    let joined = joined_within(case, spawner, GATE_WATCH).map_err(|_| "the thread still runs");
    Err(format!(
        "the spawn had not returned after {wait:?}; SIGKILL to {pid} sent {killed}, and within {GATE_WATCH:?} more the spawning thread's join read {joined:?}"
    ))
}

/// The [`held_before_its_exec`] hook fails the spawn with `ETIMEDOUT` when its gate wait expires.
const GATE_WATCH: Duration = LET_IN.saturating_mul(3);

#[derive(Clone, Copy)]
enum HeldSpawn {
    Status,
    Output,
}

/// Runs `spawn` on a thread of its own with a `cat` command whose `pre_exec` hook closes the child's copy of the
/// gate's write end, writes the child's 4-byte process ID to the readiness pipe, then waits up to [`GATE_WATCH`] for
/// one byte on the gate. Once that byte arrives the child executes `cat` with the gate as its standard input.
/// Returns the spawning thread, the child's process ID and the gate's write end once the hook has reported that ID.
///
/// The hook fails the spawn with `ENODATA` where the gate reaches its end unwritten, which happens once every copy
/// of its write end is closed, and with `ETIMEDOUT` where [`GATE_WATCH`] passes first.
fn held_before_its_exec(case: &str, spawn: HeldSpawn) -> Held {
    held_within(case, spawn, GATE_WATCH, LET_IN)
}

type Held = (
    thread::JoinHandle<io::Result<()>>,
    libc::pid_t,
    io::PipeWriter,
);

/// `Ok(false)` means `poll` reported a timeout and the subsequent deadline check found that `bound` had elapsed.
/// `readable_within` retries `EINTR` with the remaining time. The forked child's pre-exec hook requires
/// `readable_within` to use allocation-free, async-signal-safe operations.
pub(super) fn readable_within(fd: std::os::fd::RawFd, bound: Duration) -> io::Result<bool> {
    let until = Instant::now() + bound;
    loop {
        let left = until.saturating_duration_since(Instant::now());
        let left =
            libc::c_int::try_from(left.as_micros().div_ceil(1000)).unwrap_or(libc::c_int::MAX);
        let mut ready = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: `ready` is one initialized record that this frame owns for the call.
        match unsafe { libc::poll(&mut ready, 1, left) } {
            0 if Instant::now() >= until => return Ok(false),
            0 => {}
            1 => return Ok(true),
            _ => {
                let error = io::Error::last_os_error();
                if error.raw_os_error() != Some(libc::EINTR) {
                    return Err(error);
                }
            }
        }
    }
}

/// `watch` bounds the pre-exec hook's wait for the gate.
fn held_within(case: &str, spawn: HeldSpawn, watch: Duration, report: Duration) -> Held {
    one_case_child(case);
    let (mut reached, standing) = io::pipe().unwrap();
    let (gate, release) = io::pipe().unwrap();
    let (standing_fd, gate_fd) = (standing.as_raw_fd(), gate.as_raw_fd());
    let release_fd = release.as_raw_fd();
    let spawner = thread::spawn(move || {
        let mut command = Command::new("cat");
        // SAFETY: the hook runs in the forked child ahead of its exec and calls
        // only `close`, `getpid`, `write`, `poll`, `read` and `dup2`, which are
        // async-signal-safe, on values of its own stack and on descriptors the
        // child inherited; its errors carry raw numbers and allocate nothing.
        // The hook requires async-signal-safe operations throughout
        // `readable_within`, including deadline arithmetic and error handling.
        // The command stays on the spawning thread, which calls the selected
        // helper once. This thread holds `standing` and `gate` until that call
        // returns, and the calling thread holds `release` until the hook has
        // reported its process ID, so each number names an open pipe end at
        // the fork of that call. The hook closes its copy of the gate's write
        // end first, so the gate reaches its end once the parent drops its
        // writer unwritten.
        unsafe {
            command.pre_exec(move || {
                let pid = libc::getpid().to_ne_bytes();
                if libc::close(release_fd) != 0
                    || libc::write(standing_fd, pid.as_ptr().cast(), pid.len())
                        != pid.len().cast_signed()
                {
                    return Err(io::Error::last_os_error());
                }
                if !readable_within(gate_fd, watch)? {
                    return Err(io::Error::from_raw_os_error(libc::ETIMEDOUT));
                }
                let mut byte = [0_u8];
                match libc::read(gate_fd, byte.as_mut_ptr().cast(), 1) {
                    1 => {}
                    0 => return Err(io::Error::from_raw_os_error(libc::ENODATA)),
                    _ => return Err(io::Error::last_os_error()),
                }
                if libc::dup2(gate_fd, libc::STDIN_FILENO) != libc::STDIN_FILENO {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let spawned = match spawn {
            HeldSpawn::Status => status_quiet(&mut command).map(drop),
            HeldSpawn::Output => output_quiet(&mut command).map(drop),
        };
        drop((standing, gate));
        spawned
    });
    let mut pid = [0_u8; size_of::<libc::pid_t>()];
    let reported = readable_within(reached.as_raw_fd(), report).and_then(|ready| {
        if ready {
            reached.read_exact(&mut pid)
        } else {
            Err(io::Error::from_raw_os_error(libc::ETIMEDOUT))
        }
    });
    if let Err(error) = reported {
        let spawned = spawn_ended(case, spawner, None, report / 2);
        panic!(
            "{case}: the child reported no process ID within {report:?} ({error}); the spawning thread: {spawned:?}"
        )
    }
    let pid = libc::pid_t::from_ne_bytes(pid);
    assert!(pid > 0, "the child reported process ID {pid}");
    (spawner, pid, release)
}

/// After `waitid` reports a child of this process with no exit event, `kill_unreaped_child` attempts `SIGKILL`
/// through the same process descriptor and returns whether the signal was sent. The descriptor is opened from the
/// number `pid` through [`kept_threads::descriptor::of_child`], so a reused number that names another running
/// child of this process passes the check. `kill_unreaped_child` returns `false` when the open is refused or
/// `waitid` reports an exit event. When a filter makes `pidfd_open` return 0, `kill_unreaped_child` preserves the
/// existing descriptor 0.
fn kill_unreaped_child(case: &str, pid: libc::pid_t) -> bool {
    one_case_child(case);
    let opened = u32::try_from(pid)
        .map_err(io::Error::other)
        .and_then(kept_threads::descriptor::of_child);
    let Ok(descriptor) = opened else {
        return false;
    };
    let fd = descriptor.as_raw_fd();
    // SAFETY: A null `siginfo_t` pointer selects `kill` semantics for `pidfd_send_signal`. `waitid` receives a
    // writable, zero-initialized `siginfo_t` in this frame. All-zero bytes are valid for `siginfo_t`. `descriptor`
    // keeps `fd` open across both calls. `si_pid()` reads the initialized `si_pid` field. After a successful
    // `waitid`, a zero `si_pid` means `waitid` observed no exit event.
    unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        let flags = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
        let ours = libc::waitid(libc::P_PIDFD, fd.unsigned_abs(), &mut info, flags) == 0;
        let running = ours && info.si_pid() == 0;
        let (signal, none): (libc::c_long, libc::c_long) = (libc::SIGKILL.into(), 0);
        let sent = [libc::c_long::from(fd), signal, none, none, none, none];
        let [first, second, third, fourth, fifth, sixth] = sent;
        let call = libc::SYS_pidfd_send_signal;
        running && libc::syscall(call, first, second, third, fourth, fifth, sixth) == 0
    }
}

#[test]
fn a_child_held_before_its_exec_ends_where_its_gate_is_dropped_unwritten() {
    let id = "bind::fixture_tests::a_child_held_before_its_exec_ends_where_its_gate_is_dropped_unwritten";
    crate::exact_child::run(id, Duration::from_secs(60), || {
        let (spawner, pid, release) = held_before_its_exec(id, HeldSpawn::Status);
        drop(release);
        let spawned = spawn_ended(id, spawner, Some(pid), LET_IN)
            .unwrap_or_else(|left| panic!("the gate's writer is dropped, and {left}"));
        let refused = spawned.as_ref().err().and_then(io::Error::raw_os_error);
        assert_eq!(
            refused,
            Some(libc::ENODATA),
            "the hook did not read its gate's end: {spawned:?}"
        );
    });
}

/// A gate that stays open and unwritten past the hook's watch fails the spawn with `ETIMEDOUT`.
#[test]
fn a_child_held_before_its_exec_fails_its_spawn_where_its_gate_stays_unwritten_past_the_watch() {
    let id = "bind::fixture_tests::a_child_held_before_its_exec_fails_its_spawn_where_its_gate_stays_unwritten_past_the_watch";
    crate::exact_child::run(id, Duration::from_secs(60), || {
        let began = Instant::now();
        let (spawner, pid, release) = held_within(id, HeldSpawn::Status, BRIEF, LET_IN);
        let spawned = spawn_ended(id, spawner, Some(pid), LET_IN);
        let took = began.elapsed();
        drop(release);
        let spawned =
            spawned.unwrap_or_else(|left| panic!("the gate stays open and unwritten, and {left}"));
        let refused = spawned.as_ref().err().and_then(io::Error::raw_os_error);
        assert_eq!(
            refused,
            Some(libc::ETIMEDOUT),
            "the hook did not end at its watch of {BRIEF:?}: {spawned:?}"
        );
        assert!(
            took >= BRIEF,
            "the spawn failed {took:?} after the helper's call, ahead of its watch of {BRIEF:?}"
        );
        assert_eq!(*spawn_quiet(), 0);
    });
}

const REPORT: Duration = Duration::from_secs(2);

/// When a spawn stalls before the hook reports, `held_within` names the case in its panic message.
#[test]
fn a_spawn_stalled_ahead_of_its_report_fails_the_helper_no_earlier_than_its_report_bound() {
    let id = "bind::fixture_tests::a_spawn_stalled_ahead_of_its_report_fails_the_helper_no_earlier_than_its_report_bound";
    crate::exact_child::run(id, Duration::from_secs(60), || {
        // The retained `Live` membership keeps `status_quiet` blocked in `spawn_quiet` before the fork.
        std::mem::forget(Live::enter());
        let began = Instant::now();
        let caught = std::panic::catch_unwind(AssertUnwindSafe(|| {
            drop(held_within(id, HeldSpawn::Status, GATE_WATCH, REPORT));
        }));
        let took = began.elapsed();
        let payload = caught.expect_err("the helper returned a child that reported no process ID");
        let text = payload
            .downcast_ref::<String>()
            .expect("the helper's panic carries a text");
        let opening = format!("{id}: the child reported no process ID within {REPORT:?}");
        assert!(text.starts_with(&opening), "{text}");
        assert!(
            took >= REPORT,
            "the helper panicked {took:?} into a report bound of {REPORT:?}"
        );
    });
}

/// `state_of` returns the state letter that follows the command's closing parenthesis in `/proc/<pid>/stat`. `Z`
/// names a process that has ended and waits for its parent's reaping.
fn state_of(pid: u32) -> Option<char> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    stat.rsplit_once(')')?.1.trim_start().chars().next()
}

#[test]
fn kill_unreaped_child_signals_a_running_child_and_no_ended_one() {
    use std::os::unix::process::ExitStatusExt;
    let id = "bind::fixture_tests::kill_unreaped_child_signals_a_running_child_and_no_ended_one";
    crate::exact_child::run(id, Duration::from_secs(60), || {
        let start = |command: &mut Command| {
            let quiet = spawn_quiet();
            let child = command.stdin(std::process::Stdio::null()).spawn();
            drop(quiet);
            child.unwrap()
        };
        let number = |child: &std::process::Child| libc::pid_t::try_from(child.id()).unwrap();
        let mut ended = start(&mut Command::new("true"));
        let until = Instant::now() + LET_IN;
        while state_of(ended.id()) != Some('Z') {
            assert!(
                Instant::now() < until,
                "child {} had not ended within {LET_IN:?}",
                ended.id()
            );
            thread::sleep(Duration::from_millis(10));
        }
        let sent = kill_unreaped_child(id, number(&ended));
        let status = ended.wait().unwrap();
        assert!(!sent, "an ended, unreaped child was sent SIGKILL");
        assert!(status.success(), "the ended child's status: {status}");
        let mut running = start(Command::new("sleep").arg("60"));
        let sent = kill_unreaped_child(id, number(&running));
        if !sent {
            let _ = running.kill();
        }
        let status = running.wait().unwrap();
        assert!(sent, "a running child was sent no signal");
        assert_eq!(
            status.signal(),
            Some(libc::SIGKILL),
            "the running child's status: {status}"
        );
    });
}

/// A filter answers `pidfd_open` with 0, the number of the case's standard input.
/// `kill_unreaped_child` returns `false` and preserves the file referenced by descriptor 0.
#[test]
fn kill_unreaped_child_owns_no_descriptor_zero_from_pidfd_open() {
    use std::os::unix::fs::MetadataExt;
    let id = "bind::fixture_tests::kill_unreaped_child_owns_no_descriptor_zero_from_pidfd_open";
    crate::exact_child::run(id, Duration::from_secs(60), || {
        let zero = || fs::metadata("/proc/self/fd/0").map(|file| (file.dev(), file.ino()));
        let before = zero().expect("premise: descriptor 0 is open");
        let quiet = spawn_quiet();
        let running = Command::new("sleep")
            .arg("60")
            .stdin(std::process::Stdio::null())
            .spawn();
        drop(quiet);
        let mut running = running.unwrap();
        super::tool_tests::refuse(libc::SYS_pidfd_open, 0);
        let sent = kill_unreaped_child(id, libc::pid_t::try_from(running.id()).unwrap());
        let after = zero().ok();
        let _ = running.kill();
        let _ = running.wait();
        assert!(!sent, "a signal went through descriptor 0");
        assert_eq!(
            after,
            Some(before),
            "the refused open closed or replaced descriptor 0"
        );
    });
}

#[test]
fn kill_unreaped_child_signals_no_process_of_another_parent() {
    use std::io::BufRead;
    use std::process::Stdio;
    let id = "bind::fixture_tests::kill_unreaped_child_signals_no_process_of_another_parent";
    crate::exact_child::run(id, Duration::from_secs(60), || {
        let script = "sleep 60 >/dev/null 2>&1 & echo $!; read line; kill -9 $!; wait";
        let quiet = spawn_quiet();
        let shell = Command::new("sh")
            .args(["-c", script])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn();
        drop(quiet);
        let mut shell = shell.unwrap();
        let mut line = String::new();
        io::BufReader::new(shell.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let grandchild: u32 = line.trim().parse().expect("the shell prints a process ID");
        let sent = kill_unreaped_child(id, libc::pid_t::try_from(grandchild).unwrap());
        thread::sleep(BRIEF);
        let state = state_of(grandchild);
        drop(shell.stdin.take());
        let status = shell.wait().unwrap();
        assert!(!sent, "a process of another parent was sent SIGKILL");
        assert!(
            state.is_some_and(|state| state != 'Z'),
            "process {grandchild} read state {state:?} {BRIEF:?} behind the call"
        );
        assert!(status.success(), "the shell ended with {status}");
        assert_eq!(state_of(grandchild), None, "the shell reaped {grandchild}");
    });
}

/// While the child of a [`status_quiet`] call has yet to execute, no
/// membership begins: the helper holds the spawn guard through the spawn.
/// Once the child has executed one begins while the child still runs: the
/// guard ends there and not at the child's end.
#[test]
fn no_membership_begins_until_a_child_of_status_quiet_has_executed() {
    let id = "bind::fixture_tests::no_membership_begins_until_a_child_of_status_quiet_has_executed";
    no_membership_begins_until_executed(id, HeldSpawn::Status);
}

/// The same for [`output_quiet`].
#[test]
fn no_membership_begins_until_a_child_of_output_quiet_has_executed() {
    let id = "bind::fixture_tests::no_membership_begins_until_a_child_of_output_quiet_has_executed";
    no_membership_begins_until_executed(id, HeldSpawn::Output);
}

/// `MEMBERSHIP_CASE` bounds the child run by `exact_child::run`.
const MEMBERSHIP_CASE: Duration = Duration::from_secs(120);

/// The case runs in a one-case child, so the only spawn guard its membership meets is the helper's own.
fn no_membership_begins_until_executed(id: &str, spawn: HeldSpawn) {
    crate::exact_child::run(id, MEMBERSHIP_CASE, || {
        let (early, late) = membership_around_a_child_held_before_its_exec(id, spawn);
        assert!(
            !early,
            "a membership began while the child had yet to execute"
        );
        assert!(late, "no membership began while the child ran");
    });
}

/// The mount point of the mount `id` and whether that mount carries the option `noexec`, by `table`, the bytes
/// of a `mountinfo` file: the line whose first field is `id` in decimal digits holds the mount point as its
/// fifth field and the mount's options as its sixth, split at commas. `None` where no line begins with `id`, or
/// that line ends ahead of its sixth field.
///
/// The table is read as bytes and as no text. The kernel writes a mount point's bytes as they are, but for a
/// space, a tab, a newline and a backslash, which it writes in octal: a line can hold bytes that are no UTF-8,
/// and no field holds a space. The options behind the line's ` - ` are the file system's and not the mount's.
///
/// The function's text is that of the measurement cell's binding cases
/// (`storage/device/spdk/hardware_tests/cell/binding_tests.rs`), and a case of this module holds the two texts
/// equal. The two modules cannot share the function: no file of the cell's directory but its binding file names
/// an item of this module (`cell/start-commit-recipe.md`), and this module cannot name an item of the cell's.
fn mounted_at(table: &[u8], id: u64) -> Option<(&[u8], bool)> {
    let id = id.to_string();
    let mut fields = (table.split(|byte| *byte == b'\n'))
        .map(|line| line.split(|byte| *byte == b' '))
        .find_map(|mut fields| (fields.next() == Some(id.as_bytes())).then_some(fields))?;
    let (point, options) = (fields.nth(3)?, fields.next()?);
    let noexec = (options.split(|byte| *byte == b',')).any(|option| option == b"noexec");
    Some((point, noexec))
}

/// The ID of the mount that `dir` itself stands on: `statx` reports it for a descriptor of `dir` that is opened
/// with `O_PATH`, which asks for no right to read the directory and follows no mount of its parent's in its
/// place. A directory that is a mount of its own has another ID than the directory that holds it.
///
/// # Errors
///
/// A line that says why the mount is not known: `dir` is not opened, or `statx` gives no mount ID for it.
fn mount_id(dir: &Path) -> Result<u64, String> {
    use std::os::fd::AsFd;
    use std::os::unix::fs::OpenOptionsExt;
    let held = (fs::OpenOptions::new().read(true))
        .custom_flags(libc::O_PATH)
        .open(dir)
        .map_err(|error| format!("{} is not opened: {error}", dir.display()))?;
    crate::scratch::mount_of(held.as_fd())
        .map_err(|error| format!("statx gives no mount ID for {}: {error}", dir.display()))
}

/// Whether the mount `id` carries the option `noexec`, by `table`, the bytes of a `mountinfo` file. There are
/// three answers: the mount's point where it carries the option, `None` where it carries none, and an error
/// where it is not known.
///
/// # Errors
///
/// The line of `id` where the ID is not known, and a line of its own where `table` is not read or holds no line
/// of the ID that [`mounted_at`] reads.
fn noexec_by(
    id: Result<u64, String>,
    table: io::Result<Vec<u8>>,
) -> Result<Option<std::ffi::OsString>, String> {
    use std::os::unix::ffi::OsStringExt;
    let id = id?;
    let table = table.map_err(|error| format!("the thread's mountinfo is not read: {error}"))?;
    let (point, noexec) = mounted_at(&table, id)
        .ok_or_else(|| format!("the thread's mountinfo holds no line of the mount {id}"))?;
    Ok(noexec.then(|| std::ffi::OsString::from_vec(point.to_vec())))
}

/// The mount point of the mount that `dir` itself stands on, where that mount carries the option `noexec`, and
/// `None` where it carries none. The kernel starts no file of a `noexec` mount, whoever wrote the file and
/// whatever its mode. A case that starts a file it wrote under `dir` therefore asks this of that directory
/// first and ends through [`not_run`] with a line that names the mount: there a refused start says nothing of
/// the file or of its writer.
///
/// # Errors
///
/// As [`noexec_by`] for the ID that [`mount_id`] gives and the calling thread's `mountinfo`: the mount is then
/// not known, which is neither of the two answers.
fn noexec_mount(dir: &Path) -> Result<Option<std::ffi::OsString>, String> {
    noexec_by(mount_id(dir), fs::read("/proc/thread-self/mountinfo"))
}

/// The text of the function `mounted_at` in `source`, from its signature's line to its last line.
fn reader_text(source: &str) -> &str {
    let from = source
        .find("\nfn mounted_at(")
        .expect("the signature's line");
    let length = source[from..].find("\n}\n").expect("the last line") + 2;
    &source[from..from + length]
}

/// This module's `mounted_at` has the text of the measurement cell's, line for line, so what the case of the
/// reader over bytes shows of this module's copy holds for the cell's while the two texts are equal.
#[test]
fn the_fixture_tests_reader_of_a_mount_s_line_has_the_text_of_the_cell_s() {
    let here = reader_text(include_str!("fixture_tests.rs"));
    let cell = reader_text(include_str!(
        "../storage/device/spdk/hardware_tests/cell/binding_tests.rs"
    ));
    assert_eq!(here, cell);
}

/// A table of five mounts: 21 and 23 carry `noexec`, 22 stands at a point with the byte `0xFF`, 24 carries the
/// word in its file system's options alone, and 25 ends ahead of its options.
const MOUNTS: &[u8] = b"21 1 0:21 / /a rw,noexec shared:1 - tmpfs a rw\n\
    22 21 0:22 / /b\xff rw,nosuid - ext4 b rw\n\
    23 21 0:23 / /c rw,nosuid,noexec,relatime - tmpfs c rw\n\
    24 21 0:24 / /d rw - tmpfs d rw,noexec\n\
    25 21 0:25 / /e\n";

/// [`mounted_at`] reads a mount's line from a table of bytes that is no text. The table's second line holds a
/// mount point with the byte `0xFF`: the reader gives that point as it stands and no `noexec`, and it reads the
/// lines behind it. It takes `noexec` from the mount's options alone, so a line whose file system's options
/// hold the word gives none, and it finds a mount by the whole of the line's first field, so an ID that is the
/// beginning of another, or that stands as a line's parent alone, gives no line. A line that ends ahead of its
/// options gives none either. A reader that took the table as text would give no line of this table.
#[test]
fn the_reader_of_a_mount_s_line_reads_a_table_of_bytes_that_is_no_text() {
    let read = [21, 22, 23, 24, 25, 2, 1].map(|id| mounted_at(MOUNTS, id));
    assert_eq!(
        read,
        [
            Some((&b"/a"[..], true)),
            Some((&b"/b\xff"[..], false)),
            Some((&b"/c"[..], true)),
            Some((&b"/d"[..], false)),
            None,
            None,
            None,
        ],
        "the mount point and noexec of the mounts 21 to 25, 2 and 1"
    );
}

/// [`noexec_by`] gives three answers. Over the table of [`MOUNTS`], the mount 23 gives its point, the mount 22
/// gives `None`, and the mount is not known for an ID that is an error, for the ID 99, of which the table holds
/// no line, and for a table that is not read. A look that took a mount that is not known for one without
/// `noexec` would answer `None` for the three last.
#[test]
fn the_mount_look_gives_the_point_none_or_that_the_mount_is_not_known() {
    let table = || Ok(MOUNTS.to_vec());
    let looks = [
        noexec_by(Ok(23), table()),
        noexec_by(Ok(22), table()),
        noexec_by(Err("no ID".to_owned()), table()),
        noexec_by(Ok(99), table()),
        noexec_by(Ok(23), Err(io::ErrorKind::PermissionDenied.into())),
    ];
    let known = looks.clone().map(|look| look.ok());
    assert_eq!(
        known,
        [Some(Some("/c".into())), Some(None), None, None, None],
        "the looks at the mounts 23 and 22, at an ID that is an error, at the mount 99 and over a table that \
         is not read: {looks:?}"
    );
}

/// Ends a case's look at a scratch `dir` that stands on the `noexec` mount at `mount`, and returns the reason
/// for [`not_run`]. The case has laid nothing below `dir` there, so the directory goes by the call that takes
/// an empty directory alone. Where that call fails, the directory is left with all below it, and the reason
/// names it as left with the call's error: the call fails where another's entry stands below `dir`, and where
/// a mount covers `dir`, which the kernel refuses to remove also where the covering file system is empty.
fn skipped(dir: &Path, mount: &OsStr) -> String {
    skipped_by(dir, mount, |dir| fs::remove_dir(dir))
}

/// As [`skipped`], with `remove` in the place of the call that takes an empty directory alone.
fn skipped_by(dir: &Path, mount: &OsStr, remove: impl FnOnce(&Path) -> io::Result<()>) -> String {
    let left = match remove(dir) {
        Ok(()) => String::new(),
        Err(error) => {
            format!("; the directory is left, for it does not go as an empty one: {error}")
        }
    };
    format!(
        "the case starts files it writes under {}, which stands on the mount at {}, and that mount carries \
         noexec{left}",
        dir.display(),
        Path::new(mount).display()
    )
}

/// The skip removes an empty directory and no other, and enters none. Of three directories it is asked to end
/// the look at, the empty one is gone and its reason names nothing as left. The one that holds an entry stands
/// with that entry as it was, and its reason names the directory as left. The third is empty, and its removal
/// is refused as the kernel refuses that of a directory that a mount covers, with `EBUSY`: the case makes no
/// mount, which asks for a right it does not have, and gives the refusal in the kernel's place. That directory
/// stands as well, and its reason names it as left with the refusal. A skip that removed its directory with
/// all below it would take the entry away and the third directory with it.
#[test]
fn the_skip_on_a_noexec_mount_removes_an_empty_directory_and_leaves_every_other() {
    let scratch = crate::scratch::own_dir(&super::fixture::temp_base(), "stand-in-skip", 0o700);
    let [empty, filled, covered] = ["empty", "filled", "covered"].map(|name| scratch.join(name));
    for dir in [&empty, &filled, &covered] {
        fs::create_dir(dir).unwrap();
    }
    let entry = filled.join("entry");
    fs::write(&entry, b"another's").unwrap();
    let mount = OsStr::new("/mount");
    let busy = |_: &Path| Err(io::Error::from_raw_os_error(libc::EBUSY));
    let reasons = [
        skipped(&empty, mount),
        skipped(&filled, mount),
        skipped_by(&covered, mount, busy),
    ];
    let stand = [&empty, &filled, &covered].map(|dir| dir.exists());
    let kept = fs::read(&entry).ok();
    fs::remove_dir_all(&scratch).unwrap();
    let busy = io::Error::from_raw_os_error(libc::EBUSY).to_string();
    assert_eq!(
        (stand, kept.as_deref()),
        ([false, true, true], Some(&b"another's"[..])),
        "(the empty directory, the one with an entry and the one whose removal is refused stand behind the \
         skip; the entry's bytes)"
    );
    assert_eq!(
        reasons.each_ref().map(|reason| reason.contains("is left")),
        [false, true, true],
        "each reason names its directory as left: {reasons:?}"
    );
    assert!(
        reasons[2].ends_with(&busy),
        "the third reason ends with the refusal: {reasons:?}"
    );
}

/// The look at a mount is of the directory itself. A directory of mode 0o000 in the case's scratch is no
/// mount of its own: [`mount_id`] gives its ID with no right to read it, the same as the scratch's, and
/// [`noexec_mount`] answers for it as for the scratch. `/proc` is a mount of its own: its ID is another than
/// that of `/`, which holds it. For a path at which nothing stands the mount is not known. A look that opened
/// the directory for reading would not know the mount of the directory of mode 0o000.
///
/// Root reads any directory, and so does a process with the capability to pass a directory's mode: there a
/// look that opens the directory for reading answers as well, and the case cannot tell the two looks apart.
/// Where this process lists the directory of mode 0o000, the case therefore ends through [`not_run`], behind
/// its assertions, and not as passed.
#[test]
fn the_mount_look_asks_the_directory_itself_with_no_right_to_read_it() {
    use std::os::unix::fs::DirBuilderExt;
    let scratch = crate::scratch::own_dir(&super::fixture::temp_base(), "stand-in-look", 0o700);
    let closed = scratch.join("closed");
    fs::DirBuilder::new().mode(0o000).create(&closed).unwrap();
    let listed = fs::read_dir(&closed).is_ok();
    let ids = [&closed, &scratch].map(|dir| mount_id(dir));
    let looks = [&closed, &scratch].map(|dir| noexec_mount(dir));
    let missing = mount_id(&scratch.join("missing"));
    let [proc, root] = ["/proc", "/"].map(|dir| mount_id(Path::new(dir)));
    fs::remove_dir(&closed).unwrap();
    fs::remove_dir_all(&scratch).unwrap();
    assert!(
        ids[0].is_ok() && ids[0] == ids[1] && looks[0].is_ok() && looks[0] == looks[1],
        "the mount of the directory of mode 0o000 is known and is the scratch's: {ids:?}, {looks:?}"
    );
    assert!(
        proc.is_ok() && root.is_ok() && proc != root,
        "the mounts of /proc and of / are known and are two: {proc:?}, {root:?}"
    );
    assert!(
        missing.is_err(),
        "the mount of a path at which nothing stands is not known: {missing:?}"
    );
    if listed {
        not_run(
            "this process lists a directory of mode 0o000, as root does, so a look that opens the directory \
             for reading answers here as well",
        );
    }
}

/// What opens the report by which the child of a case hands its reason for not running to the case's parent.
const REASON: &str = "reason: ";

/// Ends the body of a case's child as not run: it reports `reason` to the parent, and then hands it to
/// [`not_run`], which prints it and fails the child where the run asks for the case's body.
fn not_run_told(reason: &str) {
    exact_child::report(&format!("{REASON}{reason}"));
    not_run(reason);
}

/// The reason a case's child reported for not running, among `reports`, the child's reports: the text behind
/// [`REASON`] of the first report that opens so, and a line of this function's own where the child reported
/// none.
fn told(reports: &[String]) -> &str {
    (reports.iter())
        .find_map(|report| report.strip_prefix(REASON))
        .unwrap_or("the case's child took a `not run` path and reported no reason")
}

/// Runs `body` as the case `id` in a one-case child of the test executable, as [`run_body`] does, and where the
/// child's body took a `not run` path, ends the case through [`not_run`] with the reason the child reported
/// ([`not_run_told`], [`told`]). So a directory that the child left behind is named in this process's line as
/// well, and not in the child's alone, which the test harness of this process does not print.
fn run_body_told(id: &str, deadline: Duration, body: impl FnOnce()) {
    if exact_child::is_child(id) {
        return run_body(id, deadline, body);
    }
    let outcome = ExactChild::spawn(id, &[])
        .unwrap_or_else(|error| panic!("spawn {id}: {error}"))
        .finish(Instant::now() + deadline);
    assert!(
        exact_child::credited(id, &outcome),
        "{id} in a fresh child: {outcome:?}"
    );
    match &outcome {
        Outcome::Completed { reports } if reports.contains(&body_ran(id)) => {
            println!("{}", body_ran(id));
        }
        Outcome::Completed { reports } => not_run(told(reports)),
        _ => not_run(told(&[])),
    }
}

/// [`told`] gives the child's own reason. Among the reports of a child that named a directory it left, the
/// reason is that report's text behind [`REASON`]; among reports that hold none, it is the line that says so.
/// A parent that gave one reason for every child would name no directory.
#[test]
fn the_reason_of_a_child_that_did_not_run_is_the_one_the_child_reported() {
    let reports = |texts: &[&str]| {
        texts
            .iter()
            .map(|text| (*text).to_owned())
            .collect::<Vec<_>>()
    };
    let named = reports(&[
        "entered the case",
        "reason: the case starts files it writes under /scratch; the directory is left",
        "reason: a second report",
    ]);
    let silent = reports(&["entered the case"]);
    assert_eq!(
        [told(&named), told(&silent)],
        [
            "the case starts files it writes under /scratch; the directory is left",
            "the case's child took a `not run` path and reported no reason"
        ]
    );
}

/// A copy forked while this process has a file open for writing keeps that descriptor past this process's
/// close, and the kernel refuses the start of a file that any process holds open for writing: the file's
/// start fails with `ETXTBSY` until the copy ends. A file that [`executable_beside`] wrote starts while a
/// copy lives that the call's step forked ahead of the writer's start, since that copy holds no descriptor
/// of the file.
///
/// The second copy holds no descriptor of the file ahead of the file's start, by a scan of its list that has
/// to be read whole, and it lives through that start. The step forks it while the case holds a descriptor of
/// its own open, the marker. Behind the end of
/// the file's run the copy's list of descriptors holds the marker, holds none of the file, and holds the
/// marker again: the marker is the witness of the copy's life, and it is read behind the scan that finds no
/// descriptor of the file as well as ahead of it. A copy that ended ahead of the start would hold neither,
/// and its list is unread or empty: the case reads an unread list as such, and a list without the marker
/// never as a copy that holds no descriptor of the file.
///
/// Both files start from the case's scratch, which the case's child makes. Where the mount of that directory
/// carries `noexec`, no file of it starts, whoever wrote it, and the child ends through [`not_run_told`] with a
/// line that names the mount, behind [`skipped`], which removes the scratch where it is empty and leaves it
/// otherwise; the case then ends as not run as well, with the reason the child reported ([`run_body_told`]),
/// and fails where the run asks for its body. Where the mount is not known, the body runs, and a start that
/// the mount refuses fails the case.
#[test]
fn a_copy_forked_during_this_process_s_write_busies_that_file_and_one_forked_ahead_of_the_writer_s_start_busies_not_the_writer_s_file()
 {
    let id = "bind::fixture_tests::a_copy_forked_during_this_process_s_write_busies_that_file_and_one_forked_ahead_of_the_writer_s_start_busies_not_the_writer_s_file";
    run_body_told(id, Duration::from_secs(60), || {
        const TEXT: &str = "#!/bin/sh\nexit 7\n";
        let scratch = crate::scratch::own_dir(&super::fixture::temp_base(), "stand-in", 0o700);
        match noexec_mount(&scratch) {
            Ok(Some(mount)) => return not_run_told(&skipped(&scratch, &mount)),
            Ok(None) => {}
            Err(unknown) => {
                eprintln!("the mount of the scratch is not known, so the body runs: {unknown}")
            }
        }
        let started = |file: &Path| {
            let ended = status_quiet(&mut Command::new(file));
            ended
                .map(|status| status.code())
                .map_err(|error| error.raw_os_error())
        };
        let here = scratch.join("written-here");
        let mut file = fs::File::create(&here).unwrap();
        file.write_all(TEXT.as_bytes()).unwrap();
        let copy = Sleeper::forked();
        drop(file);
        fs::set_permissions(&here, PermissionsExt::from_mode(0o755)).unwrap();
        let held = copy.as_ref().is_some_and(|copy| copy.holds(&here));
        let busy = started(&here);
        let killed = copy.is_some_and(Sleeper::killed);
        let freed = started(&here);

        let by_child = scratch.join("written-by-the-child");
        let own = scratch.join("held-by-the-copy");
        let kept = fs::File::create(&own).unwrap();
        let mut copy = None;
        executable_beside(&by_child, TEXT, || copy = Sleeper::forked());
        let unread =
            |error: io::Error| format!("the copy's list of descriptors is unread: {error}");
        let ahead = copy
            .as_ref()
            .map(|copy| copy.lists(&by_child).map_err(unread));
        let free = started(&by_child);
        let listed = copy
            .as_ref()
            .map(|copy| [&own, &by_child, &own].map(|file| copy.lists(file).map_err(unread)));
        let ended = copy.is_some_and(Sleeper::killed);
        drop(kept);
        fs::remove_dir_all(&scratch).unwrap();
        assert_eq!(
            (held, busy, killed, freed),
            (true, Err(Some(libc::ETXTBSY)), true, Ok(Some(7))),
            "premise: (the copy holds the file this process wrote, that file's start beside the copy, the kill \
             ended the copy, the file's start behind the copy's end)"
        );
        assert_eq!(
            (ahead, free, ended),
            (Some(Ok(false)), Ok(Some(7)), true),
            "(whether the list of the copy forked beside the writer, read whole ahead of the start, holds the \
             file the writer wrote; that file's start beside the copy; the kill ended the copy)"
        );
        assert_eq!(
            listed,
            Some([Ok(true), Ok(false), Ok(true)]),
            "whether the copy's list of descriptors, read behind the end of the run of the file the writer \
             wrote, holds [the marker the case kept open across the fork, that file, the marker behind the \
             scan for the file]"
        );
    });
}

/// The text of the function `written_by_a_child` in `source`, from its signature's line to its last line.
fn writer_text(source: &str) -> &str {
    let from = source
        .find("pub(super) fn written_by_a_child(")
        .expect("the signature's line");
    let length = source[from..].find("\n}\n").expect("the last line") + 2;
    &source[from..from + length]
}

/// The fixture module's `written_by_a_child` has the text of the measurement cell's, line for line. The case
/// that forks a copy beside the writer runs this module's copy, and the cell's binding cases write their
/// stand-ins through the cell's, so what that case shows holds for the cell's helper while the two texts are
/// equal.
#[test]
fn the_fixture_module_s_stand_in_writer_has_the_text_of_the_cell_s() {
    let here = writer_text(include_str!("fixture.rs"));
    let cell = writer_text(include_str!(
        "../storage/device/spdk/hardware_tests/cell/binding_tests/stand_in.rs"
    ));
    assert_eq!(here, cell);
}

/// [`written_by_a_child`] opens no file of the stand-in's directory in this process, and it gives the new
/// file mode 0755 and renames it to the path. The `run` of this case starts no child: it renames a file made
/// outside the directory to the new file's name, so each open that the watch of the directory reads from the
/// call's entry to its return is this process's. A writer that wrote the new file here ahead of its child's
/// start, or that opened the new file or the stand-in behind the child's end, would hold a descriptor that a
/// copy of this process forked at that instant keeps; the case that forks a copy forks it at the child's
/// start alone.
#[test]
fn the_stand_in_writer_opens_no_file_of_the_stand_in_s_directory_in_this_process() {
    const TEXT: &str = "#!/bin/sh\nexit 7\n";
    let scratch = crate::scratch::own_dir(&super::fixture::temp_base(), "stand-in-opens", 0o700);
    let (dir, made) = (scratch.join("dir"), scratch.join("made"));
    fs::create_dir(&dir).unwrap();
    fs::write(&made, TEXT).unwrap();
    let watched = data_opened(&dir, || fs::write(dir.join("other"), TEXT).unwrap());
    let path = dir.join("stand-in");
    let opened = data_opened(&dir, || {
        written_by_a_child(&path, TEXT, |_| {
            fs::rename(&made, path.with_added_extension("staged"))?;
            Ok(Output {
                status: ExitStatus::default(),
                stdout: Vec::new(),
                stderr: Vec::new(),
            })
        });
    });
    let stands = fs::read_to_string(&path).ok();
    let mode = fs::metadata(&path).ok();
    let mode = mode.map(|found| found.permissions().mode() & 0o7777);
    fs::remove_dir_all(&scratch).unwrap();
    assert!(
        watched,
        "premise: the watch reads this process's open of a file of the directory"
    );
    assert_eq!(
        (opened, stands.as_deref(), mode),
        (false, Some(TEXT), Some(0o755)),
        "(this process opened a file of the directory during the call, the text at the path, its mode)"
    );
}

/// Whether this process has a child that it has yet to reap, running or ended, whichever of its threads started
/// the child: `waitid` over the children of every thread, which takes none (`WNOWAIT`) and waits for none
/// (`WNOHANG`), fails with `ECHILD` where the process has no child. The answer is of the whole process, so the
/// caller is a case that runs alone in its process.
///
/// # Panics
///
/// If `waitid` fails with another error.
fn a_child_stands() -> bool {
    let options = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
    // SAFETY: all-zero bytes are a valid `siginfo_t`, and `found` is writable for the one record the call writes.
    let answer = unsafe {
        let mut found: libc::siginfo_t = std::mem::zeroed();
        libc::waitid(libc::P_ALL, 0, &raw mut found, options)
    };
    let error = io::Error::last_os_error();
    assert!(
        answer == 0 || error.raw_os_error() == Some(libc::ECHILD),
        "waitid: {error}"
    );
    answer == 0
}

/// The step of [`executable_beside`] runs ahead of the start of the writer's child: where the step runs, this
/// process has no child, and neither the stand-in nor the new file beside it stands; the stand-in stands once
/// the call has returned. So what the step forks lives beside the child from the child's start to its end.
///
/// The case runs alone in a child of the test executable, and the look is of that whole process: it has no
/// child where the case begins, and it has one from the start of a child by any of its threads until the
/// child is reaped. So a launcher that started its child ahead of the step, on the calling thread or on
/// another, would show one there, however late the child opened the new file. The control is such a launcher:
/// it starts the writer's child on another thread, which lives through the same look, and the look reads the
/// child. A look at the calling thread's own children would read none there. A step run behind the child's end
/// would find the new file or the stand-in.
#[test]
fn the_step_of_executable_beside_runs_ahead_of_the_start_of_the_writer_s_child() {
    let id = "bind::fixture_tests::the_step_of_executable_beside_runs_ahead_of_the_start_of_the_writer_s_child";
    run_body(id, Duration::from_secs(60), || {
        const TEXT: &str = "#!/bin/sh\n";
        let scratch = crate::scratch::own_dir(&super::fixture::temp_base(), "stand-in-step", 0o700);
        let begun = a_child_stands();
        let mut behind = None;
        written_by_a_child(&scratch.join("control"), TEXT, |writer| {
            thread::scope(|scope| {
                let (started, child) = mpsc::channel();
                let (looked, look) = mpsc::channel::<()>();
                scope.spawn(move || {
                    let quiet = spawn_quiet();
                    let spawned = writer
                        .stdin(Stdio::null())
                        .stdout(Stdio::piped())
                        .stderr(Stdio::piped())
                        .spawn();
                    drop(quiet);
                    started.send(spawned).unwrap();
                    // The thread lives until the look is made: the sender's drop ends this wait.
                    let _ = look.recv();
                });
                let child = child.recv().unwrap();
                behind = Some(a_child_stands());
                drop(looked);
                child?.wait_with_output()
            })
        });
        let path = scratch.join("stand-in");
        let mut ahead = None;
        executable_beside(&path, TEXT, || {
            let files = [&path, &path.with_added_extension("staged")].map(|file| file.exists());
            ahead = Some((a_child_stands(), files));
        });
        let stands = path.exists();
        fs::remove_dir_all(&scratch).unwrap();
        assert_eq!(
            (begun, behind),
            (false, Some(true)),
            "premise: (this process has a child where the case begins, the look reads a child that another \
             thread of this process started ahead of it)"
        );
        assert_eq!(
            (ahead, stands),
            (Some((false, [false, false])), true),
            "(where the step runs: a child of this process stands, the stand-in and the new file beside it \
             stand; the stand-in stands behind the call)"
        );
    });
}

/// Expiry tests use `BRIEF` as the wait bound.
const BRIEF: Duration = Duration::from_millis(50);

/// `Verdict` pairs a panic message (`None` on normal return) with the helper thread's elapsed time around
/// `catch_unwind`.
struct Verdict {
    text: Option<String>,
    took: Duration,
}

fn verdict_of(call: impl FnOnce() + Send + 'static) -> Result<Verdict, mpsc::RecvTimeoutError> {
    let (judged, verdict) = mpsc::channel();
    let helper = thread::spawn(move || {
        let began = Instant::now();
        let caught = std::panic::catch_unwind(AssertUnwindSafe(call));
        let took = began.elapsed();
        let text = caught
            .err()
            .map(|payload| match payload.downcast::<String>() {
                Ok(text) => *text,
                Err(_) => String::from("a panic with no text"),
            });
        let _ = judged.send(Verdict { text, took });
    });
    let verdict = verdict.recv_timeout(LET_IN)?;
    helper.join().expect("the helper caught its call's panic");
    Ok(verdict)
}

fn judged(
    verdict: Result<Verdict, mpsc::RecvTimeoutError>,
    live: &mut Option<Live>,
    wait: &str,
) -> Verdict {
    verdict.unwrap_or_else(|_| {
        let live = live.take();
        thread::spawn(move || drop(live));
        panic!("{wait} gave no verdict within its limit")
    })
}

fn assert_expiry(text: &str, bound: Duration) {
    let words = format!(
        "memberships live after {bound:?}: a fixture or a test that holds a membership stays live"
    );
    assert!(
        names_its_count(text, &words),
        "{text:?} is the failure of a wait past {bound:?}"
    );
}

/// Callers supply `threads` in membership entry order, oldest first.
fn entered_on(threads: &[&str]) -> String {
    format!(
        "; the threads that entered them, oldest first: {}",
        threads.join(", ")
    )
}

fn names_its_count(text: &str, words: &str) -> bool {
    let tail = format!(" {words}; the threads that entered them, oldest first: ");
    text.split_once(&tail).is_some_and(|(count, threads)| {
        matches!(count.parse::<usize>(), Ok(count @ 1..) if count == threads.split(", ").count())
    })
}

fn entered_by(name: Option<&str>) -> Live {
    let builder = thread::Builder::new();
    let builder = match name {
        Some(name) => builder.name(name.to_owned()),
        None => builder,
    };
    builder.spawn(Live::enter).unwrap().join().unwrap()
}

#[test]
fn a_failed_wait_names_the_threads_that_entered_its_live_memberships_oldest_first() {
    let id = "bind::fixture_tests::a_failed_wait_names_the_threads_that_entered_its_live_memberships_oldest_first";
    crate::exact_child::run(id, Duration::from_secs(60), || {
        let failed = |latched: bool| {
            verdict_of(move || drop(quiet_within(BRIEF, &AtomicBool::new(latched))))
                .expect("the wait gave no verdict within its limit")
                .text
        };
        let expiry =
            "memberships live after 50ms: a fixture or a test that holds a membership stays live";
        let latch =
            "memberships live and an earlier wait of this process expired: this call did not wait";
        let shut = entered_by(Some("holds-the-guard-shut"));
        let unnamed = entered_by(None);
        let own = Live::enter();
        let three = entered_on(&["holds-the-guard-shut", "an unnamed thread", id]);
        assert_eq!(failed(false), Some(format!("3 {expiry}{three}")));
        assert_eq!(failed(true), Some(format!("3 {latch}{three}")));
        drop(unnamed);
        let two = entered_on(&["holds-the-guard-shut", id]);
        assert_eq!(failed(false), Some(format!("2 {expiry}{two}")));
        drop(shut);
        let one = entered_on(&[id]);
        assert_eq!(failed(true), Some(format!("1 {latch}{one}")));
        drop(own);
        assert_eq!(failed(true), None, "a wait failed with no membership live");
    });
}

/// A membership keeps the count above zero across wakes throughout a [`BRIEF`] wait. The wait fails with
/// the bound's text, [`BRIEF`] or later from its start. Returns how many times the wait noted a count above zero.
fn a_wait_woken_inside_its_bound_fails_at_the_bound() -> u32 {
    let mut live = Some(Live::enter());
    let (stop, stopped) = mpsc::channel::<()>();
    let churn = thread::spawn(move || {
        while stopped.recv_timeout(BRIEF / 50) == Err(mpsc::RecvTimeoutError::Timeout) {
            drop(Live::enter());
        }
    });
    let notes = Arc::new(AtomicU32::new(0));
    let verdict = verdict_of({
        let notes = Arc::clone(&notes);
        move || {
            let note = || {
                notes.fetch_add(1, Ordering::Relaxed);
            };
            drop(quiet_noting(BRIEF, &AtomicBool::new(false), note));
        }
    });
    let Verdict {
        text: verdict,
        took,
    } = judged(verdict, &mut live, "the wait");
    drop((live, stop));
    churn.join().unwrap();
    let text = verdict.expect("the wait returned while a membership lived");
    assert_expiry(&text, BRIEF);
    assert!(took >= BRIEF, "the wait failed {took:?} into its bound");
    notes.load(Ordering::Relaxed)
}

#[test]
fn a_wait_past_its_bound_fails_with_the_live_count_and_the_bound() {
    a_wait_woken_inside_its_bound_fails_at_the_bound();
}

fn once(entered: mpsc::Sender<()>) -> impl FnMut() {
    let mut entered = Some(entered);
    move || {
        if let Some(entered) = entered.take() {
            let _ = entered.send(());
        }
    }
}

#[test]
fn a_wait_whose_last_membership_ends_inside_its_bound_returns_the_guard() {
    let id =
        "bind::fixture_tests::a_wait_whose_last_membership_ends_inside_its_bound_returns_the_guard";
    crate::exact_child::run(id, Duration::from_secs(60), || {
        let live = Live::enter();
        let first = Live::enter();
        let early = verdict_of(|| drop(quiet_within(BRIEF, &AtomicBool::new(false))));
        let two =
            "2 memberships live after 50ms: a fixture or a test that holds a membership stays live";
        let two = format!("{two}{}", entered_on(&[id, id]));
        assert_eq!(early.unwrap().text.as_deref(), Some(two.as_str()));
        let (calling, called) = mpsc::channel();
        let wait = move |waiter: usize| {
            move || {
                let expired = AtomicBool::new(false);
                let count = *quiet_noting(QUIET, &expired, || {
                    let _ = calling.send(waiter);
                });
                (count, expired.into_inner())
            }
        };
        let (other, waiter) = (thread::spawn(wait.clone()(0)), thread::spawn(wait(1)));
        let both = |missing| {
            let (mut seen, until) = ([false; 2], Instant::now() + LET_IN);
            while seen != [true; 2] {
                let left = until.saturating_duration_since(Instant::now());
                seen[called.recv_timeout(left).expect(missing)] = true;
            }
        };
        both("a waiter entered no wait within its limit");
        drop(first);
        both("a waiter saw no wake at a count of one within its limit");
        let waited = !waiter.is_finished() && !other.is_finished();
        let ended = Instant::now();
        drop(live);
        let (count, expired) = waiter.join().unwrap();
        assert_eq!(other.join().unwrap(), (0, false), "the other wait");
        let woken = ended.elapsed();
        assert!(waited, "the wait returned while a membership lived");
        assert!(
            woken < LET_IN,
            "the wait returned {woken:?} after the membership ended"
        );
        assert_eq!(count, 0, "the guard holds a count of zero");
        assert!(!expired, "a wait that returned set its latch");
    });
}

#[test]
fn a_later_wait_under_an_expired_latch_fails_at_once() {
    let mut live = Some(Live::enter());
    let expired = Arc::new(AtomicBool::new(false));
    let first = verdict_of({
        let expired = Arc::clone(&expired);
        move || drop(quiet_within(BRIEF, &expired))
    });
    let began = Instant::now();
    let later = verdict_of({
        let expired = Arc::clone(&expired);
        move || drop(quiet_within(QUIET, &expired))
    });
    let took = began.elapsed();
    let kept = expired.load(Ordering::Relaxed);
    let apart = verdict_of(|| drop(quiet_within(BRIEF, &AtomicBool::new(false))));
    let first = judged(first, &mut live, "the first wait").text;
    let later = judged(later, &mut live, "the later wait").text;
    let Verdict {
        text: apart,
        took: waited,
    } = judged(apart, &mut live, "the wait under a latch of its own");
    drop(live);
    let first = first.expect("the first wait returned while a membership lived");
    assert_expiry(&first, BRIEF);
    assert_expiry(&apart.expect("that wait returned the guard"), BRIEF);
    assert!(waited >= BRIEF, "that wait failed after {waited:?}");
    let later = later.expect("the later wait returned while a membership lived");
    assert!(
        kept,
        "the latched call cleared the latch while a membership lived"
    );
    let latched =
        "memberships live and an earlier wait of this process expired: this call did not wait";
    assert!(
        names_its_count(&later, latched),
        "{later:?} is the failure of a latched call"
    );
    assert!(took < LET_IN / 10, "the later wait failed after {took:?}");
}

#[test]
fn an_expired_latch_returns_the_guard_where_no_membership_lives() {
    let id = "bind::fixture_tests::an_expired_latch_returns_the_guard_where_no_membership_lives";
    crate::exact_child::run(id, Duration::from_secs(60), || {
        let expired = AtomicBool::new(true);
        assert_eq!(*quiet_within(QUIET, &expired), 0);
        assert!(!expired.load(Ordering::Relaxed), "the call kept the latch");
        expired.store(true, Ordering::Relaxed);
        let mut notes = 0_u32;
        assert_eq!(*quiet_noting(QUIET, &expired, || notes += 1), 0);
        assert_eq!(notes, 0, "the latched call noted a count of zero");
        assert!(!expired.into_inner(), "the call kept the latch");
    });
}

#[test]
fn a_wait_behind_a_latch_cleared_at_a_count_of_zero_runs_its_own_bound() {
    let id =
        "bind::fixture_tests::a_wait_behind_a_latch_cleared_at_a_count_of_zero_runs_its_own_bound";
    crate::exact_child::run(id, Duration::from_secs(60), || {
        let expired = Arc::new(AtomicBool::new(false));
        let wait = |bound| {
            let expired = Arc::clone(&expired);
            verdict_of(move || drop(quiet_within(bound, &expired)))
                .expect("the wait gave no verdict within its limit")
        };
        let live = Live::enter();
        let first = wait(BRIEF).text;
        let first = first.expect("the first wait returned while a membership lived");
        drop(live);
        assert_expiry(&first, BRIEF);
        assert_eq!(
            wait(BRIEF).text,
            None,
            "a latched wait failed with no membership live"
        );
        let live = Live::enter();
        let Verdict { text: later, took } = wait(HELD);
        let later = later.expect("the later wait returned while a membership lived");
        drop(live);
        assert_expiry(&later, HELD);
        assert!(took >= HELD, "the later wait failed after {took:?}");
    });
}

#[test]
fn a_wait_entered_unlatched_clears_a_latch_set_while_it_waited() {
    let id = "bind::fixture_tests::a_wait_entered_unlatched_clears_a_latch_set_while_it_waited";
    crate::exact_child::run(id, Duration::from_secs(60), || {
        let live = Live::enter();
        let expired = Arc::new(AtomicBool::new(false));
        let (waiting, waited) = mpsc::channel();
        let waiter = thread::spawn({
            let expired = Arc::clone(&expired);
            move || *quiet_noting(QUIET, &expired, once(waiting))
        });
        waited
            .recv_timeout(LET_IN)
            .expect("the waiter entered no wait within its limit");
        let entered = LIVE.0.lock().unwrap();
        expired.store(true, Ordering::Relaxed);
        drop(entered);
        drop(live);
        assert_eq!(waiter.join().unwrap(), 0, "the guard holds a count of zero");
        assert!(!expired.load(Ordering::Relaxed), "the wait kept the latch");
    });
}

#[test]
fn spawn_quiet_waits_quiet_under_the_latch_of_the_process() {
    let id = "bind::fixture_tests::spawn_quiet_waits_quiet_under_the_latch_of_the_process";
    crate::exact_child::run(id, Duration::from_secs(60), || {
        assert_eq!(QUIET, Duration::from_secs(300));
        let live = Live::enter();
        EXPIRED.store(true, Ordering::Relaxed);
        let latched = verdict_of(|| drop(spawn_quiet()));
        let kept = EXPIRED.load(Ordering::Relaxed);
        drop(live);
        let words = "an earlier wait of this process expired: this call did not wait";
        let latched = latched
            .expect("the latched call gave no verdict within its limit")
            .text;
        let named = entered_on(&[id]);
        assert_eq!(
            latched,
            Some(format!("1 memberships live and {words}{named}"))
        );
        assert!(
            kept,
            "the latched call cleared the latch while a membership lived"
        );
        assert_eq!(*spawn_quiet(), 0);
        assert!(!EXPIRED.load(Ordering::Relaxed), "the call kept the latch");
    });
}

/// The note lets `ender` start dropping `live` before the latched call returns. The call still counts that
/// membership.
#[test]
fn a_latched_wait_whose_only_membership_ends_in_flight_fails_latched() {
    let id =
        "bind::fixture_tests::a_latched_wait_whose_only_membership_ends_in_flight_fails_latched";
    crate::exact_child::run(id, Duration::from_secs(60), || {
        let live = Live::enter();
        let expired = Arc::new(AtomicBool::new(true));
        let (noting, noted) = mpsc::channel();
        let (probing, probed) = mpsc::channel();
        let (receipting, receipt) = mpsc::channel();
        let ender = thread::spawn(move || {
            let at_note = noted.recv_timeout(LET_IN).is_ok();
            let held = matches!(LIVE.0.try_lock(), Err(std::sync::TryLockError::WouldBlock));
            let _ = probing.send(());
            drop(live);
            (at_note, held)
        });
        let notes = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let verdict = verdict_of({
            let (expired, notes) = (Arc::clone(&expired), Arc::clone(&notes));
            move || {
                let note = || {
                    if notes.fetch_add(1, Ordering::Relaxed) == 0 {
                        let sent = noting.send(()).is_ok();
                        let acknowledged = probed.recv_timeout(LET_IN).is_ok();
                        let _ = receipting.send((sent, acknowledged));
                    }
                };
                drop(quiet_noting(QUIET, &expired, note));
            }
        });
        let (at_note, held) = ender.join().unwrap();
        let latched = verdict
            .expect("the latched call gave no verdict within its limit")
            .text;
        assert!(at_note, "the latched call made no note");
        assert_eq!(
            receipt.try_recv(),
            Ok((true, true)),
            "inside the note: whether its send reached the ender, and whether the ender's probe was acknowledged"
        );
        assert!(held, "the ender found the lock free at the note");
        assert_eq!(notes.load(Ordering::Relaxed), 1, "the latched call's notes");
        let words = "an earlier wait of this process expired: this call did not wait";
        let named = entered_on(&[id]);
        assert_eq!(
            latched,
            Some(format!("1 memberships live and {words}{named}"))
        );
        assert!(
            expired.load(Ordering::Relaxed),
            "the latched call cleared the latch"
        );
    });
}

/// The guard of [`spawn_quiet`] drops in the unwind of its holder's panic, which poisons the lock of [`LIVE`].
fn fail_a_case_under_the_spawn_guard() {
    let failed = thread::spawn(|| {
        let _quiet = spawn_quiet();
        panic!("the case's own assertion")
    })
    .join();
    assert!(
        failed.is_err() && LIVE.0.is_poisoned(),
        "premise: a panic under the spawn guard poisons the lock"
    );
}

/// On a poisoned lock, the wait continues across wakes at a count above zero and reports its bound on
/// expiry.
#[test]
fn a_wait_on_a_poisoned_lock_fails_at_its_bound_and_no_earlier() {
    let id = "bind::fixture_tests::a_wait_on_a_poisoned_lock_fails_at_its_bound_and_no_earlier";
    crate::exact_child::run(id, Duration::from_secs(60), || {
        fail_a_case_under_the_spawn_guard();
        let notes = a_wait_woken_inside_its_bound_fails_at_the_bound();
        assert!(
            notes >= 3,
            "premise: a wake reaches the wait inside its bound: {notes} notes, of which its entry and its last check make two"
        );
    });
}

const LATE: Duration = Duration::from_secs(2);

/// A wake three quarters into the bound leaves the wait the last quarter. A wait that asked for a whole
/// bound behind that wake would end past the case's upper limit.
#[test]
fn a_wait_woken_late_in_its_bound_fails_at_the_bound() {
    let id = "bind::fixture_tests::a_wait_woken_late_in_its_bound_fails_at_the_bound";
    crate::exact_child::run(id, Duration::from_secs(60), || {
        let mut live = Some(Live::enter());
        let (noting, noted) = mpsc::channel();
        let waker = thread::spawn(move || {
            let entered = noted.recv_timeout(LET_IN).is_ok();
            thread::sleep(LATE * 3 / 4);
            drop(Live::enter());
            entered
        });
        let verdict = verdict_of(move || {
            let note = || {
                let _ = noting.send(());
            };
            drop(quiet_noting(LATE, &AtomicBool::new(false), note));
        });
        let Verdict { text, took } = judged(verdict, &mut live, "the wait");
        drop(live);
        let entered = waker.join().unwrap();
        assert!(entered, "the waiter entered no wait within its limit");
        let text = text.expect("the wait returned while a membership lived");
        assert_expiry(&text, LATE);
        assert!(took >= LATE, "the wait failed {took:?} into its bound");
        assert!(
            took < LATE * 3 / 2,
            "the wait failed after {took:?}, half its bound of {LATE:?} or more past it"
        );
    });
}

/// The first note precedes the waiter's first release of the lock, so the membership that then begins and
/// ends wakes the waiter while `live` holds the count at one.
#[test]
fn a_wait_on_a_poisoned_lock_returns_the_guard_once_the_last_membership_ends() {
    let id = "bind::fixture_tests::a_wait_on_a_poisoned_lock_returns_the_guard_once_the_last_membership_ends";
    crate::exact_child::run(id, Duration::from_secs(60), || {
        fail_a_case_under_the_spawn_guard();
        let live = Live::enter();
        let (noting, noted) = mpsc::channel();
        let waiter = thread::spawn(move || {
            *quiet_noting(QUIET, &EXPIRED, || {
                let _ = noting.send(());
            })
        });
        let entered = noted.recv_timeout(LET_IN).is_ok();
        drop(Live::enter());
        let waited_on = noted.recv_timeout(LET_IN).is_ok();
        drop(live);
        let returned = waiter
            .join()
            .map_err(|payload| payload.downcast_ref::<String>().cloned());
        assert!(entered, "the waiter entered no wait within its limit");
        assert_eq!(returned, Ok(0), "the wait on the poisoned lock");
        assert!(
            waited_on,
            "the wait noted no count above zero at the wake beside the live membership"
        );
        assert!(
            !EXPIRED.load(Ordering::Relaxed),
            "a wait that returned the guard set the latch"
        );
    });
}

#[test]
fn the_inotify_premise_names_the_errno_and_the_instance_limit() {
    let limit = fs::read_to_string("/proc/sys/fs/inotify/max_user_instances").unwrap();
    assert_eq!(
        inotify_premise(io::Error::from_raw_os_error(libc::EMFILE)),
        format!(
            "premise: the kernel grants an inotify instance; it refused one with errno 24 (Too many open files (os error 24)) under fs.inotify.max_user_instances {}",
            limit.trim()
        )
    );
}

#[test]
fn the_inotify_premise_names_the_error_of_an_instance_limit_it_cannot_read() {
    let id = "bind::fixture_tests::the_inotify_premise_names_the_error_of_an_instance_limit_it_cannot_read";
    crate::exact_child::run(id, Duration::from_secs(60), || {
        super::tool_tests::refuse(libc::SYS_openat, libc::EACCES);
        assert_eq!(
            inotify_premise(io::Error::from_raw_os_error(libc::EMFILE)),
            "premise: the kernel grants an inotify instance; it refused one with errno 24 (Too many open files (os error 24)) under fs.inotify.max_user_instances unreadable (Permission denied (os error 13))"
        );
    });
}

const OWN: &str = "the case's own panic; ";

fn fixture_dropped_in_a_panic(stderr: &impl AsRawFd, text: &str) -> (PathBuf, Box<dyn Any + Send>) {
    let [mut fixture, mut quiet] = [(); 2].map(|()| super::fixture::Fixture::new(512));
    fixture.host.unwatched = false;
    quiet.host.unwatched = false;
    let stand_in = super::fixture::Fixture::new(512);
    let root = fixture.root.clone();
    super::tool_tests::refuse(libc::SYS_inotify_init1, libc::EMFILE);
    // SAFETY: each call takes descriptors this process holds.
    let saved = unsafe {
        let saved = libc::dup(2);
        assert!(saved > 2 && libc::dup2(stderr.as_raw_fd(), 2) == 2);
        saved
    };
    drop(quiet);
    let caught = std::panic::catch_unwind(AssertUnwindSafe(move || {
        let _fixtures = (stand_in, fixture);
        panic!("{text}")
    }));
    // SAFETY: `saved` is open.
    unsafe { assert_eq!((libc::dup2(saved, 2), libc::close(saved)), (2, 0)) };
    (root, caught.unwrap_err())
}

#[test]
fn a_fixture_dropped_in_a_panic_under_a_refused_inotify_instance_prints_the_premise() {
    let id = "bind::fixture_tests::a_fixture_dropped_in_a_panic_under_a_refused_inotify_instance_prints_the_premise";
    crate::exact_child::run(id, Duration::from_secs(60), || {
        let (mut printed, stderr) = io::pipe().unwrap();
        // SAFETY: `stderr` is an open pipe.
        let room = unsafe { libc::fcntl(stderr.as_raw_fd(), libc::F_SETPIPE_SZ, 4096) };
        let room = usize::try_from(room).expect("the kernel reports the pipe's capacity");
        let own = OWN.repeat(room / OWN.len() + 1);
        let reader = thread::spawn(move || {
            let mut text = String::new();
            printed.read_to_string(&mut text).map(|_| text)
        });
        let _ = fixture_dropped_in_a_panic(&stderr, &own);
        drop(stderr);
        let Err(refused) = super::changes::Changes::new() else {
            panic!("the kernel granted an inotify instance")
        };
        let line = format!("at the fixture's drop, {}\n", inotify_premise(refused));
        let text = reader.join().unwrap().unwrap();
        let (outside, inside) = text
            .rsplit_once(&own)
            .expect("the hook printed the case's panic");
        let counts = [outside, inside].map(|part| part.matches(&line).count());
        assert_eq!(counts, [0, 1], "{inside:?}");
    });
}

/// `Fixture::drop` keeps its thread's panic and removes its tree where
/// `inotify_init1` fails and every write to standard error fails.
#[test]
fn a_fixture_dropped_in_a_panic_under_a_refusing_stderr_keeps_the_panic() {
    let id =
        "bind::fixture_tests::a_fixture_dropped_in_a_panic_under_a_refusing_stderr_keeps_the_panic";
    crate::exact_child::run(id, Duration::from_secs(60), || {
        let full = fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .unwrap();
        let (root, payload) = fixture_dropped_in_a_panic(&full, OWN);
        let left = fs::symlink_metadata(&root).map_err(|error| error.kind());
        let _ = fs::remove_dir_all(&root);
        assert_eq!(
            left.err(),
            Some(io::ErrorKind::NotFound),
            "the fixture's drop left its tree"
        );
        assert_eq!(*quiet_within(BRIEF, &AtomicBool::new(false)), 0);
        assert_eq!(payload.downcast_ref(), Some(&OWN.to_owned()));
    });
}

#[test]
fn a_fixture_dropped_in_a_panic_whose_removal_fails_keeps_the_panic_and_the_tree() {
    let id = "bind::fixture_tests::a_fixture_dropped_in_a_panic_whose_removal_fails_keeps_the_panic_and_the_tree";
    crate::exact_child::run(id, Duration::from_secs(60), || {
        let fixture = super::fixture::Fixture::new(512);
        let root = fixture.root.clone();
        let mut limit = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: `limit` is writable for one record.
        assert_eq!(
            unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) },
            0
        );
        let zero = libc::rlimit {
            rlim_cur: 0,
            ..limit
        };
        // SAFETY: `zero` is one initialized record; the lowered limit stays inside this one-case child.
        assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &zero) }, 0);
        let caught = std::panic::catch_unwind(AssertUnwindSafe(move || {
            let _fixture = fixture;
            panic!("{OWN}")
        }));
        // SAFETY: `limit` is one initialized record.
        let restored = unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limit) };
        assert_eq!(restored, 0, "{}", io::Error::last_os_error());
        let left = fs::symlink_metadata(&root).map(|meta| meta.is_dir());
        let removed = fs::remove_dir_all(&root);
        assert!(
            matches!(left, Ok(true)),
            "the fixture's drop removed its tree: {left:?}"
        );
        removed.unwrap_or_else(|error| panic!("remove {}: {error}", root.display()));
        assert_eq!(*quiet_within(BRIEF, &AtomicBool::new(false)), 0);
        let payload = caught.expect_err("the case's own panic");
        assert_eq!(payload.downcast_ref(), Some(&OWN.to_owned()));
    });
}

#[test]
fn a_tools_start_runs_the_named_binary_on_the_checkout_and_the_launcher_where_none_is_named() {
    let top = fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")).unwrap();
    let named = tools_from(Some("/built/kestrike-tools".into()), "binder_fixtures");
    assert_eq!(named.get_program(), "/built/kestrike-tools");
    let words: Vec<_> = named.get_args().collect();
    assert_eq!(words, [top.as_os_str(), "binder_fixtures".as_ref()]);

    let relative = tools_from(Some("built/kestrike-tools".into()), "binder_fixtures");
    let here = std::env::current_dir().unwrap();
    assert_eq!(relative.get_program(), here.join("built/kestrike-tools"));

    let launched = tools_from(None, "binder_fixtures");
    assert_eq!(launched.get_program(), "bash");
    let words: Vec<_> = launched.get_args().collect();
    let [launcher, tool] = words[..] else {
        panic!("the launcher's words: {words:?}");
    };
    let launcher = fs::canonicalize(launcher).unwrap();
    assert_eq!(launcher, top.join("scripts/tool.sh"));
    assert_eq!(tool, "binder_fixtures");
}

#[test]
fn a_not_run_path_fails_the_case_s_child_where_the_body_is_required() {
    const ID: &str =
        "bind::fixture_tests::a_not_run_path_fails_the_case_s_child_where_the_body_is_required";
    const WITHHELD: &str = "KESTRIKE_TEST_WITHHELD_PREMISE";
    if exact_child::is_child(ID) {
        run_body(ID, Duration::ZERO, || {
            if std::env::var_os(WITHHELD).is_some() {
                not_run("the premise this case withholds");
            }
        });
        return;
    }
    let child = |required: bool, withheld: bool| {
        let withheld = withheld.then_some((WITHHELD, OsStr::new("1")));
        let child = if required {
            let env: Vec<_> = withheld
                .into_iter()
                .chain([(REQUIRE_BODY, OsStr::new("1"))])
                .collect();
            ExactChild::spawn(ID, &env)
        } else {
            ExactChild::spawn_under("env", &["-u", REQUIRE_BODY], ID, withheld.as_slice())
        };
        child
            .unwrap_or_else(|error| panic!("spawn {ID}: {error}"))
            .finish_observed(Instant::now() + Duration::from_secs(60))
    };
    let (outcome, _) = child(true, true);
    let refusal = format!(
        "not run where {REQUIRE_BODY} requires the case's body: the premise this case withholds"
    );
    assert!(
        matches!(&outcome, Outcome::Failed { stderr, .. } if stderr.contains(&refusal)),
        "a `not run` path under {REQUIRE_BODY}: {outcome:?}"
    );
    let (outcome, stderr) = child(false, true);
    assert!(
        matches!(&outcome, Outcome::Completed { reports } if *reports == [exact_child::entered(ID)])
            && stderr.contains(&"not run: the premise this case withholds".to_owned()),
        "control: the same path with {REQUIRE_BODY} unset passes with no report of its body's \
         end: {outcome:?}, {stderr:?}"
    );
    let (outcome, _) = child(true, false);
    assert!(
        matches!(&outcome, Outcome::Completed { reports }
            if *reports == [exact_child::entered(ID), body_ran(ID)]),
        "control: a body that returns with no `not run` path reports its end under \
         {REQUIRE_BODY}: {outcome:?}"
    );
}

/// The words that open the line [`not_run`] prints. In two parts, so that no literal of this file opens with
/// them but the two the fixture's own case expects.
const NOT_RUN: &str = concat!("not ", "run");

/// The string literals among `tokens` that open with [`NOT_RUN`]. A literal that holds the words behind others
/// is not among them.
fn not_run_literals<'a>(tokens: &[&'a str]) -> Vec<&'a str> {
    let opens = |token: &&str| {
        token
            .split_once('"')
            .is_some_and(|(_, text)| text.starts_with(NOT_RUN))
    };
    tokens.iter().copied().filter(opens).collect()
}

/// Each source of `sources` that holds such a literal, with its literals. A comment holds no literal.
fn not_run_lines(sources: &[(String, String)]) -> Vec<(&str, Vec<&str>)> {
    sources
        .iter()
        .map(|(path, text)| (path.as_str(), not_run_literals(&literal_tokens(text))))
        .filter(|(_, literals)| !literals.is_empty())
        .collect()
}

/// A case whose premise the host does not give says so through [`not_run`], which fails the case where
/// [`REQUIRE_BODY`] requires its body. A line that a case writes itself passes under the variable with the body
/// not run, so no source under `bind/` holds a literal that opens with the line's words, but for the places this
/// case counts: the two of `not_run`'s own body; the two that
/// [`a_not_run_path_fails_the_case_s_child_where_the_body_is_required`] expects of it; and an outcome of
/// `release_record_states_tests.rs` that no stream is given, whose case fails on the premises the text names.
/// The failure names each file whose count is another, with its literals.
#[test]
fn the_binder_s_cases_say_not_run_through_the_fixture_alone() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut scanned = Vec::new();
    sources(&root, &root.join("bind"), &mut scanned);
    scanned.sort();
    let standing = [
        ("bind/fixture.rs", 2),
        ("bind/fixture_tests.rs", 2),
        ("bind/release_record_states_tests.rs", 1),
    ];
    let found = not_run_lines(&scanned);
    let counted: Vec<_> = (found.iter())
        .map(|(path, literals)| (*path, literals.len()))
        .collect();
    let beside: Vec<_> = (found.iter().zip(&counted))
        .filter(|(_, count)| !standing.contains(count))
        .map(|(lines, _)| lines)
        .collect();
    assert_eq!(
        counted, standing,
        "a case whose premise the host does not give hands its reason to `not_run`, and these write the line \
         themselves: {beside:#?}"
    );
    let (_, fixture) = scanned
        .iter()
        .find(|(path, _)| path == "bind/fixture.rs")
        .expect("the scanned source");
    let own = body(&literal_tokens(fixture), "not_run").expect("the body of not_run");
    assert_eq!(
        not_run_literals(&own).len(),
        2,
        "the fixture's two stand in the body of `not_run`"
    );
    for (path, text) in [
        (
            "bind/planted_print_tests.rs",
            "fn skips() { println!(\"not run: no premise\"); }",
        ),
        (
            "bind/planted_constant_tests.rs",
            "const NO_PREMISE: &str = \"not run: no premise\";",
        ),
        (
            "bind/planted_words_tests.rs",
            "// \"not run: a comment\"\nconst WORDS: &str = \"the child did not run\";",
        ),
    ] {
        scanned.push((path.to_owned(), text.to_owned()));
    }
    let literal = format!("\"{NOT_RUN}: no premise\"");
    assert_eq!(
        not_run_lines(&scanned)[standing.len()..],
        [
            ("bind/planted_print_tests.rs", vec![literal.as_str()]),
            ("bind/planted_constant_tests.rs", vec![literal.as_str()]),
        ],
        "a planted print and a planted constant, each with its literal, and no planted comment or sentence"
    );
}
