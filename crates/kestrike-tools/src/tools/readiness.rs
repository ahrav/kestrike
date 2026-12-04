//! `run` serves the readiness record's commands `check`, `judge`, `pin` and `digest` through
//! [`crate::readiness::run`], with SIGXFSZ caught ahead of it, on a thread whose stack holds
//! `STACK` bytes.

pub const NAME: &str = "readiness";

/// `STACK` is the stack size, in bytes, of the thread that runs [`crate::readiness::run`], which
/// resolves a path's links by recursion, one level a link up to [`crate::paths::DEPTH`]. It holds
/// that depth several times over in an unoptimized build and is twice the 8 MiB of a common main
/// stack.
#[cfg(target_os = "linux")]
const STACK: usize = 16 << 20;

/// `run` catches SIGXFSZ and then runs [`crate::readiness::run`] on one thread of `STACK` bytes of
/// stack and returns that run's exit. The thread carries the name `main`, the label the runtime
/// writes into the line of a panic or of a stack overflow. `run` writes one line on standard error
/// and returns 2 where SIGXFSZ cannot be caught or the thread cannot be started, and 120 where that
/// line cannot be written. A panic of the thread resumes on the calling thread.
#[cfg(target_os = "linux")]
pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use std::io;
    use std::os::fd::AsFd;
    use std::thread;

    use crate::stream::{catch_file_size_signal, emit};

    let refused = |line: &str| emit(io::stderr().as_fd(), line).map_or(120, |()| 2);
    if let Err(error) = catch_file_size_signal() {
        return refused(&format!("{NAME}: SIGXFSZ cannot be caught: {error}\n"));
    }
    thread::scope(|scope| {
        let entry = thread::Builder::new()
            .name("main".to_owned())
            .stack_size(STACK)
            .spawn_scoped(scope, || crate::readiness::run(top, args));
        match entry {
            Ok(entry) => entry
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
            Err(error) => refused(&format!(
                "{NAME}: the thread of the run cannot be started: {error}\n"
            )),
        }
    })
}

/// `run` rejects the run with exit 2 on a host other than Linux, whose process and file controls the run
/// needs.
#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"readiness: error: the run needs Linux\n");
    2
}
