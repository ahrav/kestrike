pub const NAME: &str = "native-install";

#[cfg(target_os = "linux")]
mod answer;
#[cfg(target_os = "linux")]
mod apply;
#[cfg(target_os = "linux")]
pub mod cleared;
#[cfg(target_os = "linux")]
mod command;
#[cfg(target_os = "linux")]
pub mod digest;
#[cfg(target_os = "linux")]
mod lookups;
#[cfg(target_os = "linux")]
mod outputs;
#[cfg(target_os = "linux")]
pub mod prefix;
#[cfg(target_os = "linux")]
mod reader;
#[cfg(target_os = "linux")]
pub mod register;
#[cfg(target_os = "linux")]
pub mod scratch;
#[cfg(target_os = "linux")]
mod sums;

#[cfg(target_os = "linux")]
pub use command::{USAGE, answer, run};

#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"native-install: error: the run needs Linux\n");
    2
}
