//! The tool `reach-measure` serves the two steps of `verification/reach/measure.sh` that read
//! what a build and a run printed. `reach-measure campaign-executable` reads Cargo's JSON
//! messages on standard input and prints the one executable the build names for the target
//! `campaign`. `reach-measure batches SCRATCH PROFILES RECOVERY RESTARTS LONG COMMIT FLAGS LAST
//! WIDTH BUILD` judges the batches of a measured run and writes the run's record, the list of
//! profiles to merge and the violations under `SCRATCH`; a batch that is no complete run of its
//! profile stops the measurement with exit 2 and no file written.

pub const NAME: &str = "reach-measure";

mod batches;
mod command;
#[cfg(target_os = "linux")]
mod hold;

pub use batches::batches;
pub use command::{USAGE, answer, campaign_executable, run};
#[cfg(target_os = "linux")]
pub use hold::{HOLD_USAGE, hold};

#[cfg(test)]
mod tests;
