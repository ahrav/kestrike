//! `run` writes to `stderr` before `stdout`, even when both share a destination.

use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

#[cfg(target_os = "linux")]
use super::admit;
#[cfg(target_os = "linux")]
use super::aggregate_command;
use super::{arguments, gate, report::Output};
use crate::args::{Parsed, Values};
use crate::environ::{self, Environ};

const STREAM_FAILED: u8 = 120;

fn deliver(stream: &mut dyn Write, bytes: &[u8]) -> io::Result<()> {
    if bytes.is_empty() {
        return Ok(());
    }
    stream.write_all(bytes)?;
    stream.flush()
}

#[cfg_attr(
    not(target_os = "linux"),
    expect(
        unused_variables,
        reason = "the commands that read `top` and `environ` build on Linux alone"
    )
)]
fn judged(top: &Path, values: &Values, environ: &Environ, results: Option<&[u8]>) -> Output {
    match values.get("command").and_then(OsStr::to_str) {
        #[cfg(target_os = "linux")]
        Some("admit") => admit::admit(top, values.get("--base"), values.all("--ledger"), environ),
        #[cfg(target_os = "linux")]
        Some("aggregate") => aggregate_command::aggregate_command(top, values, environ),
        Some("gate") => gate::judge(values.get("--event"), values.get("--action"), results),
        #[cfg(target_os = "linux")]
        Some("receipt" | "credit") => super::command::lane_command(top, values, environ),
        #[cfg(target_os = "linux")]
        Some("row") => super::row::row_command(top, values, environ),
        Some(command) => Output::crashed(
            command,
            format!("Crash: the command {command} has no judgment in this tool"),
        ),
        None => Output::diagnostic(2, String::new()),
    }
}

/// `serve` runs the command `args` name with the checkout at `top` and the variables of
/// `environ`. Stdout takes the help or JSON document; stderr takes usage errors, notices and
/// refusal reasons. Help and admission return 0. A refusal returns 1. A container result for a
/// policy job, excessive nesting or a failed reader reservation returns 1 with a diagnostic alone.
/// Command-line errors and crash documents return 2. The command `row` returns its row's verdict:
/// 0 credited, 1 a mismatch, 3 an incomplete run, and 2 a tool failure or a refused request. A
/// write or flush error on either nonempty stream takes precedence and returns 120. The return
/// code alone reports a delivery error.
///
/// A `row` run takes the process's signals from its read of the commit that `HEAD` names on,
/// ahead of every read of the checkout's files: it installs handlers of SIGINT, SIGTERM and SIGHUP there, leaves them
/// installed, and a signal it recorded stays recorded. A run that ends ahead of that point
/// installs none. A `row` run belongs in a process of its own, as the tool's executable gives
/// it; a caller that goes on in the same process inherits the handlers and the recorded
/// signal.
///
/// A `row` run stages the admission's census and makes each scratch copy under one temporary
/// directory, which the `TMPDIR` of
/// `environ` and the process's own temporary directory both name: a run refuses an `environ`
/// whose `TMPDIR` resolves to another directory than the process's. A receipt is staged in a
/// directory of its own inside the directory of the receipt's place.
pub fn serve(
    top: &Path,
    args: &[OsString],
    environ: &Environ,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> u8 {
    let results = environ::get(environ, "RESULTS").map(|value| value.as_bytes());
    delivered(top, args, (environ, results), stdout, stderr)
}

pub(super) fn delivered(
    top: &Path,
    args: &[OsString],
    (environ, results): (&Environ, Option<&[u8]>),
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> u8 {
    let output = match arguments::parse(args) {
        Parsed::Run(values) => judged(top, &values, environ, results),
        Parsed::Help(stdout) => Output {
            code: 0,
            stdout,
            stderr: String::new(),
        },
        Parsed::Refused { code, text } => Output::diagnostic(code, text),
    };
    let diagnostic = deliver(stderr, output.stderr.as_bytes());
    let document = deliver(stdout, output.stdout.as_bytes());
    if diagnostic.is_ok() && document.is_ok() {
        output.code
    } else {
        STREAM_FAILED
    }
}

pub fn run(
    args: &[OsString],
    results: Option<&[u8]>,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> u8 {
    delivered(
        Path::new(""),
        args,
        (&Environ::new(), results),
        stdout,
        stderr,
    )
}
