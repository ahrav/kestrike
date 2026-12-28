//! `measure-host judge` requires one unit per owner and rejects units from a different boot.

pub const NAME: &str = "measure-host";

#[cfg(target_os = "linux")]
mod command;
#[cfg(target_os = "linux")]
mod figure;
#[cfg(target_os = "linux")]
mod record;
#[cfg(target_os = "linux")]
mod unit;

#[cfg(target_os = "linux")]
pub use command::run;

#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"measure-host: error: the judge needs Linux\n");
    2
}
