//! A run stops early at its deadline or at the first of SIGTERM, SIGINT and SIGHUP. Either sends
//! SIGTERM to the campaign command that runs, and [`STOP_WAIT`] later SIGKILL to the command's
//! process group and to the command.
//!
//! The deadline bounds the campaign commands together: its clock starts at the first command. The
//! stopper holds each command unreaped while it signals it, so the command's PID identifies the
//! command and the group it leads.

use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use crate::environ::{self, Environ};
use crate::json::Text;
use crate::process::{self, Environment, Interrupt};
use crate::text::text;

use super::files::{RunError, create_new};

/// The time from the SIGTERM of a stopped campaign command to its SIGKILL.
pub const STOP_WAIT: Duration = Duration::from_secs(120);
/// The longest pause between two looks at a running campaign command.
pub const POLL: Duration = Duration::from_millis(500);

pub struct Stopper<'a> {
    interrupt: &'a Interrupt,
    deadline_s: u64,
    stop_wait: Duration,
    deadline: Option<Instant>,
    kill_at: Option<Instant>,
    deadline_fired: bool,
}

fn signalled(child: &Child, signal: libc::c_int, group: bool) -> io::Result<()> {
    let id = libc::pid_t::try_from(child.id()).map_err(io::Error::other)?;
    // SAFETY: `kill` and `killpg` take two integers and read no memory of the caller.
    let sent = unsafe {
        match group {
            true => libc::killpg(id, signal),
            false => libc::kill(id, signal),
        }
    };
    match sent {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

impl<'a> Stopper<'a> {
    pub fn new(interrupt: &'a Interrupt, deadline_s: u64) -> Self {
        Self::within(interrupt, deadline_s, STOP_WAIT)
    }

    pub(super) fn within(interrupt: &'a Interrupt, deadline_s: u64, stop_wait: Duration) -> Self {
        Self {
            interrupt,
            deadline_s,
            stop_wait,
            deadline: None,
            kill_at: None,
            deadline_fired: false,
        }
    }

    /// The first stop signal the run received.
    pub fn signal(&self) -> Option<i32> {
        self.interrupt.recorded()
    }

    pub fn deadline_fired(&self) -> bool {
        self.deadline_fired
    }

    pub fn stopped(&self) -> bool {
        self.signal().is_some() || self.deadline_fired
    }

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
        let seconds = self.deadline_s;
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
        match signalled(child, libc::SIGTERM, false) {
            Err(error) if error.raw_os_error() != Some(libc::ESRCH) => Err(error),
            _ => Ok(()),
        }
    }

    /// `kill` sends SIGKILL to the group `child` leads and to `child`, and returns the error of the
    /// signal to `child`.
    fn kill(child: &mut Child) -> io::Result<()> {
        let _ = signalled(child, libc::SIGKILL, true);
        child.kill()
    }

    /// `run` runs one campaign command to its end in a session of its own, with standard input on
    /// the null device and its output in the new files `out` and `err`, and returns its exit,
    /// negative for a signal. It returns `None` without a start when the run has stopped.
    ///
    /// # Errors
    ///
    /// `run` returns `cannot start <word>: <error>` for a capture file it cannot create and a start
    /// that fails, and `cannot stop <word>: <error>` when `followed` returns an error. On a
    /// `followed` error, `run` attempts SIGKILL on the group and then on `child`. If `child.kill()`
    /// succeeds, `run` calls `child.wait()`.
    pub fn run(
        &mut self,
        argv: &[OsString],
        environ: &Environ,
        cwd: &Path,
        out: &Path,
        err: &Path,
    ) -> Result<Option<i32>, RunError> {
        self.late();
        if self.stopped() {
            return Ok(None);
        }
        if self.deadline.is_none() {
            self.deadline = Instant::now().checked_add(Duration::from_secs(self.deadline_s));
        }
        let word = argv
            .get(1)
            .map_or_else(Text::new, |word| Text::from_os(word));
        let unstarted =
            |error: io::Error| RunError::new(text!("cannot start ", word, ": ", error.to_string()));
        let (stdout, stderr) = (create_log(out), create_log(err));
        let (stdout, stderr) = (stdout.map_err(unstarted)?, stderr.map_err(unstarted)?);
        self.late();
        if self.stopped() {
            return Ok(None);
        }
        let mut command = Command::new(&argv[0]);
        command.args(&argv[1..]).env_clear().current_dir(cwd);
        command.stdin(Stdio::null()).stdout(stdout).stderr(stderr);
        environ::give(&mut command, environ);
        process::session(&mut command);
        let started = environ::check(environ)
            .and_then(|()| process::exec_last(&mut command, Environment::Cleared))
            .and_then(|()| command.spawn());
        drop(command);
        let mut child = started.map_err(unstarted)?;
        let status = self.followed(&mut child).map_err(|error| {
            let ended = Self::kill(&mut child).and_then(|()| child.wait());
            let cause = ended.err().unwrap_or(error).to_string();
            RunError::new(text!("cannot stop ", word, ": ", cause))
        })?;
        self.late();
        Ok(Some(process::exit_code(status)))
    }

    /// `followed` polls `child` until exit. It sends one SIGTERM when a poll observes an increase in
    /// `deliveries` or detects the deadline before escalation begins. On polls with no new
    /// deliveries, it attempts SIGKILL once `self.stop_wait` has elapsed since the first SIGTERM.
    fn followed(&mut self, child: &mut Child) -> io::Result<std::process::ExitStatus> {
        let mut seen = 0;
        let mut pause = process::FIRST_PAUSE;
        loop {
            if let Some(status) = child.try_wait()? {
                return Ok(status);
            }
            let now = Instant::now();
            let deliveries = self.interrupt.deliveries();
            if deliveries > seen || (self.kill_at.is_none() && self.late()) {
                seen = deliveries;
                self.terminate(child)?;
            } else if self.kill_at.is_some_and(|kill_at| now >= kill_at) {
                Self::kill(child)?;
            }
            let until = self.kill_at.or(self.deadline);
            let left = until.map_or(POLL, |until| until.saturating_duration_since(now));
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
