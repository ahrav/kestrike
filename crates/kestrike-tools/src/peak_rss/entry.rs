//! Argument counts distinguish usage faults from errors reading a bound or starting a binary.

use std::{
    ffi::OsString,
    io::{self, Write},
};

pub(super) fn refuse(reason: &str) -> u8 {
    let _ = writeln!(io::stderr().lock(), "peak-rss: {reason}");
    1
}

/// Call from a dedicated runner process whose caller has installed the file-size signal handler.
/// A `run` changes the runner's process group and may terminate it with the child's signal.
pub fn entry(words: &[OsString]) -> u8 {
    match words {
        [cmd, binary, args @ ..] if cmd == "run" => {
            super::run::run(binary, args).unwrap_or_else(|e| refuse(&e))
        }
        [cmd, record, name, bound, what @ ..] if cmd == "check" && what.len() <= 1 => {
            super::check::check(record, name, bound, what.first())
        }
        _ => {
            let _ = writeln!(
                io::stderr().lock(),
                "usage: peak-rss run BINARY [ARGS...] | check RECORD NAME BOUND_MIB [WHAT] | holds DIRECTORY"
            );
            2
        }
    }
}
