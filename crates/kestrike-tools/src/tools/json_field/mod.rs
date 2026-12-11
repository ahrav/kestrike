//! The tool `json-field` prints one member of a JSON file: `json-field FILE KEY [KEY ...]` prints
//! what Python's `print(json.load(open(FILE))[KEY]...)` prints, and `json-field --lines FILE KEY
//! [KEY ...]` what `print("\n".join(...))` prints of the same member. The lane script reads its
//! declarations, a judge's report and an identity record through it.
//!
//! [`document`] holds the reads and the endings this tool shares with the other lane tools.

pub const NAME: &str = "json-field";

mod command;
pub mod document;

pub use command::{USAGE, answer, run};

#[cfg(test)]
pub(crate) mod replay_support;
#[cfg(test)]
mod tests;
