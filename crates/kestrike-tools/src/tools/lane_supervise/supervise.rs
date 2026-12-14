use std::ffi::OsString;
use std::io::{self, Write};
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Child, Command, ExitStatus};
use std::thread;
use std::time::{Duration, Instant};

use super::limit::limit;
use super::members::live;
use crate::process::{self, Environment, Held, INTERRUPT, Interrupt, POLL};

pub const USAGE: &str = "usage: lane-supervise [--drain] LIMIT COMMAND [ARGUMENT ...]";

pub const TIMED_OUT: u8 = 124;

pub const UNREAD: u8 = 125;

pub const GRACE: Duration = Duration::from_secs(30);

pub const REAP: Duration = Duration::from_secs(10);

const PAUSE: Duration = Duration::from_millis(100);

const SLACK: Duration = Duration::from_secs(86_400);

const SAID: Duration = Duration::from_secs(1);

/// `READS` caps `waitid` attempts per state read.
const READS: usize = 32;

const PROBE: Duration = Duration::from_secs(10);

/// The calls a run makes for its child and its lines. The tool passes [`Kernel::REAL`], and a
/// case replaces a call to script its answers.
pub(super) struct Kernel<'a> {
    pub(super) held: &'a dyn Fn(u32) -> io::Result<Held>,
    pub(super) signal: &'a dyn Fn(libc::pid_t, libc::c_int) -> io::Result<()>,
    /// `live` returns `Ok(true)` if a single scan finds a running nonleader in the specified
    /// process group.
    pub(super) live: &'a dyn Fn(u32) -> io::Result<bool>,
    pub(super) say: &'a dyn Fn(String),
}

impl Kernel<'static> {
    pub(super) const REAL: Self = Self {
        held: &read,
        signal: &signal_group,
        live: &pass,
        say: &say,
    };
}

fn pass(leader: u32) -> io::Result<bool> {
    live(Path::new("/proc"), std::process::id(), leader)
}

/// `read` checks the child's state without blocking and retries when `waitid` returns `EINTR`.
///
/// # Errors
///
/// `read` propagates non-`EINTR` errors and returns an error of kind `Interrupted` once
/// [`READS`] calls in a row have returned `EINTR`.
fn read(pid: u32) -> io::Result<Held> {
    for _ in 0..READS {
        match process::answered(libc::P_PID, pid, libc::WNOHANG) {
            Err(error) if error.raw_os_error() == Some(libc::EINTR) => {}
            answer => return answer,
        }
    }
    Err(io::Error::new(
        io::ErrorKind::Interrupted,
        format!("waitid was interrupted {READS} times in a row"),
    ))
}

/// `say` waits up to [`SAID`] for a worker thread to write `line` to standard error.
fn say(line: String) {
    let written = thread::Builder::new().spawn(move || {
        let _ = io::stderr().write_all(format!("{line}\n").as_bytes());
    });
    if let Ok(writer) = written {
        let _ = process::polled(SAID, POLL, &|| false, || {
            Ok(writer.is_finished().then_some(()))
        });
    }
}

fn signal_group(group: libc::pid_t, signal: libc::c_int) -> io::Result<()> {
    // SAFETY: `killpg` takes two integers and touches no memory of the caller.
    if unsafe { libc::killpg(group, signal) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn admitted(limit: Duration) -> bool {
    limit
        .checked_add(SLACK)
        .and_then(|padded| Instant::now().checked_add(padded))
        .is_some()
}

fn by_signal(signal: i32) -> u8 {
    u8::try_from(128 + signal).unwrap_or(UNREAD)
}

fn code(status: ExitStatus) -> u8 {
    match (status.code(), status.signal()) {
        (Some(code), _) => u8::try_from(code).unwrap_or(UNREAD),
        (None, Some(signal)) => by_signal(signal),
        (None, None) => UNREAD,
    }
}

#[derive(Debug)]
enum Sent {
    /// The kernel delivered the signal to the group.
    Taken,
    /// `sent` stops before signalling when `held(pid)` returns `Held::Gone`.
    Gone,
    /// `Unread` carries the error from `held(pid)`. `sent` stops before signalling when the
    /// child-state check fails.
    Unread(io::Error),
    /// `Unsent` carries `EINVAL` when `pid` fails group-ID validation, or the error from
    /// `signal`. If `signal` returns `ESRCH` after `held(pid)` finds the group leader unreaped,
    /// `sent` returns `Sent::Unsent(error)`.
    Unsent(io::Error),
}

fn sent(kernel: &Kernel<'_>, pid: u32, signal: libc::c_int) -> Sent {
    let Some(group) = libc::pid_t::try_from(pid).ok().filter(|group| *group > 1) else {
        return Sent::Unsent(io::Error::from_raw_os_error(libc::EINVAL));
    };
    match (kernel.held)(pid) {
        Ok(Held::Gone) => return Sent::Gone,
        Ok(_) => {}
        Err(error) => return Sent::Unread(error),
    }
    match (kernel.signal)(group, signal) {
        Ok(()) => Sent::Taken,
        Err(error) => Sent::Unsent(error),
    }
}

/// What [`cleared`] did for a group whose leader it found unreaped.
#[derive(Debug)]
pub(super) enum Cleared {
    /// The group got its TERM and its KILL.
    Signalled,
    /// The group got its TERM and its KILL, and the grace ran to its bound with its last pass
    /// over the members failed.
    Unread(String),
    /// The TERM was refused and the group got its KILL without a grace.
    TermRefused(io::Error),
    /// The pre-SIGTERM check failed. A later check found the child unreaped, so `sent` sent
    /// SIGKILL to the group.
    TermUnread(io::Error),
    /// [`sent`] returned [`Sent::Gone`]. Another waiter reaped the child, so `cleared` stops using
    /// `pid` as its group ID.
    Gone,
}

/// `cleared` sends the group of the unreaped child `pid` SIGTERM, waits up to [`GRACE`] until the
/// child has ended and a pass finds no other running member, and sends SIGKILL. `early` ends the
/// wait. When the kernel refuses the SIGTERM, or the state reading ahead of it fails and `sent`
/// stops before signalling, `cleared` skips the wait and attempts the SIGKILL.
///
/// # Errors
///
/// When `sent` returns `Sent::Gone`, `cleared` stops using `pid` as its group ID and returns
/// `Cleared::Gone`. `cleared`
/// returns the error of a SIGKILL that was not sent, joined to the error of a refused SIGTERM, and
/// the error of a state reading of the wait, behind the SIGKILL.
pub(super) fn cleared(
    kernel: &Kernel<'_>,
    pid: u32,
    early: &dyn Fn() -> bool,
) -> io::Result<Cleared> {
    let (asked, refused) = match sent(kernel, pid, libc::SIGTERM) {
        Sent::Taken => (true, None),
        Sent::Gone => return Ok(Cleared::Gone),
        Sent::Unread(error) => (false, Some(error)),
        Sent::Unsent(error) => (true, Some(error)),
    };
    if let Some(refused) = refused {
        let term = if asked {
            "the TERM was refused"
        } else {
            "the state reading ahead of the TERM failed"
        };
        return match sent(kernel, pid, libc::SIGKILL) {
            Sent::Taken if asked => Ok(Cleared::TermRefused(refused)),
            Sent::Taken => Ok(Cleared::TermUnread(refused)),
            Sent::Gone => Ok(Cleared::Gone),
            Sent::Unread(killed) | Sent::Unsent(killed) => Err(io::Error::new(
                killed.kind(),
                format!("{term}: {refused}; the KILL was not sent: {killed}"),
            )),
        };
    }
    let mut unread = None;
    let waited = process::polled(GRACE, PAUSE, early, || {
        if (kernel.held)(pid)? == Held::Running {
            unread = None;
            return Ok(None);
        }
        let pass = (kernel.live)(pid);
        unread = pass.as_ref().err().map(ToString::to_string);
        Ok(matches!(pass, Ok(false)).then_some(()))
    });
    match sent(kernel, pid, libc::SIGKILL) {
        Sent::Taken => {}
        Sent::Gone => return Ok(Cleared::Gone),
        Sent::Unread(error) | Sent::Unsent(error) => return Err(error),
    }
    let bound = waited?.is_none() && !early();
    Ok(unread
        .filter(|_| bound)
        .map_or(Cleared::Signalled, Cleared::Unread))
}

fn reaped(kernel: &Kernel<'_>, child: &mut Child, name: &str) -> Option<u8> {
    let pid = child.id();
    match child.try_wait() {
        Ok(Some(status)) => Some(code(status)),
        Ok(None) => {
            (kernel.say)(format!(
                "deadline: the wait for {name} ({pid}) found it running behind its end; its exit is unknown"
            ));
            None
        }
        Err(error) => {
            (kernel.say)(format!(
                "deadline: the wait for {name} ({pid}) failed: {error}; its exit is unknown"
            ));
            None
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Clearing {
    /// `clear` attempted SIGTERM and sent SIGKILL to the group.
    Complete,
    /// `clear` sent SIGKILL after the pre-SIGTERM child-state check failed.
    Unread,
    /// `cleared` returned `Cleared::Gone` or an error.
    Unsent,
}

fn clear(kernel: &Kernel<'_>, child: &Child, name: &str, early: &dyn Fn() -> bool) -> Clearing {
    let pid = child.id();
    let (line, clearing) = match cleared(kernel, pid, early) {
        Ok(Cleared::Signalled) => return Clearing::Complete,
        Ok(Cleared::Unread(error)) => (
            format!(
                "deadline: the group of {name} ({pid}) got its KILL {} seconds behind its TERM with its members unread: {error}",
                GRACE.as_secs()
            ),
            Clearing::Complete,
        ),
        Ok(Cleared::TermRefused(error)) => (
            format!(
                "deadline: the TERM to the group of {name} ({pid}) was refused: {error}; the group got its KILL"
            ),
            Clearing::Complete,
        ),
        Ok(Cleared::TermUnread(error)) => (
            format!(
                "deadline: the state of {name} ({pid}) was not read ahead of its TERM: {error}; the group got its KILL and no TERM"
            ),
            Clearing::Unread,
        ),
        Ok(Cleared::Gone) => (
            format!(
                "deadline: the group of {name} ({pid}) was not cleared: another waiter reaped {name}"
            ),
            Clearing::Unsent,
        ),
        Err(error) => (
            format!("deadline: the group of {name} ({pid}) was not cleared: {error}"),
            Clearing::Unsent,
        ),
    };
    (kernel.say)(line);
    clearing
}

/// [`Emptied`] distinguishes child-state failures from group-membership failures so `stopped` can
/// decide whether to call `reaped`.
#[derive(Debug, PartialEq, Eq)]
enum Emptied {
    /// The child has ended. When `members` is true, `live(pid)` also returned `Ok(false)`.
    Empty,
    /// The child has ended, and the last `live(pid)` call inside [`REAP`] returned `Ok(true)` or
    /// an error.
    Member,
    /// At [`REAP`] the child still runs, or `held(pid)` returned `Held::Gone` or an error.
    Unread,
}

/// `emptied` polls for up to [`REAP`], returning [`Emptied::Empty`] when `held(pid)` reports
/// `Held::Ended` and either `members` is false or `live(pid)` returns `Ok(false)`. A `live(pid)`
/// error keeps `emptied` polling. `emptied` writes one diagnostic line when it returns
/// [`Emptied::Member`] or [`Emptied::Unread`].
fn emptied(kernel: &Kernel<'_>, pid: u32, name: &str, members: bool) -> Emptied {
    let mut member = None;
    let waited = process::polled(REAP, PAUSE, &|| false, || {
        member = None;
        let held = (kernel.held)(pid)?;
        if members && matches!(held, Held::Ended(_)) {
            member = match (kernel.live)(pid) {
                Ok(false) => None,
                Ok(true) => Some(None),
                Err(error) => Some(Some(error.to_string())),
            };
        }
        Ok(Some(held).filter(|held| *held != Held::Running && member.is_none()))
    });
    let behind = format!("{} seconds behind its KILL", REAP.as_secs());
    let (line, read) = match (waited, member) {
        (Ok(Some(Held::Ended(_))), _) => return Emptied::Empty,
        (Ok(Some(_)), _) => (
            format!("deadline: another waiter reaped {name} ({pid})"),
            Emptied::Unread,
        ),
        (Ok(None), Some(None)) => (
            format!("deadline: a member of the group of {name} ({pid}) runs {behind}"),
            Emptied::Member,
        ),
        (Ok(None), Some(Some(error))) => (
            format!(
                "deadline: the members of the group of {name} ({pid}) stay unread {behind}: {error}"
            ),
            Emptied::Member,
        ),
        (Ok(None), None) => (
            format!("deadline: {name} ({pid}) stays unreaped {behind}"),
            Emptied::Unread,
        ),
        (Err(error), _) => (
            format!("deadline: the state of {name} ({pid}) cannot be read: {error}"),
            Emptied::Unread,
        ),
    };
    (kernel.say)(line);
    read
}

pub(super) fn stopped(kernel: &Kernel<'_>, child: &mut Child, name: &str) -> bool {
    let clearing = clear(kernel, child, name, &|| false);
    match emptied(kernel, child.id(), name, clearing != Clearing::Unsent) {
        Emptied::Unread => false,
        read => {
            let reaped = reaped(kernel, child, name).is_some();
            reaped && clearing == Clearing::Complete && read == Emptied::Empty
        }
    }
}

/// `probed` forks a child that exits at once and reads its state through `kernel.held` for up to
/// `patience`. `Held::Ended` confirms that `kernel.held` recognizes an exited child of this process
/// while the child is still unreaped. `probed` then reaps the child within `patience`.
///
/// # Errors
///
/// `probed` returns `Err` if `fork` or `kernel.held` fails, `kernel.held` reports `Held::Gone`,
/// the child still reads as `Held::Running` at `patience`, or the reap fails or exceeds
/// `patience`.
fn probed(kernel: &Kernel<'_>, patience: Duration) -> Result<(), String> {
    // SAFETY: After `fork`, the child calls only `_exit`, which satisfies the async-signal-safety
    // requirement for a multithreaded parent.
    let forked = unsafe { libc::fork() };
    if forked == 0 {
        // SAFETY: `_exit` is async-signal-safe and terminates the child immediately.
        unsafe { libc::_exit(0) }
    }
    if forked < 0 {
        let error = io::Error::last_os_error();
        return Err(format!(
            "the probe of the state reading cannot fork: {error}"
        ));
    }
    let child = forked.unsigned_abs();
    let read = process::polled(patience, POLL, &|| false, || {
        Ok(Some((kernel.held)(child)?).filter(|held| *held != Held::Running))
    });
    let answered = match read {
        Ok(Some(Held::Ended(_))) => Ok(()),
        Ok(Some(_)) => Err(
            "the state reading answered that an unreaped child of this process is gone".to_owned(),
        ),
        Ok(None) => Err(format!(
            "the state reading shows a child that exited as running {patience:?} on"
        )),
        Err(error) => Err(format!(
            "the kernel refused the state reading of a child: {error}"
        )),
    };
    let reaped = process::polled(patience, POLL, &|| false, || {
        // SAFETY: a null status pointer makes `waitpid` store nothing, and `forked` is the ID of
        // a child that this process forked and has not reaped.
        match unsafe { libc::waitpid(forked, std::ptr::null_mut(), libc::WNOHANG) } {
            0 => Ok(None),
            -1 => match io::Error::last_os_error() {
                error if error.kind() == io::ErrorKind::Interrupted => Ok(None),
                error => Err(error),
            },
            _ => Ok(Some(())),
        }
    });
    let unreaped = match reaped {
        Ok(Some(())) => return answered,
        Ok(None) => format!("the probe's child stays unreaped {patience:?} behind its exit"),
        Err(error) => format!("the wait for the probe's child failed: {error}"),
    };
    Err(match answered {
        Ok(()) => unreaped,
        Err(refusal) => format!("{refusal}; {unreaped}"),
    })
}

/// How the wait for a command ended.
#[derive(Debug)]
pub(super) enum End {
    Exited,
    Gone,
    Signal(i32),
    Limit,
    Unread(io::Error),
}

/// `Ok(None)` means the deadline or a recorded signal ended the wait. Read errors take precedence
/// over a child reaped by another waiter. For a running or exited child, the signal that
/// `recorded` returns takes precedence. With no signal after an expired deadline, `last` takes
/// one more reading: an exited child returns its own status, and a running one is past its limit.
/// A signal recorded during `last` takes precedence over the child's exit status or timeout.
pub(super) fn settled(
    recorded: &dyn Fn() -> Option<i32>,
    waited: io::Result<Option<Held>>,
    last: impl FnOnce() -> io::Result<Held>,
) -> End {
    let read = match waited {
        Err(error) => return End::Unread(error),
        Ok(Some(read)) => read,
        Ok(None) if recorded().is_some() => Held::Running,
        Ok(None) => match last() {
            Ok(read) => read,
            Err(error) => return End::Unread(error),
        },
    };
    match (read, recorded()) {
        (Held::Gone, _) => End::Gone,
        (_, Some(signal)) => End::Signal(signal),
        (Held::Ended(_), None) => End::Exited,
        (Held::Running, None) => End::Limit,
    }
}

pub(super) struct Request<'a> {
    pub(super) drain: bool,
    pub(super) limit: Duration,
    pub(super) shown: String,
    pub(super) program: &'a OsString,
    pub(super) arguments: &'a [OsString],
}

/// `supervised` starts the request's command in a session of its own, waits for its end up to the
/// limit or a signal recorded in `interrupt`, clears its group where [`settled`] says so, reaps it
/// and returns the tool's exit code. The caller has installed the handlers that record into
/// `interrupt` and is the command's only waiter.
pub(super) fn supervised(request: &Request<'_>, kernel: &Kernel<'_>, interrupt: &Interrupt) -> u8 {
    let name = request.program.to_string_lossy();
    if let Err(reason) = probed(kernel, PROBE) {
        (kernel.say)(format!("deadline: {reason}; {name} is not started"));
        return UNREAD;
    }
    if let Some(signal) = interrupt.recorded() {
        return by_signal(signal);
    }
    let mut command = Command::new(request.program);
    command.args(request.arguments);
    process::session(&mut command);
    let started =
        process::exec_last(&mut command, Environment::Inherited).and_then(|()| command.spawn());
    let mut child = match started {
        Ok(child) => child,
        Err(error) => {
            (kernel.say)(format!("deadline: {name} is not started: {error}"));
            return if error.kind() == io::ErrorKind::NotFound {
                127
            } else {
                126
            };
        }
    };
    let pid = child.id();
    let interrupted = || interrupt.recorded().is_some();
    let waited = process::polled(request.limit, POLL, &interrupted, || {
        Ok(Some((kernel.held)(pid)?).filter(|held| *held != Held::Running))
    });
    match settled(&|| interrupt.recorded(), waited, || (kernel.held)(pid)) {
        End::Exited => {
            let cleared = !request.drain || {
                let clearing = clear(kernel, &child, &name, &interrupted);
                let emptied = clearing != Clearing::Unsent
                    && emptied(kernel, pid, &name, true) == Emptied::Empty;
                emptied && clearing == Clearing::Complete
            };
            let code = reaped(kernel, &mut child, &name);
            code.filter(|_| cleared).unwrap_or(UNREAD)
        }
        End::Gone => {
            (kernel.say)(format!(
                "deadline: another waiter reaped {name} ({pid}); its exit is unknown"
            ));
            UNREAD
        }
        End::Signal(signal) => {
            if stopped(kernel, &mut child, &name) {
                by_signal(signal)
            } else {
                UNREAD
            }
        }
        End::Limit => {
            (kernel.say)(format!(
                "deadline: {name} passed {}; stopping it",
                request.shown
            ));
            if stopped(kernel, &mut child, &name) {
                TIMED_OUT
            } else {
                UNREAD
            }
        }
        End::Unread(error) => {
            (kernel.say)(format!(
                "deadline: the state of {name} ({pid}) cannot be read: {error}; stopping it"
            ));
            stopped(kernel, &mut child, &name);
            UNREAD
        }
    }
}

pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    let kernel = Kernel::REAL;
    // A write to standard error past the soft file size limit then returns `EFBIG`, where the
    // default action of SIGXFSZ would end the tool ahead of its stop of the command.
    if let Err(error) = process::ignore_file_size_signal() {
        let _ = crate::stream::block_file_size_signal();
        (kernel.say)(format!(
            "deadline: SIGXFSZ was not ignored: {error}; no command is started"
        ));
        return UNREAD;
    }
    let (drain, rest) = match args.split_first() {
        Some((first, rest)) if first == "--drain" => (true, rest),
        _ => (false, args),
    };
    let [text, program, arguments @ ..] = rest else {
        (kernel.say)(format!("deadline: {USAGE}"));
        return UNREAD;
    };
    let (name, shown) = (program.to_string_lossy(), text.to_string_lossy());
    let refused = |reason: &str| {
        (kernel.say)(format!("deadline: {reason}; {name} is not started"));
        UNREAD
    };
    let Some(limit) = text
        .to_str()
        .and_then(limit)
        .filter(|limit| admitted(*limit))
    else {
        return refused(&format!(
            "the limit {shown} of {name} is no count of seconds, minutes, hours or days"
        ));
    };
    if let Err(error) = process::install_handlers() {
        return refused(&format!("the signal handlers were not installed: {error}"));
    }
    if let Err(sentence) = process::refuse_ignored_sigchld() {
        return refused(&sentence);
    }
    let request = Request {
        drain,
        limit,
        shown: shown.into_owned(),
        program,
        arguments,
    };
    supervised(&request, &kernel, &INTERRUPT)
}

#[cfg(test)]
#[path = "supervise_tests.rs"]
mod tests;
