//! `measure-raw-pair` reads the two raw samples files of a device kind's ceiling run, the volume's and the
//! wire's, and prints a `MEASURE` line for each of the kind's seven rows that has a value. `plan` prints the
//! figures of a workload file that the
//! raw cases of the cache crate's test build run by.
//!
//! The tool's files other than its `_tests.rs` cases name `std`, the `measure` module and each other alone,
//! but for the entry, `run` of `command`, which also names the crate's `stream` module, for the file size
//! signal alone, and for `behind`, which names the crate `libc` for the status, the offsets and the write
//! of the two standard streams.
//! [`schedule`] builds the tape again from the workload and the seed, [`raw`] refuses a samples file that
//! differs from it, `derive` computes the lines, `record` writes each part's raw figures as one JSON object
//! and `arrival` states, for standard error alone, how the reads of the volume's open part arrived.
//! `derive` and `record` are private to the tool: the command hands them the pair of files it read
//! against one workload and one schedule, the volume's first, and `arrival` the volume's open part.
//! `allowance`, private as well, holds the four values an order passes `lines`, derives the cap of a
//! throughput line from them and the workload's byte costs, and names the regime of a rate part of the wire.
//! `arrival` is open to the crate for the rule of an arrival's form and the idle share's print, which
//! stand in it once and which the tool `measure-pair` reads its steady hits by as well.
//! `behind` is open to the crate as well: it holds standard error behind standard output where the two are
//! one file, for this tool's entry and for `measure-pair`'s, and standard output behind standard error for
//! this tool's entry.

pub const NAME: &str = "measure-raw-pair";

mod allowance;
pub(crate) mod arrival;
pub(crate) mod behind;
mod command;
mod derive;
pub mod plan;
pub mod raw;
mod record;
pub mod schedule;

#[cfg(all(test, target_os = "linux"))]
pub(crate) use command::entered;
pub use command::{USAGE, run};
