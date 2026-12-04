//! The rules that assemble warm-recovery acceptance by failure class and evidence kind.
//!
//! [`check_source`], [`check_citation`] and [`check_class`] write values into their sentences by
//! recursion, once for each level of a value's nesting, so each needs every value it reads, of the
//! record, the context and `owner`, within [`json::MAX_DEPTH`](crate::json::MAX_DEPTH) levels.
//! [`lane_verdict`], [`package_verdict`] and [`comparison_read`] write values into their reasons the
//! same way, so callers must keep each input within that depth bound.

mod check;
mod class;
#[cfg(test)]
pub(crate) mod class_support;
mod command;
mod context;
#[cfg(test)]
pub(crate) mod context_support;
mod judge;
mod judges;
mod lane;
#[cfg(test)]
pub(crate) mod lane_support;
mod record;
mod verdict;

pub use check::{
    ASSUMED, EXCLUSIONS, FRAMES, INSUFFICIENT, KEYS, NEVER, PROPERTIES, REOPEN, UNRUN, check,
};
pub use class::{Evidence, RETAINS, judge_class, member_row, quantitative_gaps};
pub use command::run;
pub use context::{RECORD, context};
pub use judge::{ENVELOPE, INPUT_KEYS, Judges, check_inputs, identities, judge};
pub use judges::{Digests, ExistingJudges};
pub use lane::{LANE_TIMEOUT, LaneAdapter, QUINT, lane_pins};
pub use record::{
    CLASS_KEYS, COLUMNS, Context, FAMILIES, ISSUES, JOBS, JUDGES, ROWS, SOURCE_KEYS, STORE,
    SUBJECT, TERMS, Table, VERDICT, check_citation, check_class, check_source, need,
};
pub use verdict::{
    LaneEntry, combine, comparison_read, decided, demoted, lane_verdict, package_verdict,
};
