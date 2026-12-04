//! The research-artifact scan judges the tree of one commit, read through Git, by four classes:
//! `benches-path`, `bench-path`, `bench-line` and `profile-output`. [`command`] reads the tool's
//! arguments and calls [`scan`], which returns the exit code.

mod command;
mod rules;
mod scan;

pub use command::command;
pub use scan::scan;

pub const TOOL: &str = "scan-research-artifacts";
