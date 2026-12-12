//! `run` probes one credential fence of the chaos contract, or reads the identity the probe runs as.

pub const NAME: &str = "chaos-reach-probe";

/// `run` first selects the probe's output codec from the process locale with `codec_at_start`.
/// If `codec_at_start` returns an error, `run` returns its exit status: 1 for a codeset with
/// `Unknown::startup`, even if writing the startup diagnostic to standard error fails. `run`
/// then ignores SIGXFSZ so a probe write past the soft file size limit fails with `EFBIG`, and
/// gives the probe the process's own environment. Where standard error was closed
/// when the process started, a cause line goes to standard output, where the script's `print`
/// writes it. The probe writes through descriptors 1 and 2 themselves, so a write the kernel
/// refuses with `EBADF` on an open descriptor reaches the probe as a failed write.
#[cfg(target_os = "linux")]
pub fn run(_top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use std::io;
    use std::os::fd::AsFd as _;

    use crate::process::ignore_file_size_signal;
    use crate::stream::emit;
    use crate::tools::chaos_validate_contract::codec_at_start;

    match codec_at_start(NAME, "probe") {
        Ok(Some(codec)) => crate::chaos_contract::locale::set(codec),
        Ok(None) => {}
        Err(exit) => return exit,
    }
    if let Err(error) = ignore_file_size_signal() {
        let line = format!("{NAME}: SIGXFSZ cannot be ignored: {error}\n");
        return emit(io::stderr().as_fd(), &line).map_or(120, |()| 2);
    }
    let environ: crate::environ::Environ = std::env::vars_os().collect();
    let probe = crate::chaos_harness::reach::probe;
    // SAFETY: descriptors 1 and 2 are open for the life of the process, the Rust runtime having
    // opened each closed one on the null device, and `ManuallyDrop` keeps both open at return.
    let (mut out, mut err) = unsafe {
        use std::os::fd::FromRawFd as _;
        (
            std::mem::ManuallyDrop::new(std::fs::File::from_raw_fd(1)),
            std::mem::ManuallyDrop::new(std::fs::File::from_raw_fd(2)),
        )
    };
    if crate::tools::chaos_validate_contract::closed_at_start(2) {
        // SAFETY: as above; this second handle of descriptor 1 is never dropped either.
        let mut cause = unsafe {
            use std::os::fd::FromRawFd as _;
            std::mem::ManuallyDrop::new(std::fs::File::from_raw_fd(1))
        };
        return probe(NAME, args, &environ, &mut *out, &mut *cause);
    }
    probe(NAME, args, &environ, &mut *out, &mut *err)
}

#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"chaos-reach-probe: the probe runs on Linux alone\n");
    2
}
