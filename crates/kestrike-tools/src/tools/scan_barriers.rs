//! On Linux, [`run`] catches SIGXFSZ, refuses a start where
//! [`refuse_ignored_sigchld`](crate::process::refuse_ignored_sigchld) returns an error, and then
//! serves the barrier scan's commands `limits`, `select`, `identity`, `scan` and `judge`; on another
//! host it refuses the run with exit 2.

pub const NAME: &str = "scan-barriers";

/// `run` writes one line on standard error and returns 2 where SIGXFSZ cannot be caught or
/// [`refuse_ignored_sigchld`](crate::process::refuse_ignored_sigchld) returns an error, or 120 where
/// that write returns an error. Otherwise it returns the exit of [`crate::scan_barriers::run`].
///
/// The starter of the tool trusts the directory of each `--output` and `--extents` path with each
/// directory above it, which [`crate::scan_barriers::write_output`] requires of its caller.
#[cfg(target_os = "linux")]
pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use std::io;
    use std::os::fd::AsFd;

    use crate::stream::{catch_file_size_signal, emit};

    if let Err(error) = catch_file_size_signal() {
        let line = format!("{NAME}: SIGXFSZ cannot be caught: {error}\n");
        return emit(io::stderr().as_fd(), &line).map_or(120, |()| 2);
    }
    if let Err(sentence) = crate::process::refuse_ignored_sigchld() {
        let line = format!("{NAME}: refused: {sentence}\n");
        return emit(io::stderr().as_fd(), &line).map_or(120, |()| 2);
    }
    crate::scan_barriers::run(top, args)
}

/// `run` rejects the run with exit 2 on a host other than Linux, whose process and file controls the run
/// needs.
#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"scan-barriers: error: the run needs Linux\n");
    2
}
