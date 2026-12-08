//! The judgment of a libtest run's text: each target's summary counts and case names, or a refusal with
//! its code and reason, and the reasons the fleet catalog's run lines disagree with their row.
//!
//! Each function's result comes from its arguments alone.

mod fleet_scenarios;
mod summaries;

pub use fleet_scenarios::judge_fleet_scenarios;
pub use summaries::{
    EXECUTION_MISMATCH, Error, Refusal, Summary, new_summary, parse_summaries, target_of,
};
