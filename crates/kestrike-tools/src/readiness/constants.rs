//! Readiness checks share a byte limit and runbook paths so they bound reads consistently and use the same files.

pub const RUNBOOKS: &str = "docs/runbooks/failover/";
pub const README: &str = "docs/runbooks/failover/README.md";
/// The most bytes a check reads of an optional pinned file, a runbook, the README, the runbook index or an anchored source.
pub const INPUT_LIMIT: u64 = 1 << 20;
