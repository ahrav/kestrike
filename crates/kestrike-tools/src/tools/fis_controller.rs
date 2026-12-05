pub const NAME: &str = "fis-controller";

#[cfg(target_os = "linux")]
pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use std::io::{self, Write};
    use std::os::fd::AsFd;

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
    // A write through the descriptor returns `EBADF` for a descriptor 1 or 2 opened for reading
    // alone. `out` passes each text that ends in a line feed to descriptor 1 as it is written.
    let (stdout, stderr) = (io::stdout(), io::stderr());
    let mut out = io::LineWriter::new(crate::stream::Unbuffered(stdout.as_fd()));
    let mut err = crate::stream::Unbuffered(stderr.as_fd());
    std::panic::set_hook(Box::new(|_| {}));
    reported(
        || entry(top, args, &environ, &mut out, &mut err, &DELIVERED),
        &mut io::stderr(),
    )
}

/// The silent hook leaves panic reporting to `reported`. When a panic escapes `ran`, `reported`
/// writes its text on one line to `err` and returns 101, the code of a panic that ends `main`.
pub fn reported(ran: impl FnOnce() -> u8, err: &mut impl std::io::Write) -> u8 {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(ran)) {
        Ok(code) => code,
        Err(payload) => {
            let text = payload
                .downcast_ref::<&str>()
                .map(|text| (*text).to_owned())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "a panic that holds no text".to_owned());
            let line = format!("{NAME}: {}\n", text.replace('\n', " "));
            let _ = err.write_all(line.as_bytes());
            101
        }
    }
}

#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"fis-controller: error: the controller needs Linux\n");
    2
}
