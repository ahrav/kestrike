//! `run` checks the chaos contract with the arguments and the environment the process is given. It
//! catches SIGXFSZ first, so a write past the soft file size limit fails with `EFBIG` and reaches the
//! validator's refusal of a failed write. It wraps the usage and the help for the terminal on
//! standard output where `COLUMNS` names no width, as the script's argument reader does.

pub const NAME: &str = "chaos-validate-contract";

/// `terminal` asks the terminal on descriptor 1 for its window size and gives its columns, or
/// `None` where the descriptor is no terminal.
fn terminal() -> Option<u16> {
    let mut size = libc::winsize {
        ws_row: 0,
        ws_col: 0,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: `TIOCGWINSZ` writes one `winsize` through the pointer, which names `size` for the
    // length of the call.
    let answered = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &raw mut size) };
    (answered == 0).then_some(size.ws_col)
}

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
    crate::chaos_contract::entry::run_on(
        NAME,
        args,
        &environ,
        terminal(),
        &mut io::stdout().lock(),
        &mut io::stderr().lock(),
    )
}
