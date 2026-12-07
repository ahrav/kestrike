//! The selector returns an input file's text, a `--list` listing's targets with their test names, and a
//! libtest run's summary counts and case names, or a refusal with its code and reason.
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
    CLASSES, Key, MAX_QUARANTINE_DAYS, QUARANTINE_FIELDS, Registry, Row, judge_registry,
    load_registry, policy_gaps,
};
pub use summaries::{
    EXECUTION_MISMATCH, Error, INVENTORY_MISMATCH, Refusal, Summary, TOOL_FAILURE, new_summary,
    parse_summaries, target_of,
};
