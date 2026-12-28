//! The research-artifact scan judges the tree of one commit, read through Git, by seven classes:
//! `bench-target`, `bench-crate`, `benches-path`, `bench-path`, `bench-line`, `profile-output` and
//! `stale-admission`, with the entries of `verification/end-to-end-benchmarks.json` admitting an
//! end-to-end benchmark, and the profile that guides the release build where its bytes are those its
//! record states. [`command`] reads the tool's arguments and calls [`scan`], which returns the exit
//! code.

mod admissions;
mod command;
mod manifests;
mod rules;
mod scan;

pub use command::command;
pub(crate) use manifests::on_stack;
pub(crate) use rules::{Entry, tree_entries};
pub use scan::scan;

pub const TOOL: &str = "scan-research-artifacts";
