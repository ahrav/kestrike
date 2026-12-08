//! The Quint judge's rules, each a function over values its caller reads and passes in.

mod registry;

#[cfg(test)]
mod registry_tests;

pub use registry::{
    Pinned, RunnerCases, blocked_cases, check_entries, counted, declared_cases, entry,
    mark_blocked, outcome, runner_cases, shard_cases,
};
