pub const NAME: &str = "fis-controller";

#[cfg(target_os = "linux")]
pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use std::io::{self, Write};

    use crate::environ::Environ;
    use crate::fis_controller::entry;
    use crate::host_stop::{DELIVERED, Signal, install_each};

    if let Err(error) = install_each(&DELIVERED, &[Signal::Terminate, Signal::Interrupt]) {
        let line =
            format!("{NAME}: the signal handlers are not installed: {error}; nothing written\n");
        let _ = io::stderr().write_all(line.as_bytes());
        return 2;
    }
    if let Err(error) = ignore_file_size_signal() {
        let line = format!("{NAME}: SIGXFSZ is not ignored: {error}; nothing written\n");
        let _ = io::stderr().write_all(line.as_bytes());
        return 2;
    }
    let environ: Environ = std::env::vars_os().collect();
    let (mut out, mut err) = (io::stdout(), io::stderr());
    entry(top, args, &environ, &mut out, &mut err, &DELIVERED)
}

#[cfg(target_os = "linux")]
fn ignore_file_size_signal() -> std::io::Result<()> {
    // SAFETY: all-zero bytes are a valid `sigaction`, and `sigemptyset` initializes its mask.
    // `SIG_IGN` selects the kernel's ignore disposition, `action` stays valid while `sigaction`
    // reads it, and the null `oldact` tells `sigaction` to discard the previous disposition.
    let status = unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = libc::SIG_IGN;
        libc::sigemptyset(&mut action.sa_mask);
        libc::sigaction(libc::SIGXFSZ, &action, std::ptr::null_mut())
    };
    if status == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"fis-controller: error: the controller needs Linux\n");
    2
}
