//! The tool `lane-quarantine` runs the quarantine lane: `lane-quarantine EVIDENCE SUMMARY` reads
//! the registry's rows of class `flaky-quarantine` from the tool `select-tests`, runs each
//! ordinary row's recipe through the tool `reproduce-test` with its artifacts under `EVIDENCE`,
//! and appends a line for each row to the file `SUMMARY`. A row is red where its recipe is
//! unusable or its run ends without the verdict the reproducer reports for that exit, and the
//! tool then exits 1 behind one `::error::` line for each red row.
//!
//! [`host`] holds what the lane reads and starts beside the registry, [`rows`] the reading of
//! the registry and a row's recipe, and [`lane`] the run of each row.

pub const NAME: &str = "lane-quarantine";

mod command;
pub mod host;
mod lane;
mod rows;

pub use command::{USAGE, answer, run};

#[cfg(test)]
mod tests;
