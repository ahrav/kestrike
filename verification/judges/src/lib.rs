#![doc = include_str!("../README.md")]

use std::sync::atomic::{AtomicI32, Ordering};

mod judge;
pub mod lanes;
pub mod ledger;
pub mod phase;
pub mod receipt;
pub mod scratch;
mod tree;
pub mod verdict;
pub mod words;

pub use judge::judge;
pub use lanes::{LOOM, Lane, WORKSPACE};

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

fn install() -> std::io::Result<()> {
    let handler = stopped as extern "C" fn(libc::c_int) as libc::sighandler_t;
    for (signal, action) in [
        (libc::SIGINT, handler),
        (libc::SIGTERM, handler),
        (libc::SIGCHLD, libc::SIG_DFL),
        (libc::SIGXFSZ, libc::SIG_IGN),
    ] {
        // SAFETY: `stopped` makes one atomic store, which is async-signal-safe. SIGCHLD at its
        // default keeps each exited child a zombie until the judge reaps it. SIGXFSZ ignored
        // makes a write past a file-size limit fail with EFBIG, which refuses the run; each
        // phase's program starts with SIGXFSZ at its default.
        if unsafe { libc::signal(signal, action) } == libc::SIG_ERR {
            return Err(std::io::Error::last_os_error());
        }
    }
    // SAFETY: `sigset_t` admits an all-zero bit pattern.
    let mut stops: libc::sigset_t = unsafe { std::mem::zeroed() };
    // SAFETY: `stops` is a live, writable `sigset_t` for each call; a null old set asks for none.
    let unblocked = unsafe {
        libc::sigemptyset(&mut stops) == 0
            && libc::sigaddset(&mut stops, libc::SIGINT) == 0
            && libc::sigaddset(&mut stops, libc::SIGTERM) == 0
            && libc::pthread_sigmask(libc::SIG_UNBLOCK, &stops, std::ptr::null_mut()) == 0
    };
    if !unblocked {
        return Err(std::io::Error::other(
            "SIGINT and SIGTERM could not be unblocked",
        ));
    }
    Ok(())
}

pub fn main(lane: &Lane) -> i32 {
    if let Err(error) = install() {
        eprintln!("{}: installing the stop handler: {error}", lane.name);
        return Outcome::ToolFailure.code();
    }
    let code = std::panic::catch_unwind(|| match std::env::current_dir() {
        Ok(root) => judge(lane, &root, std::env::args_os(), &STOP),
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
pub(crate) mod tests;
