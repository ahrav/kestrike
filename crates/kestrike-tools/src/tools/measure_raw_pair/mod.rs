//! `measure-raw-pair` reads the two raw samples files of a device kind's ceiling run, the volume's and the
//! wire's, and prints the kind's seven `MEASURE` lines. `plan` prints the figures of a workload file that the
//! raw cases of the cache crate's test build run by.
//!
//! The tool's files name `std`, the `measure` module and each other alone. [`schedule`] builds the tape again
//! from the workload and the seed, [`raw`] refuses a samples file that differs from it, [`derive`] computes the
//! lines and [`record`] writes every raw figure as one JSON object.

pub const NAME: &str = "measure-raw-pair";

mod command;
pub mod derive;
pub mod plan;
pub mod raw;
pub mod record;
pub mod schedule;

pub use command::{USAGE, run};
