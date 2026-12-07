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
    let (code, message) = match run.save() {
        Err(Stop::Fault(fault) | Stop::Refused { reason: fault, .. }) => (
            REJECTED,
            text!(
                RESULTS[REJECTED as usize],
                ": artifact.json could not be written (",
                &fault,
                "); ",
                message
            ),
        ),
        Ok(()) => {
            if let Some(dir) = run.dir() {
                let line = text!(ANNOUNCEMENT, &dir.join("artifact.json"));
                if written(err, &line).is_err() {
                    return STREAM_FAILED;
                }
            }
            (code, message.clone())
        }
    };
    written(out, &message).map_or(STREAM_FAILED, |()| code)
}

fn written(stream: &mut dyn Write, line: &Text) -> io::Result<()> {
    stream.write_all(format!("{line}\n").as_bytes())?;
    stream.flush()
}

#[cfg(test)]
#[path = "finish_tests.rs"]
mod tests;
