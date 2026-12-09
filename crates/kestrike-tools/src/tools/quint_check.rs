pub const NAME: &str = "quint-check";

/// `run` catches SIGXFSZ before dispatch. `cases` selects the listing when it is the sole
/// argument; extra operands return 2. A failed diagnostic write returns 120.
///
/// For execution with an empty table, the bridge replaces the process and preserves its ID.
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
        [command] if command == "cases" => crate::quint_check::listing::run(top),
        [command, ..] if command == "cases" => {
            let line = format!("{NAME}: error: cases takes no operands\n");
            emit(io::stderr().as_fd(), &line).map_or(120, |()| 2)
        }
        _ if crate::quint_check::RUN_TABLE.is_empty() => crate::quint_check::bridge::run(top, args),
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
