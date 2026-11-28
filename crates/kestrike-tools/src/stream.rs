//! [`emit`] writes a tool's text to a standard stream so that every failed write reaches the caller, and
//! [`writable`] waits until a stream can take a write while its caller's signal record is read.

use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsRawFd, BorrowedFd};
use std::time::Duration;

/// The longest slice a tool writes after one [`writable`]: POSIX's least `PIPE_BUF`, so a pipe that
/// reports room for a write takes the slice whole unless another writer fills it first.
pub const SLICE: usize = 512;

/// The time one poll of [`writable`] waits before its caller's check runs again.
const PAUSE: Duration = Duration::from_millis(20);

/// `writable` returns once `stream` can take a write, polling it every 20 ms and calling `check`
/// between polls. A stream that reports an error or a hang-up, and a failed poll, return at once, so
/// the write that follows reports the failure.
///
/// # Errors
///
/// `check` returned an error while `stream` could not take a write; that error is returned.
pub fn writable<E>(
    stream: BorrowedFd<'_>,
    mut check: impl FnMut() -> Result<(), E>,
) -> Result<(), E> {
    let timeout = libc::c_int::try_from(PAUSE.as_millis()).expect("the pause fits c_int");
    loop {
        let mut polled = libc::pollfd {
            fd: stream.as_raw_fd(),
            events: libc::POLLOUT,
            revents: 0,
        };
        // SAFETY: `polled` is one initialized `pollfd` that outlives the call, and the count is 1.
        let ready = unsafe { libc::poll(&mut polled, 1, timeout) };
        if ready != 0 {
            let interrupted =
                ready < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted;
            if !interrupted {
                return Ok(());
            }
        }
        check()?;
    }
}

/// `emit` writes `text` to a duplicate of `stream`, so a write error such as `EBADF` on a descriptor opened
/// read-only reaches the caller. If duplication returns `EBADF`, `emit` discards `text` and returns `Ok(())`.
pub fn emit(stream: BorrowedFd<'_>, text: &str) -> io::Result<()> {
    match stream.try_clone_to_owned() {
        Ok(owned) => File::from(owned).write_all(text.as_bytes()),
        Err(error) if error.raw_os_error() == Some(libc::EBADF) => Ok(()),
        Err(error) => Err(error),
    }
}
