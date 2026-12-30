//! `measure-compare rows --lines FILE --baseline FILE --targets FILE` holds the `MEASURE` lines of
//! one run of the end-to-end benchmark against the benchmark's recorded baseline, with each
//! row's sealed noise floor as the tolerance, and prints one `COMPARE` line for each row of the
//! record and one closing `COMPARED` line. It writes no record of its own.
//!
//! `record` reads the baseline and refuses one that is not whole; `rows` reads the targets file
//! and the lines, compares in exact decimals and writes the report; `command` reads the words
//! and the three files and gives the exit status. The tool names no device kind: the record's
//! `kind`, the targets file's and the prefix of every target agree, or the input is refused.
//! No input states the workload that the run played, so the tool cannot tell a run of another
//! workload from a run of the record's: the caller holds the run's workload to the record's
//! `workload_sha256`.

pub const NAME: &str = "measure-compare";

#[cfg(target_os = "linux")]
mod command;
#[cfg(target_os = "linux")]
mod record;
#[cfg(target_os = "linux")]
mod rows;
#[cfg(target_os = "linux")]
pub use command::run;

/// `run` refuses the comparison with exit 2 on a system other than Linux, where the exact
/// reader of a number's token is not built.
#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"measure-compare: error: the comparison needs Linux\n");
    2
}
