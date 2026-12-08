#![doc = include_str!("../test_run/help.md")]

pub const NAME: &str = "reproduce-test";

#[cfg(target_os = "linux")]
pub use crate::test_run::run;

/// `run` rejects the run with exit 2 on a host other than Linux, whose process controls the run needs.
#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"reproduce-test: error: the run needs Linux\n");
    2
}
