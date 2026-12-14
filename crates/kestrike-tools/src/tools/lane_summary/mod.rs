//! The tool `lane-summary` writes a lane's lines for the job's step summary. `lane-summary
//! barriers REPORT SUMMARY CODE` and `lane-summary tag-compare REPORT SUMMARY CODE` append the
//! heading and the site lines of a scan's report to the file `SUMMARY`, with `CODE` as the
//! scan's exit; [`scans`] holds both. `lane-summary report LANE EVIDENCE MODULE` prints the
//! summary of a lane's judgment from its evidence directory; [`report`] holds its entry.

pub const NAME: &str = "lane-summary";

mod checkers;
mod command;
mod envelopes;
mod loom;
pub mod report;
pub mod scans;
mod suites;
mod values;

pub use command::{USAGE, answer, run};

#[cfg(test)]
mod loom_tests;
#[cfg(test)]
mod tests;
