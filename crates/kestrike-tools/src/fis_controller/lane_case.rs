//! The real start of the lane's case and the started case: [`LaneStart::start`] takes the seam's
//! [`Launch`], and [`LaneCase`] is the [`Case`] a seam hands out.
//!
//! The case starts with the standard library's `Command`: its first word is the program, found on
//! the `PATH` of the case's environment where it names no path; the rest are its arguments. Its
//! environment is the launch's `base`, the first entry of each name, with the launch's
//! variables added and nothing of the process's own, so the case runs under the variables the target
//! check and the launch identity read. It takes standard input inherited, and
//! standard output and standard error on two duplicates of the launch's log; it gets no session or
//! process group of its own. Where the launch holds the reservation, the case starts through
//! [`Reservation::spawn_holding`](crate::hardware_host::Reservation::spawn_holding), which leaves the
//! reservation's descriptor open in it at its own number, 3 or above; standard input is the
//! controller's, the null device where the controller started with none. A descriptor the controller
//! holds without close-on-exec also reaches the case. The case starts with the signal mask of the
//! thread that starts it. A signal the controller ignores stays ignored in the case and one it
//! catches is at its default there; the standard library sets SIGPIPE back to its default.
//!
//! Each start registers a last `pre_exec` hook, `process::exec_last`, which calls `execve` on
//! each candidate along the `PATH` of the case's environment. A program file with no
//! interpreter line that the system refuses to execute fails the start with `ENOEXEC`, with and
//! without the reservation, named by a path or as a bare name found on that `PATH`. The hook is
//! registered on every C library and the standard library forks for a command with a hook, so
//! under musl a start without the reservation forks too, also for a program named by a path;
//! this is read from the code and was run on no musl target.
//!
//! A started case is held until a look or a wait reaps it; the exit code it then reads is kept, so
//! a signal goes to the case's process id only while the case is held unreaped and the id names it.
//! That holds while this value is the case's one waiter and SIGCHLD is neither ignored nor set with
//! `SA_NOCLDWAIT` from the start to the last signal: under either the kernel reaps the case as it
//! ends, a look fails with `ECHILD`, and the id can name another process. [`LaneStart::start`]
//! refuses to start a case under either disposition. A look that fails with `ECHILD`, and a signal
//! that fails with `ESRCH`, mark the case lost: each later look returns `ECHILD`, and no signal is sent
//! to its id. SIGTERM and SIGKILL go to a case held unreaped with no look at its end first.

use std::io;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use super::failure::{Failure, SystemError};
use super::seam::{Case, Launch};
use crate::environ;
use crate::host_stop::{Record, SLICE, sleep};
use crate::process::{Environment, exec_last, refuse_ignored_sigchld};
use crate::python::returncode;

#[derive(Clone, Copy, Debug, Default)]
pub struct LaneStart;

impl LaneStart {
    /// Starts the case `launch` describes, as the module states. The case's signals name its process
    /// id, so the returned [`LaneCase`] is the case's one waiter: nothing else of the process waits
    /// for the case, and SIGCHLD stays waitable, neither ignored nor set with `SA_NOCLDWAIT`, until
    /// its last signal.
    ///
    /// # Errors
    ///
    /// `start` returns `InvalidInput` if `launch.words` is empty or a name in either environment
    /// contains `=` after its first byte. Before starting the case, `start` returns `Other` with the
    /// refusal message if SIGCHLD is ignored, has `SA_NOCLDWAIT` set, or has an unreadable
    /// disposition. `start` also propagates errors from duplicating a log or starting the case.
    pub fn start(&mut self, launch: &Launch<'_>) -> io::Result<LaneCase> {
        let Some((program, arguments)) = launch.words.split_first() else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the case's start names no program",
            ));
        };
        environ::check(launch.base)?;
        environ::check(launch.environment)?;
        refuse_ignored_sigchld().map_err(io::Error::other)?;
        let mut command = Command::new(program);
        command.env_clear();
        environ::give(&mut command, launch.base);
        command
            .args(arguments)
            .envs(launch.environment.iter().map(|(name, value)| (name, value)))
            .stdin(Stdio::inherit())
            .stdout(launch.log.try_clone()?)
            .stderr(launch.log.try_clone()?);
        let child = match launch.reservation {
            Some(reservation) => reservation.spawn_holding(command, Environment::Cleared)?,
            None => {
                exec_last(&mut command, Environment::Cleared)?;
                command.spawn()?
            }
        };
        Ok(LaneCase {
            child,
            end: End::Open,
        })
    }
}

/// What a look or a failed signal last found of a case's end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    /// No look has read the case's end: the case is held unreaped.
    Open,
    /// The exit code a look read as it reaped the case.
    Code(i32),
    /// A status check returning `ECHILD` or a signal attempt returning `ESRCH` marks the case as
    /// `Lost`; its id may name another process.
    Lost,
}

/// A case [`LaneStart::start`] started, with its exit code once a look or a wait reads it. Its
/// signals go to the case's process id while it is held unreaped, under the conditions of
/// [`LaneStart::start`].
#[derive(Debug)]
pub struct LaneCase {
    child: Child,
    end: End,
}

impl LaneCase {
    /// Reads the record, then looks at the case's end each [`SLICE`], reading the record in each
    /// sleep, until the case ends or `bound`, where one is given, has passed.
    fn waited(
        &mut self,
        record: &mut Record<'_>,
        bound: Option<Duration>,
    ) -> Result<Option<i32>, Failure> {
        let begun = Instant::now();
        loop {
            record.read()?;
            if let Some(code) = self.ended().map_err(system)? {
                return Ok(Some(code));
            }
            let slice = match bound {
                None => SLICE,
                Some(bound) => match bound.checked_sub(begun.elapsed()) {
                    Some(left) if !left.is_zero() => left.min(SLICE),
                    _ => return Ok(None),
                },
            };
            sleep(record, slice)?;
        }
    }
}

impl Case for LaneCase {
    fn ended(&mut self) -> io::Result<Option<i32>> {
        match self.end {
            End::Code(code) => Ok(Some(code)),
            End::Lost => Err(io::Error::from_raw_os_error(libc::ECHILD)),
            End::Open => match self.child.try_wait() {
                Ok(None) => Ok(None),
                Ok(Some(status)) => {
                    let code = returncode(status);
                    self.end = End::Code(code);
                    Ok(Some(code))
                }
                Err(error) => {
                    if error.raw_os_error() == Some(libc::ECHILD) {
                        self.end = End::Lost;
                    }
                    Err(error)
                }
            },
        }
    }

    fn wait(&mut self, record: &mut Record<'_>, bound: Duration) -> Result<Option<i32>, Failure> {
        self.waited(record, Some(bound))
    }

    fn terminate(&mut self) -> io::Result<()> {
        if self.end != End::Open {
            return Ok(());
        }
        signalled(&mut self.end, sigterm(self.child.id()))
    }

    fn kill(&mut self, record: &mut Record<'_>) -> Result<i32, Failure> {
        if self.end == End::Open {
            signalled(&mut self.end, self.child.kill()).map_err(system)?;
        }
        // A lost case returns `ECHILD` from the wait's first look, behind the record's read.
        let code = self.waited(record, None)?;
        Ok(code.expect("a wait with no bound returns at the case's end"))
    }
}

/// The signal's result `sent`, with the case marked lost where the signal failed with `ESRCH`: no
/// process has the id, so the kernel reaped the case and the id may name another process later.
fn signalled(end: &mut End, sent: io::Result<()>) -> io::Result<()> {
    if let Err(error) = &sent
        && error.raw_os_error() == Some(libc::ESRCH)
    {
        *end = End::Lost;
    }
    sent
}

/// The id `id` as the one process a signal names: above zero and within `pid_t`.
fn one_process(id: u32) -> io::Result<libc::pid_t> {
    match libc::pid_t::try_from(id) {
        Ok(pid) if pid > 0 => Ok(pid),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the case's id names no one process",
        )),
    }
}

/// Sends SIGTERM to the process `id`. The caller holds that process unreaped as its one waiter, with
/// SIGCHLD neither ignored nor set with `SA_NOCLDWAIT` since the process started.
fn sigterm(id: u32) -> io::Result<()> {
    let pid = one_process(id)?;
    // SAFETY: `kill` takes two integers and touches no memory of the caller. `one_process` returned
    // `pid`, so it is above zero and names one process and no group. By the caller's precondition
    // the process is still unreaped, so `pid` names that process and no other.
    if unsafe { libc::kill(pid, libc::SIGTERM) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn system(error: io::Error) -> Failure {
    Failure::System(SystemError::of(&error, &[]))
}

#[cfg(test)]
#[path = "lane_case_tests.rs"]
mod tests;
