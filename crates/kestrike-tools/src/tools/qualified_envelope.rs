//! [`run`] catches SIGXFSZ and then serves the envelope's commands `asan` and `qemu`.

pub const NAME: &str = "qualified-envelope";

/// Where SIGXFSZ cannot be caught, `run` blocks the signal in the calling thread and writes one line on
/// standard error, returning 2, or 120 where that write returns an error; where the block fails as
/// well, it returns 120 and writes nothing, since a write past the soft file size limit could then
/// end the process. Otherwise it returns the exit of [`crate::qualified_envelope::run`], whose write
/// past the soft file size limit then returns `EFBIG`.
pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use std::io;
    use std::os::fd::AsFd;

    use crate::stream::{block_file_size_signal, catch_file_size_signal, emit};

    if let Err(error) = catch_file_size_signal() {
        if block_file_size_signal().is_err() {
            return 120;
        }
        let line = format!("{NAME}: SIGXFSZ cannot be caught: {error}\n");
        return emit(io::stderr().as_fd(), &line).map_or(120, |()| 2);
    }
    crate::qualified_envelope::run(top, args)
}
