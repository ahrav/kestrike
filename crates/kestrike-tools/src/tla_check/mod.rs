//! This module defines the TLC runner's case record. The case families share one failure type,
//! [`Error`]. The family modules `lifecycle`, `identity`, `recovery` and `device` are private, so
//! callers access each family's cases only through [`cases`].

mod case;
mod configuration;
mod device;
mod error;
mod identity;
mod lifecycle;
mod recovery;

#[cfg(test)]
mod recorded_support;

pub use case::{
    COMPLETED, Case, EXIT_STATUS, PROFILES, Settings, cases, completes, exit_status, killing,
    violation,
};
pub use configuration::{
    CHECKED, CONFIG_KEYWORDS, Checked, PRUNING, Statement, checked, configuration, statements,
    unchecked, uncommented, words,
};
pub use error::Error;
