//! On Linux, [`run`] catches SIGXFSZ and then serves the GenMC judge's commands `options`, `cases`,
//! `identity`, `config` and `judge` through [`crate::genmc::command::run`]; on another host it
//! calls that entry directly, which refuses `identity` and `judge`.

pub const NAME: &str = "judge-genmc";

/// `run` writes one line on standard error and returns 2 where SIGXFSZ cannot be caught, or 120
/// where that write returns an error; SIGXFSZ then keeps the action the process started with, so
/// that write past the soft file size limit can end the process by the signal. Otherwise it returns
/// the exit of [`crate::genmc::command::run`].
///
/// The caller trusts what the module docs of [`crate::genmc::identity`] and
/// [`crate::genmc::judgment`] name for the command it starts: the directories that `--toolchain` and
/// `--evidence` name with their ancestors, the paths the toolchain record gives, the checkout at
/// `top`, the working directory for a relative name, each `PATH` entry searched for `ldd` in
/// `identity` and `judge`, and for `git` in a `judge` with no `--revision`.
#[cfg(target_os = "linux")]
pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use std::io;
    use std::os::fd::AsFd;

    use crate::stream::{catch_file_size_signal, emit};

    if let Err(error) = catch_file_size_signal() {
        let line = format!("{NAME}: SIGXFSZ cannot be caught: {error}\n");
        return emit(io::stderr().as_fd(), &line).map_or(120, |()| 2);
    }
    crate::genmc::command::run(top, args)
}

/// `run` returns the exit of [`crate::genmc::command::run`], which refuses `identity` and `judge` on
/// a host other than Linux.
#[cfg(not(target_os = "linux"))]
pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    crate::genmc::command::run(top, args)
}
