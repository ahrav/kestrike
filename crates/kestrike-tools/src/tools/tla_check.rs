pub const NAME: &str = "tla-check";

#[cfg(target_os = "linux")]
pub use crate::tla_check::command::run;

#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;

    match std::io::stderr().write_all(b"tla-check: error: the run needs Linux\n") {
        Ok(()) => 2,
        Err(_) => 120,
    }
}
