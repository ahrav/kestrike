//! On Linux, [`run`] catches SIGXFSZ and then serves the TLC judge's commands `identity`, `judge`,
//! `pins`, `derive`, `profile-cases` and `model-files`; on another host it refuses the run with exit 2.

pub const NAME: &str = "judge-tlc";

/// `run` writes one line on standard error and returns 2 where SIGXFSZ cannot be caught, or 120
/// where that write returns an error. Otherwise it returns the exit of
/// [`crate::judge_tlc::run`].
#[cfg(target_os = "linux")]
pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use std::io;
    use std::os::fd::AsFd;

    use crate::stream::{catch_file_size_signal, emit};

    if let Err(error) = catch_file_size_signal() {
        let line = format!("{NAME}: SIGXFSZ cannot be caught: {error}\n");
        return emit(io::stderr().as_fd(), &line).map_or(120, |()| 2);
    }
    crate::judge_tlc::run(top, args)
}

/// `run` rejects the run with exit 2 on a host other than Linux, whose process and file controls the run
/// needs.
#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"judge-tlc: error: the run needs Linux\n");
    2
}
