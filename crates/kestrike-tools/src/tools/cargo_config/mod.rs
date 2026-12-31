pub const NAME: &str = "cargo-config";

#[cfg(target_os = "linux")]
mod command;
#[cfg(target_os = "linux")]
mod merged;

#[cfg(target_os = "linux")]
pub use command::{USAGE, answer, run};
#[cfg(target_os = "linux")]
pub(crate) use merged::{LIMIT, Unread, merged, merged_under, printed};

#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"cargo-config: error: the run needs Linux\n");
    2
}
