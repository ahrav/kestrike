#![doc = include_str!("help.md")]
//!
//! # Trust
//!
//! `run` acts with the authority of the user who starts it and trusts the root it checks: the child
//! executes that root's `tla/check.py` and `scripts/judge-verus.py`.

pub const NAME: &str = "model-links";

#[cfg(target_os = "linux")]
mod command;

#[cfg(target_os = "linux")]
pub use command::run;

/// `run` refuses the check with exit 2 on a host other than Linux, whose process controls the child
/// needs. It catches SIGXFSZ first, so a write of its line that the file size limit refuses fails
/// with `EFBIG` and `run` returns 2.
#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = crate::stream::catch_file_size_signal();
    let _ = std::io::stderr().write_all(b"model-links: error: the check needs Linux\n");
    2
}
