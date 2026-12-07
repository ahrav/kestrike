//! [`stop_as_the_shell_s_wait_takes_the_timer_s_exit`] stops a lane's shell at the exit of the
//! `wait4` that reaped the timer of its command's deadline, by tracing the shell.
//!
//! The calling thread is the tracer from the seize to the detach, so every trace request and every
//! read of a stop comes from that thread. From the seize to the detach the tracer is the sole
//! waiter for the shell, since a trace stop reads as a child's report. The tracer consumes the
//! shell's stops alone, so the shell's termination report stays for the process that reaps it.
//!
//! The helper traces only the shell and holds a pidfd it opened before the seize. The shell is the
//! parent of the command recorded in the lane's scratch directory. The shell is the step or the
//! step's child. The helper sends that shell `SIGTERM` through the pidfd. A helper that returns an
//! error or unwinds after the seize sends the shell `SIGKILL` through the pidfd.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use crate::fis_support::process::report;
use crate::pre_push_checks::validated::{SYSCALL_STOP, trace};
use crate::process_support::{Pinned, Stat, marker};
use crate::rust_lane::{Lane, scanned};

/// `HANG` bounds each event wait, measured from a monotonic clock reading taken before the wait.
pub(super) const HANG: Duration = Duration::from_secs(120);

/// The pause between two looks for an event.
const LOOK: Duration = Duration::from_millis(10);

/// `Step` starts the child as the leader of its own process group. Dropping a `Step` kills the
/// child and reaps it where [`Step::poll`] has not.
pub(super) struct Step {
    child: Child,
    id: libc::pid_t,
}

impl Step {
    /// `started` starts `command` with the null device as its three standard streams.
    ///
    /// # Panics
    ///
    /// `started` panics where the kernel would reap the child itself and where the start fails.
    pub(super) fn started(mut command: Command) -> Self {
        crate::restart::waitable().unwrap_or_else(|reason| panic!("no step starts: {reason}"));
        let child = command
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap_or_else(|error| panic!("{:?} starts: {error}", command.get_program()));
        let id = libc::pid_t::try_from(child.id()).expect("a process id fits pid_t");
        Self { child, id }
    }

    pub(super) fn id(&self) -> libc::pid_t {
        self.id
    }

    /// `poll` is the child's exit status once it has ended, and `None` while it runs. While the
    /// calling thread traces the child, a trace stop of the child also reads as its end, so the
    /// helper polls a step only before its seize.
    ///
    /// # Panics
    ///
    /// `poll` panics if `try_wait` fails.
    pub(super) fn poll(&mut self) -> Option<ExitStatus> {
        self.child.try_wait().expect("the step is polled")
    }

    /// `ended_within` polls before it compares the clock with `limit`, so a limit of zero permits
    /// one poll.
    pub(super) fn ended_within(&mut self, limit: Duration) -> Option<ExitStatus> {
        let begun = Instant::now();
        loop {
            let ended = self.poll();
            if ended.is_some() || begun.elapsed() >= limit {
                return ended;
            }
            std::thread::sleep(LOOK);
        }
    }
}

impl Drop for Step {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// What [`stop_as_the_shell_s_wait_takes_the_timer_s_exit`] came to.
#[derive(Debug)]
pub(super) enum Stop {
    /// The shell got its `SIGTERM` at the reap of the timer and runs on untraced. The id is the
    /// command's.
    AtTheReap(libc::pid_t),
    /// The kernel refused the trace of the shell; the text is the refusal.
    Refused(String),
}

/// `awaited` polls `event` until it gives a value, and compares the clock with `limit` after each
/// poll that gave none.
///
/// # Errors
///
/// `awaited` returns the error of `event`, and an error that names `name` once `limit` has passed.
fn awaited<T>(
    limit: Instant,
    name: &str,
    mut event: impl FnMut() -> Result<Option<T>, String>,
) -> Result<T, String> {
    loop {
        if let Some(found) = event()? {
            return Ok(found);
        }
        if Instant::now() > limit {
            return Err(format!("{} seconds passed without {name}", HANG.as_secs()));
        }
        std::thread::sleep(LOOK);
    }
}

/// `awaited_of` is [`awaited`] for an event of a running step: a poll that gave no value fails
/// once the step has ended.
fn awaited_of<T>(
    step: &mut Step,
    limit: Instant,
    name: &str,
    mut event: impl FnMut() -> Result<Option<T>, String>,
) -> Result<T, String> {
    awaited(limit, name, || {
        if let Some(found) = event()? {
            return Ok(Some(found));
        }
        match step.poll() {
            Some(status) => Err(format!("the step ended with {status} ahead of {name}")),
            None => Ok(None),
        }
    })
}

/// `recorded` is the process id on the first complete line of the record at `pids`, and `None`
/// while the file is absent or holds no line feed.
///
/// # Errors
///
/// `recorded` returns `Err` for read errors other than `NotFound`. It accepts a complete first
/// line only if its ASCII digits represent a positive `libc::pid_t`; otherwise it returns `Err`.
fn recorded(pids: &Path) -> Result<Option<libc::pid_t>, String> {
    let bytes = match marker(pids) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("{}: {error}", pids.display())),
    };
    let Some(end) = bytes.iter().position(|&byte| byte == b'\n') else {
        return Ok(None);
    };
    std::str::from_utf8(&bytes[..end])
        .ok()
        .filter(|line| line.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|line| line.parse::<libc::pid_t>().ok())
        .filter(|id| *id > 0)
        .map(Some)
        .ok_or_else(|| format!("{} holds no process id on its first line", pids.display()))
}

/// `record` is the stat record of `pid`, and `None` where no process has that id.
fn record(pid: libc::pid_t) -> Result<Option<Stat>, String> {
    Stat::read(pid).map_err(|error| error.to_string())
}

/// `timers` scans `/proc` once for the processes named `sleep` whose parent is `shell` and whose
/// process group is `group`. `timers` skips a process when reading its stat record returns
/// `ENOENT` or `ESRCH`.
///
/// # Errors
///
/// `timers` returns `Err` if listing `/proc` fails, a stat read yields another error, or stat
/// parsing fails.
fn timers(shell: libc::pid_t, group: libc::pid_t) -> Result<Vec<libc::pid_t>, String> {
    let refused = |error: io::Error| format!("/proc: {error}");
    let mut found = Vec::new();
    for entry in fs::read_dir("/proc").map_err(refused)? {
        let name = entry.map_err(refused)?.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if name.is_empty() || !name.bytes().all(|byte| byte.is_ascii_digit()) {
            continue;
        }
        let path = format!("/proc/{name}/stat");
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if matches!(error.raw_os_error(), Some(libc::ENOENT | libc::ESRCH)) => {
                continue;
            }
            Err(error) => return Err(format!("{path}: {error}")),
        };
        let stat = Stat::parsed(&bytes).ok_or_else(|| format!("{path} holds no stat record"))?;
        let open = bytes.iter().position(|&byte| byte == b'(');
        let close = bytes.iter().rposition(|&byte| byte == b')');
        let named = open.zip(close).map(|(open, close)| &bytes[open + 1..close]);
        if (stat.parent, stat.group, named) == (shell, group, Some(&b"sleep"[..])) {
            found.push(stat.pid);
        }
    }
    Ok(found)
}

/// `tracer` is the `TracerPid` of `/proc/<pid>/status`: the id of the thread that traces `pid`, or
/// 0 for an untraced process.
///
/// # Errors
///
/// `tracer` returns `Err` if reading the status fails, the `TracerPid:\t` prefix is missing, or
/// parsing the first matching value as `libc::pid_t` fails.
pub(super) fn tracer(pid: libc::pid_t) -> Result<libc::pid_t, String> {
    let path = format!("/proc/{pid}/status");
    let status = fs::read_to_string(&path).map_err(|error| format!("{path}: {error}"))?;
    status
        .lines()
        .find_map(|line| line.strip_prefix("TracerPid:\t"))
        .and_then(|id| id.parse().ok())
        .ok_or_else(|| format!("{path} holds no TracerPid"))
}

/// `seized` makes the calling thread the tracer of `pid`, which runs on, and has the kernel mark
/// each system call stop of `pid` with bit 7 of the stop's signal.
///
/// # Errors
///
/// `seized` returns the kernel's refusal of the request.
fn seized(pid: libc::pid_t) -> io::Result<()> {
    let options = libc::PTRACE_O_TRACESYSGOOD as usize;
    // SAFETY: glibc reads the two operands behind the tracee's id as `void *`; a seize takes a null
    // address and its options as an integer value in the data slot, and dereferences neither.
    let done = unsafe {
        libc::ptrace(
            libc::PTRACE_SEIZE,
            pid,
            std::ptr::null_mut::<libc::c_void>(),
            options as *mut libc::c_void,
        )
    };
    if done == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// `stopped` waits for the next trace stop of `shell`, which the calling thread traces, consumes
/// that stop's report and returns its code: the signal in its low byte and the trace event above
/// it. A poll that finds no stop reads the shell's termination report and leaves it in place.
///
/// # Errors
///
/// `stopped` returns `Err` if a report read fails, `limit` expires, or the shell has ended.
fn stopped(shell: libc::pid_t, limit: Instant) -> Result<libc::c_int, String> {
    let id = u32::try_from(shell).expect("a process id is positive");
    let read = |options: libc::c_int| {
        report(id, options).map_err(|error| format!("the report of the shell {shell}: {error}"))
    };
    awaited(limit, "a stop of the traced shell", || {
        if let Some((_, code)) = read(libc::WSTOPPED)? {
            return Ok(Some(code));
        }
        match read(libc::WEXITED | libc::WNOWAIT)? {
            Some((libc::CLD_EXITED | libc::CLD_KILLED | libc::CLD_DUMPED, status)) => Err(format!(
                "the traced shell {shell} ended with the status {status:#x}"
            )),
            _ => Ok(None),
        }
    })
}

/// `stop_as_the_shell_s_wait_takes_the_timer_s_exit` stops the shell of a lane whose command still
/// runs at the one point where the shell's `wait` drops an exit. Bash leaves a `wait` for a trapped
/// signal by a jump out of its signal handler. Where the kernel has ended the shell's `wait4` with
/// the timer's exit and delivers the shell's `SIGTERM` as that call returns, the jump drops the
/// call's result: the kernel has reaped the timer, and the shell's job table holds it as running.
///
/// 1. The command's id is the first line of the record `pids` in `lane`'s scratch directory, and
///    the scan for `lane`'s marker lists that id.
/// 2. The shell is the command's parent, and it is `step` or a child of `step`.
/// 3. The shell sleeps, and one process named `sleep` is its child in its process group: the timer
///    of the command's deadline. An earlier deadline's timer can remain unreaped, so the helper
///    waits until `timers` finds exactly one timer.
/// 4. The helper opens a pidfd on the shell, seizes it, interrupts it and reads its stop. `stop`,
///    when called with the timer's id, triggers delivery of `SIGTERM` to the timer while the shell
///    remains stopped. The helper waits until the timer becomes a zombie that only the shell can
///    reap.
/// 5. The shell runs from one stop to the next. The helper suppresses `SIGTERM` and forwards every
///    other signal to the shell.
/// 6. At the system call stop where `/proc` shows no process at the timer's id, the exit of the
///    `wait4` that reaped it, the helper sends the shell `SIGTERM` and detaches.
///
/// [`HANG`] from the call bounds the waits of all steps together.
///
/// # Errors
///
/// The helper returns `Err` with a diagnostic for the failed step. A failure in steps 1 to 3
/// precedes the first trace request and the first signal. A failure after the seize kills the
/// shell.
///
/// # Panics
///
/// The helper panics where the kernel refuses a trace request after the seize.
pub(super) fn stop_as_the_shell_s_wait_takes_the_timer_s_exit(
    lane: &Lane,
    step: &mut Step,
    stop: impl FnOnce(libc::pid_t) -> Result<(), String>,
) -> Result<Stop, String> {
    let limit = Instant::now() + HANG;
    let pids = lane.path("pids");
    let name = "the command's record of its process ID";
    let command = awaited_of(step, limit, name, || recorded(&pids))?;
    let listed = scanned(lane.marker()).map_err(|error| format!("/proc: {error}"))?;
    if !listed.contains(&command) {
        return Err(format!(
            "the scan for the marker {} lists no command {command}",
            lane.marker()
        ));
    }
    let left = |pid: libc::pid_t| format!("the process {pid} left ahead of the trace");
    let shell = record(command)?.ok_or_else(|| left(command))?.parent;
    let led = record(shell)?;
    if step.id != shell && led.map(|stat| stat.parent) != Some(step.id) {
        return Err(format!(
            "the shell {shell} of the command {command} is neither the step {} nor its child",
            step.id
        ));
    }
    let group = led.ok_or_else(|| left(shell))?.group;
    let asleep = || Ok(record(shell)?.filter(|stat| stat.state == b'S'));
    let name = "the shell's sleep in its wait for the command and the timer";
    awaited_of(step, limit, name, asleep)?;
    let name = "the timer of the command's deadline as the shell's one timer";
    let timer = awaited_of(step, limit, name, || {
        let found = timers(shell, group)?;
        Ok(<[libc::pid_t; 1]>::try_from(found)
            .ok()
            .map(|[timer]| timer))
    })?;
    let held = Pinned::carrying(shell, "RUNNER_TRACKING_ID", OsStr::new(lane.marker()))
        .map_err(|error| format!("the shell {shell} is held by a pidfd: {error}"))?;
    if let Err(error) = seized(shell) {
        let refused = matches!(error.raw_os_error(), Some(libc::EPERM | libc::EACCES));
        let running = !held.ended();
        held.released();
        let sentence = format!("ptrace({:#x}) of {shell}: {error}", libc::PTRACE_SEIZE);
        return if refused && running {
            Ok(Stop::Refused(sentence))
        } else {
            Err(sentence)
        };
    }
    if held.ended() {
        return Err(format!("the shell {shell} ended as its trace began"));
    }
    if tracer(shell)? == 0 {
        return Err(format!("/proc shows no tracer of the seized shell {shell}"));
    }
    trace(libc::PTRACE_INTERRUPT, shell, 0);
    stopped(shell, limit)?;
    let child = |stat: Stat| (stat.parent, stat.group) == (shell, group);
    if !record(timer)?.is_some_and(child) {
        return Err(format!(
            "the timer {timer} is no child of the stopped shell {shell}"
        ));
    }
    stop(timer)?;
    let exited = || Ok(record(timer)?.filter(|stat| stat.state == b'Z'));
    awaited(limit, "the timer's exit", exited)?;
    trace(libc::PTRACE_SYSCALL, shell, 0);
    loop {
        let code = stopped(shell, limit)?;
        let signal = code & 0xff;
        if signal == SYSCALL_STOP && record(timer)?.is_none() {
            break;
        }
        let event = code >> 8 != 0;
        let passed = if event || signal == SYSCALL_STOP || signal == libc::SIGTERM {
            0
        } else {
            usize::try_from(signal).expect("a stop's signal is a byte")
        };
        trace(libc::PTRACE_SYSCALL, shell, passed);
    }
    match held.signal(libc::SIGTERM) {
        Ok(true) => {}
        sent => return Err(format!("the stopped shell {shell} takes SIGTERM: {sent:?}")),
    }
    trace(libc::PTRACE_DETACH, shell, 0);
    held.released();
    Ok(Stop::AtTheReap(command))
}
