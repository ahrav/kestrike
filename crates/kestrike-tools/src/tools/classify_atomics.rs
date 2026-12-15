//! `classify-atomics` catches SIGXFSZ before passing `top` and `args` to [`crate::classify_atomics::run`].

pub const NAME: &str = "classify-atomics";

/// `run` writes one line on standard error and returns 2 where SIGXFSZ cannot be caught, or 120 where
/// that write returns an error. Otherwise it returns the exit of [`crate::classify_atomics::run`]. The
/// starter of the tool trusts the checkout at `top` and each file the options name.
pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use std::io;
    use std::os::fd::AsFd;

    use crate::stream::{catch_file_size_signal, emit};

    if let Err(error) = catch_file_size_signal() {
        let line = format!("{NAME}: SIGXFSZ cannot be caught: {error}\n");
        return emit(io::stderr().as_fd(), &line).map_or(120, |()| 2);
    }
    crate::classify_atomics::run(top, args)
}
