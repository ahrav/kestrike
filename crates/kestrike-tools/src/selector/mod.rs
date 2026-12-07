//! The selector returns an input file's text, a `--list` listing's targets with their test names, a
//! libtest run's summary counts and case names, the ignore registry's rows by key, the policy gaps of its
//! `flaky-quarantine` rows on a given [`Day`], and the judgment of an `--ignored` listing's tests against
//! the rows, or an error: a refusal with its code and reason, or a fault with its sentence.
//!
//! [`read`] reads one file, and [`load_registry`] reads the registry's file through [`read`]. Each other
//! function computes its result from its arguments alone.

mod day;
mod input;
mod listing;
mod registry;
mod summaries;

pub use day::Day;
pub use input::{READ_BYTES, read};
pub use listing::parse_listing;
pub use registry::{
    CLASSES, Key, MAX_QUARANTINE_DAYS, MAX_REGISTRY_DEPTH, QUARANTINE_FIELDS, Registry, Row,
    judge_registry, load_registry, policy_gaps,
};
pub use summaries::{
    EXECUTION_MISMATCH, Error, INVENTORY_MISMATCH, Refusal, Summary, TOOL_FAILURE, new_summary,
    parse_summaries, target_of,
};
