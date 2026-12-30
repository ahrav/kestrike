pub const NAME: &str = "measure-host";

#[cfg(target_os = "linux")]
mod command;
#[cfg(target_os = "linux")]
mod figure;
#[cfg(target_os = "linux")]
mod record;
#[cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod run;
#[cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod share;
#[cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod start;
#[cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
pub(super) use start::host_timed;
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
