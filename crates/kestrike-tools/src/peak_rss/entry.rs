//! Argument counts distinguish usage faults from errors reading a bound or starting a binary.

use std::{
    ffi::OsString,
    io::{self, Write},
};

/// Call in a dedicated process with the file-size signal handler installed and SIGPIPE ignored,
/// so a failed verdict write returns 120. Usage and refused patterns return 2; check failures return 1.
/// `run` changes the runner's process group. After recording a signal death it signals itself
/// and returns 128 plus the signal number if execution continues. Callers relying on signal
/// termination should use a single thread with the signal unblocked.
pub fn entry(words: &[OsString]) -> u8 {
    match words {
        [cmd, binary, args @ ..] if cmd == "run" => super::run::run(binary, args),
        [cmd, record, name, bound, what @ ..] if cmd == "check" && what.len() <= 1 => {
            super::check::check(record, name, bound, what.first())
        }
        _ => {
            let _ = writeln!(
                io::stderr().lock(),
                "usage: peak-rss run BINARY [ARGS...] | check RECORD NAME BOUND_MIB [WHAT] | holds DIRECTORY"
            );
            return 2;
        }
    }.unwrap_or_else(|reason| {
        let _ = writeln!(io::stderr().lock(), "peak-rss: {reason}");
        1
    })
}
