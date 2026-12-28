//! `measure-composed` writes the tape of a composed workload file and judges a composed run's samples.

pub const NAME: &str = "measure-composed";

mod command;
#[cfg(test)]
mod full_tests;
mod invalidations;
pub mod member;
mod record;
pub mod tape;
pub mod third;

pub use command::{Judged, USAGE, judged, run};
