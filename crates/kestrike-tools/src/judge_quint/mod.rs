//! This module exports the Quint judge's run records on every target and its
//! readers and installation checks only on Linux.
//!
//! Its rules on the registry and on a run are functions over values their caller reads and passes in.

#[cfg(target_os = "linux")]
mod installation;

#[cfg(all(test, target_os = "linux"))]
mod installation_tests;

#[cfg(target_os = "linux")]
mod readers;

#[cfg(all(test, target_os = "linux"))]
mod readers_tests;

mod registry;

#[cfg(target_os = "linux")]
mod result;

#[cfg(all(test, target_os = "linux"))]
mod result_tests;

mod run;

#[cfg(test)]
mod registry_tests;
#[cfg(test)]
mod run_tests;

#[cfg(target_os = "linux")]
pub use installation::{check_identity, trees};

#[cfg(target_os = "linux")]
pub use readers::{Read, finite, joined, read_below, read_json, resolved, write_output};

pub use registry::{
    Pinned, RunnerCases, blocked_cases, check_entries, counted, declared_cases, entry,
    mark_blocked, outcome, runner_cases, shard_cases,
};

#[cfg(target_os = "linux")]
pub use result::{Checked, RunnerView, common_checks};

pub use run::{
    CI_RUN, HOST_CLOCK_SLACK_MINUTES, HOST_RUN, HostRun, Run, RunKind, SHARD_DEADLINE_MINUTES,
    SHARD_INPUTS, SHARDS, check_start, host_run_name, minted, named_run, producer_path, run_record,
    shard_name, shard_run,
};
