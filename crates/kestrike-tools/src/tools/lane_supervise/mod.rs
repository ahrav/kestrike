//! `lane-supervise` runs `COMMAND` under `LIMIT` on Linux.
//!
//! ```sh
//! bash scripts/tool.sh lane-supervise [--drain] LIMIT COMMAND [ARGUMENT ...]
//! ```

pub const NAME: &str = "lane-supervise";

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
pub use supervise::{GRACE, LAUNCH, REAP, TIMED_OUT, UNREAD, USAGE, run};
#[cfg(target_os = "linux")]
pub(crate) use supervise::{pinned, reporting, say};

#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"deadline: lane-supervise needs Linux\n");
    125
}
