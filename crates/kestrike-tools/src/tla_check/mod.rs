//! This module holds the TLC runner's case record with the rules that read a case's declared outcome,
//! the readers of a TLC configuration with the configuration a case generates from its base file, and
//! the readers of a run's logs. The three share one failure type, [`Error`]. The family modules
//! `lifecycle`, `identity`, `recovery` and `device` are private, so callers access each family's cases
//! only through [`cases`].
//! [`member`] reads one member of the TLC jar and returns [`Archive`] for each failure.

mod archive;
mod case;
mod configuration;
mod device;
mod error;
mod identity;
mod lifecycle;
mod log;
mod recovery;

#[cfg(test)]
mod recorded_support;

pub use archive::{Archive, member};
pub use case::{
    COMPLETED, Case, EXIT_STATUS, PROFILES, Settings, cases, completes, exit_status, killing,
    violation,
};
pub use configuration::{
    CHECKED, CONFIG_KEYWORDS, Checked, PRUNING, Statement, checked, configuration, statements,
    unchecked, uncommented, words,
};
pub use error::Error;
pub use log::{
    Location, Section, ends_with, listed, outcomes, parsed, state_counts, steps, takes_step,
    uncovered,
};
