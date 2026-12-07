//! The peak record pairs each waited child's basename and end with its maximum resident KiB.
//! The caller trusts the binary it starts and the directory it names for the record.

mod check;
mod entry;
mod pattern;
mod run;
#[cfg(test)]
#[path = "peak_rss_tests.rs"]
mod tests;

pub use check::verdict;
pub use entry::entry;
