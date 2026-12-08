//! The selector returns an input file's text, a `--list` listing's targets with their test names, and a
//! libtest run's summary counts and case names, or a refusal with its code and reason, and the reasons
//! the fleet catalog's run lines disagree with their row.
//!
//! [`read`] reads one file. Each other function computes its result from its arguments alone.

mod fleet_scenarios;
mod input;
mod listing;
mod summaries;

pub use fleet_scenarios::judge_fleet_scenarios;
pub use input::{READ_BYTES, read};
pub use listing::parse_listing;
pub use summaries::{
    EXECUTION_MISMATCH, Error, INVENTORY_MISMATCH, Refusal, Summary, TOOL_FAILURE, new_summary,
    parse_summaries, target_of,
};
