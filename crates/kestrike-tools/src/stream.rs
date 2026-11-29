//! [`emit`] writes a tool's text to a standard stream so that every failed write reaches the caller, and
//! [`writable`] waits until a stream can take a write while its caller's signal record is read.
//! [`catch_file_size_signal`] lets a writer receive `EFBIG` when the soft file size limit keeps a write
//! from transferring any byte.

use std::fs::File;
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

/// `emit` writes `text` to a duplicate of `stream`, so a write error such as `EBADF` on a descriptor opened
/// read-only reaches the caller. If duplication returns `EBADF`, `emit` discards `text` and returns `Ok(())`.
pub fn emit(stream: BorrowedFd<'_>, text: &str) -> io::Result<()> {
    match stream.try_clone_to_owned() {
        Ok(owned) => File::from(owned).write_all(text.as_bytes()),
        Err(error) if error.raw_os_error() == Some(libc::EBADF) => Ok(()),
        Err(error) => Err(error),
    }
}
