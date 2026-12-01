//! The judgment of a libtest run's text: each target's summary counts and case names, or a refusal with
//! its code and reason.
//!
//! Each function's result comes from its arguments alone.

mod summaries;

pub use summaries::{
    EXECUTION_MISMATCH, Error, Refusal, Summary, new_summary, parse_summaries, target_of,
};
