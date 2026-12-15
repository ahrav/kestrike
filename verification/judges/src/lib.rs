#![doc = include_str!("../README.md")]

use std::sync::atomic::{AtomicI32, Ordering};

mod judge;
mod lanes;
pub mod ledger;
pub mod phase;
pub mod quint;
pub mod receipt;
pub mod scratch;
pub mod tlc;
mod tools;
mod tree;
pub mod verdict;
mod words;

pub use judge::judge;
pub use lanes::{LOOM, Lane, QUINT, TLC, WORKSPACE};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Credited,
    Mismatch,
    ToolFailure,
    Incomplete,
}

impl Outcome {
    pub fn code(self) -> i32 {
        match self {
            Outcome::Credited => 0,
            Outcome::Mismatch => 1,
            Outcome::ToolFailure => 2,
            Outcome::Incomplete => 3,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Outcome::Credited => "credited",
            Outcome::Mismatch => "mismatch",
            Outcome::ToolFailure => "tool-failure",
            Outcome::Incomplete => "incomplete",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verdict {
    pub outcome: Outcome,
    pub detail: String,
}

impl Verdict {
    pub fn new(outcome: Outcome, detail: impl Into<String>) -> Self {
        Verdict {
            outcome,
            detail: detail.into(),
        }
    }
}

pub fn refuse(detail: impl Into<String>) -> Verdict {
    Verdict::new(Outcome::ToolFailure, detail)
}

pub type Judged<T> = Result<T, Verdict>;

static STOP: AtomicI32 = AtomicI32::new(0);

extern "C" fn stopped(signal: libc::c_int) {
    STOP.store(signal, Ordering::SeqCst);
}

fn install() {
    let handler = stopped as extern "C" fn(libc::c_int) as libc::sighandler_t;
    // SAFETY: `stopped` makes one atomic store, which is async-signal-safe. SIGCHLD at its
    // default keeps each exited child a zombie until the judge reaps it.
    unsafe {
        libc::signal(libc::SIGINT, handler);
        libc::signal(libc::SIGTERM, handler);
        libc::signal(libc::SIGCHLD, libc::SIG_DFL);
    }
}

pub fn main(lane: &Lane) -> i32 {
    install();
    let code = std::panic::catch_unwind(|| match std::env::current_dir() {
        Ok(root) => judge(lane, &root, std::env::args_os(), &STOP, &|key| {
            std::env::var_os(key)
        }),
        Err(error) => {
            eprintln!("{}: the current directory: {error}", lane.name);
            Outcome::ToolFailure.code()
        }
    });
    code.unwrap_or_else(|_| {
        eprintln!("{}: the judge panicked", lane.name);
        Outcome::ToolFailure.code()
    })
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
