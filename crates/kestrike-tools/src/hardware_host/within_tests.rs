//! A bound on a probe that blocks when the rule it tests breaks, so such a case fails at the bound
//! where it would hang the run.

use std::ffi::CString;
use std::fs::File;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::thread;
use std::time::Duration;

/// The bound: long enough that a probe that does not block ends within it on a loaded host.
pub(super) const BOUND: Duration = Duration::from_secs(10);

/// Runs `probe` on a thread of its own and gives its result, failing the case with `what` when the
/// probe has not ended within [`BOUND`]. A blocked `probe` retains the descriptors and locks it still
/// owns at [`BOUND`], including any open FIFO end; a case that wants a blocked probe released keeps
/// the holder on the test thread and drops it there.
pub(super) fn within<T: Send + 'static>(
    what: &str,
    probe: impl FnOnce() -> T + Send + 'static,
) -> T {
    released(what, probe, || {})
}

/// If the first [`BOUND`] expires, the test thread calls `release`. `released` then waits one more
/// [`BOUND`] for the probe and fails the case with whether the probe ended.
pub(super) fn released<T: Send + 'static>(
    what: &str,
    probe: impl FnOnce() -> T + Send + 'static,
    release: impl FnOnce(),
) -> T {
    let (sender, receiver) = channel();
    thread::spawn(move || {
        let _ = sender.send(probe());
    });
    match receiver.recv_timeout(BOUND) {
        Ok(result) => result,
        Err(RecvTimeoutError::Timeout) => {
            release();
            let ended = receiver.recv_timeout(BOUND).is_ok();
            panic!("{what} did not end within {BOUND:?}; it ended once released: {ended}")
        }
        Err(RecvTimeoutError::Disconnected) => panic!("{what} panicked"),
    }
}

pub(super) fn fifo(path: &Path) {
    let name = CString::new(path.as_os_str().as_bytes()).expect("a path without a NUL byte");
    // SAFETY: `name` is a NUL-terminated string that outlives the call, and `mkfifo` reads it alone.
    let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
    assert_eq!(made, 0, "mkfifo: {}", io::Error::last_os_error());
}

/// A successful read-write open supplies the peer for a blocked reader or writer open. A reader
/// sees EOF when the FIFO is empty and its last writer has closed.
pub(super) fn partner(path: &Path) {
    let opened = File::options()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path);
    drop(opened);
}
