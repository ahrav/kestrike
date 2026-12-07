//! `run` requires an empty or unset `PEAK_RSS_HOLD` and appends to `PEAK_RSS_RECORD`.
//! The terminal wait reports peak KiB, which can come from a descendant the child waited for.
//! A terminal status without a peak is a wait failure and leaves the record unchanged.
//! `check` compares the largest matching peak with a MiB bound.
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
