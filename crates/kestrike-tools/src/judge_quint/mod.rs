//! The Quint judge's rules, each a function over values its caller reads and passes in.

mod registry;
mod run;

#[cfg(test)]
mod registry_tests;
#[cfg(test)]
mod run_tests;

pub use registry::{
    Pinned, RunnerCases, blocked_cases, check_entries, counted, declared_cases, entry,
    mark_blocked, outcome, runner_cases, shard_cases,
};
pub use run::{
    CI_RUN, HOST_CLOCK_SLACK_MINUTES, HOST_RUN, HostRun, Run, RunKind, SHARD_DEADLINE_MINUTES,
    SHARD_INPUTS, SHARDS, check_start, host_run_name, minted, named_run, producer_path, run_record,
    shard_name, shard_run,
};
