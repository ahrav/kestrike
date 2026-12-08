//! The run table: the families whose cases the tool `quint-check` runs through `run_case`. The
//! declarations of [`super::DISPATCH`] define each family's cases; `RUN_TABLE` selects the families
//! that `run_case` runs.

/// Each family of the run table, in name order.
pub const RUN_TABLE: &[&str] = &[
    "coverage",
    "extent",
    "fill",
    "join",
    "keyops",
    "mint",
    "overlap",
    "pool",
    "prefix",
    "preserve",
    "put",
    "read",
    "visit",
];

#[cfg(target_os = "linux")]
pub(super) fn all_native(table: &[&str]) -> bool {
    super::dispatch::family_names().all(|family| table.contains(&family))
}
