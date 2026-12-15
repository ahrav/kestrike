//! [`emit`] writes a tool's text to a stream's own descriptor: it retries `EINTR`, discards the rest of
//! the text if the descriptor is closed, and returns every other write error. `emit` writes through
//! `Unbuffered`, whose `write` makes one `write(2)` on the descriptor.
//! [`writable`] waits until a stream can take a write while its caller's signal record is read.
//! [`catch_file_size_signal`] lets a writer receive `EFBIG` when the soft file size limit keeps a write
//! from transferring any byte. [`block_file_size_signal`] blocks the signal for the diagnostic of the
//! calling thread when installing the handler fails.

use std::io::{self, Write};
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

/// `block_file_size_signal` blocks SIGXFSZ in the calling thread and leaves it blocked. When the soft
/// file size limit then keeps a write of that thread from transferring any byte, the write fails
/// with `EFBIG`. On Linux the kernel sends the signal to the writing thread, where it stays pending
/// under its default action. The block protects the write in a process whose calling thread is its
/// one thread that leaves SIGXFSZ unblocked: a kernel that sends the signal to the process can
/// deliver it to another thread. `bounded-start`, `pre-push-checks`, `qualified-envelope` and `scan-weakened-tests` call
/// it where [`catch_file_size_signal`] failed, ahead of their first thread or child, then write one
/// diagnostic and exit.
///
/// # Errors
///
/// `pthread_sigmask` fails; the error holds the number it returned.
pub fn block_file_size_signal() -> io::Result<()> {
    // SAFETY: all-zero bytes are a valid `sigset_t`. `sigemptyset` initializes the set before
    // `sigaddset` and `pthread_sigmask` read it, and a null old set makes `pthread_sigmask` write
    // nothing back.
    let status = unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGXFSZ);
        libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut())
    };
    if status != 0 {
        return Err(io::Error::from_raw_os_error(status));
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
    Unbuffered(stream).write_all(text.as_bytes())
}

/// `Unbuffered::write` makes one `write(2)` on the borrowed descriptor and returns the count that call
/// wrote. If the descriptor is closed, `write` discards the slice and returns its length. `flush`
/// returns `Ok(())`, since `write` holds no byte back.
pub(crate) struct Unbuffered<'fd>(pub(crate) BorrowedFd<'fd>);

impl Write for Unbuffered<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        put(self.0, bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// `put` calls `write(2)` once to send `bytes` to `stream` and returns the count written. On `EBADF`,
/// `put` calls `fcntl` once with `F_GETFD`. If `fcntl` also reports `EBADF`, `put` treats `stream` as
/// closed and returns the length of `bytes`. In all other cases, `put` returns the `write` error.
fn put(stream: BorrowedFd<'_>, bytes: &[u8]) -> io::Result<usize> {
    // On an Apple target `write(2)` fails with `EINVAL` for a count above `INT_MAX`, so one call there
    // asks for at most `INT_MAX` bytes, the standard library's own limit for a write.
    let most = if cfg!(target_vendor = "apple") {
        0x7fff_ffff
    } else {
        usize::MAX
    };
    let count = bytes.len().min(most);
    // SAFETY: `bytes` is an initialized slice that outlives the call, and the count is at most its
    // length.
    let wrote = unsafe { libc::write(stream.as_raw_fd(), bytes.as_ptr().cast(), count) };
    if let Ok(wrote) = usize::try_from(wrote) {
        return Ok(wrote);
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::EBADF) {
        // SAFETY: `fcntl` with `F_GETFD` takes a descriptor and touches no memory of the caller.
        let flags = unsafe { libc::fcntl(stream.as_raw_fd(), libc::F_GETFD) };
        if flags < 0 && io::Error::last_os_error().raw_os_error() == Some(libc::EBADF) {
            return Ok(bytes.len());
        }
    }
    Err(error)
}

#[cfg(test)]
#[path = "stream_tests.rs"]
mod tests;
