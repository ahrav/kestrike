//! The tool `fuzz-credit` judges two outputs of the fuzz lane's instrumented worker.
//! `fuzz-credit control LOG CODE` exits 0 where the wrong-byte control audited its planted
//! violation before it aborted with a nonzero `CODE`, and 1 otherwise. `fuzz-credit target
//! RECORD LOG TARGET SEEDS RUNS` credits a timed run of `TARGET`: it joins the run's counts to
//! the JSON record at `RECORD`, or exits 1 with the reason the run earns no credit on standard
//! error and the record as it stood.

pub const NAME: &str = "fuzz-credit";

mod judge;

pub use judge::{USAGE, answer, control, run, target};

#[cfg(test)]
mod tests;
