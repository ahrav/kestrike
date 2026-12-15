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
/// On Linux, an empty Quint name fails with `ENOENT`, whatever `PATH` holds.
/// On Linux, a bare Quint name of more than `NAME_MAX` bytes fails with `ENAMETOOLONG` for every `PATH`.
/// On Linux, when searching `PATH` for a nonempty bare Quint name, `run` skips entries of at least `PATH_MAX` bytes. If every entry reaches that limit, `run` fails with `ENAMETOOLONG` before calling `stdout_factory`.
/// It uses a program name containing `/` as the executable path.
/// The Linux launcher snapshots the process environment.
/// The launcher calls `stdout_factory` during command configuration.
/// With `limit` as `None`, `run` waits until the child exits or the wait fails, and a failed wait
/// returns [`Failure::Wait`].
///
/// An ignored SIGCHLD is a Linux startup error.
/// On Linux, `run` also fails at startup if the SIGCHLD disposition has `SA_NOCLDWAIT` set.
///
/// On Linux, for a nonempty bare Quint name of at most `NAME_MAX` bytes, `run_with_limit` returns [`Failure::Start`] with an `InvalidInput` error if any nonfinal `PATH` entry is at least `PATH_MAX` bytes long, even if an earlier entry contains the program.
/// On Linux, the pool skips overlong `PATH` entries during lookup, and `run_with_limit` starts Quint directly from the resolved path.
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
    start(
        program,
        args,
        directory,
        stdout_factory,
        limit.into(),
        false,
    )
}

/// `program` is the executable path already resolved by the pool.
pub(super) fn run_with_limit(
    program: &OsStr,
    args: &[OsString],
    directory: &Path,
    stdout_factory: impl Fn() -> Stdio,
    limit: Option<Duration>,
) -> Result<(), Failure> {
    start(program, args, directory, stdout_factory, limit, true)
}

fn start(
    program: &OsStr,
    args: &[OsString],
    directory: &Path,
    stdout_factory: impl Fn() -> Stdio,
    limit: Option<Duration>,
    _sealed: bool,
) -> Result<(), Failure> {
    let configure = |command: &mut Command| {
        command
            .args(args)
            .current_dir(directory)
            .stdout(stdout_factory());
    };
    #[cfg(target_os = "linux")]
    let child = crate::process::refuse_ignored_sigchld()
        .map_err(io::Error::other)
        .and_then(|()| {
            let environ: crate::environ::Environ = std::env::vars_os().collect();
            if _sealed {
                crate::environ::check(&environ)?;
                let mut command = Command::new(program);
                command.env_clear();
                crate::environ::give(&mut command, &environ);
                configure(&mut command);
                crate::bounded_start::closed_above_2(&mut command);
                crate::process::exec_last(&mut command, crate::process::Environment::Cleared)?;
                command.spawn()
            } else {
                crate::process::spawned(
                    program,
                    &environ,
                    crate::process::Overlong::Skipped,
                    &mut |command| {
                        configure(command);
                        Ok(())
                    },
                )
            }
        });
    #[cfg(not(target_os = "linux"))]
    let child = {
        let mut command = Command::new(program);
        configure(&mut command);
        command.spawn()
    };
    let mut child = child.map_err(Failure::Start)?;
    let Some(limit) = limit else {
        let status = child.wait().map_err(Failure::Wait)?;
        return if status.success() {
            Ok(())
        } else {
            Err(Failure::Exit(status))
        };
    };
    match observed(limit, || child.try_wait()).map_err(Failure::Wait)? {
        Some(status) if status.success() => Ok(()),
        Some(status) => Err(Failure::Exit(status)),
        None => Err(expired(&mut child, limit, std::process::Child::kill)),
    }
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
}
