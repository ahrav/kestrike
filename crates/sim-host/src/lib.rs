//! The operator's guide is `docs/agents/sim-hosts.md`.

pub mod assignment;
pub mod build;
pub mod capture;
pub mod cgroup;
pub mod check;
pub(crate) mod child;
pub mod cli;
#[cfg(test)]
mod detaches;
pub mod file;
pub mod health;
pub mod host;
pub mod hosts;
pub mod instance;
pub mod lenient;
pub mod lines;
pub mod pass;
pub mod publish;
pub mod report;
pub mod runner;
pub mod signal;
pub mod snapshot;
#[cfg(all(test, target_os = "linux", target_env = "gnu"))]
mod starts;
pub mod state;
pub mod status;
pub mod store;
pub mod watch;
