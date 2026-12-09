//! `run` writes to `stderr` before `stdout`, even when both share a destination.

use std::ffi::OsString;
use std::io::{self, Write};

use super::{arguments, gate, report::Output};
use crate::args::Parsed;

const STREAM_FAILED: u8 = 120;

fn deliver(stream: &mut dyn Write, bytes: &[u8]) -> io::Result<()> {
    if bytes.is_empty() {
        return Ok(());
    }
    stream.write_all(bytes)?;
    stream.flush()
}

/// Stdout takes the help or JSON document; stderr takes usage errors and refusal reasons.
/// Help and admission return 0. A refusal returns 1. A container result for a policy job,
/// excessive nesting or a failed reader reservation returns 1 with a diagnostic alone.
/// Command-line errors and crash documents return 2. A write or flush error on either
/// nonempty stream takes precedence and returns 120. The return code alone reports a delivery error.
pub fn run(
    args: &[OsString],
    results: Option<&[u8]>,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> u8 {
    let output = match arguments::parse(args) {
        Parsed::Run(values) => gate::judge(values.get("--event"), values.get("--action"), results),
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
