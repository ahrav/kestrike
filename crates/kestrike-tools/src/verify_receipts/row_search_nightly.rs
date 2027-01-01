//! The lane `search-nightly` as the arm [`Qualified`] judges it: its job and the two steps of its
//! hosted job. The lane runs the service's nightly searches and the fleet's scheduled roots, among
//! the ignored cases of one integration test.
//!
//! The lane's entry in the inventory declares each scheduled root as a member of its row, and the
//! judge of the lane's selection credits that row by a run that prints every member once. So a
//! stored run that skipped a root credits no record of the job. A rerun for a mutant runs a
//! record's test with each root the test names, and reads no member line of it.
//!
//! No test of the lane starts a tool that the lane's script puts in place, so no name is reserved.

use super::row_long_run::Qualified;

pub(super) const SEARCH_NIGHTLY: &str = "search-nightly";

/// The arm of the job [`SEARCH_NIGHTLY`].
pub(super) const SEARCH_NIGHTLY_LANE: Qualified = Qualified {
    jobs: &[SEARCH_NIGHTLY],
    hosted_steps: [
        "exec timeout --kill-after=60s 70m bash scripts/rust-lane.sh search-nightly",
        "exec bash scripts/rust-lane.sh summary search-nightly",
    ],
    tooled: None,
};
