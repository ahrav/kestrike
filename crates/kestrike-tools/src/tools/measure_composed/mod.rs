//! `measure-composed` writes the tape of a composed workload file and judges a composed run's samples.

pub const NAME: &str = "measure-composed";

mod command;
#[cfg(test)]
mod full_tests;
pub mod member;
pub mod spells;
pub mod tape;
pub mod third;
#[cfg(test)]
mod young_tests;

pub use command::{Judged, USAGE, judged, run};
