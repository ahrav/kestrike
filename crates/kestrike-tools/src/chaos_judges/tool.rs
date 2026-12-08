//! The judge tool catches SIGXFSZ before judging one row with the supplied family on the process's
//! own standard output and standard error.

use std::ffi::OsString;
use std::io;
use std::os::fd::AsFd as _;
use std::path::Path;

use crate::stream::{catch_file_size_signal, emit};

use super::core::{Family, INVALID, Start, judge};

/// `run` judges the row `args` name with `family`, under the receipt command word `tool`, and returns
/// the judgement's exit. Where SIGXFSZ cannot be caught, `run` writes one line on standard error and
/// returns 2, or 120 where that line fails.
pub fn run(tool: &str, top: &Path, args: &[OsString], family: &mut dyn Family) -> u8 {
    if let Err(error) = catch_file_size_signal() {
        let line = format!("{tool}: SIGXFSZ cannot be caught: {error}\n");
        return emit(io::stderr().as_fd(), &line).map_or(120, |()| INVALID.exit());
    }
    let start = Start { top, tool };
    judge(
        &start,
        args,
        family,
        &mut io::stdout().lock(),
        &mut io::stderr().lock(),
    )
}
