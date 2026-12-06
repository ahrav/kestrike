//! This module defines the TLC runner's case record. The case families share one failure type,
//! [`Error`]. The family modules `lifecycle`, `identity`, `recovery` and `device` are private, so
//! callers access each family's cases only through [`cases`].

mod case;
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
pub use error::Error;
