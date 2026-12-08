//! A run stops early at its deadline or at the first of SIGTERM, SIGINT and SIGHUP. Either sends
//! SIGTERM to the campaign command that runs, and [`STOP_WAIT`] later SIGKILL to the command's
//! process group and to the command, if the command still runs. A command that ends at the SIGTERM
//! ends the stop. The run counts and kills surviving group members through its cgroups.
//!
//! The deadline bounds the campaign commands together: its clock starts at the first command. The
//! deadline and the stop wait run on [`Instant`], the monotonic clock, which stands still while the
//! host is suspended. The stopper holds each command unreaped while it signals it, so the command's
//! PID identifies the command and the group it leads.

use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::{Duration, Instant};

use crate::environ::{self, Environ};
use crate::json::{Integer, Text};
use crate::process::{self, Environment, Interrupt};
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

/// `close_inherited` makes the child close every descriptor above 2 at its `execve`, so the
/// child starts with the three standard streams alone.
pub(super) fn close_inherited(command: &mut Command) {
    const FIRST: libc::c_uint = 3;
    // SAFETY: the hook runs in the forked child before `exec` and makes one `close_range` system
    // call with three integers, which is async-signal-safe and reads no memory of the caller; the
    // error path reads `errno` alone.
    unsafe {
        command.pre_exec(|| {
            let flags = libc::CLOSE_RANGE_CLOEXEC;
            match libc::syscall(libc::SYS_close_range, FIRST, libc::c_uint::MAX, flags) {
                0 => Ok(()),
                _ => Err(io::Error::last_os_error()),
            }
        });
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

fn sent(result: libc::c_int) -> io::Result<()> {
    match result {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

fn id_of(child: &Child) -> io::Result<libc::pid_t> {
    libc::pid_t::try_from(child.id()).map_err(io::Error::other)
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
    /// Clock overflow leaves `kill_at` unset. Each call attempts SIGTERM and treats `ESRCH` as
    /// success.
    fn terminate(&mut self, child: &Child) -> io::Result<()> {
        if self.kill_at.is_none() {
            self.kill_at = Instant::now().checked_add(self.stop_wait);
        }
        // SAFETY: `kill` takes two integers and reads no memory of the caller.
        match sent(unsafe { libc::kill(id_of(child)?, libc::SIGTERM) }) {
            Err(error) if error.raw_os_error() != Some(libc::ESRCH) => Err(error),
            _ => Ok(()),
        }
    }

    /// `kill` sends SIGKILL to the group `child` leads and to `child`, and returns the error of the
    /// signal to `child`.
    fn kill(child: &mut Child) -> io::Result<()> {
        // SAFETY: `killpg` takes two integers and reads no memory of the caller.
        let _ = id_of(child).and_then(|id| sent(unsafe { libc::killpg(id, libc::SIGKILL) }));
        child.kill()
    }

    /// `run` runs one campaign command to its end in a session of its own, with standard input on
    /// the null device and its output in the new files `out` and `err`, and returns its exit,
    /// negative for a signal. `argv` holds the program and its arguments, and `<word>` in an error
    /// is `argv[1]` when present and empty otherwise. `run` returns `None` if it observes a stop
    /// before spawning the command.
    ///
    /// The caller must be the sole waiter of the command, and SIGCHLD must keep its default
    /// disposition or a handler, with `SA_NOCLDWAIT` clear, while `run` runs.
    ///
    /// # Errors
    ///
    /// `run` returns `cannot start <word>: <error>` for an ignored SIGCHLD, a capture file it
    /// cannot create and a start that fails, the error naming the file or the program. An empty
    /// `argv` is a system fault, and a deadline too large for a float is the fault `OverflowError`.
    /// When `followed` returns an error, `run` returns it as a system fault; unless the error is
    /// `ECHILD`, `run` first attempts SIGKILL on the group and on `child` and then calls
    /// `child.wait()`.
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
        process::refuse_ignored_sigchld()
            .map_err(|refusal| RunError::new(text!("cannot start ", word, ": ", refusal)))?;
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
        command.args(arguments).env_clear().current_dir(cwd);
        command.stdin(Stdio::null()).stdout(stdout).stderr(stderr);
        environ::give(&mut command, environ);
        process::session(&mut command);
        close_inherited(&mut command);
        let started = environ::check(environ)
            .and_then(|()| process::exec_last(&mut command, Environment::Cleared))
            .and_then(|()| command.spawn());
        drop(command);
        let mut child = at(started, Path::new(program)).map_err(unstarted)?;
        let status = match self.followed(&mut child) {
            Ok(status) => status,
            Err(error) => {
                if error.raw_os_error() != Some(libc::ECHILD) {
                    let _ = Self::kill(&mut child);
                    let _ = child.wait();
                }
                return Err(Fault::Os(error));
            }
        };
        self.late();
        Ok(Some(process::exit_code(status)))
    }

    /// `followed` polls `child` until exit, at pauses of at most [`process::POLL`]. It sends one
    /// SIGTERM when a poll observes an increase in `deliveries` or detects the deadline before
    /// escalation begins.
    /// On each poll that finds `child` still running and `kill_at` at or before the sampled time,
    /// `followed` attempts SIGKILL.
    fn followed(&mut self, child: &mut Child) -> io::Result<std::process::ExitStatus> {
        let mut seen = 0;
        let mut pause = process::FIRST_PAUSE;
        loop {
            if let Some(status) = child.try_wait()? {
                return Ok(status);
            }
            let now = Instant::now();
            let deliveries = self.interrupt.deliveries();
            if deliveries > seen {
                seen = deliveries;
                self.terminate(child)?;
            }
            if self.kill_at.is_none() && self.late() {
                self.terminate(child)?;
            } else if self.kill_at.is_some_and(|kill_at| now >= kill_at) {
                let _ = Self::kill(child);
            }
            let until = self.kill_at.or(self.deadline);
            let left = until.map_or(process::POLL, |until| until.saturating_duration_since(now));
            std::thread::sleep(pause.min(left.max(Duration::from_millis(10))));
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
