//! The rules that assemble warm-recovery acceptance by failure class and evidence kind.

#[cfg(test)]
pub(crate) mod context_support;
mod lane;
mod record;
mod verdict;

pub use lane::{LANE_TIMEOUT, LaneAdapter, QUINT, lane_pins};
pub use record::{
    CLASS_KEYS, COLUMNS, Context, FAMILIES, ISSUES, JOBS, JUDGES, ROWS, SOURCE_KEYS, STORE,
    SUBJECT, TERMS, Table, VERDICT, check_citation, check_class, check_source, need,
};
pub use verdict::{
    LaneEntry, combine, comparison_read, decided, demoted, lane_verdict, package_verdict,
};
