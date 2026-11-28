#![doc = include_str!("help.md")]
//!
//! # Trust
//!
//! `run` acts with the authority of the user who starts it: it trusts the checkout it is started from and
//! the work directory it is given, makes the copy and the evidence directories there with the mode a
//! plain `mkdir` gets under the umask, and runs each test the catalog names on the copy.
//!
//! The content the checkout tracks is judged, and its author holds no authority of the run. `check` and
//! `run` read no source through a tracked path or link that leaves the checkout, hold each GenMC case
//! name and each loom test's log name to one file-name component before a path is built from it, and
//! `run` holds its copy to the tree of the revision it reports.

pub const NAME: &str = "weaken-orderings";

#[cfg(target_os = "linux")]
mod command;
#[cfg(target_os = "linux")]
mod execute;
#[cfg(target_os = "linux")]
mod files;
#[cfg(target_os = "linux")]
mod halt;
#[cfg(target_os = "linux")]
mod pins;
#[cfg(target_os = "linux")]
mod run;
#[cfg(target_os = "linux")]
mod runner;

#[cfg(target_os = "linux")]
pub use command::run;

/// `run` refuses the run with exit 2 on a host other than Linux, whose process and file controls the run
/// needs.
#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"weaken-orderings: error: the tool needs Linux\n");
    2
}
