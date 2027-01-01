//! The judge evaluates a Quint evidence directory.

mod architecture;
mod cases;
mod command;
mod derive;
mod identity;
mod installation;
mod models;
mod properties;
mod readers;
mod registry;
mod result;
mod roster;
mod run;
mod shards;
mod sources;
mod view;

#[cfg(test)]
mod cases_tests;
#[cfg(test)]
mod command_tests;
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
mod sources_tests;
#[cfg(test)]
mod view_tests;

pub use architecture::{AARCH64, X86_64, declared_for, variant};
pub use cases::{Outcomes, Reads, RunPaths, judge_cases, run_checks};
pub use command::{Declared, run, run_declared};
pub use derive::{Runner, derive, pins};
pub use identity::{Paths, Shard, identity};
pub use installation::{
    REGISTRY, check_identity, declared_version, declared_versions, installed, trees,
};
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
pub(crate) use sources::own;
pub use sources::{BUILT, sources};
