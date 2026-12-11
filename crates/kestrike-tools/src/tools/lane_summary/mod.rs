//! The tool `lane-summary` writes a lane's lines for the job's step summary. `lane-summary
//! barriers REPORT SUMMARY CODE` and `lane-summary tag-compare REPORT SUMMARY CODE` append the
//! heading and the site lines of a scan's report to the file `SUMMARY`, with `CODE` as the
//! scan's exit; [`scans`] holds both.

pub const NAME: &str = "lane-summary";

mod command;
pub mod scans;

pub use command::{USAGE, answer, run};

#[cfg(test)]
mod tests;
