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
use std::process::{Command, Stdio};
use std::time::Duration;

use super::failure::Failure;
use super::operator::Operator;
use crate::host_stop::{Ended, Interrupted, Record, output};
use crate::json::{self, Value};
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
        let Some(command) = self
            .command
            .iter()
            .map(Text::to_os)
            .collect::<Option<Vec<OsString>>>()
        else {
            return Ok(None);
        };
        let mut argv = command.into_iter().chain(words.iter().cloned());
        let Some(program) = argv.next() else {
            return Ok(None);
        };
        let mut child = Command::new(program);
        child.args(argv).stdin(Stdio::inherit());
        if words.len() >= 2 && words[0] == "fis" && words[1] == "start-experiment" {
            child.env("AWS_MAX_ATTEMPTS", "1");
        }
        let ended = output(record, child, &[], limit);
        reply(record, ended)
    }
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
