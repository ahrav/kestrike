//! The judgment of a libtest run's text: each target's summary counts and case names, or a refusal with
//! its code and reason. `Pattern` compiles a test inventory row's pattern and searches one output
//! line with it.
//!
//! Each function's result comes from its arguments alone.

mod pattern;
mod summaries;

pub use pattern::{
    GrammarRefusal, Group, MAX_COUNT, MAX_COUNT_DIGITS, MAX_NESTING, MAX_STEPS, Match, Pattern,
    StepsExceeded,
};
pub use summaries::{
    EXECUTION_MISMATCH, Error, Refusal, Summary, new_summary, parse_summaries, target_of,
};
