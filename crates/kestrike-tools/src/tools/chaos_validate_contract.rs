//! `run` checks the chaos contract with the arguments and the environment the process is given. It
//! catches SIGXFSZ first, so a write past the soft file size limit fails with `EFBIG` and reaches the
//! validator's refusal of a failed write.

pub const NAME: &str = "chaos-validate-contract";

/// Where SIGXFSZ cannot be caught, `run` writes one line on standard error and returns 2, or 120
/// if `emit` returns an error.
pub fn run(_top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use std::io;
    use std::os::fd::AsFd as _;

    use crate::stream::{catch_file_size_signal, emit};

    if let Err(error) = catch_file_size_signal() {
        let line = format!("{NAME}: SIGXFSZ cannot be caught: {error}\n");
        return emit(io::stderr().as_fd(), &line).map_or(120, |()| 2);
    }
    let environ: crate::environ::Environ = std::env::vars_os().collect();
    crate::chaos_contract::entry::run(
        NAME,
        args,
        &environ,
        &mut io::stdout().lock(),
        &mut io::stderr().lock(),
    )
}
