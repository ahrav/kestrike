//! The standard-output writer checks for a recorded signal before each poll. A signal recorded during a
//! poll ends the wait at the next signal check if that poll times out.

use std::io::{self, Write};
use std::os::fd::{AsRawFd, BorrowedFd};

use super::execute::POLL;
use crate::process::Interrupt;

/// A writer on `fd` that reads `interrupt` between waits of at most [`POLL`].
pub(super) struct Patient<'a> {
    pub(super) fd: BorrowedFd<'a>,
    pub(super) interrupt: &'a Interrupt,
}

impl Write for Patient<'_> {
    /// # Errors
    ///
    /// A recorded signal ends the wait with `ErrorKind::Other`. `write` retries `Interrupted` and
    /// `WouldBlock` errors from either call and returns other errors unchanged.
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let chunk = &bytes[..bytes.len().min(libc::PIPE_BUF)];
        let timeout = i32::try_from(POLL.as_millis()).unwrap_or(i32::MAX);
        let retried = |error: &io::Error| {
            matches!(
                error.kind(),
                io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
            )
        };
        loop {
            if self.interrupt.recorded().is_some() {
                return Err(io::Error::other(
                    "a handled signal ended the wait for standard output",
                ));
            }
            let mut waited = libc::pollfd {
                fd: self.fd.as_raw_fd(),
                events: libc::POLLOUT,
                revents: 0,
            };
            // SAFETY: `waited` is one initialized record that outlives the call.
            let ready = unsafe { libc::poll(&mut waited, 1, timeout) };
            if ready < 0 {
                let error = io::Error::last_os_error();
                if retried(&error) {
                    continue;
                }
                return Err(error);
            }
            if ready == 0 {
                continue;
            }
            // SAFETY: `chunk` is a readable slice of `chunk.len()` bytes that outlives the call.
            let written =
                unsafe { libc::write(self.fd.as_raw_fd(), chunk.as_ptr().cast(), chunk.len()) };
            match usize::try_from(written) {
                Ok(written) => return Ok(written),
                Err(_) => {
                    let error = io::Error::last_os_error();
                    if !retried(&error) {
                        return Err(error);
                    }
                }
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
#[path = "stdout_tests.rs"]
mod tests;
