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
use crate::fis_support::process::report;
use crate::stand_in::{LIMIT, install_with};

/// The shell holds the staged file open as standard output across the stop, and `cat` inherits
/// the descriptor.
const STOPS_AT_ITS_OPEN: &str =
    "set -C; umask 077; exec > executable; kill -STOP $$; exec /bin/cat";

const PAUSE: Duration = Duration::from_millis(2);

/// `install_beside` installs `path` through the stand-in writer and calls `beside` once, while
/// the writer is stopped with the staged file open for writing as its standard output. The
/// writer copies `bytes` after `beside` returns.
///
/// # Errors
///
/// If [`stopped_at_its_open`] fails, `install_beside` attempts to send `SIGKILL`, skips `beside`
/// and returns that error. It returns the error of a failed `SIGCONT`. Otherwise it returns the
/// result of [`install_with`].
pub(crate) fn install_beside(
    path: &Path,
    bytes: &[u8],
    mode: u32,
    beside: impl FnOnce(),
) -> io::Result<()> {
    install_beside_with(path, bytes, mode, STOPS_AT_ITS_OPEN, LIMIT, beside)
}

/// `install_beside_with` is [`install_beside`] with `script` as the writer's command and `limit`
/// as the bound of the writer's run and of the wait for its stop.
pub(super) fn install_beside_with(
    path: &Path,
    bytes: &[u8],
    mode: u32,
    script: &str,
    limit: Duration,
    beside: impl FnOnce(),
) -> io::Result<()> {
    own_proc();
    let mut held = None;
    let installed = install_with(path, bytes, mode, script, limit, |child| {
        let writer = Pid::from_child(child);
        held = Some(match stopped_at_its_open(child, limit) {
            Ok(()) => {
                beside();
                kill_process(writer, Signal::CONT).map_err(io::Error::from)
            }
            Err(error) => {
                let _the_writer_may_have_ended = kill_process(writer, Signal::KILL);
                Err(error)
            }
        });
    });
    match held {
        Some(Err(error)) => Err(error),
        Some(Ok(())) | None => installed,
    }
}

/// `WNOWAIT` leaves each report for the writer's next waiter.
///
/// # Errors
///
/// `stopped_at_its_open` propagates errors from `report` and the procfs reads. A writer exit
/// report produces an error. If `report` returns `None` and elapsed time exceeds `limit`, the
/// function returns `TimedOut`. The function requires descriptor 1 of the stopped writer to
/// target a path with basename `executable` and have access mode `O_WRONLY`. Either mismatch
/// produces an error.
fn stopped_at_its_open(writer: &Child, limit: Duration) -> io::Result<()> {
    let asked = libc::WEXITED | libc::WSTOPPED | libc::WNOWAIT;
    let begun = Instant::now();
    loop {
        match report(writer.id(), asked)? {
            Some((libc::CLD_STOPPED, _)) => break,
            Some((code, status)) => {
                return Err(io::Error::other(format!(
                    "the writer ended ahead of its stop: code {code}, status {status}"
                )));
            }
            None if begun.elapsed() > limit => {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!("the writer ran {limit:?} without its stop"),
                ));
            }
            None => std::thread::sleep(PAUSE),
        }
    }
    let id = writer.id();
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
