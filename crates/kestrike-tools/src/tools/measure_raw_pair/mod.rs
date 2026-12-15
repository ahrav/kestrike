//! `measure-raw-pair` serves a device kind's ceiling run. `plan` prints the figures of a workload file that the
//! raw cases of the cache crate's test build run by.
//!
//! The tool's files other than its `_tests.rs` cases name `std`, the `measure` module and each other alone.
//! [`schedule`] builds the tape again from the workload and a seed, and [`raw`] reads a raw samples file of the
//! volume or of the wire and refuses one that differs from that tape.

pub const NAME: &str = "measure-raw-pair";

mod command;
pub mod plan;
pub mod raw;
pub mod schedule;

pub use command::{USAGE, run};
