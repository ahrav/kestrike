//! The tool `scan-research-artifacts`, whose rules stand in [`crate::research_artifacts`].

use std::ffi::OsString;
use std::io;
use std::os::fd::AsFd;
use std::path::Path;

use crate::stream::{catch_file_size_signal, emit};

pub const NAME: &str = crate::research_artifacts::TOOL;

/// `run` writes one line on standard error and returns 2 where SIGXFSZ cannot be caught, or 120
/// where that write returns an error; under the default action of SIGXFSZ, a write of that line past
/// the soft file size limit ends the process by the signal. Otherwise it returns the exit of
/// [`crate::research_artifacts::command`].
pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    if let Err(error) = catch_file_size_signal() {
        let line = format!("{NAME}: SIGXFSZ cannot be caught: {error}\n");
        return emit(io::stderr().as_fd(), &line).map_or(120, |()| 2);
    }
    crate::research_artifacts::command(args)
}
