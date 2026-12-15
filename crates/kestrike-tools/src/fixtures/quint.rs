//! [`run`] starts one `quint run` and waits for it, under a time limit where the caller gives one.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io;
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(50);
const REAP_LIMIT: Duration = Duration::from_secs(10);

#[derive(Debug)]
pub enum Failure {
    Start(io::Error),
    Wait(io::Error),
    Exit(ExitStatus),
    Signal {
        limit: Duration,
        error: io::Error,
        status: io::Result<Option<ExitStatus>>,
    },
    /// The limit passed and the child was sent SIGKILL. `status` records the status the reap returned,
    /// including a natural exit between the last poll and the signal.
    Limit {
        limit: Duration,
        status: Option<ExitStatus>,
    },
    /// `cause` triggered an attempt to stop a pooled job's process group. `end` records the
    /// result: `Ok(Some(status))` for a reaped leader, `Ok(None)` if the leader remains unreaped
    /// [`REAP_LIMIT`] after SIGKILL, or `Err` if the stop failed.
    Group {
        cause: Cause,
        end: io::Result<Option<ExitStatus>>,
    },
}

/// The event that triggers the pool's attempt to stop a job's process group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    /// The job exceeded the given duration.
    Limit(Duration),
    /// The writer recorded this signal while the job ran.
    Signal(i32),
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Start(error) => write!(f, "Quint did not start: {error}"),
            Self::Wait(error) => write!(f, "waiting for Quint failed: {error}"),
            Self::Exit(status) => write!(f, "Quint ended with {status}"),
            Self::Signal {
                limit,
                error,
                status,
            } => {
                write!(
                    f,
                    "Quint reached the {} second limit; SIGKILL failed: {error}",
                    limit.as_secs_f64()
                )?;
                match status {
                    Ok(Some(status)) => write!(f, "; child ended with {status}"),
                    Ok(None) => f.write_str("; child still running after the refused signal"),
                    Err(error) => write!(f, "; checking the child failed: {error}"),
                }
            }
            Self::Limit { limit, .. } => write!(
                f,
                "Quint ran past {} seconds and was sent SIGKILL",
                limit.as_secs_f64()
            ),
            Self::Group { cause, end } => {
                match cause {
                    Cause::Limit(limit) => {
                        write!(f, "Quint ran past {} seconds", limit.as_secs_f64())?;
                    }
                    Cause::Signal(signal) => {
                        write!(f, "the writer took signal {signal} while Quint ran")?;
                    }
                }
                match end {
                    Ok(Some(_)) => f.write_str("; its process group was stopped"),
                    Ok(None) => write!(
                        f,
                        "; its process group was sent SIGKILL and its leader is unreaped after {} \
                         seconds",
                        REAP_LIMIT.as_secs()
                    ),
                    Err(error) => write!(f, "; stopping its process group failed: {error}"),
                }
            }
        }
    }
}

/// `run` starts the clock of `limit` after the child is spawned. Before `limit` passes, a failed
/// read of the child's status returns [`Failure::Wait`] at once and sends the child no signal. At
/// `limit`, `run` sends SIGKILL: behind a sent signal a failed read of the status also returns
/// [`Failure::Wait`], and behind a refused signal the read's result, an error included, is the
/// `status` of [`Failure::Signal`].
///
/// The caller is the child's only waiter until it is reaped. The caller keeps SIGCHLD at its default
/// disposition or a handler and keeps `SA_NOCLDWAIT` clear.
///
/// On Linux, `run` and the pool's job start search the `PATH` of the process environment, or the
/// C library's default search path where the environment holds none, for a bare Quint name by
/// one rule. Each entry shorter than `PATH_MAX` bytes gives one candidate, in the order of the
/// entries; an empty entry gives `./` and the name. The search skips each entry of
/// at least `PATH_MAX` bytes. The kernel reads a relative candidate against `directory`. Quint is
/// the first candidate the kernel starts. The search passes on to the next candidate after
/// `ENOENT`, `ENOTDIR`, `EACCES`, `ESTALE`, `ENODEV` and `ETIMEDOUT`, and every other error ends
/// it at its candidate: `ELOOP` for a link to itself, `ENOEXEC` for an executable text file
/// without a `#!` line. A search that runs out of candidates fails with `EACCES` where a
/// candidate returned it, else with the last candidate's error.
/// On Linux, an empty Quint name fails with `ENOENT`, whatever `PATH` holds.
/// On Linux, a bare Quint name of more than `NAME_MAX` bytes fails with `ENAMETOOLONG` for every
/// `PATH`, and a `PATH` whose entries all hold at least `PATH_MAX` bytes fails a bare name with
/// `ENAMETOOLONG` before the launcher calls `stdout_factory`.
/// It uses a program name containing `/` as the executable path.
/// The Linux launcher snapshots the process environment.
/// The launcher calls `stdout_factory` during command configuration.
/// With `limit` as `None`, `run` waits until the child exits or the wait fails, and a failed wait
/// returns [`Failure::Wait`].
///
/// An ignored SIGCHLD is a Linux startup error.
/// On Linux, `run` also fails at startup if the SIGCHLD disposition has `SA_NOCLDWAIT` set.
#[cfg_attr(
    not(target_os = "linux"),
    doc = "On other targets, `run` follows the platform contract of `Command::spawn`."
)]
pub fn run(
    program: &OsStr,
    args: &[OsString],
    directory: &Path,
    stdout_factory: impl Fn() -> Stdio,
    limit: impl Into<Option<Duration>>,
) -> Result<(), Failure> {
    start(program, args, directory, stdout_factory, limit.into(), None)
}

/// A read of the signal the writer recorded: `None` until a signal is recorded.
type Recorded<'a> = &'a dyn Fn() -> Option<i32>;

/// `recorded` returns the first signal the writer's handlers recorded in `process::INTERRUPT`.
pub(super) fn recorded() -> Option<i32> {
    #[cfg(target_os = "linux")]
    let signal = crate::process::INTERRUPT.recorded();
    #[cfg(not(target_os = "linux"))]
    let signal = None;
    signal
}

/// `run_with_limit` starts one job of the pool and waits for it as [`run`] does. On Linux it
/// searches `PATH` for a bare `program` by the rule of [`run`], and the child starts with
/// descriptors 0, 1 and 2 alone.
///
/// On Linux, a job with a `limit` leads a process group of its own. When `limit` passes or
/// [`recorded`] returns a signal while the job runs, `run_with_limit` sends SIGTERM and then
/// SIGKILL to that group, reaps the leader for up to [`REAP_LIMIT`] and returns
/// [`Failure::Group`]. A job without a `limit` runs in the writer's process group, and
/// `run_with_limit` waits for its exit.
///
/// The caller is the child's only waiter, with the SIGCHLD conditions of [`run`], and may signal
/// each member of the job's process group.
pub(super) fn run_with_limit(
    program: &OsStr,
    args: &[OsString],
    directory: &Path,
    stdout_factory: impl Fn() -> Stdio,
    limit: Option<Duration>,
) -> Result<(), Failure> {
    start(
        program,
        args,
        directory,
        stdout_factory,
        limit,
        Some(&recorded),
    )
}

/// `pooled` is the read of the writer's recorded signal for a job of the pool, and `None` for
/// every other start.
fn start(
    program: &OsStr,
    args: &[OsString],
    directory: &Path,
    stdout_factory: impl Fn() -> Stdio,
    limit: Option<Duration>,
    pooled: Option<Recorded<'_>>,
) -> Result<(), Failure> {
    let grouped = pooled.filter(|_| cfg!(target_os = "linux") && limit.is_some());
    let configure = |command: &mut Command| {
        command
            .args(args)
            .current_dir(directory)
            .stdout(stdout_factory());
        if grouped.is_some() {
            std::os::unix::process::CommandExt::process_group(command, 0);
        }
    };
    let mut child = spawned(program, pooled.is_some(), configure).map_err(Failure::Start)?;
    let Some(limit) = limit else {
        let status = child.wait().map_err(Failure::Wait)?;
        return if status.success() {
            Ok(())
        } else {
            Err(Failure::Exit(status))
        };
    };
    #[cfg(target_os = "linux")]
    if let Some(recorded) = grouped {
        return led(&mut child, limit, recorded);
    }
    match observed(limit, || child.try_wait()).map_err(Failure::Wait)? {
        Some(status) if status.success() => Ok(()),
        Some(status) => Err(Failure::Exit(status)),
        None => Err(expired(&mut child, limit, std::process::Child::kill)),
    }
}

/// `spawned` starts `program` with the settings of `configure`. A `pooled` start also marks the
/// child's descriptors above 2 close-on-exec, in a `pre_exec` hook, and so goes through
/// `process::spawned_hooked`; every other start goes through `process::spawned`. Both search
/// under `Overlong::Skipped` with a snapshot of the process environment.
#[cfg(target_os = "linux")]
fn spawned(
    program: &OsStr,
    pooled: bool,
    configure: impl Fn(&mut Command),
) -> io::Result<std::process::Child> {
    use crate::process::{self, Overlong};
    process::refuse_ignored_sigchld().map_err(io::Error::other)?;
    let environ: crate::environ::Environ = std::env::vars_os().collect();
    if pooled {
        process::spawned_hooked(program, &environ, Overlong::Skipped, &mut |command| {
            configure(command);
            crate::bounded_start::closed_above_2(command);
            Ok(())
        })
    } else {
        process::spawned(program, &environ, Overlong::Skipped, &mut |command| {
            configure(command);
            Ok(())
        })
    }
}

#[cfg(not(target_os = "linux"))]
fn spawned(
    program: &OsStr,
    _pooled: bool,
    configure: impl Fn(&mut Command),
) -> io::Result<std::process::Child> {
    let mut command = Command::new(program);
    configure(&mut command);
    command.spawn()
}

/// `led` waits for the group leader `child` to exit. If `limit` expires or `recorded` returns a
/// signal while the job runs, `led` attempts to stop the group through `process::stop_group`
/// with a grace of zero. After SIGKILL, `led` waits up to [`REAP_LIMIT`] to reap the leader.
#[cfg(target_os = "linux")]
fn led(
    child: &mut std::process::Child,
    limit: Duration,
    recorded: Recorded<'_>,
) -> Result<(), Failure> {
    use crate::process::{self, GroupStopped};
    let signalled = || recorded().is_some();
    let exited = process::polled(limit, POLL, &signalled, || child.try_wait());
    match exited.map_err(Failure::Wait)? {
        Some(status) if status.success() => return Ok(()),
        Some(status) => return Err(Failure::Exit(status)),
        None => {}
    }
    let cause = recorded().map_or(Cause::Limit(limit), Cause::Signal);
    let end = match process::stop_group(child, &job_stop()) {
        Ok(GroupStopped::Reaped(status)) => Ok(Some(status)),
        Ok(GroupStopped::Running) => Ok(None),
        Ok(GroupStopped::ReapedElsewhere) => {
            Err(io::Error::other("another waiter reaped the job's leader"))
        }
        Err(error) => Err(error),
    };
    Err(Failure::Group { cause, end })
}

#[cfg(target_os = "linux")]
fn job_stop() -> crate::process::GroupStop<'static> {
    use crate::process::{GroupStop, POLL};
    GroupStop::new(Duration::ZERO, None, Some(REAP_LIMIT), POLL).with_leader_kill()
}

fn observed(
    limit: Duration,
    mut read: impl FnMut() -> io::Result<Option<ExitStatus>>,
) -> io::Result<Option<ExitStatus>> {
    let start = Instant::now();
    let mut pause = Duration::from_micros(500);
    loop {
        if let Some(status) = read()? {
            return Ok(Some(status));
        }
        let elapsed = start.elapsed();
        if elapsed >= limit {
            return Ok(None);
        }
        pause = (pause * 2).min(limit - elapsed).min(POLL);
        thread::sleep(pause);
    }
}

pub(super) fn expired(
    child: &mut std::process::Child,
    limit: Duration,
    kill: impl FnOnce(&mut std::process::Child) -> io::Result<()>,
) -> Failure {
    if let Err(error) = kill(child) {
        let status = child.try_wait();
        return Failure::Signal {
            limit,
            error,
            status,
        };
    }
    match observed(REAP_LIMIT, || child.try_wait()) {
        Ok(status) => Failure::Limit { limit, status },
        Err(error) => Failure::Wait(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_child_still_running_at_the_reap_limit_has_no_status() {
        let mut reads = 0;
        let limit = Duration::from_millis(2);
        let at = Instant::now();
        let status = observed(limit, || {
            reads += 1;
            assert!(at.elapsed() < Duration::from_secs(1));
            Ok(None)
        });
        assert!(status.unwrap().is_none());
        assert!(at.elapsed() >= limit);
        assert!(reads >= 1);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_job_stop_bounds_the_reap_and_signals_the_leader_itself() {
        let stop = job_stop();
        assert_eq!(stop.reap(), Some(REAP_LIMIT));
        assert!(stop.kills_leader());
    }

    #[test]
    fn a_stopped_group_names_its_cause_and_where_the_stop_left_the_leader() {
        use std::os::unix::process::ExitStatusExt;

        let shown = |cause, end| Failure::Group { cause, end }.to_string();
        let limit = Cause::Limit(Duration::from_millis(1500));
        assert_eq!(
            shown(limit, Ok(Some(ExitStatus::from_raw(libc::SIGKILL)))),
            "Quint ran past 1.5 seconds; its process group was stopped"
        );
        assert_eq!(
            shown(limit, Ok(None)),
            "Quint ran past 1.5 seconds; its process group was sent SIGKILL and its leader is \
             unreaped after 10 seconds"
        );
        assert_eq!(
            shown(
                Cause::Signal(libc::SIGHUP),
                Err(io::Error::other("refused"))
            ),
            "the writer took signal 1 while Quint ran; stopping its process group failed: refused"
        );
    }
}
