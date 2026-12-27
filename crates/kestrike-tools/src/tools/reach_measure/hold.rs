//! `verification/reach/measure.sh` uses `reach-measure hold [--group] STOP STATUS COMMAND
//! [ARGUMENT ...]` to supervise one invocation of `COMMAND`. `STOP` and `STATUS` identify the
//! read and write ends of separate pipes, respectively. The script holds the opposite ends.
//!
//! After the grant, closing the script's end of `STOP`, writing a further byte to that end, or
//! sending SIGHUP, SIGINT or SIGTERM to the tool requests a stop. The tool blocks the three
//! signals outside its waits. A signal that arrives between waits remains pending until `ppoll`
//! unblocks it, and ahead of its first status the tool takes one pending signal of the three
//! without waiting and reads it as a stop request. A separate thread launches the command, and the tool watches `STOP` during the
//! launch. A stop request that the tool reads before launch prevents the tool from starting the
//! command. If the tool reads a stop request during launch handoff, it sends SIGKILL to the child
//! in both direct and group modes, and it reaps the child if the launch returns within [`REAP`].
//! The tool sends a signal by process ID or process-group ID only while it holds the child
//! unreaped, so the ID names that child or the group that the child leads.
//!
//! After launch, the tool answers the first stop request with the stop signal and SIGCONT. It
//! sends them to the child through its process descriptor, or with `--group` to the process group
//! the child leads. The tool sends SIGKILL through the descriptor to a child that remains alive
//! for [`ESCALATE`] after them. With `--group`, the tool sends the stop signal and SIGCONT to the
//! group again when the leader ends.
//!
//! The tool writes each status and a line feed to `STATUS` in one nonblocking write. It closes
//! `STATUS` behind the status of a stop request and behind a write that failed. Behind the status
//! of a command that ended with no stop request it keeps `STATUS` open, and the first byte `H`,
//! `I` or `T` on `STOP` gets a second status, 125 or 128 plus that signal's number, and then the
//! close of `STATUS`. The tool then waits on `STOP` and exits when a read finds its end or a call
//! of that wait fails, with the last status it wrote, or with 125 if the last write failed. A
//! thread writes each diagnostic line with SIGXFSZ blocked, and the tool waits up to one second
//! for the thread to finish.

use std::ffi::{CStr, OsStr, OsString};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use super::{NAME, USAGE};
use crate::process::{self, Environment, Held, INTERRUPT};
use crate::tools::lane_supervise::{
    READS, UNREAD, by_signal, code, live, pinned, read as state, reporting, said,
};
use crate::tools::pre_push_checks::statx;

/// The tool sends the child the first signal of `STOPS` that it did not inherit as ignored.
const STOPS: [libc::c_int; 3] = [libc::SIGTERM, libc::SIGHUP, libc::SIGINT];

/// The tool sends SIGKILL if the child remains alive for `ESCALATE` after the stop signal. It
/// exceeds the 30-second grace and the 10-second reap of `lane-supervise`.
const ESCALATE: Duration = Duration::from_secs(60);

/// `REAP` bounds two waits: child exit after SIGKILL and launch completion after a stop request
/// during launch.
const REAP: Duration = Duration::from_secs(10);

/// `LOOK` bounds each pause between two reads of the launch's report after a stop request.
const LOOK: Duration = Duration::from_millis(20);

/// `SCAN` sets the pause between `/proc` scans for live members while the tool drains a process
/// group.
const SCAN: Duration = Duration::from_millis(100);

/// `TICK` sets the interval between line feeds on `STATUS`.
const TICK: Duration = Duration::from_millis(100);

/// `WAKE` caps each `ppoll` timeout during child termination. The kernel resumes a `ppoll` that a
/// job-control stop interrupted with the time that was left at the stop, so the tool reads the
/// monotonic clock again within `WAKE` of its resume.
const WAKE: Duration = Duration::from_secs(1);

const ZERO: libc::c_long = 0;

/// `ADOPTED` limits descriptor adoption to one attempt per process.
static ADOPTED: AtomicBool = AtomicBool::new(false);

/// The caller passes the arguments after `hold` and uses the return value as the exit code.
/// When `checked` succeeds, `hold` adopts the descriptor named by `STATUS`, so the caller passes
/// sole ownership of that descriptor with the call.
pub fn hold(args: &[OsString]) -> u8 {
    let (group, [stop, status], program, arguments) = match checked(args, &say) {
        Ok(words) => words,
        Err(code) => return code,
    };
    // SAFETY: The launcher must pass sole ownership of `status` to the tool. `checked` checks
    // the invocation through `commanded`, `ADOPTED` limits adoption to one attempt per process,
    // and `end` verified that `status` is open. The returned value takes that ownership.
    let status = Arc::new(File::from(unsafe { OwnedFd::from_raw_fd(status) }));
    let signal = chosen();
    let code = match &signal {
        Ok(signal) => held(group, (stop, &status), *signal, program, arguments),
        Err(error) => refused(
            &program.to_string_lossy(),
            &format!("the dispositions cannot be read: {error}"),
        ),
    };
    answered(stop, status, code, signal.unwrap_or(libc::SIGTERM))
}

/// The words of a command line that [`checked`] admits: the group mode, the descriptors `STOP`
/// and `STATUS`, the program and its arguments.
type Words<'a> = (bool, [RawFd; 2], &'a OsString, &'a [OsString]);

pub(super) fn checked<'a>(args: &'a [OsString], say: &dyn Fn(&str)) -> Result<Words<'a>, u8> {
    let (group, rest) = match args.split_first() {
        Some((first, rest)) if first == "--group" => (true, rest),
        _ => (false, args),
    };
    let [stop, status, program, arguments @ ..] = rest else {
        say(USAGE);
        return Err(2);
    };
    let (Some(stop), Some(status)) = (number(stop), number(status)) else {
        say(USAGE);
        return Err(2);
    };
    let ends = end(stop, libc::O_RDONLY).and_then(|read| {
        let write = end(status, libc::O_WRONLY)?;
        if read == write {
            return Err(format!(
                "descriptors {stop} and {status} are ends of one pipe"
            ));
        }
        Ok(())
    });
    if let Err(reason) = ends {
        say(&format!("reach-measure: {reason}"));
        return Err(2);
    }
    if !commanded(args) || ADOPTED.swap(true, Ordering::SeqCst) {
        say(&format!(
            "reach-measure: hold takes descriptors {stop} and {status} once, from the command line of its own process"
        ));
        return Err(2);
    }
    if let Err(reason) = closing(stop).and_then(|()| closing(status)) {
        say(&format!("reach-measure: {reason}"));
        return Err(2);
    }
    Ok((group, [stop, status], program, arguments))
}

/// `number` reads a descriptor number of 3 or more, written as decimal digits with no leading
/// zero. Descriptors 0, 1 and 2 stay the child's streams.
fn number(text: &OsString) -> Option<RawFd> {
    let text = text.to_str()?;
    let digits = !text.starts_with('0') && text.bytes().all(|byte| byte.is_ascii_digit());
    let number = text.parse::<RawFd>().ok().filter(|_| digits)?;
    (number >= 3).then_some(number)
}

/// `commanded` checks whether `args` match the arguments after `TOP reach-measure hold` on this
/// process's command line.
fn commanded(args: &[OsString]) -> bool {
    let line: Vec<OsString> = std::env::args_os().collect();
    matches!(line.get(2..4), Some([tool, word]) if tool == NAME && word == "hold")
        && line.get(4..) == Some(args)
}

/// `end` checks that `number` is a pipe end opened for `access` and returns the pipe's device and
/// inode numbers. It refuses an `O_PATH` descriptor.
fn end(number: RawFd, access: libc::c_int) -> Result<(libc::dev_t, libc::ino_t), String> {
    let side = if access == libc::O_RDONLY {
        "read"
    } else {
        "write"
    };
    let refused = |what: &str| format!("descriptor {number} {what}");
    // SAFETY: `F_GETFL` takes the descriptor number by value and reads its status flags. The
    // unused operand is a long word, the width that the C library reads.
    let flags = unsafe { libc::fcntl(number, libc::F_GETFL, ZERO) };
    if flags == -1 {
        let error = io::Error::last_os_error();
        return Err(refused(&format!("is not open: {error}")));
    }
    let mut status = std::mem::MaybeUninit::<libc::stat>::zeroed();
    // SAFETY: `fstat` writes one `stat` into `status`, which outlives the call.
    if unsafe { libc::fstat(number, status.as_mut_ptr()) } != 0 {
        let error = io::Error::last_os_error();
        return Err(refused(&format!("cannot be read: {error}")));
    }
    // SAFETY: `fstat` returned 0 and filled `status`.
    let status = unsafe { status.assume_init() };
    let path = flags & libc::O_PATH != 0;
    if status.st_mode & libc::S_IFMT != libc::S_IFIFO || flags & libc::O_ACCMODE != access || path {
        return Err(refused(&format!("is no {side} end of a pipe")));
    }
    Ok((status.st_dev, status.st_ino))
}

/// `closing` sets the close-on-exec flag of `number`, so a successful `exec` closes it.
fn closing(number: RawFd) -> Result<(), String> {
    let close = libc::c_long::from(libc::FD_CLOEXEC);
    // SAFETY: `F_SETFD` takes the descriptor number and the flag word by value.
    if unsafe { libc::fcntl(number, libc::F_SETFD, close) } == -1 {
        let error = io::Error::last_os_error();
        return Err(format!(
            "descriptor {number} takes no close-on-exec flag: {error}"
        ));
    }
    Ok(())
}

fn held(
    group: bool,
    (stop, status): (RawFd, &Arc<File>),
    signal: libc::c_int,
    program: &OsString,
    arguments: &[OsString],
) -> u8 {
    let name = program.to_string_lossy();
    if let Err(error) = process::install_handlers() {
        return refused(&name, &format!("the handlers were not installed: {error}"));
    }
    let open = match blocked() {
        Ok(open) => open,
        Err(error) => return refused(&name, &format!("the signals stay unblocked: {error}")),
    };
    if let Err(sentence) = process::refuse_ignored_sigchld() {
        return refused(&name, &sentence);
    }
    let ticker = match Ticker::started(Arc::clone(status)) {
        Ok(ticker) => ticker,
        Err(error) => return refused(&name, &format!("the status end gets no tick: {error}")),
    };
    let status = status.as_raw_fd();
    match granted(stop, &ticker, &open) {
        Ok(true) => {}
        Ok(false) => return by_signal(INTERRUPT.recorded().unwrap_or(signal)),
        Err(error) => return refused(&name, &format!("the stop end cannot be read: {error}")),
    }
    let mut command = Command::new(program);
    command.args(arguments);
    if group {
        command.process_group(0);
    }
    // SAFETY: the hook runs in the forked child before `exec` and calls the async-signal-safe
    // `close` on the child's copies of `stop` and `status`. The parent retains `status` for
    // reporting and `stop` for cleanup.
    unsafe {
        command.pre_exec(move || {
            libc::close(stop);
            libc::close(status);
            Ok(())
        });
    }
    let handled = process::handled_set();
    // SAFETY: the hook runs in the forked child before `exec` and calls `child_defaults` alone,
    // which must use only async-signal-safe operations. The closure owns `handled`, initialized
    // before the fork.
    unsafe {
        command.pre_exec(move || process::child_defaults(&handled));
    }
    let report = reporting(&mut command).and_then(|report| {
        process::exec_last(&mut command, Environment::Inherited).map(|()| report)
    });
    let launch = match report {
        Ok(report) => launched(command, &report, (stop, group), &open, signal, &name),
        Err(error) => Launch::Failed(error),
    };
    match launch {
        Launch::Started(child, alive) => {
            let code = stopped(child, group, signal, stop, &open, &name);
            drop(alive);
            code
        }
        Launch::Failed(error) => {
            say(&format!("reach-measure: {name} is not started: {error}"));
            if error.kind() == io::ErrorKind::NotFound {
                127
            } else {
                126
            }
        }
        Launch::Cut(code) => code,
    }
}

enum Launch {
    /// The launch returned the child before a stop request. The sender holds the thread that
    /// forked the child, which ends when the sender drops.
    Started(Child, mpsc::Sender<()>),
    Failed(io::Error),
    /// A stop request came during the launch. The value is the status the tool reports.
    Cut(u8),
}

/// `returned` takes the launching thread's answer without blocking. A thread that ended with no
/// answer reads as a failed launch.
fn returned(taken: &Receiver<io::Result<Child>>) -> Option<io::Result<Child>> {
    match taken.try_recv() {
        Ok(started) => Some(started),
        Err(TryRecvError::Empty) => None,
        Err(TryRecvError::Disconnected) => Some(Err(io::Error::other(
            "the thread that starts the command ended with no answer",
        ))),
    }
}

fn launched(
    mut command: Command,
    report: &File,
    (stop, group): (RawFd, bool),
    open: &libc::sigset_t,
    signal: libc::c_int,
    name: &str,
) -> Launch {
    let (done, finished) = match io::pipe() {
        Ok(ends) => ends,
        Err(error) => return Launch::Failed(error),
    };
    let (handed, taken) = mpsc::channel();
    let (alive, ended) = mpsc::channel::<()>();
    let called = Arc::new(AtomicBool::new(false));
    let off = Arc::clone(&called);
    let starter = thread::Builder::new().spawn(move || {
        let started = if off.load(Ordering::SeqCst) {
            Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "a stop came before the fork",
            ))
        } else {
            command.spawn()
        };
        let _ = handed.send(started);
        drop(finished);
        let _ = ended.recv();
    });
    if let Err(error) = starter {
        return Launch::Failed(error);
    }
    let mut watching = true;
    while watching && INTERRUPT.recorded().is_none() {
        match ready(&[done.as_raw_fd(), stop], open, None) {
            Ok(events) if events.first().is_some_and(|&event| event != 0) => {
                match returned(&taken) {
                    Some(Ok(child)) => return Launch::Started(child, alive),
                    Some(Err(error)) => return Launch::Failed(error),
                    None => {}
                }
            }
            Ok(events) => watching = events.get(1).is_none_or(|&event| event == 0),
            Err(error) if error.raw_os_error() == Some(libc::EINTR) => {}
            Err(error) => {
                say(&format!(
                    "reach-measure: the start of {name} cannot be awaited: {error}; stopping it"
                ));
                break;
            }
        }
    }
    called.store(true, Ordering::SeqCst);
    let requested = !watching || INTERRUPT.recorded().is_some();
    let signal = INTERRUPT.recorded().unwrap_or(signal);
    let cut = if requested { by_signal(signal) } else { UNREAD };
    let began = Instant::now();
    let (mut id, mut pin) = (None, None);
    let mut killed: Option<Instant> = None;
    loop {
        pin = pin.take().or_else(|| pinned(report, &mut id));
        if let Some(child) = pin.as_ref().filter(|_| killed.is_none()) {
            let running = id.and_then(|pid| runs(child, pid, open)) == Some(true);
            if running && process::killed_through(child).is_ok() {
                killed = Some(Instant::now());
            }
        }
        match taken.try_recv() {
            Ok(Ok(child)) => return Launch::Cut(settled(child, group, killed, cut, name)),
            Ok(Err(_)) => return Launch::Cut(cut),
            Err(TryRecvError::Disconnected) => {
                say(&format!(
                    "reach-measure: the thread that starts {name} ended with no answer; what it started may run"
                ));
                return Launch::Cut(UNREAD);
            }
            Err(TryRecvError::Empty) => {}
        }
        let left = REAP.saturating_sub(began.elapsed());
        if left.is_zero() {
            say(&format!(
                "reach-measure: the start of {name} did not return {} seconds after its stop; {name} may run",
                REAP.as_secs()
            ));
            return Launch::Cut(UNREAD);
        }
        let pause = left.min(LOOK);
        if ready(&[done.as_raw_fd()], open, Some(&timespec(pause))).is_err() {
            thread::sleep(pause);
        }
    }
}

/// `settled` returns the outcome of an interrupted launch. `killed` is the instant of a SIGKILL
/// sent before `settled` began. A single deadline, [`REAP`] behind the first SIGKILL, bounds the
/// waits for the child's end, its group's scans and its reap. With `group == false`, a child that
/// reads as running here gets `UNREAD` when the SIGKILL that `settled` sends ends it.
/// With `group == false`, `settled` also returns `UNREAD` when a SIGKILL the tool sent before
/// `settled` began ends the child, because processes the child started may still run.
/// With `group == true`, `settled` sends SIGKILL to the group and scans it only if the send
/// succeeds, since a scan can miss a process that a member starts after the scan lists `/proc`.
/// If the send fails, `settled` waits for the child's reap or the deadline, whichever comes
/// first, and returns `UNREAD`.
fn settled(mut child: Child, group: bool, killed: Option<Instant>, cut: u8, name: &str) -> u8 {
    let pid = child.id();
    let read = killed.is_none().then(|| state(pid));
    let early = matches!(read, Some(Ok(Held::Ended(_))));
    let mut first = killed;
    let sent = group.then(|| by_id(pid, true, libc::SIGKILL));
    if matches!(sent, Some(Ok(()))) {
        first = first.or_else(|| Some(Instant::now()));
    }
    let forced = read.is_some() && !early && child.kill().is_ok();
    if forced {
        first = first.or_else(|| Some(Instant::now()));
    }
    let deadline = first.unwrap_or_else(Instant::now) + REAP;
    let unreaped = || {
        say(&format!(
            "reach-measure: {name} ({pid}) stays unreaped {} seconds after its SIGKILL",
            REAP.as_secs()
        ));
        UNREAD
    };
    if let Some(Err(error)) = sent {
        say(&format!(
            "reach-measure: the SIGKILL of the group of {name} ({pid}) failed: {error}; its members are unknown"
        ));
        let _ = reaped_within(
            &mut child,
            deadline.saturating_duration_since(Instant::now()),
        );
        return UNREAD;
    }
    if group {
        if ended_by(pid, deadline) != Some(true) {
            return unreaped();
        }
        if !swept(pid, name, deadline) {
            let _ = reaped_within(&mut child, Duration::ZERO);
            return UNREAD;
        }
    }
    let remaining = deadline.saturating_duration_since(Instant::now());
    let Some(status) = reaped_within(&mut child, remaining) else {
        return unreaped();
    };
    let ours = first.is_some() && status.signal() == Some(libc::SIGKILL);
    if cut == UNREAD {
        return UNREAD;
    }
    if ours && !group {
        let place = if forced {
            "behind its execve"
        } else {
            "ahead of its start's return"
        };
        say(&format!(
            "reach-measure: the tool's SIGKILL ended {name} ({pid}) {place}; what it started may run"
        ));
        return UNREAD;
    }
    if ours { cut } else { code(status) }
}

/// `ready_now` treats any event on `fd` in a single zero-timeout poll as ready: the exit of the
/// process a process descriptor names, or a byte or EOF on a pipe end. A failed poll reads as
/// no event.
fn ready_now(fd: RawFd, open: &libc::sigset_t) -> bool {
    polled(fd, open).unwrap_or(false)
}

fn polled(fd: RawFd, open: &libc::sigset_t) -> io::Result<bool> {
    let now = timespec(Duration::ZERO);
    ready(&[fd], open, Some(&now)).map(|events| events.first().is_some_and(|&event| event != 0))
}

/// `descriptor` and `pid` name one child. A poll of `descriptor` with no event reads as running,
/// and one with an event as ended. If the poll fails, `runs` reads the child's state, where
/// `Held::Gone` or an error reads as unknown, `None`.
fn runs(descriptor: &OwnedFd, pid: u32, open: &libc::sigset_t) -> Option<bool> {
    match polled(descriptor.as_raw_fd(), open) {
        Ok(ready) => Some(!ready),
        Err(_) => match state(pid) {
            Ok(Held::Running) => Some(true),
            Ok(Held::Ended(_)) => Some(false),
            Ok(Held::Gone) | Err(_) => None,
        },
    }
}

fn timespec(time: Duration) -> libc::timespec {
    libc::timespec {
        tv_sec: libc::time_t::try_from(time.as_secs()).unwrap_or(libc::time_t::MAX),
        tv_nsec: time.subsec_nanos() as libc::c_long,
    }
}

fn reaped_within(child: &mut Child, bound: Duration) -> Option<ExitStatus> {
    let began = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) if began.elapsed() < bound => {
                thread::sleep(LOOK.min(bound.saturating_sub(began.elapsed())));
            }
            Ok(None) | Err(_) => return None,
        }
    }
}

fn stopped(
    mut child: Child,
    group: bool,
    signal: libc::c_int,
    stop: RawFd,
    open: &libc::sigset_t,
    name: &str,
) -> u8 {
    let pid = child.id();
    let descriptor = match process::pidfd(pid) {
        Ok(descriptor) => descriptor,
        Err(error) => {
            let sent = by_id(pid, group, signal).and_then(|()| by_id(pid, group, libc::SIGCONT));
            let halted = Instant::now();
            say(&format!(
                "reach-measure: {name} ({pid}) cannot be held: {error}; stopping it"
            ));
            if let Err(error) = sent {
                say(&format!(
                    "reach-measure: the stop of {name} ({pid}) failed: {error}"
                ));
            }
            let state = escalated(pid, group, (halted, None), || {
                let _ = child.kill();
            });
            if group && state == Some(true) {
                let _ = drained(pid, signal, name);
            }
            let _ = reaped_within(&mut child, REAP);
            return UNREAD;
        }
    };
    let halt = || {
        let sent = if group {
            by_id(pid, true, signal).and_then(|()| by_id(pid, true, libc::SIGCONT))
        } else {
            through(&descriptor, signal).and_then(|()| through(&descriptor, libc::SIGCONT))
        };
        if let Err(error) = sent {
            say(&format!(
                "reach-measure: the stop of {name} ({pid}) failed: {error}"
            ));
        }
    };
    let mut marks = Marks::default();
    match ended(
        &descriptor,
        (stop, group.then_some(pid)),
        open,
        name,
        halt,
        &mut marks,
    ) {
        Ok(true) => {}
        Ok(false) => {
            say(&format!(
                "reach-measure: {name} ({pid}) stays unreaped {} seconds after its SIGKILL; its exit is unknown",
                REAP.as_secs()
            ));
            return UNREAD;
        }
        Err(error) => {
            say(&format!(
                "reach-measure: the wait for {name} ({pid}) failed: {error}; its exit is unknown"
            ));
            let halted = marks.halted.unwrap_or_else(Instant::now);
            let state = escalated(pid, group, (halted, marks.killed), || {
                let _ = process::killed_through(&descriptor);
            });
            if group && state == Some(true) {
                let _ = drained(pid, signal, name);
            }
            let _ = reaped_within(&mut child, REAP);
            return UNREAD;
        }
    }
    if group && !drained(pid, signal, name) {
        let _ = reaped_within(&mut child, REAP);
        return UNREAD;
    }
    let forced = marks.killed.is_some();
    match reaped_within(&mut child, REAP) {
        Some(status) if forced && !group && status.signal() == Some(libc::SIGKILL) => {
            say(&format!(
                "reach-measure: the tool's SIGKILL ended {name} ({pid}); what it started may run"
            ));
            UNREAD
        }
        Some(status) => code(status),
        None => {
            say(&format!(
                "reach-measure: {name} ({pid}) ended and stays unreaped {} seconds; its exit is unknown",
                REAP.as_secs()
            ));
            UNREAD
        }
    }
}

/// `ended_by` leaves `pid` unreaped. It returns `Some(true)` for `Held::Ended`. After a
/// `Held::Running` read, `ended_by` returns `Some(false)` if the clock has reached `deadline`. It
/// returns `None` for `Held::Gone` or a failed read.
fn ended_by(pid: u32, deadline: Instant) -> Option<bool> {
    loop {
        match state(pid) {
            Ok(Held::Ended(_)) => return Some(true),
            Ok(Held::Running) => {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Some(false);
                }
                thread::sleep(LOOK.min(left));
            }
            Ok(Held::Gone) | Err(_) => return None,
        }
    }
}

/// `drained` runs while the ended leader `pid` stays unreaped, which keeps the group's ID its own.
/// A scan can miss a process that a member starts after the scan lists `/proc`. `drained` sends
/// the group SIGKILL regardless of `emptied`'s result and returns `true` only when a scan after
/// that SIGKILL finds no running member.
fn drained(pid: u32, signal: libc::c_int, name: &str) -> bool {
    let _ = by_id(pid, true, signal).and_then(|()| by_id(pid, true, libc::SIGCONT));
    let quiet = emptied(pid, Instant::now() + ESCALATE).is_ok();
    let sent = by_id(pid, true, libc::SIGKILL);
    if !quiet {
        say(&format!(
            "reach-measure: a member of the group of {name} ({pid}) ran {} seconds after the group's stop; the group got SIGKILL",
            ESCALATE.as_secs()
        ));
    }
    if let Err(error) = sent {
        say(&format!(
            "reach-measure: the SIGKILL of the group of {name} ({pid}) failed: {error}; its members are unknown"
        ));
        return false;
    }
    swept(pid, name, Instant::now() + REAP)
}

fn swept(pid: u32, name: &str, deadline: Instant) -> bool {
    let behind = format!("{} seconds after the group's SIGKILL", REAP.as_secs());
    match emptied(pid, deadline) {
        Ok(()) => true,
        Err(None) => {
            say(&format!(
                "reach-measure: a member of the group of {name} ({pid}) runs {behind}; its end is unknown"
            ));
            false
        }
        Err(Some(error)) => {
            say(&format!(
                "reach-measure: the members of the group of {name} ({pid}) stay unread {behind}: {error}"
            ));
            false
        }
    }
}

/// `emptied` scans `/proc` for a running member of the group `pid` leads. After each
/// unsuccessful scan, `emptied` checks the clock and stops if it has reached `deadline`. At
/// timeout, `emptied` returns `Err(Some(error))` if the last scan failed or `Err(None)` if the
/// last scan found a running member. A scan succeeds only where [`whole`] accepts the mount at
/// `/proc`.
fn emptied(pid: u32, deadline: Instant) -> Result<(), Option<io::Error>> {
    let own = std::process::id();
    loop {
        let procfs = i128::from(libc::PROC_SUPER_MAGIC);
        let read = scanned(Path::new("/proc"), procfs, own, pid);
        if matches!(read, Ok(false)) {
            return Ok(());
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(read.err());
        }
        thread::sleep(SCAN.min(left));
    }
}

/// `MOUNTS` names the mount table below the root of a procfs.
const MOUNTS: &CStr = c"self/mountinfo";

/// `TABLE` is the most bytes of a mount table that [`whole`] accepts, 1 MiB.
/// `whole` uses the extra byte to distinguish a table of exactly `TABLE` bytes from a longer one.
const TABLE: u64 = 1 << 20;

/// `scanned` returns [`live`]'s result for `root`. The mount ID and the mount table that
/// [`whole`] judges come through one descriptor of `root`, so both describe the directory that
/// the one open reached. `kind` is the filesystem type that the table must stand on.
///
/// # Errors
///
/// `scanned` propagates the errors of [`Proc::opened`], [`whole`] and `live`.
fn scanned(root: &Path, kind: i128, own: u32, leader: u32) -> io::Result<bool> {
    let proc = Proc::opened(root, kind)?;
    whole(&proc, proc.mount)?;
    live(root, own, leader)
}

/// `at` names `path` in `error` and keeps the error's kind.
fn at(path: &Path, error: &io::Error) -> io::Error {
    io::Error::new(error.kind(), format!("{}: {error}", path.display()))
}

/// `filesystem` returns the type that `fstatfs` reports for the filesystem of `file`.
fn filesystem(file: &File) -> io::Result<i128> {
    let mut found = std::mem::MaybeUninit::<libc::statfs>::zeroed();
    // SAFETY: `found` is writable for one `statfs`, and the descriptor is open for the borrow
    // of `file`.
    if unsafe { libc::fstatfs(file.as_raw_fd(), found.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the zeroed bytes are a valid `statfs`, which a `fstatfs` that returned 0 has
    // filled.
    Ok(i128::from(unsafe { found.assume_init() }.f_type))
}

/// `Proc` holds one descriptor of the directory `root`, the root of a procfs. `root` names that
/// directory in each error. `mount` is the mount ID that `statx` reports for the descriptor, and
/// `kind` is the filesystem type that the mount table must stand on.
struct Proc<'a> {
    root: &'a Path,
    directory: File,
    mount: u64,
    kind: i128,
}

impl<'a> Proc<'a> {
    /// `O_NOFOLLOW` refuses a symbolic link at `root`, and `O_DIRECTORY` refuses each entry there
    /// that is no directory.
    ///
    /// # Errors
    ///
    /// `opened` returns the error of the open with `root` named, and the errors of
    /// [`identified`] for the answer of `statx` on the opened directory.
    fn opened(root: &'a Path, kind: i128) -> io::Result<Self> {
        let flags = libc::O_DIRECTORY | libc::O_NOFOLLOW;
        let opened = OpenOptions::new().read(true).custom_flags(flags).open(root);
        let directory = opened.map_err(|error| at(root, &error))?;
        let held = directory.as_raw_fd();
        let found = statx(held, Some(c""), libc::AT_EMPTY_PATH, libc::STATX_MNT_ID);
        let mount = identified(root, found)?;
        Ok(Self {
            root,
            directory,
            mount,
            kind,
        })
    }

    /// `named` returns the path of the mount table below `root`.
    fn named(&self) -> PathBuf {
        self.root.join(OsStr::from_bytes(MOUNTS.to_bytes()))
    }

    /// `table` opens [`MOUNTS`] below the held directory. With `O_NONBLOCK`, the open of a FIFO
    /// returns while the FIFO has no writer. With `O_NOCTTY`, opening a terminal preserves the
    /// process's controlling terminal. A file that a mount puts over the table's name stands on
    /// another mount than the held directory, so `table` compares the two mount IDs.
    ///
    /// # Errors
    ///
    /// `table` propagates open, metadata, `statx` and `fstatfs` errors. It returns `InvalidData`
    /// when the descriptor refers to a nonregular file, to a file on another mount than `mount`
    /// or to a file on a filesystem of another type than `kind`. Each error names the table.
    fn table(&self) -> io::Result<File> {
        let name = self.named();
        let refused = |reason: String| {
            let text = format!("{}: {reason}", name.display());
            io::Error::new(io::ErrorKind::InvalidData, text)
        };
        let flags = libc::O_RDONLY | libc::O_NONBLOCK | libc::O_NOCTTY | libc::O_CLOEXEC;
        // SAFETY: `openat` reads the NUL-terminated `MOUNTS` and takes the flags and the
        // descriptor of the held directory by value. `self` keeps that descriptor open across
        // the call.
        let opened = unsafe { libc::openat(self.directory.as_raw_fd(), MOUNTS.as_ptr(), flags) };
        if opened < 0 {
            return Err(at(&name, &io::Error::last_os_error()));
        }
        // SAFETY: `opened` is the descriptor that `openat` just returned, and the file alone
        // owns it.
        let table = File::from(unsafe { OwnedFd::from_raw_fd(opened) });
        let read = table.metadata().map_err(|error| at(&name, &error))?;
        if !read.is_file() {
            return Err(refused("the table is no regular file".to_owned()));
        }
        let held = table.as_raw_fd();
        let found = statx(held, Some(c""), libc::AT_EMPTY_PATH, libc::STATX_MNT_ID);
        let on = identified(&name, found)?;
        if on != self.mount {
            let (root, mount) = (self.root.display(), self.mount);
            return Err(refused(format!(
                "the table stands on the mount {on}, and {root} on the mount {mount}"
            )));
        }
        let kind = filesystem(&table).map_err(|error| at(&name, &error))?;
        if kind != self.kind {
            let needed = self.kind;
            return Err(refused(format!(
                "the table stands on a filesystem of type {kind:#x}, and a scan takes one of type {needed:#x}"
            )));
        }
        Ok(table)
    }
}

/// `identified` returns the mount ID in `found`, the answer of `statx` for `root`. Kernels
/// before Linux 5.8 answer with no mount ID, and a read of their mount table can omit the row
/// behind a mount removed during the read. [`visible`] needs every row, so each scan on such a
/// kernel fails here.
///
/// # Errors
///
/// `identified` returns the error in `found` with `root` named, and an `Unsupported` error for
/// an answer whose mask holds no `STATX_MNT_ID`.
fn identified(root: &Path, found: io::Result<libc::statx>) -> io::Result<u64> {
    let named = |kind: io::ErrorKind, reason: &dyn std::fmt::Display| {
        io::Error::new(kind, format!("the mount of {}: {reason}", root.display()))
    };
    let found = found.map_err(|error| named(error.kind(), &error))?;
    if found.stx_mask & libc::STATX_MNT_ID == 0 {
        let reason = "statx reports no mount ID";
        return Err(named(io::ErrorKind::Unsupported, &reason));
    }
    Ok(found.stx_mnt_id)
}

/// `flags` holds per-mount options; `options` holds superblock options.
struct Entry<'a> {
    id: u64,
    point: &'a [u8],
    flags: &'a [u8],
    kind: &'a [u8],
    source: &'a [u8],
    options: &'a [u8],
}

impl<'a> Entry<'a> {
    /// `read` returns `None` unless exactly three fields stand behind the `-` field of `line`,
    /// the type, the source and the superblock options.
    fn read(line: &'a [u8]) -> Option<Self> {
        let fields: Vec<&[u8]> = line.split(|byte| *byte == b' ').collect();
        let id = |at: usize| {
            let field = std::str::from_utf8(fields.get(at)?).ok()?;
            let digits = field.bytes().all(|byte| byte.is_ascii_digit());
            field.parse::<u64>().ok().filter(|_| digits)
        };
        let behind = 6 + fields.iter().skip(6).position(|field| *field == b"-")?;
        let (id, _parent) = (id(0)?, id(1)?);
        let &[kind, source, options] = fields.get(behind + 1..)? else {
            return None;
        };
        if kind.is_empty() || options.is_empty() {
            return None;
        }
        Some(Self {
            id,
            point: fields.get(4)?,
            flags: fields.get(5)?,
            kind,
            source,
            options,
        })
    }
}

/// `whole` validates the mount visibility of `proc` before [`scanned`] calls [`live`]. Each
/// error names the mount table.
fn whole(proc: &Proc<'_>, mount: u64) -> io::Result<()> {
    let table = proc.named();
    let refused = |reason: String| {
        let text = format!("{}: {reason}", table.display());
        io::Error::new(io::ErrorKind::InvalidData, text)
    };
    let mut bytes = Vec::new();
    let read = proc.table()?.take(TABLE + 1).read_to_end(&mut bytes);
    read.map_err(|error| at(&table, &error))?;
    if bytes.len() > usize::try_from(TABLE).unwrap_or(usize::MAX) {
        return Err(refused(format!("the table holds more than {TABLE} bytes")));
    }
    let entry = visible(&bytes, mount).map_err(refused)?;
    unhidden(&entry).map_err(refused)
}

/// `visible` selects the unique `/proc` entry with mount ID `mount`.
fn visible(bytes: &[u8], mount: u64) -> Result<Entry<'_>, String> {
    let mut lines: Vec<&[u8]> = bytes.split(|byte| *byte == b'\n').collect();
    if lines.pop().is_some_and(|rest| !rest.is_empty()) {
        return Err("the table ends inside an entry".to_owned());
    }
    let mut judged = Vec::new();
    for line in lines {
        let shown = String::from_utf8_lossy(line);
        let Some(entry) = Entry::read(line) else {
            return Err(format!("a malformed entry: {shown}"));
        };
        if entry.point != b"/proc" && !entry.point.starts_with(b"/proc/") {
            continue;
        }
        let texts = [entry.point, entry.flags, entry.source, entry.options];
        if texts.iter().any(|text| std::str::from_utf8(text).is_err()) {
            return Err(format!(
                "an entry at or under /proc that is no UTF-8 in its mount point, its source or its options: {shown}"
            ));
        }
        let process = entry.point.strip_prefix(b"/proc/").is_some_and(|below| {
            let name = below.split(|byte| *byte == b'/').next().unwrap_or_default();
            !name.is_empty() && name.iter().all(u8::is_ascii_digit)
        });
        if process {
            return Err(format!(
                "a mount at or below the directory of a process, which can hide its record: {shown}"
            ));
        }
        if entry.point == b"/proc" && entry.id == mount {
            judged.push(entry);
        }
    }
    let mut judged = judged.into_iter();
    match (judged.next(), judged.next()) {
        (Some(entry), None) => Ok(entry),
        (first, _) => {
            let count = first.map_or("no entry", |_| "more than one entry");
            Err(format!("{count} at /proc with the mount ID {mount}"))
        }
    }
}

/// Under each of the four accepted `hidepid` values the listing of `/proc` names every process
/// of the PID namespace. With `hidepid=1` or `hidepid=noaccess`, `/proc` can list a PID even
/// when the reader lacks permission to read `/proc/<pid>/stat`.
fn unhidden(entry: &Entry<'_>) -> Result<(), String> {
    if entry.kind != b"proc" {
        let kind = String::from_utf8_lossy(entry.kind);
        return Err(format!("the mount at /proc is of type {kind}"));
    }
    let hiding = entry.options.split(|byte| *byte == b',').find(|option| {
        option
            .strip_prefix(b"hidepid=")
            .is_some_and(|value| !matches!(value, b"0" | b"off" | b"1" | b"noaccess"))
    });
    match hiding {
        Some(option) => {
            let option = String::from_utf8_lossy(option);
            Err(format!(
                "the procfs at /proc is mounted with {option}, so its listing can omit a member"
            ))
        }
        None => Ok(()),
    }
}

/// `ended` waits until `descriptor` reports the child's end, and watches `stop` until `stop`
/// first reports an event. It calls `halt` once, at the first wait after that event or after
/// `INTERRUPT` recorded a signal. If the child remains alive for [`ESCALATE`] after `halt`,
/// `ended` attempts to send SIGKILL through `descriptor`, and it returns `Ok(false)` if the child
/// remains alive for [`REAP`] after that. Before it returns a wait error, `ended` calls `halt` if
/// `halt` is still pending. `ended` records in `marks` when it called `halt` and when it attempted
/// to send SIGKILL through `descriptor`.
fn ended(
    descriptor: &OwnedFd,
    (stop, leader): (RawFd, Option<u32>),
    open: &libc::sigset_t,
    name: &str,
    halt: impl FnOnce(),
    marks: &mut Marks,
) -> io::Result<bool> {
    let mut halt = Some(halt);
    let mut watching = true;
    let ended = loop {
        if marks.halted.is_none()
            && (!watching || INTERRUPT.recorded().is_some())
            && let Some(halt) = halt.take()
        {
            halt();
            marks.halted = Some(Instant::now());
        }
        let mut left = None;
        if let Some(at) = marks.halted {
            if marks.tried.is_none() && at.elapsed() >= ESCALATE {
                if let Some(leader) = leader {
                    let _ = by_id(leader, true, libc::SIGKILL);
                }
                let sent = process::killed_through(descriptor);
                let now = Instant::now();
                marks.tried = Some(now);
                say(&format!(
                    "reach-measure: {name} ran {} seconds after its stop; it got SIGKILL",
                    ESCALATE.as_secs()
                ));
                match sent {
                    Ok(()) => marks.killed = Some(now),
                    Err(error) => say(&format!(
                        "reach-measure: the SIGKILL of {name} failed: {error}"
                    )),
                }
            }
            let time = match marks.tried {
                Some(sent) => REAP.saturating_sub(sent.elapsed()),
                None => ESCALATE.saturating_sub(at.elapsed()),
            };
            if marks.tried.is_some() && time.is_zero() {
                break Ok(ready_now(descriptor.as_raw_fd(), open));
            }
            left = Some(timespec(time.min(WAKE)));
        }
        let ends = [descriptor.as_raw_fd(), stop];
        let watched = if watching { &ends[..] } else { &ends[..1] };
        match ready(watched, open, left.as_ref()) {
            Ok(events) if events.first().is_some_and(|&event| event != 0) => break Ok(true),
            Ok(events) => watching = watching && events.get(1).is_none_or(|&event| event == 0),
            Err(error) if error.raw_os_error() == Some(libc::EINTR) => {}
            Err(error) => break Err(error),
        }
    };
    if ended.is_err()
        && let Some(halt) = halt.take()
    {
        halt();
        marks.halted = Some(Instant::now());
    }
    ended
}

/// [`ended`] records the `halt` call in `halted` and the SIGKILL attempt through `descriptor` in
/// `tried`. On success, `killed` holds the same instant as `tried`.
#[derive(Default)]
struct Marks {
    halted: Option<Instant>,
    tried: Option<Instant>,
    killed: Option<Instant>,
}

/// `escalated` leaves `pid` unreaped. With `killed` empty it waits for the child's end until
/// [`ESCALATE`] after `halted`, and it returns early only where [`ended_by`] reads that end. At
/// the [`ESCALATE`] deadline, `escalated` attempts to send SIGKILL to the group if `group` is
/// true, then calls `kill` regardless of the attempt's result. The [`REAP`] deadline starts when
/// `kill` returns. With `killed` set it waits until [`REAP`] after `killed`. It answers as
/// [`ended_by`] does.
fn escalated(
    pid: u32,
    group: bool,
    (halted, killed): (Instant, Option<Instant>),
    kill: impl FnOnce(),
) -> Option<bool> {
    let killed = match killed {
        Some(at) => at,
        None => {
            let until = halted + ESCALATE;
            let state = ended_by(pid, until);
            if state == Some(true) {
                return state;
            }
            thread::sleep(until.saturating_duration_since(Instant::now()));
            if group {
                let _ = by_id(pid, true, libc::SIGKILL);
            }
            kill();
            Instant::now()
        }
    };
    ended_by(pid, killed + REAP)
}

fn ignored(signal: libc::c_int) -> io::Result<bool> {
    let mut current = std::mem::MaybeUninit::<libc::sigaction>::zeroed();
    // SAFETY: With a null new action, `sigaction` writes the current disposition into
    // `current`, storage for one `sigaction` that outlives the call.
    if unsafe { libc::sigaction(signal, std::ptr::null(), current.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let read = current.as_ptr();
    // SAFETY: `sigaction` returned 0 and wrote the handler, an integer, into `current`.
    let handler = unsafe { (&raw const (*read).sa_sigaction).read() };
    Ok(handler == libc::SIG_IGN)
}

fn chosen() -> io::Result<libc::c_int> {
    for signal in STOPS {
        if !ignored(signal)? {
            return Ok(signal);
        }
    }
    Ok(libc::SIGTERM)
}

fn through(descriptor: &OwnedFd, signal: libc::c_int) -> io::Result<()> {
    let fd = libc::c_long::from(descriptor.as_raw_fd());
    // SAFETY: `pidfd_send_signal` takes the descriptor, the signal and the flag word by value and
    // a zero word in the place of its `siginfo_t` pointer. The arguments are six long words for
    // musl's `syscall`; the kernel reads the first four. `descriptor` stays open across the call.
    let sent = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            fd,
            libc::c_long::from(signal),
            ZERO,
            ZERO,
            ZERO,
            ZERO,
        )
    };
    if sent == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn blocked() -> io::Result<libc::sigset_t> {
    let handled = process::handled_set();
    // SAFETY: all-zero bytes are a valid `sigset_t`, which `pthread_sigmask` overwrites.
    let mut open: libc::sigset_t = unsafe { std::mem::zeroed() };
    // SAFETY: `handled` is an initialized set and `open` a set the call writes; both outlive it.
    let status = unsafe { libc::pthread_sigmask(libc::SIG_BLOCK, &handled, &mut open) };
    if status != 0 {
        return Err(io::Error::from_raw_os_error(status));
    }
    for signal in process::SIGNALS {
        // SAFETY: `open` is an initialized set and `signal` a valid signal number.
        unsafe { libc::sigdelset(&mut open, signal) };
    }
    Ok(open)
}

fn ready(
    ends: &[RawFd],
    open: &libc::sigset_t,
    timeout: Option<&libc::timespec>,
) -> io::Result<Vec<libc::c_short>> {
    let mut polled: Vec<libc::pollfd> = ends
        .iter()
        .map(|&fd| libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        })
        .collect();
    let count = libc::nfds_t::try_from(polled.len()).expect("two descriptors at most");
    let timeout = timeout.map_or(std::ptr::null(), std::ptr::from_ref);
    // SAFETY: `polled` holds `count` entries, which `ppoll` reads and writes; `timeout` is null or
    // points at a `timespec` the caller holds, and `open` is an initialized set.
    let answered = unsafe { libc::ppoll(polled.as_mut_ptr(), count, timeout, open) };
    if answered < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(polled.iter().map(|entry| entry.revents).collect())
}

struct Ticker {
    done: Option<mpsc::Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
    taken: io::PipeReader,
    failed: Arc<Mutex<Option<io::Error>>>,
}

impl Ticker {
    fn started(status: Arc<File>) -> io::Result<Self> {
        nonblocking(status.as_raw_fd())?;
        unread(&status)?;
        let (taken, read) = io::pipe()?;
        let (done, ended) = mpsc::channel();
        let failed = Arc::new(Mutex::new(None));
        let slot = Arc::clone(&failed);
        let thread = thread::Builder::new().spawn(move || ticking(&status, read, &ended, &slot))?;
        Ok(Self {
            done: Some(done),
            thread: Some(thread),
            taken,
            failed,
        })
    }

    fn failure(&self) -> Option<io::Error> {
        self.failed.lock().ok().and_then(|mut slot| slot.take())
    }
}

impl Drop for Ticker {
    fn drop(&mut self) {
        drop(self.done.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn ticking(
    status: &File,
    read: io::PipeWriter,
    ended: &Receiver<()>,
    failed: &Mutex<Option<io::Error>>,
) {
    let mut read = Some(read);
    let mut written = false;
    loop {
        let tick = match unread(status) {
            Ok(0) => {
                if written {
                    read = None;
                }
                let mut end = status;
                end.write(b"\n").map(|count| written |= count == 1)
            }
            Ok(_) => Ok(()),
            Err(error) => Err(error),
        };
        if let Err(error) = tick
            && !written
            && error.kind() != io::ErrorKind::Interrupted
        {
            if let Ok(mut slot) = failed.lock() {
                *slot = Some(error);
            }
            return;
        }
        let pause = if read.is_some() { LOOK } else { TICK };
        let waited = ended.recv_timeout(pause);
        if !matches!(waited, Err(mpsc::RecvTimeoutError::Timeout)) {
            return;
        }
    }
}

fn unread(end: &File) -> io::Result<libc::c_int> {
    let mut count: libc::c_int = 0;
    // SAFETY: `FIONREAD` writes one `c_int` into `count`, which outlives the call.
    let read = unsafe { libc::ioctl(end.as_raw_fd(), libc::FIONREAD, &raw mut count) };
    if read == 0 {
        Ok(count)
    } else {
        Err(io::Error::last_os_error())
    }
}

fn granted(stop: RawFd, ticker: &Ticker, open: &libc::sigset_t) -> io::Result<bool> {
    let ends = [stop, ticker.taken.as_raw_fd()];
    while INTERRUPT.recorded().is_none() {
        match ready(&ends, open, None) {
            Ok(events) if events.first().is_some_and(|&event| event != 0) => return Ok(false),
            Ok(events) if events.get(1).is_some_and(|&event| event != 0) => {
                if let Some(error) = ticker.failure() {
                    return Err(error);
                }
                return looked(&ends, open);
            }
            Ok(_) => {}
            Err(error) if error.raw_os_error() == Some(libc::EINTR) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(false)
}

fn looked(ends: &[RawFd], open: &libc::sigset_t) -> io::Result<bool> {
    let now = timespec(Duration::ZERO);
    for _ in 0..READS {
        match ready(ends, open, Some(&now)) {
            Ok(events) => {
                let quiet = events.first().is_some_and(|&event| event == 0);
                return Ok(quiet && INTERRUPT.recorded().is_none());
            }
            Err(error) if error.raw_os_error() == Some(libc::EINTR) => {
                if INTERRUPT.recorded().is_some() {
                    return Ok(false);
                }
            }
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::Interrupted,
        format!("the poll of the stop end was interrupted {READS} times in a row"),
    ))
}

#[derive(Default)]
struct Asked {
    named: Option<libc::c_int>,
    byte: bool,
    closed: bool,
}

fn heard(stop: RawFd, asked: &mut Asked) -> io::Result<()> {
    let mut bytes = [0_u8; libc::PIPE_BUF];
    loop {
        // SAFETY: `read` writes at most `bytes.len()` bytes into `bytes`, which outlives the call.
        let count = unsafe { libc::read(stop, bytes.as_mut_ptr().cast(), bytes.len()) };
        match usize::try_from(count) {
            Ok(0) => {
                asked.closed = true;
                return Ok(());
            }
            Ok(count) => {
                for byte in bytes.iter().take(count) {
                    asked.byte = true;
                    asked.named = asked.named.or(match byte {
                        b'H' => Some(libc::SIGHUP),
                        b'I' => Some(libc::SIGINT),
                        b'T' => Some(libc::SIGTERM),
                        _ => None,
                    });
                }
            }
            Err(_) => {
                let error = io::Error::last_os_error();
                match error.raw_os_error() {
                    Some(libc::EINTR) => {}
                    Some(libc::EAGAIN) => return Ok(()),
                    _ => return Err(error),
                }
            }
        }
    }
}

fn answered(stop: RawFd, status: Arc<File>, code: u8, signal: libc::c_int) -> u8 {
    let stopped = |named: Option<libc::c_int>| {
        let signal = named.or(INTERRUPT.recorded()).unwrap_or(signal);
        if code == UNREAD {
            UNREAD
        } else {
            by_signal(signal)
        }
    };
    let mut asked = Asked::default();
    let waits = blocked().and_then(|open| {
        nonblocking(stop)?;
        heard(stop, &mut asked)?;
        Ok(open)
    });
    // A group's drain takes no `ppoll`, so a stop signal that reached the tool there is still
    // pending, and the handler has recorded none.
    if let Some(signal) = pending() {
        INTERRUPT.record(signal);
    }
    let requested = asked.byte || asked.closed || INTERRUPT.recorded().is_some();
    let mut last = if requested {
        stopped(asked.named)
    } else {
        code
    };
    let mut delivered = line(&status, last);
    let mut status = (delivered && !requested).then_some(status);
    if let Ok(open) = waits {
        while !asked.closed {
            match ready(&[stop], &open, None) {
                Ok(_) if heard(stop, &mut asked).is_err() => break,
                Ok(_) => {}
                Err(error) if error.raw_os_error() == Some(libc::EINTR) => {}
                Err(_) => break,
            }
            if let Some(named) = asked.named
                && let Some(end) = status.take()
            {
                last = stopped(Some(named));
                delivered = line(&end, last);
            }
        }
    }
    if delivered { last } else { UNREAD }
}

/// `pending` takes one pending signal of `process::SIGNALS` off the calling thread's queue and
/// the process's, without waiting, and returns its number. It returns `None` where none is
/// pending and where the call fails.
fn pending() -> Option<libc::c_int> {
    let mut handled = process::handled_set();
    for signal in process::SIGNALS {
        if !matches!(ignored(signal), Ok(false)) {
            // SAFETY: `handled` is an initialized set and `signal` a valid signal number.
            unsafe { libc::sigdelset(&mut handled, signal) };
        }
    }
    let now = timespec(Duration::ZERO);
    // SAFETY: `sigtimedwait` reads the initialized set `handled` and the timeout `now`, which
    // both outlive the call, and the null pointer asks for no `siginfo_t`.
    let signal =
        unsafe { libc::sigtimedwait(&raw const handled, std::ptr::null_mut(), &raw const now) };
    (signal > 0).then_some(signal)
}

/// `by_id` signals the child `pid`, or with `group` the process group that `pid` leads. The caller
/// holds the child `pid` unreaped, so `pid` names that child and the group ID names its group.
fn by_id(pid: u32, group: bool, signal: libc::c_int) -> io::Result<()> {
    let id = libc::pid_t::try_from(pid).map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))?;
    let target = if group { -id } else { id };
    // SAFETY: `kill` takes the PID and signal number by value.
    if unsafe { libc::kill(target, signal) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn nonblocking(fd: RawFd) -> io::Result<()> {
    // SAFETY: `F_GETFL` takes the descriptor number by value and reads its status flags. The
    // unused operand is a long word, the width that the C library reads.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL, ZERO) };
    if flags == -1 {
        return Err(io::Error::last_os_error());
    }
    let set = libc::c_long::from(flags | libc::O_NONBLOCK);
    // SAFETY: `F_SETFL` takes the descriptor number and the flag word by value.
    if unsafe { libc::fcntl(fd, libc::F_SETFL, set) } == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn line(status: &File, code: u8) -> bool {
    let text = format!("{code}\n");
    let written = nonblocking(status.as_raw_fd()).and_then(|()| {
        let mut end = status;
        loop {
            match end.write(text.as_bytes()) {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                written => break written,
            }
        }
    });
    match written {
        Ok(count) if count == text.len() => true,
        Ok(count) => {
            say(&format!(
                "reach-measure: the status {code} was written in part: {count} bytes"
            ));
            false
        }
        Err(error) => {
            say(&format!(
                "reach-measure: the status {code} was not written: {error}"
            ));
            false
        }
    }
}

fn refused(name: &str, reason: &str) -> u8 {
    say(&format!("reach-measure: {reason}; {name} is not started"));
    UNREAD
}

/// `say` writes `line` to standard error from a worker thread and waits for that write as
/// [`said`] bounds it. The worker blocks SIGXFSZ ahead of the write. For a write past the soft
/// file size limit the kernel sends that signal to the writing thread, where it stays pending,
/// and the write fails with `EFBIG`. The signal's disposition and its place in the mask of
/// every other thread stay as the tool inherited them, and the command starts with both. The
/// worker writes nothing where the block fails.
fn say(line: &str) {
    let line = format!("{line}\n");
    said(move || {
        if crate::stream::block_file_size_signal().is_ok() {
            let _ = io::stderr().write_all(line.as_bytes());
        }
    });
}

#[cfg(test)]
#[path = "hold_tests.rs"]
mod tests;
