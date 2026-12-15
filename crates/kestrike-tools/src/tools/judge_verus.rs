pub const NAME: &str = "judge-verus";

/// `run` writes one line on standard error and returns 2 where SIGXFSZ cannot be caught, or 120 where
/// that write returns an error. Otherwise it returns the exit of [`crate::verus::run`], whose writes
/// past the soft file size limit then return `EFBIG`.
pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use std::io;
    use std::os::fd::AsFd;

    use crate::stream::{catch_file_size_signal, emit};

    if let Err(error) = catch_file_size_signal() {
        let line = format!("{NAME}: SIGXFSZ cannot be caught: {error}\n");
        return emit(io::stderr().as_fd(), &line).map_or(120, |()| 2);
    }
    crate::verus::run(top, args)
}
