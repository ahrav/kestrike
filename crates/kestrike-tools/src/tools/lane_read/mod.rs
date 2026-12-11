//! The tool `lane-read` prints what the lane script reads of a declaration or of a build: one
//! word for each read, which names the inventory's lane or module or the file read. [`declared`] holds the reads of the test inventory and of the checkers'
//! registries, and [`built`] the reads of Cargo's JSON messages.
//!
//! Each word prints what its inline Python program printed for the same file and operands, with
//! the program's exit code, and refuses with exit 1 and one line where the program ended in a
//! traceback.

pub const NAME: &str = "lane-read";

pub mod built;
mod command;
pub mod declared;

pub use command::{USAGE, answer, run};

#[cfg(test)]
mod tests;
