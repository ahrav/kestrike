//! `measure-raw-pair` reads the two raw samples files of a device kind's ceiling run, the volume's and the
//! wire's, and prints a `MEASURE` line for each of the kind's seven rows that has a value. `plan` prints the
//! figures of a workload file that the
//! raw cases of the cache crate's test build run by.
//!
//! The tool's files other than its `_tests.rs` cases name `std`, the `measure` module and each other alone.
//! [`schedule`] builds the tape again from the workload and the seed, [`raw`] refuses a samples file that
//! differs from it, `derive` computes the lines, `record` writes each part's raw figures as one JSON object
//! and `arrival` states, for standard error alone, how the reads of the volume's open part arrived.
//! The last three are private to the tool: the command hands `derive` and `record` the pair of files it read
//! against one workload and one schedule, the volume's first, and `arrival` the volume's open part.
//! `allowance`, private as well, holds the four values an order passes `lines`, derives the cap of a
//! throughput line from them and the workload's byte costs, and names the regime of a rate part of the wire.

pub const NAME: &str = "measure-raw-pair";

mod allowance;
mod arrival;
mod command;
mod derive;
pub mod plan;
pub mod raw;
mod record;
pub mod schedule;

pub use command::{USAGE, run};
