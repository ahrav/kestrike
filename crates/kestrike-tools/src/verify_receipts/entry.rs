//! `run` writes to `stderr` before `stdout`, even when both share a destination.

use std::ffi::OsString;
use std::io::Write;

use super::{arguments, gate, report::Output};
use crate::args::Parsed;

/// Help and admission return 0. Refusals and interrupted judgments return 1; command-line
/// errors and crash documents return 2. A failed write takes precedence and returns 120.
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
    let diagnostic = stderr.write_all(output.stderr.as_bytes());
    let document = stdout.write_all(output.stdout.as_bytes());
    if diagnostic.is_ok() && document.is_ok() {
        output.code
    } else {
        120
    }
}
