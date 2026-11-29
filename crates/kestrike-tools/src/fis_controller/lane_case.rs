//! The real start of the lane's case and the started case: [`LaneStart::start`] takes the seam's
//! [`Launch`], and [`LaneCase`] is the [`Case`] a seam hands out.
//!
//! The case starts with the standard library's `Command`: its first word is the program, found on
//! the controller's `PATH` where it names no path; the rest are its arguments. It takes the
//! controller's environment with the launch's variables added, standard input inherited, and
//! standard output and standard error on two duplicates of the launch's log; it gets no session or
//! process group of its own. Where the launch holds the reservation, the case starts through
//! [`Reservation::spawn_holding`](crate::hardware_host::Reservation::spawn_holding), which leaves the
//! reservation's descriptor open in it. A descriptor the controller holds without close-on-exec also
//! reaches the case. The case starts with no signal blocked and with the controller's signal
//! dispositions, SIGPIPE's set back to its default.
//!
//! A started case is held until a look or a wait reaps it; the exit code it then reads is kept, so
//! a signal goes to the case's process id only while the case is held unreaped and the id names it.
//! That holds while this value is the case's one waiter and SIGCHLD is neither ignored nor set with
//! `SA_NOCLDWAIT`: under either the kernel reaps the case as it ends, a look fails with `ECHILD`,
//! and the id can name another process. A caller starts a case only with SIGCHLD at another
//! disposition than ignore.

use std::io;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use super::failure::{Failure, SystemError};
use super::seam::{Case, Launch};
use crate::host_stop::{Record, SLICE, sleep};
use crate::python::returncode;

/// The start of the lane's case.
#[derive(Clone, Copy, Debug, Default)]
pub struct LaneStart;

impl LaneStart {
    /// Starts the case `launch` describes, as the module states.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a launch with no words; the error of a log's duplication and of the start.
    pub fn start(&mut self, launch: &Launch<'_>) -> io::Result<LaneCase> {
        let Some((program, arguments)) = launch.words.split_first() else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the case's start names no program",
            ));
        };
        let mut command = Command::new(program);
        command
            .args(arguments)
            .envs(launch.environment.iter().map(|(name, value)| (name, value)))
            .stdin(Stdio::inherit())
            .stdout(launch.log.try_clone()?)
            .stderr(launch.log.try_clone()?);
        let child = match launch.reservation {
            Some(reservation) => reservation.spawn_holding(command)?,
            None => command.spawn()?,
        };
        Ok(LaneCase { child, code: None })
    }
}

/// A case [`LaneStart::start`] started, with its exit code once a look or a wait reads it.
#[derive(Debug)]
pub struct LaneCase {
    child: Child,
    code: Option<i32>,
}

impl LaneCase {
    pub fn id(&self) -> u32 {
        self.child.id()
    }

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
        if self.code.is_none() {
            self.code = self.child.try_wait()?.map(returncode);
        }
        Ok(self.code)
    }

    fn wait(&mut self, record: &mut Record<'_>, bound: Duration) -> Result<Option<i32>, Failure> {
        self.waited(record, Some(bound))
    }

    fn terminate(&mut self) -> io::Result<()> {
        if self.code.is_some() {
            return Ok(());
        }
        sigterm(self.child.id())
    }

    fn kill(&mut self, record: &mut Record<'_>) -> Result<i32, Failure> {
        if self.code.is_none() {
            self.child.kill().map_err(system)?;
        }
        let code = self.waited(record, None)?;
        Ok(code.expect("a wait with no bound returns at the case's end"))
    }
}

/// Sends SIGTERM to the process `pid`, which the caller holds unreaped.
fn sigterm(pid: u32) -> io::Result<()> {
    let pid = libc::pid_t::try_from(pid)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "the case's id passes pid_t"))?;
    // SAFETY: `kill` takes two integers and touches no memory of the caller. `pid` is above zero, so
    // it names one process and no group. The caller holds the case unreaped and is its one waiter,
    // with SIGCHLD not ignored, so `pid` still names that case and no other process.
    if unsafe { libc::kill(pid, libc::SIGTERM) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn system(error: io::Error) -> Failure {
    Failure::System(SystemError::of(&error, &[]))
}
