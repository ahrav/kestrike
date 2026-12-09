//! This module exports the Quint judge's run records on every target and, on Linux alone, its
//! readers, installation checks, listing of the bound files, identity record, result checks and
//! first checks of a case set.
//!
//! Its rules on the registry and on a run are functions over values their caller reads and passes in.

#[cfg(target_os = "linux")]
mod cases;
#[cfg(target_os = "linux")]
mod identity;
#[cfg(target_os = "linux")]
mod installation;
#[cfg(target_os = "linux")]
mod models;
#[cfg(target_os = "linux")]
mod readers;
mod registry;
#[cfg(target_os = "linux")]
mod result;
mod run;

#[cfg(all(test, target_os = "linux"))]
mod cases_tests;
#[cfg(all(test, target_os = "linux"))]
mod identity_tests;
#[cfg(all(test, target_os = "linux"))]
mod installation_tests;
#[cfg(all(test, target_os = "linux"))]
mod models_tests;
#[cfg(all(test, target_os = "linux"))]
mod readers_tests;
#[cfg(test)]
mod registry_tests;
#[cfg(all(test, target_os = "linux"))]
mod result_tests;
#[cfg(test)]
mod run_tests;

#[cfg(all(test, target_os = "linux"))]
fn live_script_blob<'a>(path: &str, recorded: &'a str) -> &'a str {
    match (path, recorded) {
        ("scripts/judge-verus.py", "d6910c58708ad5207449b7c8a6c921ebf93de044") => {
            "fe24006a325fbc63e66a88626563169565052afa"
        }
        ("scripts/judge-kani.py", "646590eec03f521ef7f496dc1bf937ece955fc7b") => {
            "d631cf1784d346de08e6330f8ca0c60efe5da474"
        }
        _ => recorded,
    }
}

#[cfg(target_os = "linux")]
pub use cases::{Reads, RunPaths, run_checks};
#[cfg(target_os = "linux")]
pub use identity::{Paths, Shard, identity};
#[cfg(target_os = "linux")]
pub use installation::{check_identity, trees};
#[cfg(target_os = "linux")]
pub use models::{ENDINGS, Listing, MODELS, WRITER, model_digests, model_files};
#[cfg(target_os = "linux")]
pub use readers::{Read, finite, joined, read_below, read_json, resolved, write_output};
#[cfg(target_os = "linux")]
pub(crate) use readers::{read_bounded, read_opened};
pub use registry::{
    Pinned, RunnerCases, blocked_cases, check_entries, counted, declared_cases, entry,
    mark_blocked, outcome, runner_cases, shard_cases,
};
#[cfg(target_os = "linux")]
pub use result::{Checked, Credited, RunnerView, check_result, common_checks};
pub use run::{
    CI_RUN, HOST_CLOCK_SLACK_MINUTES, HOST_RUN, HostRun, Run, RunKind, SHARD_DEADLINE_MINUTES,
    SHARD_INPUTS, SHARDS, check_start, host_run_name, minted, named_run, producer_path, run_record,
    shard_name, shard_run,
};
