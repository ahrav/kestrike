//! The run table: the families whose cases the tool `quint-check` runs through `run_case`. The
//! declarations of [`super::DISPATCH`] define each family's cases; `RUN_TABLE` selects the families
//! that `run_case` runs.

/// Each family of the run table, in name order.
pub const RUN_TABLE: &[&str] = &[
    "burst", "coverage", "creation", "episode", "extent", "fill", "gate", "grace", "identity",
    "join", "keyops", "lookup", "mint", "overlap", "parked", "pool", "prefix", "preserve", "put",
    "read", "reclaim", "register", "session", "settle", "standbys", "suffix", "tenure", "visit",
    "watchdog",
];
