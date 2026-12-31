//! The stand-in writer stops with the staged file open for writing, and `beside` runs before
//! `SIGCONT` lets the writer copy.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::Path;
use std::process::Child;
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process};

use super::own_proc;
use crate::process_support::report;
use crate::stand_in::{LIMIT, install_with};

/// The shell holds the staged file open as standard output across the stop, and `cat` inherits
/// the descriptor.
pub(super) const STOPS_AT_ITS_OPEN: &str =
    "set -C; umask 077; exec > executable; kill -STOP $$; exec /bin/cat";

const PAUSE: Duration = Duration::from_millis(2);

/// `install_beside` installs `path` through the stand-in writer and calls `beside` once, while
/// the writer is stopped with the staged file open for writing as its standard output. The
/// writer copies `bytes` after `beside` returns.
///
/// # Errors
///
/// If [`stopped_at_its_open`] fails, `install_beside` skips `beside` and returns that error, and
/// [`install_with`] ends before publication. If `SIGCONT` fails, `install_beside` returns the
/// signal error. Otherwise `install_beside` returns the result of [`install_with`].
pub(crate) fn install_beside(
    path: &Path,
    bytes: &[u8],
    mode: u32,
    beside: impl FnOnce(),
) -> io::Result<()> {
    install_beside_with(path, bytes, mode, STOPS_AT_ITS_OPEN, LIMIT, beside)
}

/// `install_beside_with` is [`install_beside`] with `script` as the writer's command. `limit`
/// bounds both the wait for the writer to stop and [`install_with`]'s wait for the writer's
/// exit. `beside` itself runs unbounded. The calling thread must be the writer's only waiter,
/// because `SIGCONT` names the writer by process id.
pub(super) fn install_beside_with(
    path: &Path,
    bytes: &[u8],
    mode: u32,
    script: &str,
    limit: Duration,
    beside: impl FnOnce(),
) -> io::Result<()> {
    own_proc();
    install_with(path, bytes, mode, script, limit, |child| {
        stopped_at_its_open(child, limit, Instant::now)?;
        beside();
        kill_process(Pid::from_child(child), Signal::CONT).map_err(io::Error::from)
    })
}

/// `WNOWAIT` leaves each report for the writer's next waiter. The caller must leave `writer`
/// unreaped so its process id identifies the writer throughout polling and the procfs reads.
/// `stopped_at_its_open` reads `clock` ahead of each call to [`report`]: once before the first
/// call and once behind the pause that follows each call that returns `None`. A writer that
/// stops between a call and the next reading is found stopped by the call behind that reading.
///
/// # Errors
///
/// `stopped_at_its_open` propagates errors from [`report`] and the procfs reads. A writer exit
/// report produces an error. The function returns `TimedOut` when [`report`] returns `None`
/// behind a reading of `clock` that exceeds the first reading by more than `limit`. The function
/// requires descriptor 1 of the stopped writer to target a path with basename `executable` and
/// have access mode `O_WRONLY`. Either mismatch produces an error.
pub(super) fn stopped_at_its_open(
    writer: &Child,
    limit: Duration,
    mut clock: impl FnMut() -> Instant,
) -> io::Result<()> {
    let (id, asked) = (writer.id(), libc::WEXITED | libc::WSTOPPED | libc::WNOWAIT);
    let begun = clock();
    let mut late = false;
    loop {
        match report(id, asked)? {
            Some((libc::CLD_STOPPED, _)) => break,
            Some((code, status)) => {
                let ended = matches!(code, libc::CLD_EXITED | libc::CLD_KILLED | libc::CLD_DUMPED);
                let status = ended.then(|| format!(", status {status}"));
                let status = status.unwrap_or_default();
                return Err(io::Error::other(format!(
                    "the writer ended ahead of its stop: code {code}{status}"
                )));
            }
            None if late => {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!("the writer ran {limit:?} without its stop"),
                ));
            }
            None => std::thread::sleep(PAUSE),
        }
        late = clock().saturating_duration_since(begun) > limit;
    }
    let output = fs::read_link(format!("/proc/{id}/fd/1"))?;
    let status = fs::read_to_string(format!("/proc/{id}/fdinfo/1"))?;
    let flags = status
        .lines()
        .find_map(|line| line.strip_prefix("flags:"))
        .and_then(|octal| libc::c_int::from_str_radix(octal.trim(), 8).ok());
    let writes = flags.is_some_and(|flags| flags & libc::O_ACCMODE == libc::O_WRONLY);
    if output.file_name() == Some(OsStr::new("executable")) && writes {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "the stopped writer's standard output is {} with the flags {flags:?}",
            output.display()
        )))
    }
}
