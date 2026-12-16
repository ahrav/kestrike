//! `verification/reach/measure.sh` uses `reach-measure hold [--group] STOP STATUS COMMAND
//! [ARGUMENT ...]` to supervise one invocation of `COMMAND`. `STOP` and `STATUS` identify the
//! read and write ends of separate pipes, respectively. The script holds the opposite ends.
//!
//! After the grant, closing the script's end of `STOP`, writing a further byte to that end, or
//! sending SIGHUP, SIGINT or SIGTERM to the tool requests a stop. The tool blocks the three
//! signals outside its waits. A signal that arrives between waits remains pending until `ppoll`
//! unblocks it. A separate thread launches the command, and the tool watches `STOP` during the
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
//! The tool writes the status and a line feed to `STATUS` in one nonblocking write and closes
//! `STATUS`. It then waits for the close of `STOP` and exits with the status, or with 125 if the
//! write failed. A thread writes each diagnostic line, and the tool waits up to one second for the
//! thread to finish.

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Child, Command, ExitStatus};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use super::{NAME, USAGE};
use crate::process::{self, Environment, Held, INTERRUPT};
use crate::tools::lane_supervise::{UNREAD, by_signal, code, live, pinned, reporting};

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

const ZERO: libc::c_long = 0;

/// `ADOPTED` limits descriptor adoption to one attempt per process.
static ADOPTED: AtomicBool = AtomicBool::new(false);

/// The caller passes the arguments after `hold` and uses the return value as the exit code.
pub fn hold(args: &[OsString]) -> u8 {
    let (group, rest) = match args.split_first() {
        Some((first, rest)) if first == "--group" => (true, rest),
        _ => (false, args),
    };
    let [stop, status, program, arguments @ ..] = rest else {
        say(USAGE);
        return 2;
    };
    let (Some(stop), Some(status)) = (number(stop), number(status)) else {
        say(USAGE);
        return 2;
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
        return 2;
    }
    if !commanded(args) || ADOPTED.swap(true, Ordering::SeqCst) {
        say(&format!(
            "reach-measure: hold takes descriptors {stop} and {status} once, from the command line of its own process"
        ));
        return 2;
    }
    if let Err(reason) = closing(stop).and_then(|()| closing(status)) {
        say(&format!("reach-measure: {reason}"));
        return 2;
    }
    // SAFETY: The launcher must pass sole ownership of `status` to the tool. `commanded` checks
    // the invocation, `ADOPTED` limits adoption to one attempt per process, and `end` verified
    // that `status` is open. The returned value takes that ownership.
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
    match granted(stop, ticker.taken.as_raw_fd(), &open) {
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
        match returned(&taken) {
            Some(Ok(mut child)) => {
                let pid = child.id();
                let early = killed.is_none() && matches!(process::held(pid), Ok(Held::Ended(_)));
                if group {
                    let _ = by_id(pid, true, libc::SIGKILL);
                }
                if killed.is_none() && !early && child.kill().is_ok() {
                    killed = Some(Instant::now());
                }
                let bound = killed.map_or(REAP, |at| REAP.saturating_sub(at.elapsed()));
                let unreaped = || {
                    say(&format!(
                        "reach-measure: {name} ({pid}) stays unreaped {} seconds after its SIGKILL",
                        REAP.as_secs()
                    ));
                };
                if group {
                    if ended_within(pid, bound) != Some(true) {
                        unreaped();
                        return Launch::Cut(UNREAD);
                    }
                    if !swept(pid, name) {
                        let _ = reaped_within(&mut child, REAP);
                        return Launch::Cut(UNREAD);
                    }
                }
                if let Some(status) = reaped_within(&mut child, bound) {
                    let ours = killed.is_some() && status.signal() == Some(libc::SIGKILL);
                    return Launch::Cut(if ours { cut } else { code(status) });
                }
                unreaped();
                return Launch::Cut(UNREAD);
            }
            Some(Err(_)) => return Launch::Cut(cut),
            None => {}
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
/// and one with an event as ended. If the poll fails, `runs` checks `process::held(pid)`, where
/// `Held::Gone` or an error reads as unknown, `None`.
fn runs(descriptor: &OwnedFd, pid: u32, open: &libc::sigset_t) -> Option<bool> {
    match polled(descriptor.as_raw_fd(), open) {
        Ok(ready) => Some(!ready),
        Err(_) => match process::held(pid) {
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
        let _ = child.wait();
        return UNREAD;
    }
    let forced = marks.killed.is_some();
    match child.wait() {
        Ok(status) if forced && !group && status.signal() == Some(libc::SIGKILL) => {
            say(&format!(
                "reach-measure: the tool's SIGKILL ended {name} ({pid}); what it started may run"
            ));
            UNREAD
        }
        Ok(status) => code(status),
        Err(error) => {
            say(&format!(
                "reach-measure: the wait for {name} ({pid}) failed: {error}; its exit is unknown"
            ));
            UNREAD
        }
    }
}

/// `ended_within` leaves `pid` unreaped. It returns `Some(true)` on `Held::Ended`, even if the
/// final poll occurs after `bound`, `Some(false)` when `process::held` reports `Held::Running`
/// and `began.elapsed() >= bound`, and `None` where `process::held` answers `Held::Gone` or
/// fails.
fn ended_within(pid: u32, bound: Duration) -> Option<bool> {
    let began = Instant::now();
    loop {
        match process::held(pid) {
            Ok(Held::Ended(_)) => return Some(true),
            Ok(Held::Running) if began.elapsed() < bound => thread::sleep(LOOK),
            Ok(Held::Running) => return Some(false),
            Ok(Held::Gone) | Err(_) => return None,
        }
    }
}

/// `drained` runs while the ended leader `pid` stays unreaped, which keeps the group's ID its own.
/// `drained` attempts `signal`, then `SIGCONT` if `signal` succeeds. It attempts `SIGKILL` if
/// `emptied(pid, ESCALATE)` reports a running member or a scan error, and returns `true` once a
/// scan finds the group free of running members. Either `emptied` call can succeed even if its
/// final scan finishes after its bound.
fn drained(pid: u32, signal: libc::c_int, name: &str) -> bool {
    let _ = by_id(pid, true, signal).and_then(|()| by_id(pid, true, libc::SIGCONT));
    if emptied(pid, ESCALATE).is_ok() {
        return true;
    }
    let _ = by_id(pid, true, libc::SIGKILL);
    say(&format!(
        "reach-measure: a member of the group of {name} ({pid}) ran {} seconds after the group's stop; the group got SIGKILL",
        ESCALATE.as_secs()
    ));
    swept(pid, name)
}

fn swept(pid: u32, name: &str) -> bool {
    let behind = format!("{} seconds after the group's SIGKILL", REAP.as_secs());
    match emptied(pid, REAP) {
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

/// `emptied` scans `/proc` for a running member of the group `pid` leads until a scan finds none
/// or `bound` passes. Its error holds the last scan's error, or `None` for a running member.
fn emptied(pid: u32, bound: Duration) -> Result<(), Option<io::Error>> {
    let (own, began) = (std::process::id(), Instant::now());
    loop {
        let read = live(Path::new("/proc"), own, pid);
        if matches!(read, Ok(false)) {
            return Ok(());
        }
        if began.elapsed() >= bound {
            return Err(read.err());
        }
        thread::sleep(SCAN);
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
            if marks.killed.is_none() && at.elapsed() >= ESCALATE {
                if let Some(leader) = leader {
                    let _ = by_id(leader, true, libc::SIGKILL);
                }
                let sent = process::killed_through(descriptor);
                marks.killed = Some(Instant::now());
                say(&format!(
                    "reach-measure: {name} ran {} seconds after its stop; it got SIGKILL",
                    ESCALATE.as_secs()
                ));
                if let Err(error) = sent {
                    say(&format!(
                        "reach-measure: the SIGKILL of {name} failed: {error}"
                    ));
                }
            }
            let time = match marks.killed {
                Some(sent) => REAP.saturating_sub(sent.elapsed()),
                None => ESCALATE.saturating_sub(at.elapsed()),
            };
            if marks.killed.is_some() && time.is_zero() {
                break Ok(ready_now(descriptor.as_raw_fd(), open));
            }
            left = Some(timespec(time));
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

/// The instants at which [`ended`] called its `halt` and attempted its SIGKILL.
#[derive(Default)]
struct Marks {
    halted: Option<Instant>,
    killed: Option<Instant>,
}

/// `escalated` leaves `pid` unreaped. With `killed` empty it waits for the child's end until
/// [`ESCALATE`] after `halted`. If [`ended_within`] reports `Some(false)`, `escalated` calls
/// `kill`. If `group` is true, `escalated` first attempts to send SIGKILL to the group. The
/// [`REAP`] deadline starts when `kill` returns. With `killed` set it waits until [`REAP`] after
/// `killed`. It answers as [`ended_within`] does.
fn escalated(
    pid: u32,
    group: bool,
    (halted, killed): (Instant, Option<Instant>),
    kill: impl FnOnce(),
) -> Option<bool> {
    let killed = match killed {
        Some(at) => at,
        None => {
            let state = ended_within(pid, ESCALATE.saturating_sub(halted.elapsed()));
            if state != Some(false) {
                return state;
            }
            if group {
                let _ = by_id(pid, true, libc::SIGKILL);
            }
            kill();
            Instant::now()
        }
    };
    ended_within(pid, REAP.saturating_sub(killed.elapsed()))
}

fn chosen() -> io::Result<libc::c_int> {
    for signal in STOPS {
        let mut current = std::mem::MaybeUninit::<libc::sigaction>::zeroed();
        // SAFETY: With a null new action, `sigaction` writes the current disposition into
        // `current`, storage for one `sigaction` that outlives the call.
        if unsafe { libc::sigaction(signal, std::ptr::null(), current.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let read = current.as_ptr();
        // SAFETY: `sigaction` returned 0 and wrote the handler, an integer, into `current`.
        let handler = unsafe { (&raw const (*read).sa_sigaction).read() };
        if handler != libc::SIG_IGN {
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
}

impl Ticker {
    fn started(status: Arc<File>) -> io::Result<Self> {
        if unread(&status).is_none() {
            return Err(io::Error::last_os_error());
        }
        let (taken, read) = io::pipe()?;
        let (done, ended) = mpsc::channel();
        let thread = thread::Builder::new().spawn(move || ticking(&status, read, &ended))?;
        Ok(Self {
            done: Some(done),
            thread: Some(thread),
            taken,
        })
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

fn ticking(status: &File, read: io::PipeWriter, ended: &Receiver<()>) {
    let mut read = Some(read);
    let mut written = false;
    loop {
        if unread(status) == Some(0) {
            if written {
                read = None;
            }
            let mut end = status;
            written |= matches!(end.write(b"\n"), Ok(1));
        }
        let pause = if read.is_some() { LOOK } else { TICK };
        let waited = ended.recv_timeout(pause);
        if !matches!(waited, Err(mpsc::RecvTimeoutError::Timeout)) {
            return;
        }
    }
}

fn unread(end: &File) -> Option<libc::c_int> {
    let mut count: libc::c_int = 0;
    // SAFETY: `FIONREAD` writes one `c_int` into `count`, which outlives the call.
    let read = unsafe { libc::ioctl(end.as_raw_fd(), libc::FIONREAD, &raw mut count) };
    (read == 0).then_some(count)
}

fn granted(stop: RawFd, taken: RawFd, open: &libc::sigset_t) -> io::Result<bool> {
    while INTERRUPT.recorded().is_none() {
        match ready(&[stop, taken], open, None) {
            Ok(events) if events.first().is_some_and(|&event| event != 0) => return Ok(false),
            Ok(events) if events.get(1).is_some_and(|&event| event != 0) => {
                return Ok(INTERRUPT.recorded().is_none() && !ready_now(stop, open));
            }
            Ok(_) => {}
            Err(error) if error.raw_os_error() == Some(libc::EINTR) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(false)
}

#[derive(Default)]
struct Asked {
    named: Option<libc::c_int>,
    byte: bool,
    closed: bool,
}

fn heard(stop: RawFd, asked: &mut Asked) -> io::Result<()> {
    let mut bytes = [0_u8; 64];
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

fn say(line: &str) {
    crate::tools::lane_supervise::say(line.to_owned());
}
