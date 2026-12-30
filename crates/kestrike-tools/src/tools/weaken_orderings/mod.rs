#![doc = include_str!("help.md")]
//!
//! # Trust
//!
//! `run` acts with the authority of the user who starts it: it trusts the checkout it is started from and
//! the work directory it is given, makes the copy and the evidence directories there with the mode a
//! plain `mkdir` gets under the umask, and runs each test the catalog names on the copy.
//!
//! The content the checkout tracks is judged, and its author holds no authority of the run. `check` and
//! `run` read no crate source, module file, listed file, entry of the declared kernel package or
//! declared file of the GenMC judgments through a tracked path or link that leaves the checkout; the
//! catalog, the declarations, the litmus list and the obligation records are read where a link at their
//! paths leads, and build state under a `target` component of the kernel package is set aside. They hold
//! each GenMC case name and each loom test's log name to one file-name component before a path is built
//! from it, and `run` holds the files and links of its copy to the tree of the revision it reports.
//! These hold the tool's own reads: a lane or a test the run starts reads what the copy's content has it
//! read.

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
#[cfg(target_os = "linux")]
pub(crate) use pins::{NATIVE, TERM, scalars};
#[cfg(target_os = "linux")]
pub(crate) use runner::loom_entries;

/// `run` refuses the run with exit 2 on a host other than Linux, whose process and file controls the run
/// needs.
#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"weaken-orderings: error: the tool needs Linux\n");
    2
}
