//! On Linux, [`run`] catches SIGXFSZ and then serves the selector's commands; on another host it refuses
//! the run with exit 2.

pub const NAME: &str = "select-tests";

/// `run` writes one line on standard error and returns 2 where SIGXFSZ cannot be caught, or 120 where that
/// write returns an error. After `run` catches SIGXFSZ, a write past the soft file size limit returns
/// `EFBIG`, which the commands end with 120. Otherwise it returns the exit of [`crate::selector::run`],
/// whose inputs stand under `top` or at the paths the arguments name.
#[cfg(target_os = "linux")]
pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use std::io;
    use std::os::fd::AsFd;

    use crate::stream::{catch_file_size_signal, emit};

    if let Err(error) = catch_file_size_signal() {
        let line = format!("{NAME}: SIGXFSZ cannot be caught: {error}\n");
        return emit(io::stderr().as_fd(), &line).map_or(120, |()| 2);
    }
    crate::selector::run(top, args)
}

#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"select-tests: error: the run needs Linux\n");
    2
}
