//! On Linux, [`run`] catches SIGXFSZ and then passes `args` to `crate::peak_rss::entry`, which
//! serves the peak runner's commands `run`, `check` and `holds`; on other hosts, [`run`] refuses
//! the run with exit 2. Every path the tool opens comes from `args` or its environment.

pub const NAME: &str = "peak-rss";

/// `run` writes one line on standard error and returns 2 where SIGXFSZ cannot be caught, or 120
/// where that write returns an error; SIGXFSZ then keeps the action the process started with, so
/// that write past the soft file size limit can end the process by the signal. Otherwise it returns
/// the exit of [`crate::peak_rss::entry`].
#[cfg(target_os = "linux")]
pub fn run(_top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use std::io;
    use std::os::fd::AsFd;

    use crate::stream::{catch_file_size_signal, emit};

    if let Err(error) = catch_file_size_signal() {
        let line = format!("{NAME}: SIGXFSZ cannot be caught: {error}\n");
        return emit(io::stderr().as_fd(), &line).map_or(120, |()| 2);
    }
    crate::peak_rss::entry(args)
}

/// `run` rejects the run with exit 2 on a host other than Linux, whose process and file controls the
/// runner needs.
#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"peak-rss: error: the run needs Linux\n");
    2
}
