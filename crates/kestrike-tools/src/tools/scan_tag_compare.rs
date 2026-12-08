pub const NAME: &str = "scan-tag-compare";

/// `run` returns 2 with one line on standard error where SIGXFSZ cannot be caught or SIGCHLD is
/// ignored, and 120 where that line's write fails.
#[cfg(target_os = "linux")]
pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use std::io;
    use std::os::fd::AsFd;

    use crate::stream::{catch_file_size_signal, emit};

    let refused = match catch_file_size_signal() {
        Err(error) => Some(format!("{NAME}: SIGXFSZ cannot be caught: {error}\n")),
        Ok(()) => crate::process::refuse_ignored_sigchld()
            .err()
            .map(|sentence| format!("{NAME}: refused: {sentence}\n")),
    };
    if let Some(line) = refused {
        return emit(io::stderr().as_fd(), &line).map_or(120, |()| 2);
    }
    crate::scan_tag_compare::run(top, args)
}

/// `run` returns 2 on a host other than Linux, whose process and file controls the scan needs.
#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"scan-tag-compare: error: the run needs Linux\n");
    2
}
