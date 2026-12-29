//! `run` appends to `PEAK_RSS_RECORD`, and starts the child in the hold of the directory that a
//! nonempty `PEAK_RSS_HOLD` names; `holds` probes that hold.
//! The terminal wait reports peak KiB, which can come from a descendant the child waited for.
//! Starting the child requires Linux 5.11 for `CLOSE_RANGE_CLOEXEC`. On a 32-bit ABI whose
//! `wait4` leaves usage unwritten, every terminal wait fails with `missing peak resident memory`.
//! `check` compares the largest matching peak with a MiB bound.
//! `run` copies libtest's log of a child named `<target>-<hash>` into the directory that a nonempty
//! `PEAK_RSS_OUTCOMES` names.
//! The caller trusts the binary it starts and the directory it names for the record.

mod check;
mod entry;
mod hold;
mod pattern;
mod run;
#[cfg(test)]
#[path = "peak_rss_tests.rs"]
mod tests;

pub use check::{own_verdict, unrun, verdict};
pub use entry::entry;
pub use hold::{Step, Tried, probe, try_create};
