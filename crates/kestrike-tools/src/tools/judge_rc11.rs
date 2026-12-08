//! On Linux, [`run`] serves the rc11 judge's commands `options`, `identity` and `judge`; on another
//! host it refuses the run with exit 2.

pub const NAME: &str = "judge-rc11";

#[cfg(target_os = "linux")]
pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    crate::rc11::command::run(top, args)
}

/// `run` rejects the run with exit 2 on a host other than Linux, whose process and file controls the
/// commands use.
#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"judge-rc11: error: the run needs Linux\n");
    2
}
