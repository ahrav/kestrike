//! [`emit`] writes a tool's text to a stream's own descriptor: it retries `EINTR`, discards the rest of
//! the text if the descriptor is closed, and returns every other write error. `Unbuffered::write`
//! follows the same error policy for a slice of bytes.
//! [`writable`] waits until a stream can take a write while its caller's signal record is read.
//! [`catch_file_size_signal`] lets a writer receive `EFBIG` when the soft file size limit keeps a write
//! from transferring any byte.

use std::io;
use std::os::fd::{AsRawFd, BorrowedFd};
use std::time::Duration;

/// The longest slice a tool writes after one [`writable`]: POSIX's least `PIPE_BUF`, so a pipe that
/// reports room for a write takes the slice whole unless another writer fills it first.
pub const SLICE: usize = 512;

/// The time one poll of [`writable`] waits before its caller's check runs again.
const PAUSE: Duration = Duration::from_millis(20);

/// `catch_file_size_signal` installs a SIGXFSZ handler that does nothing, for the whole process. When
/// the soft file size limit keeps a write from transferring any byte, the kernel sends the signal and
/// fails the write with `EFBIG`, and the process runs on. `execve` resets a caught signal, so each
/// program the process starts takes SIGXFSZ at its default action.
///
/// # Errors
///
/// `sigaction` fails.
pub fn catch_file_size_signal() -> io::Result<()> {
    extern "C" fn nothing(_signal: libc::c_int) {}
    // SAFETY: all-zero bytes are a valid `sigaction`, and `sigemptyset` initializes its mask. The handler
    // is a function with an empty body, which is async-signal-safe. `sigaction` reads the action, which
    // outlives the call, and accepts a null old action.
    let status = unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = nothing as extern "C" fn(libc::c_int) as libc::sighandler_t;
        action.sa_flags = libc::SA_RESTART;
        libc::sigemptyset(&mut action.sa_mask);
        libc::sigaction(libc::SIGXFSZ, &action, std::ptr::null_mut())
    };
    if status != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// `writable` returns once `stream` can take a write, polling it every 20 ms and calling `check`
/// between polls. A stream that reports an error or a hang-up, a failed poll, and a descriptor opened
/// for reading alone, which a poll never reports ready, return at once, so the write that follows
/// reports the failure.
///
/// On Linux a pipe reports room only once a whole buffer slot is free, so a caller can wait here
/// where a blocking write of its slice would have gone through: a pipe whose slots are all in use
/// and whose last page has room, with a reader that takes nothing, such as a pipe of one page that
/// holds a short line. That wait ends when the reader takes a page or `check` returns an error. Each
/// caller has this limit: the lines of the pre-push tool and the progress lines of the plant runner.
///
/// # Errors
///
/// `check` returned an error while `stream` could not take a write; that error is returned.
pub fn writable<E>(
    stream: BorrowedFd<'_>,
    mut check: impl FnMut() -> Result<(), E>,
) -> Result<(), E> {
    let timeout = libc::c_int::try_from(PAUSE.as_millis()).expect("the pause fits c_int");
    // SAFETY: `fcntl` with `F_GETFL` takes a descriptor and touches no memory of the caller.
    let flags = unsafe { libc::fcntl(stream.as_raw_fd(), libc::F_GETFL) };
    if flags >= 0 && flags & libc::O_ACCMODE == libc::O_RDONLY {
        return Ok(());
    }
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

/// `emit` writes every byte of `text` to `stream` with `write(2)` on that descriptor alone, so the
/// process's descriptor table and its record locks on the stream's file stay as they are. If `stream`
/// is closed, `emit` discards `text` and returns `Ok(())`.
///
/// # Errors
///
/// `emit` returns `WriteZero` if a write returns zero while bytes remain. On an open `stream`, `emit`
/// retries `EINTR` and returns other write errors, including `EBADF` on a descriptor opened for reading
/// or as a path. A write error can leave a prefix written.
pub fn emit(stream: BorrowedFd<'_>, text: &str) -> io::Result<()> {
    put(stream, text.as_bytes())
}

/// `Unbuffered::write` returns the full slice length when it writes every byte or discards the
/// remaining bytes because the descriptor is closed. A write error can leave a prefix written.
/// `flush` returns `Ok(())`, since `write` holds no byte back.
#[cfg(target_os = "linux")]
pub(crate) struct Unbuffered<'fd>(pub(crate) BorrowedFd<'fd>);

#[cfg(target_os = "linux")]
impl io::Write for Unbuffered<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        put(self.0, bytes).map(|()| bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// `put` uses `write(2)` to send `bytes` to `stream`. It continues after a short write and retries on
/// `EINTR`. If `write` returns zero while bytes remain, `put` returns `io::ErrorKind::WriteZero`. On
/// `EBADF`, `put` calls `fcntl` once with `F_GETFD`. If `fcntl` also reports `EBADF`, `put` treats
/// `stream` as closed, discards the remaining bytes, and returns `Ok(())`. In all other cases except
/// `EINTR`, `put` returns the original `write` error.
fn put(stream: BorrowedFd<'_>, bytes: &[u8]) -> io::Result<()> {
    let mut rest = bytes;
    while !rest.is_empty() {
        // SAFETY: `rest` is an initialized slice that outlives the call, and the count is its length.
        let wrote = unsafe { libc::write(stream.as_raw_fd(), rest.as_ptr().cast(), rest.len()) };
        if let Ok(count) = usize::try_from(wrote) {
            if count == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::WriteZero,
                    "failed to write whole buffer",
                ));
            }
            rest = &rest[count..];
            continue;
        }
        let error = io::Error::last_os_error();
        match error.raw_os_error() {
            Some(libc::EINTR) => {}
            Some(libc::EBADF) => {
                // SAFETY: `fcntl` with `F_GETFD` takes a descriptor and touches no memory of the caller.
                let flags = unsafe { libc::fcntl(stream.as_raw_fd(), libc::F_GETFD) };
                let closed =
                    flags < 0 && io::Error::last_os_error().raw_os_error() == Some(libc::EBADF);
                return if closed { Ok(()) } else { Err(error) };
            }
            _ => return Err(error),
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "stream_tests.rs"]
mod tests;
