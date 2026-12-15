//! On Linux, `run` is `run::run`. On other targets, `run` writes one line to standard error and
//! returns 2.

pub const NAME: &str = "measure-raw";

#[cfg(target_os = "linux")]
mod children;
#[cfg(target_os = "linux")]
mod image;
#[cfg(target_os = "linux")]
mod inputs;
#[cfg(target_os = "linux")]
mod record;
#[cfg(target_os = "linux")]
mod run;
#[cfg(target_os = "linux")]
mod state;

#[cfg(target_os = "linux")]
pub use run::run;

#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"measure-raw: a raw measure runs on a Linux host\n");
    2
}
