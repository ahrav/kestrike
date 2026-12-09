//! [`run`] starts one `quint run` and waits for it, under a time limit where the caller gives one.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io;
use std::path::Path;
#[cfg(not(target_os = "linux"))]
use std::process::Command;
use std::process::{ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(50);
const REAP_LIMIT: Duration = Duration::from_secs(10);

#[derive(Debug)]
pub enum Failure {
    Start(io::Error),
    Wait(io::Error),
    Exit(ExitStatus),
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
            Self::Limit { limit, .. } => write!(
                f,
                "Quint ran past {} seconds and was sent SIGKILL",
                limit.as_secs_f64()
            ),
        }
    }
}

/// The caller is the child's only waiter until it is reaped. The caller keeps SIGCHLD at its default
/// disposition or a handler and keeps `SA_NOCLDWAIT` clear. With no `limit`, the wait ends only at
/// the child's exit.
///
/// The Linux launcher skips a final `PATH` entry of at least `PATH_MAX` bytes.
/// It uses a program name containing `/` as the executable path.
/// The Linux launcher snapshots the process environment.
/// The launcher calls `stdout_factory` during command configuration.
/// With `limit` as `None`, `run` waits until the child exits.
///
/// An ignored SIGCHLD is a Linux startup error.
/// On Linux, `run` also fails at startup if the SIGCHLD disposition has `SA_NOCLDWAIT` set.
#[cfg_attr(
    not(target_os = "linux"),
    doc = "The launch follows the platform contract of `Command::spawn`."
)]
pub fn run(
    program: &OsStr,
    args: &[OsString],
    directory: &Path,
    stdout_factory: impl Fn() -> Stdio,
    limit: Option<Duration>,
) -> Result<(), Failure> {
    #[cfg(target_os = "linux")]
    let child = crate::process::refuse_ignored_sigchld()
        .map_err(io::Error::other)
        .and_then(|()| {
            let environ = std::env::vars_os().collect();
            crate::process::spawned(program, &environ, &mut |command| {
                command
                    .args(args)
                    .current_dir(directory)
                    .stdout(stdout_factory());
                Ok(())
            })
        });
    #[cfg(not(target_os = "linux"))]
    let child = {
        let mut command = Command::new(program);
        command
            .args(args)
            .current_dir(directory)
            .stdout(stdout_factory());
        command.spawn()
    };
    let mut child = child.map_err(Failure::Start)?;
    let status = if let Some(limit) = limit {
        match observed(limit, || child.try_wait()).map_err(Failure::Wait)? {
            Some(status) => status,
            None => {
                child.kill().map_err(Failure::Wait)?;
                let status = observed(REAP_LIMIT, || child.try_wait()).map_err(Failure::Wait)?;
                return Err(Failure::Limit { limit, status });
            }
        }
    } else {
        child.wait().map_err(Failure::Wait)?
    };
    if status.success() {
        Ok(())
    } else {
        Err(Failure::Exit(status))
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
