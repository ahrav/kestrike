//! [`stop_as_the_shell_s_wait_takes_the_tool_s_exit`] stops a lane's shell at the exit of the
//! `wait4` that reaped the tool that runs its command, by tracing the shell.
//!
//! The calling thread is the tracer from the seize to the detach, so every trace request and every
//! read of a stop comes from that thread. From the seize to the detach the tracer is the sole
//! waiter for the shell, since a trace stop reads as a child's report. The tracer consumes the
//! shell's stops alone, so the shell's termination report stays for the process that reaps it.
//!
//! The helper traces only the shell and holds a pidfd it opened before the seize. The shell is the
//! parent of the tool that started the command recorded in the lane's scratch directory. The shell is the step or the
//! step's child. A shell that is the step's child keeps its id from the pidfd's check to the
//! seize, since the step, its only reaper, stands stopped for that time. The helper sends the
//! shell `SIGTERM` through the pidfd. A helper that returns an error or unwinds after the seize
//! sends the shell `SIGKILL` through the pidfd.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use crate::fis_support::process::report;
use crate::pre_push_checks::validated::{SYSCALL_STOP, trace, try_trace};
use crate::process_support::{Pinned, Stat, marker};
use crate::rust_lane::{Lane, cancel, scanned};

/// `HANG` bounds each event wait, measured from a monotonic clock reading taken before the wait.
pub(super) const HANG: Duration = Duration::from_secs(120);

/// The pause between two looks for an event.
const LOOK: Duration = Duration::from_millis(10);

/// `Step` starts the child as the leader of its own process group. Dropping a `Step` kills the
/// child and reaps it where [`Step::poll`] has not.
pub(super) struct Step {
    child: Child,
    id: libc::pid_t,
    ended: Option<ExitStatus>,
}

fn terminal(cause: libc::c_int) -> bool {
    matches!(
        cause,
        libc::CLD_EXITED | libc::CLD_KILLED | libc::CLD_DUMPED
    )
}

/// `positive` returns `pid` as the unsigned id of one process. `kill` treats id 0 as the caller's
/// process group, and `waitid` with `P_PID` requires a positive id.
///
/// # Panics
///
/// `positive` panics where `pid` is 0 or negative.
pub(super) fn positive(pid: libc::pid_t) -> u32 {
    assert!(pid > 0, "{pid} is the id of one process");
    pid.unsigned_abs()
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
        Self {
            child,
            id,
            ended: None,
        }
    }

    pub(super) fn id(&self) -> libc::pid_t {
        self.id
    }

    /// `poll` is the child's exit status once it has ended, and `None` while it runs. `poll` looks
    /// at the child's report and leaves it in place, and reaps the child only on a termination
    /// report, so a trace stop of a traced step stays for its tracer.
    ///
    /// # Panics
    ///
    /// `poll` panics if the look or the reap fails.
    pub(super) fn poll(&mut self) -> Option<ExitStatus> {
        if self.ended.is_none() {
            let seen = report(positive(self.id), libc::WEXITED | libc::WNOWAIT);
            let seen = seen.expect("the step's report is read");
            if seen.is_some_and(|(cause, _)| terminal(cause)) {
                self.ended = self.child.try_wait().expect("the ended step is reaped");
            }
        }
        self.ended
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
        let Err(reason) = cancel::stopped(&mut self.child) else {
            return;
        };
        // A panic raised while the thread already unwinds aborts the test process.
        if std::thread::panicking() {
            eprintln!("the step {} is not stopped: {reason}", self.id);
        } else {
            panic!("the step {} is not stopped: {reason}", self.id);
        }
    }
}

/// A step the helper stopped with `SIGSTOP` through a pidfd on the child. A stopped step reaps no
/// child, so a child of it keeps its id while the `Paused` stands. Dropping a `Paused` sends the
/// step `SIGCONT`.
struct Paused(Option<Pinned>);

impl Paused {
    /// `of` stops `step` and returns once `/proc` shows it stopped.
    ///
    /// # Errors
    ///
    /// `of` returns `Err` if the signal fails, a read of the step's record fails, or `limit`
    /// expires before the record shows state `T`.
    fn of(step: &Step, limit: Instant) -> Result<Self, String> {
        let paused = Self(Some(Pinned::child(&step.child)));
        let id = step.id;
        match paused.0.as_ref().map(|pin| pin.signal(libc::SIGSTOP)) {
            Some(Ok(true)) => {}
            sent => return Err(format!("the step {id} takes SIGSTOP: {sent:?}")),
        }
        let stopped = || Ok(record(id)?.filter(|stat| stat.state == b'T'));
        awaited(limit, "the stop of the step", stopped)?;
        Ok(paused)
    }
}

impl Drop for Paused {
    fn drop(&mut self) {
        if let Some(pin) = self.0.take() {
            let _ = pin.signal(libc::SIGCONT);
            pin.released();
        }
    }
}

/// What [`stop_as_the_shell_s_wait_takes_the_tool_s_exit`] came to.
#[derive(Debug)]
pub(super) enum Stop {
    /// The shell got its `SIGTERM` at the reap of the tool and runs on untraced. The id is the
    /// command's.
    AtTheReap(libc::pid_t),
    /// The kernel refused the trace of the shell; the text is the refusal.
    Refused(String),
}

fn within(limit: Instant, name: &str) -> Result<(), String> {
    if Instant::now() >= limit {
        return Err(format!("{} seconds passed without {name}", HANG.as_secs()));
    }
    Ok(())
}

/// `awaited` polls `event` and checks the clock after each `Ok` result. A poll that ends at or
/// after `limit` fails, whether it gave a value or none.
///
/// # Errors
///
/// `awaited` propagates `event` errors. After `event` returns `Ok`, `awaited` returns an error
/// naming `name` if the clock reads `limit` or later.
fn awaited<T>(
    limit: Instant,
    name: &str,
    mut event: impl FnMut() -> Result<Option<T>, String>,
) -> Result<T, String> {
    loop {
        let found = event()?;
        within(limit, name)?;
        if let Some(found) = found {
            return Ok(found);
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

/// `child_of` takes `read`, the result of reading `/proc/<pid>/stat`, and returns the record and
/// whether its command name is [`TOOL`] where the process is a child of `shell` in the process
/// group `group`. The name stands between the first `(` and the last `)` of the record.
/// `child_of` returns `None` for a read that failed with `ENOENT` or `ESRCH`, the errors of a
/// process that has gone, or with `EACCES` or `EPERM`, the errors of a record closed to the test
/// process.
///
/// # Errors
///
/// `child_of` returns `Err` if the read failed with another error, or the record fails to parse,
/// names another id than `pid`, or has its first `(` after its last `)`.
fn child_of(
    pid: libc::pid_t,
    read: io::Result<Vec<u8>>,
    shell: libc::pid_t,
    group: libc::pid_t,
) -> Result<Option<(Stat, bool)>, String> {
    let closed = [libc::ENOENT, libc::ESRCH, libc::EACCES, libc::EPERM];
    let record = match read {
        Ok(record) => record,
        Err(error)
            if error
                .raw_os_error()
                .is_some_and(|code| closed.contains(&code)) =>
        {
            return Ok(None);
        }
        Err(error) => return Err(format!("/proc/{pid}/stat: {error}")),
    };
    let malformed = || format!("/proc/{pid}/stat holds no stat record of {pid}");
    let stat = Stat::parsed(&record).filter(|stat| stat.pid == pid);
    let stat = stat.ok_or_else(malformed)?;
    let open = record.iter().position(|&byte| byte == b'(');
    let close = record.iter().rposition(|&byte| byte == b')');
    let name = open
        .zip(close)
        .and_then(|(open, close)| record.get(open + 1..close));
    let name = name.ok_or_else(malformed)?;
    let child = (stat.parent, stat.group) == (shell, group);
    Ok(child.then_some((stat, name == TOOL)))
}

/// `children` scans `/proc` once for the children of `shell` in the process group `group`, each
/// with a flag indicating whether its command name is [`TOOL`]. `children` reads each stat record
/// and passes the read result to [`child_of`].
///
/// # Errors
///
/// `children` returns `Err` if listing `/proc` fails or [`child_of`] returns an error.
fn children(shell: libc::pid_t, group: libc::pid_t) -> Result<Vec<(Stat, bool)>, String> {
    let refused = |error: io::Error| format!("/proc: {error}");
    let mut found = Vec::new();
    for entry in fs::read_dir("/proc").map_err(refused)? {
        let name = entry.map_err(refused)?.file_name();
        let digits = name.to_str().filter(|name| !name.is_empty());
        let digits = digits.filter(|name| name.bytes().all(|byte| byte.is_ascii_digit()));
        let Some(pid) = digits.and_then(|name| name.parse::<libc::pid_t>().ok()) else {
            continue;
        };
        let read = fs::read(format!("/proc/{pid}/stat"));
        found.extend(child_of(pid, read, shell, group)?);
    }
    Ok(found)
}

/// The command name of the tools' binary, which the kernel records for the tool `lane-supervise`.
const TOOL: &[u8] = b"kestrike-tools";

/// `tool_among` is the tool that runs the command among `children`, the shell's children in its
/// process group: the only child, named [`TOOL`], started at tick `until` or earlier, where
/// `until` is the command's start. The tool starts the command. A launcher that has yet to become
/// the tool stands as a child of another name, so `tool_among` selects none beside it.
fn tool_among(children: &[(Stat, bool)], until: u64) -> Option<Stat> {
    match children {
        [(tool, true)] if tool.start <= until => Some(*tool),
        _ => None,
    }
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

/// `stopped` waits for the next trace stop of `shell`, which the calling thread traces, consumes
/// that stop's report and returns its code: the signal in its low byte and the trace event above
/// it. A poll that finds no stop reads the shell's termination report and leaves it in place.
///
/// # Errors
///
/// `stopped` returns `Err` if a report read fails, `limit` expires, or the shell has ended.
fn stopped(shell: libc::pid_t, limit: Instant) -> Result<libc::c_int, String> {
    let id = positive(shell);
    let read = |options: libc::c_int| {
        report(id, options).map_err(|error| format!("the report of the shell {shell}: {error}"))
    };
    awaited(limit, "a stop of the traced shell", || {
        if let Some((_, code)) = read(libc::WSTOPPED)? {
            return Ok(Some(code));
        }
        match read(libc::WEXITED | libc::WNOWAIT)? {
            Some((cause, status)) if terminal(cause) => Err(format!(
                "the traced shell {shell} ended with the status {status:#x}"
            )),
            _ => Ok(None),
        }
    })
}

/// The processes [`located`] found for a step: the command, the shell that waits for it, the
/// shell's process group and the tool that runs the command.
struct Located {
    command: libc::pid_t,
    shell: libc::pid_t,
    group: libc::pid_t,
    tool: Stat,
}

/// `located` reads the command's id from the first line of the record `pids` in `lane`'s scratch
/// directory, waits until the scan for `lane`'s marker lists that id, requires that the command's
/// parent is the tool and the tool's parent, the shell, is `step` or a child of `step`, and waits
/// until the shell sleeps and [`tool_among`] selects that tool. A command that replaces itself with another program shows
/// an empty environment while the kernel builds the new image, and a scan made in that moment
/// passes over it, so the listing is a wait inside `limit`.
///
/// # Errors
///
/// `located` returns `Err` with a diagnostic for a failed read, a failed requirement, a step that
/// ended, or a wait that passed `limit`. `located` propagates scan errors immediately. If the
/// listing wait expires, `located` reports that the scan for the marker lists no such command.
fn located(lane: &Lane, step: &mut Step, limit: Instant) -> Result<Located, String> {
    let pids = lane.path("pids");
    let name = "the command's record of its process ID";
    let command = awaited_of(step, limit, name, || recorded(&pids))?;
    let name = "the command among the processes of the lane's marker";
    let listed = || {
        let listed = scanned(lane.marker()).map_err(|error| format!("/proc: {error}"))?;
        Ok(listed.contains(&command).then_some(()))
    };
    if let Err(error) = awaited_of(step, limit, name, listed) {
        // The wait's own error at `limit` is the sentence `within` gives for `name`.
        if within(limit, name).is_err_and(|passed| passed == error) {
            return Err(format!(
                "the scan for the marker {} lists no command {command}",
                lane.marker()
            ));
        }
        return Err(error);
    }
    let left = |pid: libc::pid_t| format!("the process {pid} left ahead of the trace");
    let started = record(command)?.ok_or_else(|| left(command))?;
    let launched = started.parent;
    let shell = record(launched)?.ok_or_else(|| left(launched))?.parent;
    let led = record(shell)?;
    if step.id != shell && led.map(|stat| stat.parent) != Some(step.id) {
        return Err(format!(
            "the shell {shell} of the command {command} is neither the step {} nor its child",
            step.id
        ));
    }
    let group = led.ok_or_else(|| left(shell))?.group;
    let asleep = || Ok(record(shell)?.filter(|stat| stat.state == b'S'));
    let name = "the shell's sleep in its wait for the tool";
    awaited_of(step, limit, name, asleep)?;
    let name = "the tool that runs the command as the shell's one child";
    let selected = || {
        let tool = tool_among(&children(shell, group)?, started.start);
        Ok(tool.filter(|tool| tool.pid == launched))
    };
    let tool = awaited_of(step, limit, name, selected)?;
    Ok(Located {
        command,
        shell,
        group,
        tool,
    })
}

/// `run_to_the_reap` holds `tool`, a pidfd, across every stop, so the probe reads the tool's reap
/// whatever process takes the tool's ID afterwards.
fn run_to_the_reap(shell: libc::pid_t, tool: &Pinned, limit: Instant) -> Result<(), String> {
    let exited = || Ok(record(tool.pid)?.filter(|stat| stat.state == b'Z'));
    awaited(limit, "the tool's exit", exited)?;
    trace(libc::PTRACE_SYSCALL, shell, 0);
    loop {
        let code = stopped(shell, limit)?;
        let signal = code & 0xff;
        let held = || {
            let probed = tool.signal(0);
            probed.map_err(|error| format!("the probe of the tool {}: {error}", tool.pid))
        };
        let reaped = signal == SYSCALL_STOP && !held()?;
        within(limit, "the shell's reap of the tool")?;
        if reaped {
            return Ok(());
        }
        let event = code >> 8 != 0;
        let passed = if event || signal == SYSCALL_STOP || signal == libc::SIGTERM {
            0
        } else {
            usize::try_from(signal).expect("a stop's signal is a byte")
        };
        trace(libc::PTRACE_SYSCALL, shell, passed);
    }
}

/// `stop_as_the_shell_s_wait_takes_the_tool_s_exit` stops the shell of a lane whose command still
/// runs at the one point where the shell's `wait` drops an exit. Bash leaves a `wait` for a trapped
/// signal by a jump out of its signal handler. Where the kernel has ended the shell's `wait4` with
/// the tool's exit and delivers the shell's `SIGTERM` as that call returns, the jump drops the
/// call's result: the kernel has reaped the tool, and the shell's job table holds it as running.
///
/// 1. [`located`] finds the command, the shell and the tool.
/// 2. If the shell is a child of `step`, the helper pauses `step` through the seize attempt. After
///    a successful seize, the helper resumes `step` before interrupting the shell.
/// 3. The helper opens a pidfd on the shell, which requires `lane`'s marker in the shell's
///    environment. After opening the shell's pidfd and before attempting the seize, the helper
///    rechecks that the paused `step` is the shell's parent. A refusal of the seize with `EPERM`,
///    `EACCES` or `ENOSYS` on a shell that still runs is the kernel's refusal of the trace.
/// 4. The helper interrupts the shell and reads its stop. It opens a pidfd on the tool, reads the
///    tool again to verify its parent, process group, and start time, and calls `stop` with the
///    pidfd. The caller must supply a `stop` callback that has `SIGTERM` sent to the tool while
///    the shell remains stopped. The helper waits until the tool becomes a zombie that only the
///    shell can reap.
/// 5. The shell runs from one stop to the next. The helper suppresses `SIGTERM` and forwards every
///    other signal to the shell.
/// 6. At the first system call stop where the pidfd of step 4 reports the tool reaped, the exit of the
///    `wait4` that reaped it, the helper sends the shell `SIGTERM` and detaches.
///
/// [`HANG`] from the call bounds the waits of all steps together.
///
/// # Errors
///
/// The helper returns `Err` with a diagnostic for the failed step. A failure in step 1 precedes
/// the first trace request and the first signal. A failure after the seize kills the shell.
///
/// # Panics
///
/// The helper panics where the kernel refuses a trace request after the seize.
pub(super) fn stop_as_the_shell_s_wait_takes_the_tool_s_exit(
    lane: &Lane,
    step: &mut Step,
    stop: impl FnOnce(&Pinned) -> Result<(), String>,
) -> Result<Stop, String> {
    let limit = Instant::now() + HANG;
    let Located {
        command,
        shell,
        group,
        tool,
    } = located(lane, step, limit)?;
    let marker = OsStr::new(lane.marker());
    let paused = match shell == step.id {
        true => None,
        false => Some(Paused::of(step, limit)?),
    };
    let held = Pinned::carrying(shell, "RUNNER_TRACKING_ID", marker)
        .map_err(|error| format!("the shell {shell} is held by a pidfd: {error}"))?;
    let parent = match paused {
        Some(_) => record(shell).map(|stat| stat.map(|stat| stat.parent)),
        None => Ok(Some(step.id)),
    };
    if parent != Ok(Some(step.id)) {
        held.released();
        let step = step.id;
        return Err(format!(
            "the shell {shell} is no child of the stopped step {step}: {parent:?}"
        ));
    }
    let options = libc::PTRACE_O_TRACESYSGOOD as usize;
    if let Err(error) = try_trace(libc::PTRACE_SEIZE, shell, options) {
        let refusal = [libc::EPERM, libc::EACCES, libc::ENOSYS];
        let refused = error
            .raw_os_error()
            .is_some_and(|code| refusal.contains(&code));
        let running = !held.ended();
        held.released();
        let sentence = format!("ptrace({:#x}) of {shell}: {error}", libc::PTRACE_SEIZE);
        return if refused && running {
            Ok(Stop::Refused(sentence))
        } else {
            Err(sentence)
        };
    }
    drop(paused);
    if tracer(shell)? == 0 {
        return Err(format!("/proc shows no tracer of the seized shell {shell}"));
    }
    trace(libc::PTRACE_INTERRUPT, shell, 0);
    stopped(shell, limit)?;
    let pinned = Pinned::carrying(tool.pid, "RUNNER_TRACKING_ID", marker)
        .map_err(|error| format!("the tool {} is held by a pidfd: {error}", tool.pid))?;
    let same = |stat: Stat| {
        (stat.parent, stat.group, stat.start) == (shell, group, tool.start) && stat.state != b'Z'
    };
    let sent = match record(tool.pid) {
        Ok(found) if found.is_some_and(same) => stop(&pinned),
        Ok(_) => Err(format!(
            "the tool {} is no running child of the stopped shell {shell}",
            tool.pid
        )),
        Err(error) => Err(error),
    };
    let reaped = sent.and_then(|()| run_to_the_reap(shell, &pinned, limit));
    pinned.released();
    reaped?;
    match held.signal(libc::SIGTERM) {
        Ok(true) => {}
        sent => return Err(format!("the stopped shell {shell} takes SIGTERM: {sent:?}")),
    }
    trace(libc::PTRACE_DETACH, shell, 0);
    held.released();
    Ok(Stop::AtTheReap(command))
}

#[test]
fn a_ready_event_at_or_after_the_limit_fails_and_one_before_it_is_returned() {
    let now = Instant::now();
    let ready = || Ok(Some(7));
    assert_eq!(awaited(now + HANG, "an event", ready), Ok(7));
    let passed = now
        .checked_sub(LOOK)
        .expect("the clock stands above its start");
    for limit in [now, passed] {
        assert_eq!(
            awaited(limit, "an event", ready),
            Err("120 seconds passed without an event".to_owned())
        );
    }
}

fn stat_record(pid: i32, name: &str, parent: i32, group: i32, start: u64) -> Vec<u8> {
    let tail = format!("0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 {start} 0 0");
    format!("{pid} ({name}) S {parent} {group} {group} {tail}\n").into_bytes()
}

#[test]
fn a_stat_record_gives_a_child_of_the_shell_and_its_name_or_is_refused() {
    let found = |pid, name, parent, group| {
        child_of(pid, Ok(stat_record(pid, name, parent, group, 9)), 40, 40)
            .map(|child| child.map(|(stat, tool)| (stat.pid, stat.start, tool)))
    };
    assert_eq!(found(41, "kestrike-tools", 40, 40), Ok(Some((41, 9, true))));
    assert_eq!(found(41, "bash", 40, 40), Ok(Some((41, 9, false))));
    assert_eq!(
        found(41, "kestrike-tools) (x", 40, 40),
        Ok(Some((41, 9, false)))
    );
    assert_eq!(
        found(41, "kestrike-tools", 39, 40),
        Ok(None),
        "another parent"
    );
    assert_eq!(
        found(41, "kestrike-tools", 40, 41),
        Ok(None),
        "another group"
    );
    let refused = Err("/proc/41/stat holds no stat record of 41".to_owned());
    let other = stat_record(42, "kestrike-tools", 40, 40, 9);
    assert_eq!(child_of(41, Ok(other), 40, 40), refused, "another id");
    let reversed = b"41 ) S 40 40 40 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 9 0 0 (\n".to_vec();
    assert_eq!(
        child_of(41, Ok(reversed), 40, 40),
        refused,
        "`)` before `(`"
    );
    let cut = b"41 (kestrike-tools".to_vec();
    assert_eq!(child_of(41, Ok(cut), 40, 40), refused, "a cut record");
    for code in [libc::ENOENT, libc::ESRCH, libc::EACCES, libc::EPERM] {
        let read = Err(io::Error::from_raw_os_error(code));
        assert_eq!(child_of(41, read, 40, 40), Ok(None), "error {code}");
    }
    let full = io::Error::from_raw_os_error(libc::EMFILE);
    let shown = format!("/proc/41/stat: {full}");
    assert_eq!(child_of(41, Err(full), 40, 40), Err(shown));
}

#[test]
fn the_tool_is_the_one_child_of_its_name_that_started_no_later_than_the_command() {
    let child = |pid, start, tool| {
        let name = if tool { "kestrike-tools" } else { "bash" };
        let record = stat_record(pid, name, 40, 40, start);
        child_of(pid, Ok(record), 40, 40)
            .expect("the record parses")
            .expect("a child of the shell")
    };
    let selected = |children: &[(Stat, bool)]| tool_among(children, 100).map(|tool| tool.pid);
    assert_eq!(selected(&[child(41, 100, true)]), Some(41));
    assert_eq!(selected(&[child(41, 99, true)]), Some(41));
    assert_eq!(selected(&[]), None, "no child");
    assert_eq!(
        selected(&[child(41, 101, true)]),
        None,
        "a tool younger than the command"
    );
    assert_eq!(
        selected(&[child(41, 100, false)]),
        None,
        "a launcher that has yet to become the tool"
    );
    assert_eq!(
        selected(&[child(38, 90, true), child(41, 100, false)]),
        None,
        "an earlier tool beside a launcher that has yet to become the tool"
    );
    assert_eq!(
        selected(&[child(38, 90, true), child(41, 100, true)]),
        None,
        "an earlier tool beside the command's tool"
    );
}

/// The environment variable that marks the run of the case below in a process of its own.
const UNKILLED: &str = "KESTRIKE_REAP_STEP_UNKILLED";

/// A seccomp filter answers `kill` with `EPERM` on the case's thread, so the case runs in a
/// process of its own. The step's child sleeps 5 seconds and its drop must fail within 1 second.
#[test]
fn a_step_whose_kill_is_refused_fails_its_drop_without_a_wait_for_the_child() {
    const NAME: &str = "a_step_whose_kill_is_refused_fails_its_drop_without_a_wait_for_the_child";
    if std::env::var_os(UNKILLED).is_none() {
        let module = module_path!()
            .split_once("::")
            .map_or("", |(_, module)| module);
        let executable = std::env::current_exe().expect("the test executable has a path");
        let mut again = Command::new(executable);
        again
            .args(["--exact", &format!("{module}::{NAME}")])
            .args(["--nocapture", "--test-threads=1"])
            .env(UNKILLED, "1")
            .stdin(Stdio::null());
        let output = crate::restart::bounded(again, HANG);
        let passed = String::from_utf8_lossy(&output.stdout).contains("test result: ok. 1 passed;");
        assert!(output.status.success() && passed, "{output:?}");
        return;
    }
    let mut sleeper = Command::new("sleep");
    sleeper.arg("5");
    let step = Step::started(sleeper);
    crate::process_support::call_answered(libc::SYS_kill, libc::EPERM);
    let begun = Instant::now();
    let dropped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(step)));
    let took = begun.elapsed();
    let failure = dropped.expect_err("the drop of a step whose SIGKILL is refused fails");
    let reason = failure.downcast_ref::<String>().map_or("", String::as_str);
    assert!(
        reason.ends_with("SIGKILL: Operation not permitted (os error 1)"),
        "{reason}"
    );
    assert!(took < Duration::from_secs(1), "{took:?}");
}
