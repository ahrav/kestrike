//! This module exports the Quint judge's readers only on Linux.

#[cfg(target_os = "linux")]
mod readers;

#[cfg(all(test, target_os = "linux"))]
mod readers_tests;

#[cfg(target_os = "linux")]
mod result;

#[cfg(all(test, target_os = "linux"))]
mod result_tests;

mod run;

#[cfg(test)]
mod run_tests;

#[cfg(target_os = "linux")]
pub use readers::{Read, finite, joined, read_below, read_json, resolved, write_output};

#[cfg(target_os = "linux")]
pub use result::{Checked, RunnerView, common_checks};

pub use run::{
    CI_RUN, HOST_CLOCK_SLACK_MINUTES, HOST_RUN, HostRun, Run, RunKind, SHARD_DEADLINE_MINUTES,
    SHARD_INPUTS, SHARDS, check_start, host_run_name, minted, named_run, producer_path, run_record,
    shard_name, shard_run,
};
