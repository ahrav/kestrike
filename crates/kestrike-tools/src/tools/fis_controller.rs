pub const NAME: &str = "fis-controller";

#[cfg(target_os = "linux")]
pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use std::io::{self, Write};

    use crate::environ::Environ;
    use crate::fis_controller::entry;
    use crate::host_stop::{DELIVERED, Signal, install_each};
    use crate::process::ignore_file_size_signal;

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
    std::panic::set_hook(Box::new(|_| {}));
    entry(top, args, &environ, &mut out, &mut err, &DELIVERED)
}

#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"fis-controller: error: the controller needs Linux\n");
    2
}
