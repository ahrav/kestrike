//! On Linux, [`run`] catches SIGXFSZ and then serves the acceptance record's commands `check` and
//! `judge`; on another host it refuses the run with exit 2.

pub const NAME: &str = "acceptance";

/// `run` writes one line on standard error and returns 2 where SIGXFSZ cannot be caught, or 120
/// where that write returns an error; SIGXFSZ then keeps the action the process started with, so
/// that write past the soft file size limit can end the process by the signal. Otherwise it returns
/// the exit of [`crate::acceptance::run`].
#[cfg(target_os = "linux")]
pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use std::io;
    use std::os::fd::AsFd;

    use crate::stream::{catch_file_size_signal, emit};

    if let Err(error) = catch_file_size_signal() {
        let line = format!("{NAME}: SIGXFSZ cannot be caught: {error}\n");
        return emit(io::stderr().as_fd(), &line).map_or(120, |()| 2);
    }
    crate::acceptance::run(top, args)
}

/// `run` rejects the run with exit 2 on a host other than Linux, whose process and file controls the run
/// needs.
#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"acceptance: error: the run needs Linux\n");
    2
}
