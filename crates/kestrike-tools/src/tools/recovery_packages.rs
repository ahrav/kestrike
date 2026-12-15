//! On Linux, [`run`] ignores SIGXFSZ and then calls `crate::recovery_packages::run` for the commands
//! `check` and `judge`; on another host it returns 2. A child started from this process inherits
//! SIGXFSZ ignored unless its start restores the default action.

pub const NAME: &str = "recovery-packages";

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
