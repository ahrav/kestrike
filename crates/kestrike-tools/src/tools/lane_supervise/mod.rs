//! `lane-supervise` runs `COMMAND` under `LIMIT` on Linux.
//!
//! ```sh
//! bash scripts/tool.sh lane-supervise [--drain] [--end FILE] LIMIT COMMAND [ARGUMENT ...]
//! ```
//!
//! With `--end FILE` the tool creates `FILE` ahead of the command's start and writes the command's
//! end to it behind the reap. It waits up to 10 seconds on the monotonic clock for each of the two
//! calls and exits 125 if either wait times out.
//!
//! The tool stops a command that passes `LIMIT` and exits 124, and a caller reads a stop by the
//! limit from that code. A reader can count on each line the tool writes to standard error within
//! one second or not at all: the tool waits no longer for a write and can exit with the line
//! unwritten. The limit line, `deadline: <command> passed <limit>; stopping it`, is such a line,
//! so a run that ends with 124 can leave none.

pub const NAME: &str = "lane-supervise";

pub mod end;
#[cfg(target_os = "linux")]
mod limit;
#[cfg(target_os = "linux")]
mod members;
#[cfg(target_os = "linux")]
mod poll;
#[cfg(target_os = "linux")]
mod supervise;

#[cfg(target_os = "linux")]
pub use limit::limit;
#[cfg(target_os = "linux")]
pub(crate) use members::live;
#[cfg(target_os = "linux")]
pub use supervise::{GRACE, LAUNCH, PROBE, REAP, STATED, TIMED_OUT, UNREAD, USAGE, run};
#[cfg(target_os = "linux")]
pub(crate) use supervise::{READS, by_signal, code, pinned, read, reporting, said};

#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"deadline: lane-supervise needs Linux\n");
    125
}
