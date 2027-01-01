//! The tool `lane-read` prints what the lane script reads of a declaration or of a build: one
//! word for each read, which names the inventory's lane or module or the file read. [`declared`] holds the reads of the test inventory and of the checkers'
//! registries. [`built`] reads Cargo's JSON messages, and [`listed`] compares two `cargo tree`
//! listings. [`unheld`] checks `unheld.txt` against the `MOUNT_CASE` list.
//! [`killed`] reads the end file. `exact`, which Linux alone builds, walks the checkout's
//! names.

pub const NAME: &str = "lane-read";

mod artifact;
pub mod built;
mod command;
pub mod declared;
#[cfg(target_os = "linux")]
mod evidence;
#[cfg(target_os = "linux")]
mod exact;
pub mod killed;
pub mod listed;
pub mod unheld;

pub use command::{USAGE, answer, run};

#[cfg(test)]
mod tests;
