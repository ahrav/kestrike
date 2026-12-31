//! The tool `measure-drive`: the in-process half of the end-to-end measure of a device kind, a
//! driver that runs a seeded tape against a cache through one small client interface and writes
//! one sample row for each request.
//!
//! The driver's own files are `client.rs`, `closed.rs`, `content.rs`, `driver.rs`, `plan.rs`,
//! `samples.rs`, `steady.rs` and `tape.rs`. They name paths under `std`, `core`, `self` and `super`
//! alone, read time through the client interface alone and declare no module, so a program outside
//! this crate can compile them by `#[path]` beside each other; the case
//! `the_driver_s_own_files_name_paths_under_std_core_self_and_super_alone` holds them to that. This
//! root, `command.rs` and `stand_in.rs` are the tool around the driver.
//!
//! Every file of this directory whose name does not end in `_tests.rs` is a sealed input of a
//! kind's workload once that kind's workload file names it. The root therefore declares one test
//! module, `cases_tests.rs`, which declares the unit test files: a case joins or leaves the
//! directory with no change of a sealed file.

pub const NAME: &str = "measure-drive";

mod client;
mod closed;
mod command;
mod content;
mod driver;
mod plan;
mod samples;
mod stand_in;
mod steady;
mod tape;

pub use client::{
    Admission, Bound, Client, Counters, Decided, Decision, POLL_CPU_US, POLL_LONGEST_US,
    POLL_TURNS, Poll, Port, Readings,
};
pub use command::run;
#[cfg(target_os = "linux")]
pub(crate) use command::{SPARE, printed};
pub use driver::{Stop, drive};
pub use plan::Plan;
pub use samples::{Cause, NAMED_LINE_MAX_BYTES, Pair, Patches, Phase};
pub use stand_in::{StandIn, TURN_US};
pub use tape::Tape;

#[cfg(test)]
#[path = "cases_tests.rs"]
mod cases;
