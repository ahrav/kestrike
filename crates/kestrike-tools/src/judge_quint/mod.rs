//! The judge evaluates a Quint evidence directory.

mod cases;
mod command;
mod derive;
mod identity;
mod installation;
mod models;
mod readers;
mod registry;
mod result;
mod roster;
mod run;
mod shards;
mod view;

#[cfg(test)]
mod cases_tests;
#[cfg(test)]
mod derive_tests;
#[cfg(test)]
mod identity_tests;
#[cfg(test)]
mod installation_tests;
#[cfg(test)]
mod models_tests;
#[cfg(test)]
mod readers_tests;
#[cfg(test)]
mod registry_tests;
#[cfg(test)]
mod result_tests;
#[cfg(test)]
mod roster_tests;
#[cfg(test)]
mod run_tests;
#[cfg(test)]
mod shards_tests;
#[cfg(test)]
mod view_tests;

#[cfg(test)]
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

pub use cases::{Outcomes, Reads, RunPaths, judge_cases, run_checks};
pub use command::run;
pub use derive::{Runner, derive, pins};
pub use identity::{Paths, Shard, identity};
pub use installation::{check_identity, trees};
pub use models::{
    ENDINGS, JUDGE, Listing, MODELS, WRITER, bound_files, judge_files, model_digests, model_files,
    with_judge,
};
pub use readers::{Read, finite, joined, read_below, read_json, resolved, write_output};
#[cfg(target_os = "linux")]
pub(crate) use readers::{read_bounded, read_opened};
pub use registry::{
    Pinned, RunnerCases, blocked_cases, check_entries, counted, declared_cases, entry,
    mark_blocked, outcome, runner_cases, shard_cases,
};
pub use result::{Checked, Credited, RunnerView, check_result, common_checks};
pub use roster::roster;
pub use run::{
    CI_RUN, HOST_CLOCK_SLACK_MINUTES, HOST_RUN, HostRun, Run, RunKind, SHARD_DEADLINE_MINUTES,
    SHARD_INPUTS, SHARDS, check_start, host_run_name, minted, named_run, producer_path, run_record,
    shard_name, shard_run,
};
pub use shards::{judge, judge_shards, shard_manifest, shard_pins};
pub use view::ServedView;
