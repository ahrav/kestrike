//! [`validating`] returns the tool stopped at the first system call it enters after a read of standard
//! input returns 0. [`released`] sends the requested signal, if any, before detaching to resume the tool.

use std::fs::{self, File};
use std::io;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use super::push::{BINARY, Fixture, Run, Tool, ZERO, finished};

pub(crate) const SYSCALL_STOP: libc::c_int = libc::SIGTRAP | 0x80;

/// [`validating`] sets one deadline before `spawn` and compares the clock with it at each empty poll
/// and at each stop through the stop it returns. A blocked `spawn` can outlast the deadline. The
/// traced children lead process groups of their own, apart from the group a terminal signals.
const TRACED: Duration = Duration::from_secs(60);

/// `untraceable` starts a child whose hook between `fork` and `execve` asks to be traced by this
/// process. If the request succeeds, the hook returns `ECANCELED` before `execve`. `untraceable`
/// returns the error of a request the kernel refused with `EPERM`, `EACCES` or `ENOSYS`, as under a
/// tracer of this process's children, the Yama scope 3, a security module's policy or a system call
/// filter, and `None` where the request passed. The probe uses anonymous pipes for all three
/// standard streams.
///
/// # Panics
///
/// The child's start fails with another error.
fn untraceable() -> Option<io::Error> {
    let mut probe = Command::new("/bin/sh");
    probe
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // SAFETY: between fork and exec the child calls `try_trace_me` alone, whose calls are
    // async-signal-safe, and builds its error from an error number.
    unsafe {
        probe.pre_exec(|| {
            crate::restart::try_trace_me()?;
            Err(io::Error::from_raw_os_error(libc::ECANCELED))
        });
    }
    let error = probe
        .spawn()
        .map(|child| Traced(Some(child)))
        .err()
        .expect("the probe's hook fails its start");
    match error.raw_os_error() {
        Some(libc::ECANCELED) => None,
        Some(libc::EPERM | libc::EACCES | libc::ENOSYS) => Some(error),
        _ => panic!("the probe of the trace request: {error}"),
    }
}

fn validating(fx: &Fixture, input: &str) -> (Traced, u64) {
    let lines = fx.temp.join("lines");
    fs::write(&lines, input).expect("the ref lines are written");
    let mut command = fx.command(BINARY);
    command
        .arg(&fx.top)
        .args(["pre-push-checks", "origin", "url"])
        .process_group(0)
        .stdin(File::open(&lines).expect("the ref lines open"))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // SAFETY: between fork and exec the child calls `try_trace_me` alone, whose calls are
    // async-signal-safe.
    unsafe {
        command.pre_exec(crate::restart::try_trace_me);
    }
    let until = Instant::now() + TRACED;
    let mut tool = Traced(Some(command.spawn().expect("the tool starts")));
    let pid = tool.id();
    assert_eq!(
        stop(&mut tool, until),
        libc::SIGTRAP,
        "the tool stops at its exec"
    );
    let options = libc::PTRACE_O_TRACESYSGOOD | libc::PTRACE_O_EXITKILL;
    trace(libc::PTRACE_SETOPTIONS, pid, options as usize);
    let (mut deliver, mut reading, mut ended) = (0, false, false);
    loop {
        trace(libc::PTRACE_SYSCALL, pid, deliver as usize);
        let signal = stop(&mut tool, until);
        if signal != SYSCALL_STOP {
            deliver = if signal == libc::SIGTRAP { 0 } else { signal };
            continue;
        }
        deliver = 0;
        let info = system_call(pid);
        // SAFETY: `op` names the member of the union that the kernel filled.
        unsafe {
            if info.op == libc::PTRACE_SYSCALL_INFO_ENTRY {
                let entry = info.u.entry;
                if ended {
                    return (tool, entry.nr);
                }
                reading = entry.nr == libc::SYS_read as u64 && entry.args[0] == 0;
            } else if info.op == libc::PTRACE_SYSCALL_INFO_EXIT {
                ended = reading && info.u.exit.sval == 0;
                reading = false;
            }
        }
    }
}

fn released(fx: &Fixture, input: &str, signal: Option<libc::c_int>) -> Run {
    let (mut tool, entered) = validating(fx, input);
    let memory = [
        libc::SYS_brk,
        #[cfg(not(target_arch = "arm"))]
        libc::SYS_mmap,
        #[cfg(any(target_arch = "arm", target_arch = "x86"))]
        libc::SYS_mmap2,
        libc::SYS_mremap,
        libc::SYS_munmap,
    ];
    assert!(
        memory.iter().any(|call| *call as u64 == entered),
        "the tool's first system call behind its input's end is {entered}, where its allocation of \
         the lines was expected"
    );
    let pid = tool.id();
    if let Some(signal) = signal {
        // SAFETY: `kill` takes two integers; the tool is this process's stopped, unreaped child.
        assert_eq!(unsafe { libc::kill(pid, signal) }, 0, "the signal is sent");
    }
    trace(libc::PTRACE_DETACH, pid, 0);
    finished(Tool::from(tool.0.take().expect("the tool is held")))
}

/// [`try_trace`] accepts these requests. `PTRACE_INTERRUPT` ignores the data operand. For the other
/// requests, the kernel interprets `data` as an integer: the options of a seize or of
/// `PTRACE_SETOPTIONS`, or the signal a resumed or detached tracee takes. The kernel reads no
/// memory through either operand of these requests.
const BY_VALUE: [libc::c_uint; 5] = [
    libc::PTRACE_SEIZE,
    libc::PTRACE_INTERRUPT,
    libc::PTRACE_SETOPTIONS,
    libc::PTRACE_SYSCALL,
    libc::PTRACE_DETACH,
];

/// `try_trace` makes one request of [`BY_VALUE`] on `pid` with a null address and `data` in the
/// data slot.
///
/// # Errors
///
/// `try_trace` returns the kernel's refusal of the request.
///
/// # Panics
///
/// `try_trace` panics before the call where `request` is outside [`BY_VALUE`].
pub(crate) fn try_trace(request: libc::c_uint, pid: libc::pid_t, data: usize) -> io::Result<()> {
    assert!(
        BY_VALUE.contains(&request),
        "ptrace {request} takes its operands by value"
    );
    // SAFETY: glibc reads the two operands behind the tracee's id as `void *`; a request of
    // `BY_VALUE` takes a null address and an integer in the data slot, and the kernel
    // dereferences neither.
    let done = unsafe {
        libc::ptrace(
            request,
            pid,
            std::ptr::null_mut::<libc::c_void>(),
            data as *mut libc::c_void,
        )
    };
    if done == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// `trace` is [`try_trace`] for a request whose refusal fails the case.
///
/// # Panics
///
/// `trace` panics before the call where `request` is outside [`BY_VALUE`], and with the request
/// and the kernel's error where the kernel refuses the request.
pub(crate) fn trace(request: libc::c_uint, pid: libc::pid_t, data: usize) {
    if let Err(error) = try_trace(request, pid, data) {
        panic!("ptrace {request}: {error}");
    }
}

/// The traced tool, which drop ends with SIGKILL and reaps while this process has not reaped it.
struct Traced(Option<Child>);

impl Traced {
    fn id(&self) -> libc::pid_t {
        let child = self.0.as_ref().expect("the tool is held");
        libc::pid_t::try_from(child.id()).expect("a process id fits pid_t")
    }
}

impl Drop for Traced {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// `stop` waits for the tool's next stop and returns the stop's signal. It polls the tool's state
/// with `WNOHANG`: it yields the processor between its first thousand polls and sleeps 1 ms between
/// later ones.
///
/// # Panics
///
/// The clock reads `until` or later at an empty poll or at a stop, or the tool ended.
fn stop(tool: &mut Traced, until: Instant) -> libc::c_int {
    let pid = tool.id();
    let mut status = 0;
    let mut polls = 0_u32;
    loop {
        // SAFETY: `waitpid` writes the status of this process's own child into `status`, which
        // outlives the call.
        let waited = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
        if waited == pid {
            break;
        }
        assert_eq!(waited, 0, "{}", io::Error::last_os_error());
        assert!(
            Instant::now() < until,
            "the tool reached no stop within {TRACED:?} of its start"
        );
        if polls < 1000 {
            std::thread::yield_now();
        } else {
            std::thread::sleep(Duration::from_millis(1));
        }
        polls = polls.saturating_add(1);
    }
    if !libc::WIFSTOPPED(status) {
        // The wait reaped the tool, so its id may name another process: the guard lets go of it.
        drop(tool.0.take());
        panic!("the tool ended while its system calls were followed: status {status:#x}");
    }
    assert!(
        Instant::now() < until,
        "the tool's stops ran past {TRACED:?} of its start"
    );
    libc::WSTOPSIG(status)
}

fn system_call(pid: libc::pid_t) -> libc::ptrace_syscall_info {
    // SAFETY: all-zero bytes are a valid `ptrace_syscall_info`, and the request writes at most the
    // size it is given into `info`, which outlives the call.
    unsafe {
        let mut info: libc::ptrace_syscall_info = std::mem::zeroed();
        let written = libc::ptrace(
            libc::PTRACE_GET_SYSCALL_INFO,
            pid,
            std::mem::size_of::<libc::ptrace_syscall_info>() as *mut libc::c_void,
            (&mut info as *mut libc::ptrace_syscall_info).cast::<libc::c_void>(),
        );
        assert!(written > 0, "{}", std::io::Error::last_os_error());
        info
    }
}

#[test]
fn a_signal_while_the_ref_lines_are_checked_ends_the_push_before_git_starts_or_a_line_is_refused() {
    if let Some(refusal) = untraceable() {
        println!(
            "skipped: this host refuses a child's request to be traced by its parent ({refusal}), \
             and the case stops the tool by that trace"
        );
        return;
    }
    let fx = Fixture::new();
    fx.wrap_git_around(r#"printf '%s\n' "$1" >> "$STUB_LOG.git""#);
    let deletion = format!("refs/heads/x {ZERO} refs/heads/x {}\n", "1".repeat(40));
    let formed = deletion.repeat(8192);
    let malformed = format!("ref-update\n{formed}");
    let started = || fs::read_to_string(fx.logged(".git")).unwrap_or_default();

    let run = released(&fx, &formed, Some(libc::SIGTERM));
    assert_eq!((run.code, run.stderr.as_str()), (Some(143), ""));
    assert_eq!(started(), "");
    let run = released(&fx, &formed, None);
    assert_eq!((run.code, run.stderr.as_str()), (Some(0), ""));
    assert_eq!(started(), "remote\n");
    fx.clear();

    let run = released(&fx, &malformed, Some(libc::SIGTERM));
    assert_eq!((run.code, run.stderr.as_str()), (Some(143), ""));
    let run = released(&fx, &malformed, None);
    assert_eq!(
        (run.code, run.stderr.as_str()),
        (Some(2), "pre-push: malformed ref line: 'ref-update'\n")
    );
    assert_eq!(started(), "");
}
