pub const NAME: &str = "quint-check";

/// `run` catches SIGXFSZ before dispatch. A first argument `cases` selects the listing and
/// `compiled` the comparison of the TLA+ texts, each of which reads the operands behind it; every
/// other command line is the run's. A failed diagnostic write returns 120.
#[cfg(target_os = "linux")]
pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use std::io;
    use std::os::fd::AsFd;

    use crate::stream::{catch_file_size_signal, emit};

    if let Err(error) = catch_file_size_signal() {
        let line = format!("{NAME}: SIGXFSZ cannot be caught: {error}\n");
        return emit(io::stderr().as_fd(), &line).map_or(120, |()| 2);
    }
    match args {
        [command, operands @ ..] if command == "cases" => {
            crate::quint_check::listing::run(top, operands)
        }
        [command, operands @ ..] if command == "compiled" => {
            crate::quint_check::compiled::run(top, operands)
        }
        _ => crate::quint_check::command::main(top, args),
    }
}

/// `run` rejects the run with exit 2 on a host other than Linux, whose process and signal controls
/// the run needs.
#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"quint-check: error: the run needs Linux\n");
    2
}
