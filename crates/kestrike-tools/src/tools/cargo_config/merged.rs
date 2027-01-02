//! [`merged`] and [`printed`] errors report the failure reason without a byte of Cargo's output,
//! because Cargo's standard output and standard error can hold a registry token or a URL with
//! credentials.

use std::ffi::OsStr;
use std::io::{self, Read};
use std::process::{Child, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use crate::environ::Environ;
use crate::git::spawned;
use crate::json::{self, Object, Value};
use crate::process::{
    FIRST_PAUSE, GRACE, Interrupt, Interrupted, POLL, polled, refuse_ignored_sigchld,
};
use crate::python::returncode;
use crate::text::Text;

/// [`printed`] gives Cargo 60 seconds from its own entry, which follows Cargo's start, to exit
/// and to end its standard output.
pub(crate) const LIMIT: Duration = Duration::from_secs(60);

/// [`printed`] reads at most one byte more than this many bytes of Cargo's standard output and
/// refuses an output longer than this.
pub(crate) const CEILING: u64 = 1 << 20;

/// Why there is no table, as the rest of a sentence that opens `cargo config get in DIR`, or that
/// sentence whole.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Unread {
    /// Cargo did not start, or it was reaped and its standard output read to the end, which it
    /// reaches once no process holds it. Behind a kill at a signal no process that Cargo started is
    /// looked for.
    Ended(String),
    /// Cargo was not seen to exit, or its standard output was not read to the end: at the time of the
    /// read's end a process still held it, the output passed [`CEILING`], the read failed, or its
    /// reader did not start or gave no result. A process can still run in Cargo's directory.
    Running(String),
}

impl Unread {
    fn worded(self, words: impl FnOnce(String) -> String) -> Self {
        match self {
            Self::Ended(reason) => Self::Ended(words(reason)),
            Self::Running(reason) => Self::Running(words(reason)),
        }
    }
}

impl From<Unread> for String {
    fn from(unread: Unread) -> Self {
        match unread {
            Unread::Ended(reason) | Unread::Running(reason) => reason,
        }
    }
}

/// `merged` returns the JSON table that `cargo [+TOOLCHAIN] -Zunstable-options config get --format
/// json` prints on standard output when started in `directory` under `environ` with
/// `RUSTC_BOOTSTRAP=1`, which makes a stable Cargo accept the `-Z` option. It is [`merged_under`]
/// with a record of signals of its own, which no handler writes to.
///
/// # Errors
///
/// The errors of [`merged_under`] but for a recorded signal.
pub(crate) fn merged(
    environ: &Environ,
    directory: &OsStr,
    toolchain: Option<&OsStr>,
    limit: Duration,
) -> Result<Object, Unread> {
    merged_under(environ, directory, toolchain, limit, &Interrupt::new())
}

/// `merged_under` is the read of [`merged`] under the caller's record of signals: a signal
/// recorded in `interrupt` ends the read as [`printed`] states, with Cargo reaped.
///
/// # Errors
///
/// `merged_under` returns a sentence for an ignored SIGCHLD, a Cargo that fails to start and each error
/// of [`printed`], a recorded signal included. Each error names `directory` and reports the
/// failure reason.
pub(crate) fn merged_under(
    environ: &Environ,
    directory: &OsStr,
    toolchain: Option<&OsStr>,
    limit: Duration,
    interrupt: &Interrupt,
) -> Result<Object, Unread> {
    let shown = Text::from_os(directory).repr();
    let refused = |words: String| format!("cargo config get in {shown} {words}");
    let ended = |words: String| Unread::Ended(refused(words));
    refuse_ignored_sigchld().map_err(|words| ended(format!("was not started: {words}")))?;
    let child = spawned(environ, "cargo", |cargo| {
        if let Some(toolchain) = toolchain {
            let mut selector = std::ffi::OsString::from("+");
            selector.push(toolchain);
            cargo.arg(selector);
        }
        cargo
            .args(["-Zunstable-options", "config", "get", "--format", "json"])
            .current_dir(directory)
            .env("RUSTC_BOOTSTRAP", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        Ok(())
    })
    .map_err(|error: io::Error| ended(format!("did not start: {error}")))?;
    match printed(child, limit, interrupt) {
        Ok(read) => read.map_err(|unread| unread.worded(refused)),
        Err(stop) => Err(ended(format!("was interrupted by signal {}", stop.0))),
    }
}

/// The handle [`supervised`] holds of a started Cargo. The kill by process id is sound only
/// while the holder keeps the child unreaped and is its one waiter, with SIGCHLD neither
/// ignored nor set with `SA_NOCLDWAIT`.
trait Control {
    /// `try_wait` returns the exit status of an ended child, which reaps it, and `None` for a
    /// child that still runs.
    fn try_wait(&mut self) -> io::Result<Option<ExitStatus>>;

    /// `kill` sends SIGKILL to the unreaped child.
    fn kill(&mut self) -> io::Result<()>;
}

impl Control for Child {
    fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        Child::try_wait(self)
    }

    fn kill(&mut self) -> io::Result<()> {
        Child::kill(self)
    }
}

/// The two bounds of [`supervised`]: `limit` for Cargo's exit and the end of its standard
/// output, and `grace` for the reap that follows SIGKILL and, behind a reap at the limit, once
/// more for the end of the output.
#[derive(Clone, Copy)]
struct Bounds {
    limit: Duration,
    grace: Duration,
}

/// The reader thread sends Cargo's standard output, or the read's error, through this channel.
type Reading = Receiver<io::Result<Vec<u8>>>;

/// What a wait for the reader gave: what it sent, or why nothing came.
type Awaited = Result<io::Result<Vec<u8>>, RecvTimeoutError>;

/// `awaited` waits for the reader's result until `cutoff`, at pauses of at most [`POLL`], and checks
/// `interrupt` after each pause and again when the result arrives.
///
/// # Errors
///
/// A signal recorded in `interrupt`.
fn awaited(
    reading: &Reading,
    cutoff: Option<Instant>,
    interrupt: &Interrupt,
) -> Result<Awaited, Interrupted> {
    let mut pause = FIRST_PAUSE;
    loop {
        let left = cutoff.map(|cutoff| cutoff.saturating_duration_since(Instant::now()));
        let read = reading.recv_timeout(left.map_or(pause, |left| pause.min(left)));
        interrupt.check()?;
        match read {
            Err(RecvTimeoutError::Timeout) if left != Some(Duration::ZERO) => {
                pause = pause.saturating_mul(2).min(POLL);
            }
            read => return Ok(read),
        }
    }
}

/// Whether `read`, a standard output of Cargo, holds no more than [`CEILING`] bytes, so that the
/// reader stopped at the output's end and not behind its bound.
fn whole(read: &[u8]) -> bool {
    u64::try_from(read.len()).is_ok_and(|read| read <= CEILING)
}

/// `reading` starts the thread that takes `stdout` up to one byte past [`CEILING`] and then
/// closes the pipe.
///
/// # Errors
///
/// The thread fails to start.
fn reading(stdout: Option<impl Read + Send + 'static>) -> io::Result<Reading> {
    let (send, receive) = mpsc::channel();
    thread::Builder::new().spawn(move || {
        let mut bytes = Vec::new();
        let read = match stdout {
            Some(stdout) => stdout
                .take(CEILING.saturating_add(1))
                .read_to_end(&mut bytes)
                .map(|_| bytes),
            None => Ok(bytes),
        };
        let _ = send.send(read);
    })?;
    Ok(receive)
}

/// `printed` returns the JSON table that `child`, a started `cargo config get --format json`,
/// prints on standard output. The caller starts `child` with standard output on a pipe and
/// standard error on the null device, and holds the rights [`Control`] asks of its holder.
/// `printed` starts the reader of [`reading`] and supervises Cargo as [`supervised`] does, under
/// `limit` and a grace of [`GRACE`]. When this process traces Cargo, `Child::try_wait` returns a
/// ptrace stop as a status, and `supervised` reads that status as the child's end.
///
/// # Errors
///
/// The errors of [`supervised`].
pub(crate) fn printed(
    mut child: Child,
    limit: Duration,
    interrupt: &Interrupt,
) -> Result<Result<Object, Unread>, Interrupted> {
    let reading = reading(child.stdout.take());
    let bounds = Bounds {
        limit,
        grace: GRACE,
    };
    supervised(child, reading, bounds, interrupt)
}

/// `stopped` sends `cargo` SIGKILL and polls for its exit until `grace` has passed. It returns
/// `None` for a reaped child, and otherwise the clause that ends a refusal: a failed kill, a
/// failed poll, or a child that the last poll at the grace found unreaped. That child stays
/// unreaped and may run on.
fn stopped(cargo: &mut impl Control, grace: Duration) -> Option<String> {
    if let Err(error) = cargo.kill() {
        return Some(format!("it could not be sent SIGKILL: {error}"));
    }
    match polled(grace, POLL, &|| false, || cargo.try_wait()) {
        Ok(Some(_)) => None,
        Ok(None) => Some(format!(
            "it stayed unreaped for {} seconds after SIGKILL",
            grace.as_secs_f64()
        )),
        Err(error) => Some(format!("its exit could not be read after SIGKILL: {error}")),
    }
}

/// `supervised` returns the JSON table that `cargo` prints, read from `reading`, the start of
/// the reader of its standard output. It polls `cargo` for its exit until `limit` after its own
/// entry or a signal recorded in `interrupt`, at pauses of at most [`POLL`]. The reader has until
/// the same instant to reach the output's end or one byte past [`CEILING`], by [`awaited`].
///
/// A `cargo` that runs at the limit or at a recorded signal, and one whose reader failed to
/// start, gets SIGKILL and a reap bounded by `grace`, as [`stopped`] states. Behind a reap at the
/// limit the reader has until `grace` once more to reach the output's end, by [`awaited`] as well.
/// `supervised`
/// therefore returns within `limit` and twice `grace` and the pauses between polls, and one call
/// of [`Control::try_wait`] or [`Control::kill`] has no bound of its own.
///
/// # Errors
///
/// The outer error is a signal recorded in `interrupt`, once `cargo` is reaped. The inner error
/// is the rest of a sentence that opens `cargo config get in DIR`: a reader thread that failed
/// to start or ends without a result, a failed poll or read, a run or an output past `limit`,
/// an output of more than [`CEILING`] bytes, a nonzero exit or a signal death of Cargo with its
/// code or signal, and printed bytes that are invalid UTF-8, invalid JSON, JSON with a repeated
/// key or a JSON value other than a table. Where [`stopped`] returns a clause, the inner error
/// is the cause, `; ` and that clause, and the cause of a recorded signal reads `was interrupted
/// by signal N`. A failed poll ahead of the limit sends no signal, since the process id may then
/// name another process. An inner error is [`Unread::Running`] behind such a clause, behind a
/// failed poll, and for an output that was not read to its end.
fn supervised(
    mut cargo: impl Control,
    reading: io::Result<Reading>,
    bounds: Bounds,
    interrupt: &Interrupt,
) -> Result<Result<Object, Unread>, Interrupted> {
    let Bounds { limit, grace } = bounds;
    let uncaptured = |error: &dyn std::fmt::Display| format!("was not captured: {error}");
    let late = || format!("did not end within {} seconds", limit.as_secs_f64());
    let left_unreaped =
        |cause: String, clause: String| Unread::Running(format!("{cause}; {clause}"));
    let cutoff = Instant::now().checked_add(limit);
    let receive = match reading {
        Ok(receive) => receive,
        Err(start) => {
            return match stopped(&mut cargo, grace) {
                None => interrupt
                    .check()
                    .map(|()| Err(Unread::Running(uncaptured(&start)))),
                Some(clause) => Ok(Err(left_unreaped(uncaptured(&start), clause))),
            };
        }
    };
    let left = cutoff.map_or(limit, |cutoff| {
        cutoff.saturating_duration_since(Instant::now())
    });
    let recorded = || interrupt.recorded().is_some();
    let status = match polled(left, POLL, &recorded, || cargo.try_wait()) {
        Ok(Some(status)) => status,
        Ok(None) => {
            let stop = interrupt.check();
            let cause = match stop {
                Ok(()) => late(),
                Err(Interrupted(signal)) => format!("was interrupted by signal {signal}"),
            };
            return match (stopped(&mut cargo, grace), stop) {
                (None, Ok(())) => {
                    let cutoff = Instant::now().checked_add(grace);
                    Ok(Err(match awaited(&receive, cutoff, interrupt)? {
                        Ok(Ok(bytes)) if whole(&bytes) => Unread::Ended(cause),
                        _ => Unread::Running(cause),
                    }))
                }
                (None, Err(stop)) => Err(stop),
                (Some(clause), _) => Ok(Err(left_unreaped(cause, clause))),
            };
        }
        Err(error) => return Ok(Err(Unread::Running(uncaptured(&error)))),
    };
    let unended = match awaited(&receive, cutoff, interrupt)? {
        Ok(Ok(bytes)) if whole(&bytes) => return Ok(table(status, bytes).map_err(Unread::Ended)),
        Ok(Ok(_)) => format!("printed more than {CEILING} bytes on standard output"),
        Ok(Err(error)) => uncaptured(&error),
        Err(RecvTimeoutError::Timeout) => late(),
        Err(RecvTimeoutError::Disconnected) => {
            uncaptured(&"the reader of its standard output ended without a result")
        }
    };
    Ok(Err(Unread::Running(unended)))
}

/// `table` reads `printed`, the whole standard output of a Cargo that ended with `status`, as one
/// JSON table.
fn table(status: ExitStatus, printed: Vec<u8>) -> Result<Object, String> {
    let code = returncode(status);
    if code != 0 {
        let ended = if code < 0 {
            format!("died with signal {}", code.unsigned_abs())
        } else {
            format!("exited {code}")
        };
        return Err(format!(
            "{ended}; its standard error is withheld, since it can quote a configuration value"
        ));
    }
    let printed = String::from_utf8(printed)
        .map_err(|_| "printed bytes that are invalid UTF-8".to_owned())?;
    match json::parse_unique(&printed) {
        Ok(Value::Object(config)) => Ok(config),
        Ok(_) => Err("printed a JSON value other than a table".to_owned()),
        Err(json::UniqueError::Repeated(..)) => {
            Err("printed a table that repeats a key".to_owned())
        }
        Err(json::UniqueError::Syntax(error)) => Err(format!(
            "printed invalid JSON at byte {}: {}",
            error.offset(),
            error.reason()
        )),
    }
}

#[cfg(test)]
#[path = "merged_tests.rs"]
mod tests;
