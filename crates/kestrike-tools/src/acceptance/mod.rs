//! The rules that assemble warm-recovery acceptance by failure class and evidence kind.

mod verdict;

pub use verdict::{
    LaneEntry, combine, comparison_read, decided, demoted, lane_verdict, package_verdict,
};
