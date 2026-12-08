#![doc = include_str!("help.md")]

pub const NAME: &str = "model-links";

#[cfg(target_os = "linux")]
mod command;

#[cfg(target_os = "linux")]
pub use command::run;

/// Reports the Linux requirement for the check's write-lease and signal handling.
/// `run` attempts to catch SIGXFSZ before writing. It returns 2 on a written refusal or 120 on a
/// write error.
#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = crate::stream::catch_file_size_signal();
    let line = std::io::stderr().write_all(b"model-links: error: the check needs Linux\n");
    if line.is_err() { 120 } else { 2 }
}
