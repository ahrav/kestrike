//! `clock-daemon-build` builds the clock daemon and checks the executable against the audited digest.

#[cfg(target_os = "linux")]
mod audited;
#[cfg(all(test, target_os = "linux"))]
mod tests;

#[cfg(target_os = "linux")]
pub use audited::{
    AUDITED_SHA256, COMMIT, PATCH, PATCH_SHA256, SOURCE, TARGET, TREE, USAGE, build, run, verdict,
};

pub const NAME: &str = "clock-daemon-build";

/// `run` refuses the run with exit 2 on a host other than Linux, whose process controls the build
/// needs.
#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    eprintln!("{NAME}: error: the tool needs Linux");
    2
}
