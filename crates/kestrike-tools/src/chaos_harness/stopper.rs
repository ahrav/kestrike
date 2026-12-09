//! A run stops early at its deadline or at the first of SIGTERM, SIGINT and SIGHUP. Either sends
//! SIGTERM to the campaign command that runs, and [`STOP_WAIT`] later SIGKILL to the command's
//! process group and to the command, if the command still runs. A command that ends at the SIGTERM
//! ends the stop. The run counts and kills surviving group members through its cgroups.
//!
//! The deadline bounds the campaign commands together: its clock starts at the first command. The
//! deadline and the stop wait run on [`Instant`], the monotonic clock, which stands still while the
//! host is suspended. The stopper signals a command only while the kernel holds it as an
//! unreaped child, so the command's PID identifies the command and the group it leads.
//! When the process ignores SIGCHLD, the kernel reaps
//! each command at its end; the stopper then reads the command's exit as 0, as the script does.

use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::{Duration, Instant};

use crate::environ::{self, Environ};
use crate::json::{Integer, Text};
use crate::process::{self, Held, Interrupt};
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
/// for the length of the standard library's spawn and sets the caller's action again in the
/// child's hook and in this process once the spawn has returned. The standard library waits for
/// a child whose start failed, and that wait needs the child held. A child that ends before
/// this process sets the caller's action again stays held, and its wait then reports its own
/// status where the script reads exit 0.
///
/// # Errors
///
/// `started` returns the error of the mask's read or of SIGCHLD's read or change with no child
/// started, and the standard library's error of a start that fails, a failed call of the hook
/// included. Where SIGCHLD's action cannot be set again behind a start that succeeded,
/// `started` kills the child, waits for it and returns that error.
pub(super) fn started(mut command: Command, environ: &Environ, session: bool) -> io::Result<Child> {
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
    // SAFETY: zero is a valid `sigaction`, which the query overwrites; a null new action makes
    // `sigaction` only write SIGCHLD's action into `reaping`, which outlives the call.
    let reaping = unsafe {
        let mut reaping: libc::sigaction = std::mem::zeroed();
        if libc::sigaction(libc::SIGCHLD, std::ptr::null(), &mut reaping) != 0 {
            return Err(io::Error::last_os_error());
        }
        reaping
    };
    let released =
        reaping.sa_sigaction == libc::SIG_IGN || reaping.sa_flags & libc::SA_NOCLDWAIT != 0;
    let set = |action: &libc::sigaction| {
        // SAFETY: `action` is an initialized `sigaction` that outlives the call, and a null old
        // action makes `sigaction` write nothing back. The call is async-signal-safe.
        match unsafe { libc::sigaction(libc::SIGCHLD, action, std::ptr::null_mut()) } {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    };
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
    if !released {
        return command.spawn();
    }
    // SAFETY: all-zero bytes are a valid `sigaction`: the default action, an empty mask and no
    // flags.
    let mut held: libc::sigaction = unsafe { std::mem::zeroed() };
    held.sa_sigaction = libc::SIG_DFL;
    set(&held)?;
    let spawned = command.spawn();
    match (spawned, set(&reaping)) {
        (spawned, Ok(())) => spawned,
        (Err(unstarted), Err(_)) => Err(unstarted),
        (Ok(mut child), Err(unset)) => {
            let _the_unset_action_is_the_error = child.kill().and(child.wait().map(drop));
            Err(unset)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Reach {
    Child,
    /// The process group the child leads.
    Group,
}

/// `signalled` sends `signal` to `child` or to the group it leads while the kernel holds `child`
/// as an unreaped child of this process, and returns whether it sent the signal. It asks the
/// kernel for the child first and leaves it unreaped. Behind a reap, and under an ignored
/// SIGCHLD once the child has ended, the id can name another process, and `signalled` returns
/// `Ok(false)` with zero signals sent.
///
/// The question and the signal are two calls by the child's id. With SIGCHLD at its default
/// action and this process as the child's one waiter, the child stays held between them. Under
/// an ignored SIGCHLD, `SA_NOCLDWAIT` or a second waiter, the kernel can release the id between
/// the two calls, and another child of this process that took the id reads as held.
///
/// # Errors
///
/// `signalled` propagates errors from `id_of` and `process::held`. If `kill` or `killpg` fails,
/// it returns the OS error, including `ESRCH`.
pub(super) fn signalled(child: &Child, signal: libc::c_int, reach: Reach) -> io::Result<bool> {
    let id = id_of(child)?;
    if process::held(child.id())? == Held::Gone {
        return Ok(false);
    }
    // SAFETY: `kill` and `killpg` take two integers and read no memory of the caller.
    let sent = unsafe {
        match reach {
            Reach::Child => libc::kill(id, signal),
            Reach::Group => libc::killpg(id, signal),
        }
    };
    match sent {
        0 => Ok(true),
        _ => Err(io::Error::last_os_error()),
    }
}

/// With [`Reach::Child`], `ended` targets `child` with SIGKILL. With [`Reach::Group`], it targets
/// the group and retries against `child` only if the group attempt returns an error. It then
/// waits for `child` by its id until the kernel reports its exit or the signal that ended it. A
/// status that reports a stop under a tracer makes `ended` wait again. Each signal goes through
/// [`signalled`], which targets the process or group only while the kernel still holds `child`.
///
/// After a group error, `ended` waits if the child attempt returns `Ok(_)` or `ESRCH`. If
/// `waitpid` reports termination or `ECHILD`, `ended` returns the group attempt's result.
///
/// # Errors
///
/// If the child signal attempt returns an error other than `ESRCH`, `ended` returns that error
/// before waiting. Waiting for an unsignalled child can block indefinitely. `ended` retries
/// interrupted waits and returns any other `waitpid` error than `ECHILD`.
pub(super) fn ended(child: &Child, reach: Reach) -> io::Result<()> {
    let id = id_of(child)?;
    let group = match reach {
        Reach::Group => signalled(child, libc::SIGKILL, Reach::Group).map(drop),
        Reach::Child => Ok(()),
    };
    if reach == Reach::Child || group.is_err() {
        match signalled(child, libc::SIGKILL, Reach::Child) {
            Ok(_) => {}
            Err(error) if error.raw_os_error() == Some(libc::ESRCH) => {}
            Err(error) => return Err(error),
        }
    }
    loop {
        let mut status = 0;
        // SAFETY: `status` is writable storage for one integer and outlives the call.
        let reaped = unsafe { libc::waitpid(id, &mut status, 0) };
        if reaped == id && (libc::WIFEXITED(status) || libc::WIFSIGNALED(status)) {
            return group;
        }
        let error = io::Error::last_os_error();
        if reaped < 0 && reaped_elsewhere(&error) {
            return group;
        }
        if reaped < 0 && error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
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
    fn terminate(&mut self, child: &Child) -> io::Result<()> {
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
    fn kill(child: &Child) -> io::Result<()> {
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
    /// is `argv[1]` when present and empty otherwise. `run` returns `None` if it observes a stop
    /// before spawning the command.
    ///
    /// The caller must be the sole waiter of the command. When a wait finds no child, as under
    /// an ignored SIGCHLD or a SIGCHLD action with `SA_NOCLDWAIT`, `run` returns the exit 0.
    ///
    /// # Errors
    ///
    /// `run` returns `cannot start <word>: <error>` for a capture file it cannot create and a
    /// start that fails, the error naming the file or the program. An empty
    /// `argv` is a system fault, and a deadline too large for a float is the fault `OverflowError`.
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
        let word = argv
            .get(1)
            .map_or_else(Text::new, |word| Text::from_os(word));
        let unstarted =
            |fault: Fault| RunError::new(text!("cannot start ", word, ": ", fault.words()));
        let Some((program, arguments)) = argv.split_first() else {
            return Err(io::Error::from(io::ErrorKind::InvalidInput).into());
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
        let mut command = Command::new(program);
        command.args(arguments).current_dir(cwd);
        command.stdin(Stdio::null()).stdout(stdout).stderr(stderr);
        let spawned = environ::check(environ).and_then(|()| started(command, environ, true));
        let mut child = at(spawned, Path::new(program)).map_err(unstarted)?;
        let exit = match self.followed(&mut child) {
            Ok(exit) => exit,
            Err(error) => {
                let _waited_for_either_way = Self::kill(&child);
                return Err(Fault::Os(match child.wait() {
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
    fn followed(&mut self, child: &mut Child) -> io::Result<i32> {
        let blocked = Blocked::new()?;
        let mut seen = self.interrupt.deliveries();
        let mut owed = usize::from(seen > 0);
        let mut pause = process::FIRST_PAUSE;
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    if status.stopped_signal().is_some() {
                        ended(child, Reach::Group)?;
                    }
                    return Ok(crate::python::returncode(status));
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

#[cfg(test)]
#[path = "stopper_tests.rs"]
mod tests;
