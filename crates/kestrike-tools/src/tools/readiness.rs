//! `run` serves the readiness record's commands `check`, `judge`, `pin` and `digest` through
//! [`crate::readiness::run`], with SIGXFSZ caught and the handlers of SIGINT, SIGTERM and SIGHUP
//! installed ahead of it, and ends the process by a signal those handlers recorded once the entry
//! returns.

pub const NAME: &str = "readiness";

/// `run` writes one line on standard error and returns 2 where SIGXFSZ cannot be caught or the
/// handlers cannot be installed, and 120 where that line cannot be written. Otherwise it returns the
/// exit of [`crate::readiness::run`], unless a recorded signal ends the process first.
#[cfg(target_os = "linux")]
pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use std::io;
    use std::os::fd::AsFd;

    use crate::process::{end_by_recorded, install_handlers};
    use crate::stream::{catch_file_size_signal, emit};

    let stderr = io::stderr();
    let failed = |line: String| emit(stderr.as_fd(), &line).map_or(120, |()| 2);
    if let Err(error) = catch_file_size_signal() {
        return failed(format!("{NAME}: SIGXFSZ cannot be caught: {error}\n"));
    }
    if let Err(error) = install_handlers() {
        return failed(format!(
            "{NAME}: the signal handlers cannot be installed: {error}\n"
        ));
    }
    let code = crate::readiness::run(top, args);
    end_by_recorded();
    code
}

/// `run` rejects the run with exit 2 on a host other than Linux, whose process and file controls the run
/// needs.
#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"readiness: error: the run needs Linux\n");
    2
}
