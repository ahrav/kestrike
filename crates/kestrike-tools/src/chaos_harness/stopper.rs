//! A run stops early at its deadline or at the first of SIGTERM, SIGINT and SIGHUP. Either sends
//! SIGTERM to the campaign command that runs, and [`STOP_WAIT`] later SIGKILL to the command's
//! process group and to the command, if the command still runs. A command that ends at the SIGTERM
//! ends the stop. The run counts and kills surviving group members through its cgroups.
//!
//! The deadline bounds the campaign commands together: its clock starts at the first command. The
//! deadline and the stop wait run on [`Instant`], the monotonic clock, which stands still while the
//! host is suspended. [`started`] opens a process descriptor on each command while the kernel holds
//! the command as an unreaped child, and a signal for the command goes through that descriptor,
//! so it reaches the command alone. A signal for the command's group goes by the command's id
//! while the kernel holds the command unreaped.
//! When the process ignores SIGCHLD, the kernel reaps
//! each command at its end; the stopper then reads the command's exit as 0, as the script does.

use std::cell::Cell;
use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd as _, OwnedFd};
use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::{Duration, Instant};

use crate::environ::{self, Environ};
use crate::json::{Integer, Text};
use crate::process::{self, Held, Interrupt};
use crate::python;
use crate::text::text;

use super::files::{RunError, at, create_new};
use super::sweep::Fault;

/// The time from the SIGTERM of a stopped campaign command to its SIGKILL.
pub const STOP_WAIT: Duration = Duration::from_secs(120);
/// The script's `POLL_S`, which the run record names. [`Stopper::run`] looks at a running command at
/// pauses of at most [`process::POLL`].
pub const POLL: Duration = Duration::from_millis(500);

/// The number of the last stop signal a handler of [`record_last`] received, 0 before the first.
static LAST: AtomicI32 = AtomicI32::new(0);

/// `record_last` adds to each of SIGINT, SIGTERM and SIGHUP that has a handler an action that
/// stores the signal's number in [`LAST`]. A run calls it once, behind
/// `process::install_handlers`, from its only thread.
///
/// # Errors
///
/// Reading a disposition or adding an action fails.
pub(super) fn record_last() -> io::Result<()> {
    for signal in process::SIGNALS {
        // SAFETY: zero is a valid value of `current`, and the query writes the disposition into it.
        let handler = unsafe {
            let mut current: libc::sigaction = std::mem::zeroed();
            if libc::sigaction(signal, std::ptr::null(), &mut current) != 0 {
                return Err(io::Error::last_os_error());
            }
            current.sa_sigaction
        };
        if handler == libc::SIG_IGN || handler == libc::SIG_DFL {
            continue;
        }
        // SAFETY: the action stores one integer in an atomic of a static, which takes no lock and
        // allocates nothing, so the action is async-signal-safe.
        unsafe { signal_hook::low_level::register(signal, move || store_last(signal)) }?;
    }
    Ok(())
}

fn store_last(signal: i32) {
    LAST.store(signal, Ordering::SeqCst);
}

fn action() -> io::Result<libc::sigaction> {
    // SAFETY: zero is a valid `sigaction`, which the query overwrites; a null new action makes
    // `sigaction` only write SIGCHLD's action into `current`, which outlives the call.
    unsafe {
        let mut current: libc::sigaction = std::mem::zeroed();
        if libc::sigaction(libc::SIGCHLD, std::ptr::null(), &mut current) != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(current)
    }
}

/// `set` makes `action` the process's action for SIGCHLD. The call is async-signal-safe.
fn set(action: &libc::sigaction) -> io::Result<()> {
    // SAFETY: `action` is an initialized `sigaction` that outlives the call, and a null old
    // action makes `sigaction` write nothing back.
    match unsafe { libc::sigaction(libc::SIGCHLD, action, std::ptr::null_mut()) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Under an `action` of SIGCHLD that `releases`, the kernel reaps each child at its end: the
/// action ignores the signal or carries `SA_NOCLDWAIT`.
fn releases(action: &libc::sigaction) -> bool {
    action.sa_sigaction == libc::SIG_IGN || action.sa_flags & libc::SA_NOCLDWAIT != 0
}

/// `holding` gives the default action with an empty mask and no flags, under which the kernel
/// holds each child that ends until a wait reaps it.
fn holding() -> libc::sigaction {
    // SAFETY: all-zero bytes are a valid `sigaction`.
    let mut held: libc::sigaction = unsafe { std::mem::zeroed() };
    held.sa_sigaction = libc::SIG_DFL;
    held
}

/// `sent_through` sends `signal` with `pidfd_send_signal` to the process that `descriptor`, a
/// process descriptor, names, whatever process its id names by then.
///
/// # Errors
///
/// The `pidfd_send_signal` error, including `ESRCH` after the process is reaped.
fn sent_through(descriptor: &OwnedFd, signal: libc::c_int) -> io::Result<()> {
    let zero = libc::c_long::from(0_i32);
    // SAFETY: `pidfd_send_signal` takes the descriptor, the signal and the flag word by value
    // and a zero word in the place of its `siginfo_t` pointer, which it reads as absent.
    // `descriptor` stays open across the call. The arguments are six long words, of which the
    // kernel's `pidfd_send_signal` reads the first four.
    let sent = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            libc::c_long::from(descriptor.as_raw_fd()),
            libc::c_long::from(signal),
            zero,
            zero,
            zero,
            zero,
        )
    };
    match sent {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// A command that [`started`] gave, with the process descriptor that `started` opened on it
/// while the kernel held it as an unreaped child of this process. The descriptor names that
/// command whatever process its id names later.
#[derive(Debug)]
pub(super) struct Started {
    child: Child,
    descriptor: OwnedFd,
    /// The command ended while this module held SIGCHLD at its default action in the place of
    /// a releasing action, so the kernel keeps its status for a wait.
    kept: Cell<bool>,
}

impl Started {
    pub(super) fn child(&mut self) -> &mut Child {
        &mut self.child
    }

    /// `exit` gives the exit the script reads for the `status` a wait reported. It returns 0
    /// when `kept` is set and `status.stopped_signal()` is `None`, the script's result for a
    /// child the kernel reaped under a releasing SIGCHLD action: [`started`] and the group
    /// signal of [`signalled`] each hold SIGCHLD at its default action for a time, and a command
    /// that ended in that time left a status the script's wait would not find. Every other
    /// status gives its exit code or the negated number of its signal, so a command a tracer
    /// holds past such a time gives its own status, as it does to the script. A traced command
    /// that ends inside such a time reads as 0.
    pub(super) fn exit(&self, status: ExitStatus) -> i32 {
        if self.kept.get() && status.stopped_signal().is_none() {
            return 0;
        }
        python::returncode(status)
    }

    /// `noted` sets `kept` where the kernel holds the command ended and unreaped. [`started`]
    /// calls `noted` after restoring a releasing SIGCHLD action. [`signalled`] calls `noted`
    /// after attempting that restoration, even if restoration fails.
    ///
    /// # Errors
    ///
    /// The error of [`Started::state`].
    fn noted(&self) -> io::Result<()> {
        if matches!(self.state()?, Held::Ended(_)) {
            self.kept.set(true);
        }
        Ok(())
    }

    /// `state` asks the kernel for the command through its descriptor and leaves it unreaped.
    /// `state` returns [`Held::Gone`] when `waitid` reports `ECHILD`, including after this
    /// process reaps the command.
    ///
    /// # Errors
    ///
    /// `waitid` fails with an error other than `ECHILD` or `EINTR`.
    fn state(&self) -> io::Result<Held> {
        let id = libc::id_t::try_from(self.descriptor.as_raw_fd()).map_err(io::Error::other)?;
        loop {
            match process::answered(libc::P_PIDFD, id, libc::WNOHANG) {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                answer => return answer,
            }
        }
    }
}

fn undone(mut started: Started, session: bool, error: io::Error) -> io::Error {
    if session {
        let _the_setup_error_is_returned = signalled(&started, libc::SIGKILL, Reach::Group);
    }
    let _the_setup_error_is_returned = sent_through(&started.descriptor, libc::SIGKILL);
    let _waited_for_either_way = started.child.wait();
    error
}

/// `started` starts `command` through the standard library with the variables of `environ` alone,
/// the first of each name. The standard library searches the child's `PATH` for a program named
/// without a `/`, sets SIGPIPE to its default action and passes the descriptors 0, 1 and 2 with
/// each descriptor that stands inheritable in this process.
///
/// With `session` the child leads a session of its own, the script's `start_new_session`, and
/// each stop signal this process catches is at its default action. SIGXFSZ, which the tool roots
/// ignore, is at its default action. The child starts with the signal mask of the thread that
/// calls `started`, the mask a child of the script starts with. The caller sets the program, the
/// arguments, the working directory and the standard streams of `command`.
///
/// Where SIGCHLD is ignored or carries `SA_NOCLDWAIT`, `started` holds it at its default action
/// during `spawn` and `process::pidfd`, and restores the caller's action in the child's
/// `pre_exec` hook and in the parent after `process::pidfd` returns. The standard
/// library waits for a child whose start failed, and that wait needs the child held. A child
/// that exits before the parent restores the caller's action remains waitable, and
/// [`Started::exit`] gives exit 0 for the status its wait reports, the script's result.
///
/// After `spawn` succeeds, `started` passes `child.id()` to `process::pidfd` while the kernel
/// holds the child unreaped, so the descriptor names the child. The caller is the child's one
/// waiter.
///
/// # Errors
///
/// `started` returns the error of the mask's read or of SIGCHLD's read or change with no child
/// started, and the standard library's error of a start that fails, a failed call of the hook
/// included. If `process::pidfd` fails, or after a successful `spawn` the parent fails to restore
/// the SIGCHLD action or to check the child's state, `started` attempts SIGKILL on the group of a
/// session leader and on the child, and waits for the child even if a send fails. `started`
/// returns the first of those three errors.
///
/// `process::pidfd` calls `pidfd_open` (Linux 5.3). A signal for the child calls
/// `pidfd_send_signal` (Linux 5.1), and the state check calls `waitid` with `P_PIDFD`
/// (Linux 5.4).
pub(super) fn started(
    mut command: Command,
    environ: &Environ,
    session: bool,
) -> io::Result<Started> {
    command.env_clear();
    environ::give(&mut command, environ);
    // SAFETY: all-zero bytes are a valid `sigset_t`; with a null new set, `pthread_sigmask` only
    // writes the calling thread's mask into `inherited`, which outlives the call.
    let inherited = unsafe {
        let mut inherited: libc::sigset_t = std::mem::zeroed();
        match libc::pthread_sigmask(libc::SIG_SETMASK, std::ptr::null(), &mut inherited) {
            0 => inherited,
            status => return Err(io::Error::from_raw_os_error(status)),
        }
    };
    let reaping = action()?;
    let released = releases(&reaping);
    // SAFETY: the hook runs in the forked child before `exec`. It calls `setsid`, `sigaction`,
    // `signal` and `sigprocmask`, each async-signal-safe by its contract, and reads `errno` on
    // a failure. Zero is a valid `sigaction`, which the query overwrites. The closure owns the
    // initialized signal set and SIGCHLD's action.
    unsafe {
        command.pre_exec(move || {
            if released {
                set(&reaping)?;
            }
            if session {
                if libc::setsid() == -1 {
                    return Err(io::Error::last_os_error());
                }
                for signal in process::SIGNALS {
                    let mut current: libc::sigaction = std::mem::zeroed();
                    if libc::sigaction(signal, std::ptr::null(), &mut current) != 0 {
                        return Err(io::Error::last_os_error());
                    }
                    let caught = current.sa_sigaction != libc::SIG_IGN
                        && current.sa_sigaction != libc::SIG_DFL;
                    if caught && libc::signal(signal, libc::SIG_DFL) == libc::SIG_ERR {
                        return Err(io::Error::last_os_error());
                    }
                }
            }
            if libc::signal(libc::SIGXFSZ, libc::SIG_DFL) == libc::SIG_ERR {
                return Err(io::Error::last_os_error());
            }
            if libc::sigprocmask(libc::SIG_SETMASK, &inherited, std::ptr::null_mut()) != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    if released {
        set(&holding())?;
    }
    let opened = command.spawn().and_then(|mut child| {
        match process::pidfd(child.id()) {
            Ok(descriptor) => Ok(Started {
                child,
                descriptor,
                kept: Cell::new(false),
            }),
            Err(unopened) => {
                // The kernel holds the child unreaped, so its id names it and the group it
                // leads for these signals.
                if let (true, Ok(id)) = (session, id_of(&child)) {
                    // SAFETY: `killpg` takes two integers and reads no memory of the caller.
                    let _the_open_is_the_error = unsafe { libc::killpg(id, libc::SIGKILL) };
                }
                let _the_open_is_the_error = child.kill();
                let _waited_for_either_way = child.wait();
                Err(unopened)
            }
        }
    });
    if !released {
        return opened;
    }
    let started = match (opened, set(&reaping)) {
        (Ok(started), Ok(())) => started,
        (Err(unstarted), _) => return Err(unstarted),
        (Ok(started), Err(unset)) => return Err(undone(started, session, unset)),
    };
    match started.noted() {
        Ok(()) => Ok(started),
        Err(unread) => Err(undone(started, session, unread)),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Reach {
    Child,
    /// The process group the child leads.
    Group,
}

/// `signalled` sends `signal` to the command of `started` or to the group it leads, and returns
/// whether it sent the signal.
///
/// [`Reach::Child`] sends through the command's process descriptor, which names the command
/// even after PID reuse. Once the kernel reaps the command, `pidfd_send_signal` reports `ESRCH`,
/// and `signalled` returns `Ok(false)`.
///
/// [`Reach::Group`] checks the command's state through its process descriptor, leaves the
/// command unreaped, and calls `killpg` with the command's PID as the group ID if the command is
/// running or ended and unreaped. Where SIGCHLD's action [`releases`] a child at its end,
/// `signalled` holds SIGCHLD at its default action from the state check through `killpg`, then
/// restores the original action. A command that exits after the check remains unreaped, so its
/// PID still identifies its group at the signal. A command the kernel has reaped gives
/// `Ok(false)` with zero signals sent. The caller is the command's one waiter.
///
/// # Errors
///
/// `signalled` propagates `pidfd_send_signal` errors other than `ESRCH` and errors from reading
/// or changing the SIGCHLD action, checking the command's state, or calling `killpg` (including
/// `ESRCH`). A state-check or `killpg` error takes precedence over a SIGCHLD restoration error.
pub(super) fn signalled(started: &Started, signal: libc::c_int, reach: Reach) -> io::Result<bool> {
    if reach == Reach::Child {
        return match sent_through(&started.descriptor, signal) {
            Ok(()) => Ok(true),
            Err(error) if error.raw_os_error() == Some(libc::ESRCH) => Ok(false),
            Err(error) => Err(error),
        };
    }
    let id = id_of(&started.child)?;
    let found = action()?;
    let released = releases(&found);
    if released {
        set(&holding())?;
    }
    let sent = started.state().and_then(|state| match state {
        Held::Gone => Ok(false),
        // SAFETY: `killpg` takes two integers and reads no memory of the caller.
        Held::Running | Held::Ended(_) => match unsafe { libc::killpg(id, signal) } {
            0 => Ok(true),
            _ => Err(io::Error::last_os_error()),
        },
    });
    let restored = if released { set(&found) } else { Ok(()) };
    let noted = if released { started.noted() } else { Ok(()) };
    sent.and_then(|sent| restored.and(noted).map(|()| sent))
}

/// With [`Reach::Child`], `ended` targets the command with SIGKILL. With [`Reach::Group`], it
/// targets the group and retries against the command only if the group attempt returns an
/// error. It then waits for the command by its id until the kernel reports its exit or the
/// signal that ended it, whatever the signals returned. A status that reports a stop under a
/// tracer makes `ended` wait again. Each signal goes through [`signalled`].
///
/// # Errors
///
/// Behind the wait, `ended` returns the first error of the group attempt, the command attempt
/// and the wait. Waiting for an unsignalled command can block indefinitely. `ended` retries
/// interrupted waits and counts `ECHILD` from `waitpid` as a reaped command.
pub(super) fn ended(started: &Started, reach: Reach) -> io::Result<()> {
    let id = id_of(&started.child)?;
    let group = match reach {
        Reach::Group => signalled(started, libc::SIGKILL, Reach::Group).map(drop),
        Reach::Child => Ok(()),
    };
    let own = if reach == Reach::Child || group.is_err() {
        signalled(started, libc::SIGKILL, Reach::Child).map(drop)
    } else {
        Ok(())
    };
    let waited = loop {
        let mut status = 0;
        // SAFETY: `status` is writable storage for one integer and outlives the call.
        let reaped = unsafe { libc::waitpid(id, &mut status, 0) };
        if reaped == id && (libc::WIFEXITED(status) || libc::WIFSIGNALED(status)) {
            break Ok(());
        }
        let error = io::Error::last_os_error();
        if reaped < 0 && reaped_elsewhere(&error) {
            break Ok(());
        }
        if reaped < 0 && error.kind() != io::ErrorKind::Interrupted {
            break Err(error);
        }
    };
    group.and(own).and(waited)
}

/// `Stopper` stops the campaign commands of one run at the run's deadline and at a stop signal
/// recorded in `interrupt`. It starts no command once the run has stopped, and it holds each command
/// unreaped while it signals it.
pub struct Stopper<'a> {
    interrupt: &'a Interrupt,
    deadline_s: Integer,
    stop_wait: Duration,
    deadline: Option<Instant>,
    kill_at: Option<Instant>,
    deadline_fired: bool,
}

fn id_of(child: &Child) -> io::Result<libc::pid_t> {
    libc::pid_t::try_from(child.id()).map_err(io::Error::other)
}

/// `reaped_elsewhere` holds for the error of a wait that found no child: the kernel reaped the
/// child at its end, as it does under an ignored SIGCHLD, or another waiter did.
pub(super) fn reaped_elsewhere(error: &io::Error) -> bool {
    error.raw_os_error() == Some(libc::ECHILD)
}

/// While a `Blocked` stands, the calling thread blocks SIGINT, SIGTERM and SIGHUP outside
/// [`Blocked::pause`]. A pending stop signal interrupts the pause if the previous mask permits
/// delivery and a handler runs.
struct Blocked {
    previous: libc::sigset_t,
}

impl Blocked {
    fn new() -> io::Result<Self> {
        let handled = process::handled_set();
        // SAFETY: all-zero bytes are a valid `sigset_t`, which `pthread_sigmask` overwrites with
        // the mask it held; `handled` is an initialized set, and both outlive the call.
        let (status, previous) = unsafe {
            let mut previous: libc::sigset_t = std::mem::zeroed();
            let status = libc::pthread_sigmask(libc::SIG_BLOCK, &handled, &mut previous);
            (status, previous)
        };
        match status {
            0 => Ok(Self { previous }),
            status => Err(io::Error::from_raw_os_error(status)),
        }
    }

    /// `pause` sleeps for `pause` under the mask the thread held before this `Blocked`, and
    /// returns early when a signal's handler has run.
    ///
    /// # Errors
    ///
    /// `pause` returns `Ok(())` on `EINTR` and propagates other `ppoll` errors.
    fn pause(&self, pause: Duration) -> io::Result<()> {
        // SAFETY: all-zero bytes are a valid `timespec`, padding included.
        let mut time: libc::timespec = unsafe { std::mem::zeroed() };
        time.tv_sec = libc::time_t::try_from(pause.as_secs()).unwrap_or(libc::time_t::MAX);
        time.tv_nsec = i32::try_from(pause.subsec_nanos())
            .unwrap_or(i32::MAX)
            .into();
        // SAFETY: `ppoll` with no descriptors reads `time` and `previous`, an initialized set,
        // which both outlive the call.
        if unsafe { libc::ppoll(std::ptr::null_mut(), 0, &time, &self.previous) } >= 0 {
            return Ok(());
        }
        match io::Error::last_os_error() {
            error if error.kind() == io::ErrorKind::Interrupted => Ok(()),
            error => Err(error),
        }
    }
}

impl Drop for Blocked {
    fn drop(&mut self) {
        let _ = process::mask(libc::SIG_SETMASK, &self.previous);
    }
}

impl<'a> Stopper<'a> {
    pub fn new(interrupt: &'a Interrupt, deadline_s: &Integer) -> Self {
        Self::within(interrupt, deadline_s, STOP_WAIT)
    }

    pub(super) fn within(
        interrupt: &'a Interrupt,
        deadline_s: &Integer,
        stop_wait: Duration,
    ) -> Self {
        Self {
            interrupt,
            deadline_s: deadline_s.clone(),
            stop_wait,
            deadline: None,
            kill_at: None,
            deadline_fired: false,
        }
    }

    pub fn signal(&self) -> Option<i32> {
        let last = LAST.load(Ordering::SeqCst);
        let recorded = self.interrupt.recorded()?;
        Some(if last == 0 { recorded } else { last })
    }

    pub fn deadline_fired(&self) -> bool {
        self.deadline_fired
    }

    pub fn stopped(&self) -> bool {
        self.signal().is_some() || self.deadline_fired
    }

    /// `late` returns whether the deadline has fired. The first call that finds the deadline passed
    /// fires it, unless a stop signal already stands: a run a signal stopped keeps the signal as
    /// its one cause.
    pub fn late(&mut self) -> bool {
        let passed = self
            .deadline
            .is_some_and(|deadline| Instant::now() >= deadline);
        if !self.stopped() && passed {
            self.deadline_fired = true;
        }
        self.deadline_fired
    }

    pub fn reason(&self) -> Option<String> {
        if let Some(signal) = self.signal() {
            return Some(format!("run_scenario: stopped by signal {signal}"));
        }
        let seconds = &self.deadline_s;
        let passed = format!("run_scenario: the run passed its deadline of {seconds} s");
        self.deadline_fired.then_some(passed)
    }

    /// While `kill_at` is `None`, `terminate` tries to schedule SIGKILL for `stop_wait` from now.
    /// Clock overflow leaves `kill_at` unset. Each call attempts SIGTERM through [`signalled`] and
    /// treats `ESRCH` as success.
    fn terminate(&mut self, child: &Started) -> io::Result<()> {
        if self.kill_at.is_none() {
            self.kill_at = Instant::now().checked_add(self.stop_wait);
        }
        match signalled(child, libc::SIGTERM, Reach::Child) {
            Err(error) if error.raw_os_error() != Some(libc::ESRCH) => Err(error),
            _ => Ok(()),
        }
    }

    /// `kill` attempts SIGKILL on the group `child` leads and then on `child`, each through
    /// [`signalled`], and returns the first error of the two that is not `ESRCH`.
    fn kill(child: &Started) -> io::Result<()> {
        let group = signalled(child, libc::SIGKILL, Reach::Group);
        let own = signalled(child, libc::SIGKILL, Reach::Child);
        for attempt in [group, own] {
            match attempt {
                Err(error) if error.raw_os_error() != Some(libc::ESRCH) => return Err(error),
                _ => {}
            }
        }
        Ok(())
    }

    /// `run` runs one campaign command to its end in a session of its own, with standard input on
    /// the null device and its output in the new files `out` and `err`, and returns its exit,
    /// negative for a signal. `argv` holds the program and its arguments, and `<word>` in an error
    /// is `argv[1]`. `run` returns `None` if it observes a stop before spawning the command.
    ///
    /// The caller must be the sole waiter of the command. When a wait finds no child, as under
    /// an ignored SIGCHLD or a SIGCHLD action with `SA_NOCLDWAIT`, `run` returns 0.
    /// For a command started under such an action, [`Started::exit`] returns 0 when
    /// `status.stopped_signal()` is `None`; otherwise it returns `python::returncode(status)`.
    ///
    /// # Errors
    ///
    /// `run` returns `cannot start <word>: <error>` for a capture file it cannot create and a
    /// start that fails, the error naming the file or the program. With an `argv` of one word,
    /// either failure produces `IndexError` because the script reads `argv[1]` to format the
    /// error. With empty `argv`, `run` returns `IndexError` if capture file creation fails
    /// or if the second stop check permits spawning and the script's start reads `argv[0]`.
    /// A deadline too large for a float is the fault `OverflowError`.
    /// When `followed` returns an error, `run` attempts SIGKILL on the group and on `child`, waits
    /// for `child` regardless of either result, and returns the `followed` error as a
    /// system fault, or the wait's error where the wait fails other than with `ECHILD`.
    pub fn run(
        &mut self,
        argv: &[OsString],
        environ: &Environ,
        cwd: &Path,
        out: &Path,
        err: &Path,
    ) -> Result<Option<i32>, Fault> {
        self.late();
        if self.stopped() {
            return Ok(None);
        }
        let word = argv.get(1).map(|word| Text::from_os(word));
        let unstarted = |fault: Fault| match &word {
            Some(word) => Fault::Run(RunError::new(text!(
                "cannot start ",
                word,
                ": ",
                fault.words()
            ))),
            None => out_of_range(),
        };
        if self.deadline.is_none() {
            let shown = self.deadline_s.to_string();
            if shown.parse::<f64>().is_ok_and(f64::is_infinite) {
                let words = Text::from("int too large to convert to float");
                return Err(Fault::Shape("OverflowError", words));
            }
            let limit = match shown.parse() {
                Ok(seconds) => Some(Duration::from_secs(seconds)),
                Err(_) if self.deadline_s < Integer::from(0_u64) => Some(Duration::ZERO),
                Err(_) => None,
            };
            self.deadline = limit.and_then(|limit| Instant::now().checked_add(limit));
        }
        let stdout = at(create_log(out), out).map_err(unstarted)?;
        let stderr = at(create_log(err), err).map_err(unstarted)?;
        self.late();
        if self.stopped() {
            return Ok(None);
        }
        let Some((program, arguments)) = argv.split_first() else {
            return Err(out_of_range());
        };
        let mut command = Command::new(program);
        command.args(arguments).current_dir(cwd);
        command.stdin(Stdio::null()).stdout(stdout).stderr(stderr);
        let spawned = environ::check(environ).and_then(|()| started(command, environ, true));
        let mut child = at(spawned, Path::new(program)).map_err(unstarted)?;
        let exit = match self.followed(&mut child) {
            Ok(exit) => exit,
            Err(error) => {
                let _waited_for_either_way = Self::kill(&child);
                return Err(Fault::Os(match child.child().wait() {
                    Ok(_) => error,
                    Err(gone) if reaped_elsewhere(&gone) => error,
                    Err(unwaited) => unwaited,
                }));
            }
        };
        self.late();
        Ok(Some(exit))
    }

    /// `followed` polls `child` until its exit, at pauses of at most [`process::POLL`] that a
    /// stop signal's delivery ends, and returns the exit, negative for a signal and 0 where the
    /// wait finds no child. A wait that reports a stop under a tracer gives the negated number of
    /// the stop's signal, the script's exit for it, once [`ended`] has killed the command's group
    /// and either reaped the command or found it already reaped. A positive initial
    /// `interrupt.deliveries()` count queues one SIGTERM.
    /// Each poll that finds `child` running attempts any queued SIGTERM plus one per delivery
    /// counted since the previous sample. `followed` also attempts SIGTERM when it
    /// detects the deadline before escalation begins. On each poll that finds `child` still
    /// running and `kill_at` at or before the sampled time, `followed` attempts SIGKILL. A
    /// failed attempt leaves `kill_at` unchanged.
    ///
    /// # Errors
    ///
    /// `followed` returns the error of the mask's change, of a wait other than `ECHILD`, of a
    /// SIGTERM other than `ESRCH`, of a pause and of [`ended`] behind a stop under a tracer.
    fn followed(&mut self, child: &mut Started) -> io::Result<i32> {
        let blocked = Blocked::new()?;
        let mut seen = self.interrupt.deliveries();
        let mut owed = usize::from(seen > 0);
        let mut pause = process::FIRST_PAUSE;
        loop {
            match child.child().try_wait() {
                Ok(Some(status)) => {
                    if status.stopped_signal().is_some() {
                        ended(child, Reach::Group)?;
                    }
                    return Ok(child.exit(status));
                }
                Ok(None) => {}
                Err(error) if reaped_elsewhere(&error) => return Ok(0),
                Err(error) => return Err(error),
            }
            let now = Instant::now();
            let deliveries = self.interrupt.deliveries();
            owed = owed.saturating_add(deliveries.saturating_sub(seen));
            seen = deliveries;
            for _ in 0..std::mem::take(&mut owed) {
                self.terminate(child)?;
            }
            if self.kill_at.is_none() && self.late() {
                self.terminate(child)?;
            } else if self.kill_at.is_some_and(|kill_at| now >= kill_at) {
                let _sent_again_at_the_next_poll = Self::kill(child);
            }
            let until = self.kill_at.or(self.deadline);
            let left = until.map_or(process::POLL, |until| until.saturating_duration_since(now));
            blocked.pause(pause.min(left.max(Duration::from_millis(10))))?;
            pause = (pause * 2).min(process::POLL);
        }
    }
}

/// `create_log` creates the file of mode 0600 that takes one output stream of a command.
fn create_log(path: &Path) -> io::Result<File> {
    create_new(path, 0o600)
}

/// `out_of_range` represents the script's `IndexError` for an out-of-range `argv` index.
fn out_of_range() -> Fault {
    Fault::Shape("IndexError", Text::from("list index out of range"))
}

#[cfg(test)]
#[path = "stopper_tests.rs"]
mod tests;
