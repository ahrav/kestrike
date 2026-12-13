//! The command line of `lane-quarantine`.

use std::ffi::OsString;
use std::path::Path;

use super::NAME;
use super::host::{Host, names, started};
use super::lane::quarantine;
use crate::environ::Environ;
use crate::tools::json_field::document::{Stop, finish};

pub const USAGE: &str = "usage: lane-quarantine EVIDENCE SUMMARY";

/// The ending of `lane-quarantine` for `args` in the surroundings `host`.
///
/// # Errors
///
/// `answer` returns exit 2 with the usage for another count of operands, and the lane's own
/// ending.
pub fn answer(args: &[OsString], host: &Host<'_>) -> Result<String, Stop> {
    match args {
        [evidence, summary] => quarantine(host, evidence, summary),
        _ => Err(Stop::exit(2, USAGE)),
    }
}

/// `run` ends as [`finish`] ends [`answer`] on `args`, with the working directory, this
/// process's environment and the commands of its `PATH` as the lane's surroundings.
pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    let top = Path::new(".");
    let environ: Environ = std::env::vars_os().collect();
    let host = Host {
        top,
        env: &|name| std::env::var_os(name),
        start: &|start| started(top, &environ, start),
        names: &names,
    };
    finish(NAME, || answer(args, &host))
}
