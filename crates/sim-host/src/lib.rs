//! The operator's guide is `docs/agents/sim-hosts.md`.

#![cfg_attr(not(test), deny(clippy::print_stdout, clippy::print_stderr))]

/// `eprintln!` preserves the caller's exit status when a standard error write fails.
macro_rules! eprintln {
    ($($line:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stderr().lock(), $($line)*);
    }};
}

/// `standard_output` returns a duplicate of descriptor 1. The duplicate shares descriptor 1's access mode.
///
/// # Errors
///
/// `standard_output` returns the OS error if duplicating descriptor 1 fails.
pub fn standard_output() -> std::io::Result<std::fs::File> {
    use std::os::fd::AsFd as _;
    let duplicate = std::io::stdout().as_fd().try_clone_to_owned()?;
    Ok(std::fs::File::from(duplicate))
}

pub mod assignment;
pub mod build;
pub mod capture;
pub mod cgroup;
pub mod check;
pub(crate) mod child;
pub mod cli;
pub mod file;
pub mod health;
pub mod host;
pub mod hosts;
pub mod instance;
pub mod lenient;
pub mod lines;
pub mod pass;
pub(crate) mod probe;
pub mod publish;
pub mod report;
pub mod retire;
pub mod runner;
pub(crate) mod services;
pub mod signal;
pub mod snapshot;
pub mod state;
pub mod status;
pub mod store;
pub mod watch;
