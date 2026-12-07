//! `run` requires an empty or unset `PEAK_RSS_HOLD` and appends to `PEAK_RSS_RECORD`.
//! The terminal wait reports peak KiB, which can come from a descendant the child waited for.
//! Starting the child requires Linux 5.11 for `CLOSE_RANGE_CLOEXEC`. On a 32-bit ABI whose
//! `wait4` leaves usage unwritten, every terminal wait fails with `missing peak resident memory`.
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
