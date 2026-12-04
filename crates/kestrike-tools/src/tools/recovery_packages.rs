//! On Linux, [`run`] ignores SIGXFSZ and then serves the recovery packages' commands `check` and
//! `judge` through [`crate::recovery_packages::run`]; on another host it refuses the run with exit 2.

pub const NAME: &str = "recovery-packages";

/// `run` writes one line on standard error and returns 2 where SIGXFSZ cannot be ignored, or 120
/// where that line cannot be written. Otherwise it returns the exit of
/// [`crate::recovery_packages::run`], under which a write to a standard stream past the soft file
/// size limit returns `EFBIG` and exits 120.
#[cfg(target_os = "linux")]
pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use std::io;
    use std::os::fd::AsFd;

    use crate::stream::emit;

    if let Err(error) = crate::process::ignore_file_size_signal() {
        let line = format!("{NAME}: SIGXFSZ is not ignored: {error}\n");
        return emit(io::stderr().as_fd(), &line).map_or(120, |()| 2);
    }
    crate::recovery_packages::run(top, args)
}

/// `run` rejects the run with exit 2 on a host other than Linux, whose process and file controls the run
/// needs.
#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"recovery-packages: error: the run needs Linux\n");
    2
}
