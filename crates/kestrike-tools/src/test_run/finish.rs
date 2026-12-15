//! After saving the record with its `result` and `exit`, [`finish`] announces the `artifact.json` path on
//! `err` before writing the verdict to `out`, so a reader of the announcement finds the saved ending.

use std::io::{self, Write};

use super::build::integer;
use super::run::Run;
use super::{REJECTED, Stop};
use crate::json::Value;
use crate::red_green::runner::{ANNOUNCEMENT, RESULTS};
use crate::text::{Text, text};

/// The exit of a run whose write to `out` or `err` fails.
pub const STREAM_FAILED: i32 = 120;

/// `finish` sets the record's `result` to `message` and its `exit` to `code`, saves, then writes
/// `artifact: <directory>/artifact.json` and a line feed to `err` where the run has a directory, then
/// `message` and a line feed to `out`, and returns `code`. Before [`Run::open`], `finish` updates the
/// record only in memory and sends only the result line to `out`. `finish` uses [`Text`]'s `Display`
/// format and flushes each line.
///
/// Where the save fails, `finish` returns [`REJECTED`] and writes to `out` alone the message
/// `rejected input: artifact.json could not be written (<fault>); <message>`. `<fault>` comes from the
/// payload of `Stop::Fault` or the `reason` field of `Stop::Refused`. The in-memory record keeps
/// `message` and `code`.
///
/// `finish` returns [`STREAM_FAILED`] where a write or a flush fails. If writing or flushing `err`
/// fails, `finish` returns before writing to `out`. A second call saves and writes again.
///
/// `finish` proceeds regardless of the run's [`Interrupt`](crate::process::Interrupt) state and leaves
/// every signal disposition as the caller set it. The save's write past the soft file size limit returns
/// `EFBIG` when the caller ignores or catches SIGXFSZ. `finish` returns [`REJECTED`] if it writes and
/// flushes the rejection line, or [`STREAM_FAILED`] if either operation fails.
pub fn finish(
    run: &mut Run<'_>,
    code: i32,
    message: &Text,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    run.record_mut()
        .insert("result", Value::String(message.clone()));
    run.record_mut()
        .insert("exit", Value::Integer(integer(code)));
    let (code, message, saved) = match run.save() {
        Err(Stop::Fault(fault) | Stop::Refused { reason: fault, .. }) => (
            REJECTED,
            text!(
                RESULTS[REJECTED as usize],
                ": artifact.json could not be written (",
                &fault,
                "); ",
                message
            ),
            false,
        ),
        Ok(()) => (code, message.clone(), true),
    };
    let announced = run.dir().filter(|_| saved);
    announced
        .map_or(Ok(()), |dir| {
            written(err, &text!(ANNOUNCEMENT, &dir.join("artifact.json")))
        })
        .and_then(|()| written(out, &message))
        .map_or(STREAM_FAILED, |()| code)
}

fn written(stream: &mut dyn Write, line: &Text) -> io::Result<()> {
    stream.write_all(format!("{line}\n").as_bytes())?;
    stream.flush()
}

#[cfg(test)]
#[path = "finish_tests.rs"]
mod tests;
