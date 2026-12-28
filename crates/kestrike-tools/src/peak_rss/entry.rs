//! Argument counts distinguish usage faults from errors reading a bound or starting a binary.

use std::{
    ffi::OsString,
    io::{self, Write},
};

const USAGE: &str = "usage: peak-rss run BINARY [ARGS...] | check RECORD NAME BOUND_MIB [WHAT] | \
                     own RECORD NAME BOUND_MIB TREE_BOUND_MIB | holds DIRECTORY";

/// Call in a dedicated process with stable standard descriptors, SIGPIPE ignored and the
/// file-size signal handler installed. A failed verdict write returns 120. Usage and refused
/// patterns return 2; other check failures return 1. Bound externally supplied NAME text
/// before `check`: compilation allocates for the supplied expression.
///
/// Keep SIGCHLD waitable from preflight through reap, including a failed exec. The runner
/// must be the child's sole waiter; ignoring SIGCHLD or enabling automatic reaping loses its status.
/// The runner refuses to start BINARY where the preflight finds SIGCHLD ignored or automatic
/// reaping enabled. A standard descriptor that the starter closed reaches BINARY as the null
/// device, which the Rust runtime opens at this process's start.
/// A session leader keeps its group; other runners leave the inherited group after spawn.
/// Under a nonempty `PEAK_RSS_OUTCOMES`, `run` reads the manifest that `CARGO_MANIFEST_PATH` names for a
/// BINARY named `<target>-<hash>` and returns 1 ahead of the start where it cannot read it.
/// An exit returns BINARY's code; a start or wait refusal returns 1. After a signal death,
/// even if the append failed, the runner signals itself and returns 128 plus the signal number
/// if execution continues. For signal termination, use a single thread with the signal unblocked.
///
/// `holds DIRECTORY` reads `TMPDIR` and `HOME`, builds the hold, forks this process and returns 0
/// if the hold denies the child permission to create a file in DIRECTORY, else 1. The parent kills
/// the child when a poll shows it still running and the deadline check finds that 10 seconds have
/// elapsed since the fork. If the kill fails, the parent polls with a 10-second grace period,
/// checking for exit before checking elapsed time, and returns 1; a child still running when
/// that grace period ends is left unreaped, a child of this process. The caller keeps SIGCHLD
/// waitable and this process the sole waiter of the forked child until `holds` returns.
pub fn entry(words: &[OsString]) -> u8 {
    let result = match words {
        [cmd, binary, args @ ..] if cmd == "run" => super::run::run(binary, args),
        [cmd, directory] if cmd == "holds" => Ok(super::hold::holds(directory)),
        [cmd, record, name, bound, what @ ..] if cmd == "check" && what.len() <= 1 => {
            super::check::check(record, name, bound, what.first())
        }
        [cmd, record, name, bound, tree_bound] if cmd == "own" => {
            super::check::own(record, name, bound, tree_bound)
        }
        _ => {
            let _ = writeln!(io::stderr().lock(), "{USAGE}");
            return 2;
        }
    };
    result.unwrap_or_else(|reason| {
        let _ = writeln!(io::stderr().lock(), "peak-rss: {reason}");
        1
    })
}
