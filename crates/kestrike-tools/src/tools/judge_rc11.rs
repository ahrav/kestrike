//! On Linux, [`run`] catches SIGXFSZ and then serves the rc11 judge's commands through
//! [`crate::rc11::command::run`]; on other hosts [`run`] returns 2.

pub const NAME: &str = "judge-rc11";

#[cfg(target_os = "linux")]
pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use std::os::fd::AsFd;

    if let Err(error) = crate::stream::catch_file_size_signal() {
        let line = format!("{NAME}: SIGXFSZ cannot be caught: {error}\n");
        return crate::stream::emit(std::io::stderr().as_fd(), &line).map_or(120, |()| 2);
    }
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
