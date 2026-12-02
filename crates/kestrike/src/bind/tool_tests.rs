//! Runs of real tools at the default `SIGCHLD` disposition live in the
//! `kernel_tools` test process. Each case here that ignores `SIGCHLD` runs
//! in a fresh process of its own, since a disposition holds for the whole
//! process.

use std::io::ErrorKind;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use super::tool::{self, Acts, Bound, LIMITS, Limits, Running, Stopped};
use crate::exact_child;

/// Bounds each case's fresh process from its spawn.
const CHILD_DEADLINE: Duration = Duration::from_secs(60);

const RELEASE: Duration = Duration::from_secs(10);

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

/// Ignoring `SIGCHLD` makes the kernel release every child of this process
/// at the child's exit.
fn spawn_released_at_exit(script: &str) -> Child {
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

fn spawn_sh(script: &str) -> Child {
    Command::new("sh")
        .args(["-c", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn sh")
}

/// A missing `/proc/{pid}` entry shows the kernel released the process.
/// `await_release` panics on a lookup error, or where it finds the entry
/// once [`RELEASE`] has passed.
fn await_release(pid: u32) {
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
            running.feed("go\n");
            await_release(pid);
            let error = running.run().expect_err("the run of a released tool");
            assert_eq!(error.raw_os_error(), Some(libc::ECHILD), "{error}");
            let ran = tool::acts();
            assert_eq!(
                ran,
                Acts {
                    pid_signals: 0,
                    descriptor_signals: 0,
                    waits: 2,
                    descriptor_waits: 1,
                }
            );
            drop(running);
            assert_eq!(tool::acts(), ran, "the drop acted on a released tool");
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
            running.feed("go\n");
            let error = running.run().expect_err("the run past its bound");
            assert_eq!(error.kind(), ErrorKind::FileTooLarge, "{error}");
            let stopped = error
                .get_ref()
                .and_then(|inner| inner.downcast_ref::<Stopped>())
                .copied();
            assert_eq!(
                stopped,
                Some(Stopped {
                    pid,
                    bound: Bound::Stdout,
                    reaped: false,
                }),
                "{error}"
            );
            let ran = tool::acts();
            assert_eq!(
                ran,
                Acts {
                    pid_signals: 0,
                    descriptor_signals: 0,
                    waits: 1,
                    descriptor_waits: 0,
                }
            );
            drop(running);
            assert_eq!(tool::acts(), ran, "the drop acted on a stopped tool");
        },
    );
}

/// When `SIGCHLD` is ignored, the kernel releases a tool that exits behind
/// its confirmed descriptor, and the signal through that descriptor fails
/// with `ESRCH`, at the drop and at the stop.
#[test]
fn a_confirmed_tool_released_before_its_signal_gets_one_descriptor_signal_and_no_wait() {
    exact_child::run(
        "bind::tool_tests::a_confirmed_tool_released_before_its_signal_gets_one_descriptor_signal_and_no_wait",
        CHILD_DEADLINE,
        || {
            let child = spawn_released_at_exit("read line");
            let pid = child.id();
            let mut running = Running::new(child);
            running.feed("go\n");
            await_release(pid);
            drop(running);
            let one_signal = Acts {
                pid_signals: 0,
                descriptor_signals: 1,
                waits: 1,
                descriptor_waits: 0,
            };
            assert_eq!(tool::acts(), one_signal, "the drop");

            let before = tool::acts();
            let child = spawn_released_at_exit("read line; head -c 1048577 /dev/zero &");
            let pid = child.id();
            let mut running = Running::new(child);
            running.feed("go\n");
            await_release(pid);
            let error = running.run().expect_err("the run past its bound");
            let stopped = error
                .get_ref()
                .and_then(|inner| inner.downcast_ref::<Stopped>())
                .copied();
            assert_eq!(
                stopped,
                Some(Stopped {
                    pid,
                    bound: Bound::Stdout,
                    reaped: false,
                }),
                "{error}"
            );
            drop(running);
            assert_eq!(since(before), one_signal, "the stop");
        },
    );
}

fn since(before: Acts) -> Acts {
    let now = tool::acts();
    let less = |now: u32, before: u32| now.checked_sub(before).expect("a count only grows");
    Acts {
        pid_signals: less(now.pid_signals, before.pid_signals),
        descriptor_signals: less(now.descriptor_signals, before.descriptor_signals),
        waits: less(now.waits, before.waits),
        descriptor_waits: less(now.descriptor_waits, before.descriptor_waits),
    }
}

/// With `pidfd_open` failing with `ENOSYS` while the tool runs, the stop and
/// the drop each send their tool one kill by PID.
#[test]
fn a_refused_descriptor_leaves_stop_and_the_drop_one_kill_by_pid_each_behind_a_wait() {
    exact_child::run(
        "bind::tool_tests::a_refused_descriptor_leaves_stop_and_the_drop_one_kill_by_pid_each_behind_a_wait",
        CHILD_DEADLINE,
        || {
            let past = spawn_sh("read line; head -c 1048577 /dev/zero; exec sleep 60");
            let held = spawn_sh("read line");
            let quiet = spawn_sh("exec <&- >&- 2>&-; exec sleep 60");
            let (past_pid, held_pid, quiet_pid) = (past.id(), held.id(), quiet.id());
            refuse(libc::SYS_pidfd_open, libc::ENOSYS);
            let mut stopping = Running::new(past);
            stopping.feed("go\n");
            let error = stopping.run().expect_err("the run past its bound");
            let stopped = tool::acts();
            drop(stopping);
            let after_stop = tool::acts();
            let before_held = tool::acts();
            drop(Running::new(held));
            let held_acts = since(before_held);
            let before_quiet = tool::acts();
            let mut outlived = Running::new(quiet);
            let refused = outlived
                .run()
                .expect_err("the run of a tool past its pipes");
            let quiet_run = since(before_quiet);
            drop(outlived);
            let quiet_acts = since(before_quiet);

            assert_eq!(error.kind(), ErrorKind::FileTooLarge, "{error}");
            let record = error
                .get_ref()
                .and_then(|inner| inner.downcast_ref::<Stopped>())
                .copied()
                .unwrap_or_else(|| panic!("no stop record in {error}"));
            assert_eq!((record.pid, record.bound), (past_pid, Bound::Stdout));
            assert_eq!(record.reaped, !is_child(past_pid), "{record:?}");
            let one_kill = Acts {
                pid_signals: 1,
                descriptor_signals: 0,
                waits: 3,
                descriptor_waits: 0,
            };
            assert_eq!(stopped, one_kill, "the stop");
            assert_eq!(after_stop, stopped, "the drop acted on a stopped tool");
            assert_eq!(held_acts, one_kill, "the drop of a runner never run");
            assert!(!is_child(held_pid), "the drop left {held_pid} unreaped");
            assert_eq!(refused.raw_os_error(), Some(libc::ENOSYS), "{refused}");
            assert_eq!(
                quiet_run,
                Acts {
                    pid_signals: 0,
                    descriptor_signals: 0,
                    waits: 2,
                    descriptor_waits: 0,
                },
                "the run of a tool past its pipes"
            );
            assert_eq!(
                quiet_acts,
                Acts {
                    pid_signals: 1,
                    descriptor_signals: 0,
                    waits: 4,
                    descriptor_waits: 0,
                },
                "the drop behind that run"
            );
            assert!(!is_child(quiet_pid), "the drop left {quiet_pid} unreaped");
        },
    );
}

/// `refuse` makes each later invocation of the system call `call` fail with
/// `errno`.
fn refuse(call: libc::c_long, errno: libc::c_int) {
    let statement = |code: u32, k: u32| libc::sock_filter {
        code: u16::try_from(code).expect("a BPF code fits 16 bits"),
        jt: 0,
        jf: 0,
        k,
    };
    let number = u32::try_from(call).expect("a system call number");
    let errno = u32::try_from(errno).expect("an errno");
    // The system call's number is the first word of `seccomp_data`.
    let mut filter = [
        statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0),
        libc::sock_filter {
            jt: 0,
            jf: 1,
            ..statement(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, number)
        },
        statement(libc::BPF_RET, libc::SECCOMP_RET_ERRNO | errno),
        statement(libc::BPF_RET, libc::SECCOMP_RET_ALLOW),
    ];
    let program = libc::sock_fprog {
        len: u16::try_from(filter.len()).expect("four statements"),
        filter: filter.as_mut_ptr(),
    };
    // SAFETY: `PR_SET_NO_NEW_PRIVS` takes all four arguments as integer
    // values.
    let unprivileged = unsafe {
        libc::prctl(
            libc::PR_SET_NO_NEW_PRIVS,
            libc::c_ulong::from(1_u8),
            libc::c_ulong::from(0_u8),
            libc::c_ulong::from(0_u8),
            libc::c_ulong::from(0_u8),
        )
    };
    assert_eq!(unprivileged, 0, "{}", std::io::Error::last_os_error());
    // SAFETY: the kernel copies the filter `program` points at during the
    // call.
    let installed = unsafe {
        libc::syscall(
            libc::SYS_seccomp,
            libc::SECCOMP_SET_MODE_FILTER,
            0,
            &raw const program,
        )
    };
    assert_eq!(installed, 0, "{}", std::io::Error::last_os_error());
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

#[test]
fn a_descriptor_signal_refused_with_eperm_leaves_stop_and_the_drop_the_tools_own_exit() {
    exact_child::run(
        "bind::tool_tests::a_descriptor_signal_refused_with_eperm_leaves_stop_and_the_drop_the_tools_own_exit",
        CHILD_DEADLINE,
        || {
            refuse(libc::SYS_pidfd_send_signal, libc::EPERM);
            let past = spawn_sh("read line; head -c 1048577 /dev/zero; exec sleep 1");
            let past_pid = past.id();
            let before = tool::acts();
            let mut stopping = Running::new(past);
            stopping.feed("go\n");
            let error = stopping.run().expect_err("the run past its bound");
            let stopped = since(before);
            drop(stopping);
            assert_eq!(
                stop_record(&error),
                Some(Stopped {
                    pid: past_pid,
                    bound: Bound::Stdout,
                    reaped: true,
                }),
                "{error}"
            );
            assert_eq!(
                (stopped.pid_signals, stopped.descriptor_signals),
                (0, 1),
                "the stop: {stopped:?}"
            );
            assert!(!is_child(past_pid), "the stop left {past_pid} unreaped");

            let quiet = spawn_sh("exec sleep 1");
            let quiet_pid = quiet.id();
            let before = tool::acts();
            drop(Running::new(quiet));
            assert_eq!(
                since(before),
                Acts {
                    pid_signals: 0,
                    descriptor_signals: 1,
                    waits: 2,
                    descriptor_waits: 1,
                },
                "the drop"
            );
            assert!(!is_child(quiet_pid), "the drop left {quiet_pid} unreaped");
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
            let held_pid = held.id();
            await_state(held_pid, "sh", 't');
            let before = tool::acts();
            drop(Running::new(held));
            assert_eq!(
                since(before),
                Acts {
                    pid_signals: 0,
                    descriptor_signals: 1,
                    waits: 2,
                    descriptor_waits: 1,
                },
                "the drop"
            );
            assert!(!is_child(held_pid), "the drop left {held_pid} unreaped");

            let past =
                spawn_traced("{ read line <&3; head -c 1048577 /dev/zero; } 3<&0 & exec sleep 60");
            let past_pid = past.id();
            await_state(past_pid, "sh", 't');
            let mut stopping = Running::new(past);
            resume(past_pid);
            await_state(past_pid, "sleep", 't');
            stopping.feed("go\n");
            let error = stopping.run().expect_err("the run past its bound");
            drop(stopping);
            assert_eq!(
                stop_record(&error),
                Some(Stopped {
                    pid: past_pid,
                    bound: Bound::Stdout,
                    reaped: true,
                }),
                "{error}"
            );
            assert!(!is_child(past_pid), "the stop left {past_pid} unreaped");
        },
    );
}

fn stop_record(error: &std::io::Error) -> Option<Stopped> {
    error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<Stopped>())
        .copied()
}

fn spawn_traced(script: &str) -> Child {
    use std::os::unix::process::CommandExt;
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

fn await_state(pid: u32, name: &str, state: char) {
    let path = format!("/proc/{pid}/stat");
    let started = Instant::now();
    loop {
        let stat = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"));
        let (head, tail) = stat.rsplit_once(") ").expect("a stat line");
        let comm = head.split_once(" (").map(|(_, comm)| comm);
        if comm == Some(name) && tail.starts_with(state) {
            return;
        }
        assert!(started.elapsed() < RELEASE, "{path}: {stat}");
        thread::sleep(Duration::from_millis(5));
    }
}
