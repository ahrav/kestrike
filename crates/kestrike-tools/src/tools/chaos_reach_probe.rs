//! `run` probes one credential fence of the chaos contract, or reads the identity the probe runs as.

pub const NAME: &str = "chaos-reach-probe";

/// `run` ignores SIGXFSZ ahead of the probe, so a write past the soft file size limit fails with
/// `EFBIG`, and gives the probe the process's own environment. Where standard error was closed
/// when the process started, a cause line goes to standard output, where the script's `print`
/// writes it.
#[cfg(target_os = "linux")]
pub fn run(_top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use std::io;
    use std::os::fd::AsFd as _;

    use crate::process::ignore_file_size_signal;
    use crate::stream::emit;

    if let Err(error) = ignore_file_size_signal() {
        let line = format!("{NAME}: SIGXFSZ cannot be ignored: {error}\n");
        return emit(io::stderr().as_fd(), &line).map_or(120, |()| 2);
    }
    let environ: crate::environ::Environ = std::env::vars_os().collect();
    let probe = crate::chaos_harness::reach::probe;
    if crate::chaos_harness::closed_at_start(2) {
        return probe(NAME, args, &environ, &mut io::stdout(), &mut io::stdout());
    }
    probe(
        NAME,
        args,
        &environ,
        &mut io::stdout().lock(),
        &mut io::stderr().lock(),
    )
}

#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"chaos-reach-probe: the probe runs on Linux alone\n");
    2
}
