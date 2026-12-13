//! The tool `hardware-gate` serves the three steps of `.github/workflows/hardware.yml` that read
//! a run's jobs and a revision's pins. `hardware-gate admission JOBS` prints whether the
//! completed `agent-checks` run admits the hardware lane and the FIS campaign.
//! `hardware-gate revision hardware` and `hardware-gate revision fis` write the pins of the
//! checked-out revision's `agent-checks.yml` to the file `GITHUB_ENV` names and whether the
//! revision has adopted the split of its job to the file `GITHUB_OUTPUT` names.

pub const NAME: &str = "hardware-gate";

mod admission;
mod command;
mod revision;

pub use admission::admission;
pub use command::{USAGE, answer, run};
pub use revision::{Job, revision};

#[cfg(test)]
mod tests;
