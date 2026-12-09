//! Fast jobs run for every event. Heavy jobs run on a schedule or a manual dispatch.

pub(super) const EVENT_HEAVY: &[(&str, bool)] = &[
    ("pull_request", false),
    ("push", false),
    ("schedule", true),
    ("workflow_dispatch", true),
];
pub(super) const PULL_REQUEST_ACTIONS: &[&str] = &["opened", "synchronize", "reopened"];
pub(super) const FAST_JOBS: &[&str] = &[
    "comment-policy",
    "lane-script",
    "rust-format",
    "preflight",
    "workspace",
    "rc11",
    "campaigns",
    "search",
    "fuzz-smoke",
];
pub(super) const HEAVY_JOBS: &[&str] = &[
    "long-run",
    "search-nightly",
    "verus",
    "loom",
    "miri",
    "sweep",
    "genmc",
    "kani",
    "tlc",
    "quint",
    "fuzz",
    "asan",
    "qemu",
    "isa-x86-64",
];
pub(super) const ADVISORY_JOBS: &[&str] = &["asan"];
pub(super) const ADVISORY_RESULTS: &[&str] = &["success", "failure", "cancelled"];
pub(super) const PENDING_JOBS: &[(&str, &str)] = &[
    ("barriers", "native AArch64 Linux runner is not provisioned"),
    (
        "isa-aarch64",
        "qualified native AArch64 Linux runner is not provisioned",
    ),
    (
        "tag-compare-x86-64",
        "security and build owner confirmation is missing",
    ),
    (
        "tag-compare-aarch64",
        "security and build owner confirmation is missing",
    ),
];

pub(super) fn selected_jobs(heavy: bool) -> impl Iterator<Item = &'static str> {
    FAST_JOBS
        .iter()
        .chain(if heavy { HEAVY_JOBS } else { &[] })
        .copied()
}
