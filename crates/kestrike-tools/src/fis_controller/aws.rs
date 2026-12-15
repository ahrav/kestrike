//! [`Aws`] runs the `--aws` command as one child process per call. At the call's `limit`, counted
//! from the spawn's return, the child gets SIGKILL, and the call returns once it is reaped.
//! [`Aws::new`] shell-splits `--aws`; [`Aws::call`] appends its `words` as separate arguments.
//! The child inherits the caller's environment and standard input, and starts with each signal the
//! caller ignores still ignored, SIGXFSZ among them where the calling process ignores it.
//! For `fis start-experiment`, `AWS_MAX_ATTEMPTS=1` limits the AWS CLI to its initial request attempt.
//! The reply is the JSON value of the standard output of a child that exits 0.
//! [`Aws::call`] returns `Ok(None)` on launch failure, unsuccessful exit, timeout, invalid UTF-8, or invalid JSON.
//! [`Aws::call`] checks `record` after `output` returns, so a pending interruption takes precedence over the child's result.

use std::ffi::OsString;
use std::io;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::Duration;

use super::failure::Failure;
use super::operator::Operator;
use crate::host_stop::{Ended, Interrupted, Record, SLICE, output};
use crate::json::{self, Value};
use crate::process::refuse_ignored_sigchld;
use crate::shell;
use crate::text::Text;

/// The `--aws` command, split once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Aws {
    command: Vec<Text>,
}

impl Aws {
    /// # Errors
    ///
    /// [`Failure::Refused`] with `No closing quotation` for text that ends inside a quotation, and
    /// with `No escaped character` for text that ends after an unescaped backslash.
    pub fn new(aws: &Text) -> Result<Self, Failure> {
        let command = shell::split(aws).map_err(|error| {
            Failure::Refused(Text::from(match error {
                shell::Error::UnclosedQuotation => "No closing quotation",
                shell::Error::TrailingBackslash => "No escaped character",
            }))
        })?;
        Ok(Self { command })
    }

    /// If a command word contains an unrepresentable surrogate, [`Aws::call`] returns `Ok(None)` before launching the child.
    /// [`Aws::call`] makes no test of a spent limit: handed a zero `limit`, it starts the child and
    /// kills it at the first turn of the wait. A caller that holds a deadline asks through
    /// [`call`](super::call), which reaches the seam only with a positive limit.
    ///
    /// # Errors
    ///
    /// The signal an armed record raised before the start, during the wait or after it.
    pub fn call(
        &self,
        record: &mut Record<'_>,
        words: &[OsString],
        limit: Duration,
    ) -> Result<Option<Value>, Interrupted> {
        record.read()?;
        let Some(child) = self.child(words) else {
            return Ok(None);
        };
        let ended = output(record, child, &[], limit);
        reply(record, ended)
    }

    /// `starts` starts the child that [`Aws::call`] starts for `words` and stops it through
    /// [`stop`], whose result it returns. It returns `false` where [`Aws::call`] starts none or the
    /// spawn fails. [`call`](super::call) reads `false` as no reply, as [`Aws::call`] reads a child
    /// it could not stop at its limit, so `false` leaves open whether the command ran.
    ///
    /// When [`stop`]'s look reports a child status, including a traced stop, which indicates that
    /// the child is suspended, `starts` proceeds directly to the wait and returns `true` if the
    /// wait succeeds or reports `ECHILD`; after a traced stop, the child remains unreaped.
    ///
    /// Killing by process ID requires the caller to remain the child's sole waiter from spawn to
    /// return. Throughout that interval, the caller handles all child waits in the process, and
    /// SIGCHLD must retain its default disposition or an installed handler, with `SA_NOCLDWAIT`
    /// clear. `starts` checks the disposition once before the spawn. A child that survives a
    /// failed kill and writes to neither pipe holds `starts` until that child ends or the armed
    /// record raises a signal. A look that fails with an error other than `ECHILD` keeps
    /// `starts` polling the child's status.
    ///
    /// # Errors
    ///
    /// The signal an armed record raised before the start, after a kill that failed with an
    /// error other than `ESRCH`, or after the wait.
    pub fn starts(&self, record: &mut Record<'_>, words: &[OsString]) -> Result<bool, Interrupted> {
        self.started_by(record, words, Child::kill, Child::wait)
    }

    /// `started_by` implements [`Aws::starts`] using `kill` and `wait` to stop the child.
    fn started_by(
        &self,
        record: &mut Record<'_>,
        words: &[OsString],
        kill: impl FnOnce(&mut Child) -> io::Result<()>,
        wait: impl FnOnce(&mut Child) -> io::Result<ExitStatus>,
    ) -> Result<bool, Interrupted> {
        record.read()?;
        let Some(mut command) = self.child(words) else {
            return Ok(false);
        };
        if refuse_ignored_sigchld().is_err() {
            return Ok(false);
        }
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        let Ok(child) = command.spawn() else {
            return Ok(false);
        };
        let stopped = stop(record, child, Child::try_wait, kill, wait)?;
        record.read()?;
        Ok(stopped)
    }

    fn child(&self, words: &[OsString]) -> Option<Command> {
        let command = self
            .command
            .iter()
            .map(Text::to_os)
            .collect::<Option<Vec<OsString>>>()?;
        let mut argv = command.into_iter().chain(words.iter().cloned());
        let mut child = Command::new(argv.next()?);
        child.args(argv).stdin(Stdio::inherit());
        if words.len() >= 2 && words[0] == "fis" && words[1] == "start-experiment" {
            child.env("AWS_MAX_ATTEMPTS", "1");
        }
        Some(child)
    }
}

/// `stop` returns `true` when both steps confirm the child: `look` returns a status or fails with
/// `ECHILD`, or `kill` succeeds or fails with `ESRCH`; and `wait` succeeds or fails with `ECHILD`.
/// A `true` result sends [`call`](super::call) on to the limit's overflow, and `false` reads there
/// as no reply.
///
/// `stop` calls `look` first, which reads the child's status without blocking. If `look` returns a
/// status, including a traced stop, `stop` skips `kill`. The child remains unreaped after a
/// traced stop. If
/// `look` fails with `ECHILD`, the child is gone and `stop` sends no signal. If `look` returns
/// `Ok(None)` or an error other than `ECHILD`, `stop` calls `kill`: a failure with `ESRCH` finds
/// the child gone, and any other failure gives `false`.
///
/// `stop` then closes the read ends of the child's two pipes and calls `wait`. If those were the
/// last readers, the child's next write raises `SIGPIPE` or fails with `EPIPE`; the child can
/// survive the write. A `wait` that fails with `ECHILD` finds the child gone, and any other
/// failed `wait` gives `false`.
///
/// After a `kill` that failed with another error than `ESRCH`, the child can run on. Ahead of
/// `wait`, `stop` then reads `record` and calls `look` once a [`SLICE`] until `look` returns a
/// status or fails with `ECHILD`.
///
/// # Errors
///
/// After `kill` fails with an error other than `ESRCH`, `stop` propagates any interruption from
/// `record.read()`. It calls `look` once more first, which reaps a child that has ended.
fn stop(
    record: &mut Record<'_>,
    mut child: Child,
    mut look: impl FnMut(&mut Child) -> io::Result<Option<ExitStatus>>,
    kill: impl FnOnce(&mut Child) -> io::Result<()>,
    wait: impl FnOnce(&mut Child) -> io::Result<ExitStatus>,
) -> Result<bool, Interrupted> {
    let gone = |error: &io::Error, errno: i32| error.raw_os_error() == Some(errno);
    let runs = match look(&mut child) {
        Ok(status) => status.is_none(),
        Err(error) => !gone(&error, libc::ECHILD),
    };
    let ended = !runs
        || match kill(&mut child) {
            Ok(()) => true,
            Err(error) => gone(&error, libc::ESRCH),
        };
    drop((child.stdout.take(), child.stderr.take()));
    if !ended {
        loop {
            if let Err(signal) = record.read() {
                let _ = look(&mut child);
                return Err(signal);
            }
            match look(&mut child) {
                Ok(None) => {}
                Err(error) if !gone(&error, libc::ECHILD) => {}
                _ => break,
            }
            std::thread::sleep(SLICE);
        }
    }
    let reaped = match wait(&mut child) {
        Ok(_) => true,
        Err(error) => gone(&error, libc::ECHILD),
    };
    Ok(ended && reaped)
}

/// An interruption from `record.read()` takes precedence over any `ended` result.
fn reply(
    record: &mut Record<'_>,
    ended: Result<String, Ended>,
) -> Result<Option<Value>, Interrupted> {
    record.read()?;
    match ended {
        Ok(stdout) => Ok(json::parse(&stdout).ok()),
        Err(Ended::Interrupted(signal)) => Err(signal),
        Err(Ended::Failed(_)) => Ok(None),
    }
}

/// The words of one call: `call`, then `--region`, the contract's region, `--output` and `json`.
/// [`words`] returns `None` if the region or a `call` word contains U+0000 or a surrogate that an OS
/// argument cannot represent.
pub fn words(call: &[&Text], operator: &Operator) -> Option<Vec<OsString>> {
    let region = argument(operator.region())?;
    let mut words = call
        .iter()
        .map(|word| argument(word))
        .collect::<Option<Vec<OsString>>>()?;
    words.extend([
        OsString::from("--region"),
        region,
        OsString::from("--output"),
        OsString::from("json"),
    ]);
    Some(words)
}

/// `word` as one OS argument, or `None` for a word that holds U+0000, which ends an argument, or a
/// surrogate that [`Text::to_os`] refuses.
fn argument(word: &Text) -> Option<OsString> {
    if word.code_points().any(|code| code == 0) {
        return None;
    }
    word.to_os()
}

#[cfg(test)]
#[path = "aws_tests.rs"]
mod tests;
