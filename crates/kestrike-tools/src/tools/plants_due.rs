//! On Linux, [`run`] prints which plants a change makes due, for the plant lane's `plants-due`
//! command; on another host it refuses the run with exit 2.

pub const NAME: &str = "plants-due";

#[cfg(target_os = "linux")]
pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    crate::plants_due::run(top, args)
}

#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"plants-due: error: the run needs Linux\n");
    2
}
