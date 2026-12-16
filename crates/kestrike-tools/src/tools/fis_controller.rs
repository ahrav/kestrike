pub const NAME: &str = "fis-controller";

/// `own_lane` returns a shell command that invokes the running executable with `top` and
/// `hardware-lane`, or `None` if the system gives no path for the executable.
pub fn own_lane(top: &std::path::Path) -> Option<crate::text::Text> {
    use crate::text::Text;

    let program = std::env::current_exe().ok()?;
    Some(crate::shell::join(&[
        Text::from_os(program.as_os_str()),
        Text::from_os(top.as_os_str()),
        Text::from("hardware-lane"),
    ]))
}

/// `writable_and_searchable` answers whether `access(2)` grants the process's real user and group
/// both write and search permission on the entry `directory` resolves to. It answers `false` for
/// a name that holds a NUL byte and for every failure of the call.
#[cfg(target_os = "linux")]
pub(crate) fn writable_and_searchable(directory: &std::ffi::OsStr) -> bool {
    use std::os::unix::ffi::OsStrExt;

    let Ok(path) = std::ffi::CString::new(directory.as_bytes()) else {
        return false;
    };
    // SAFETY: `path` is a NUL-terminated string that outlives the call, and `access` only reads
    // it.
    unsafe { libc::access(path.as_ptr(), libc::W_OK | libc::X_OK) == 0 }
}

/// `run` installs process-wide handlers for SIGTERM and SIGINT that record delivery in
/// [`DELIVERED`](crate::host_stop::DELIVERED) and makes the process ignore SIGXFSZ. If either
/// step fails, `run` writes one line to standard error and returns 2. Otherwise it replaces the
/// panic hook with one that prints nothing and returns the code of
/// [`entry`](crate::fis_controller::entry). It writes one line to standard error and returns 101
/// if a panic unwinds out of `entry`. The handlers, the ignored SIGXFSZ and the hook remain
/// installed after `run` returns.
///
/// `entry` writes through `write(2)` on descriptors 1 and 2. If the underlying write fails,
/// `entry` receives the error, such as `EBADF` for a descriptor opened for reading alone. `run`
/// sends setup and panic diagnostics through the standard library's `Stderr`. A diagnostic
/// write failure preserves the return code: 2 for setup failure, 101 for panic. Controller
/// output goes to descriptor 1 directly, bypassing the standard library's `Stdout` buffer. To
/// order pending `Stdout` bytes before controller output, flush `Stdout` before calling `run`.
#[cfg(target_os = "linux")]
pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use std::io::{self, Write};
    use std::os::fd::AsFd;

    use crate::environ::Environ;
    use crate::fis_controller::entry_with_lane;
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
    // alone. With its 1,024-byte buffer empty, `out` buffers a newline-free write shorter than
    // 1,024 bytes until a later write that holds a line feed or needs more space, or a flush.
    // `out` reports an error when the underlying write fails.
    let (stdout, stderr) = (io::stdout(), io::stderr());
    let mut out = io::LineWriter::with_capacity(1024, crate::stream::Unbuffered(stdout.as_fd()));
    let mut err = crate::stream::Unbuffered(stderr.as_fd());
    std::panic::set_hook(Box::new(|_| {}));
    let lane = own_lane(top);
    reported(
        || entry_with_lane(top, args, &environ, &mut out, &mut err, &DELIVERED, lane),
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
