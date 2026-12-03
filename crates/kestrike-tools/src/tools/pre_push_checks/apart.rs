//! One `openat` in a child process, with a bound on the wait for it.
//!
//! An open can wait in the kernel with no limit: at an automount point for the automount daemon, on a
//! FUSE or network filesystem for its server. Some of those waits end on no signal, and a thread that
//! waits there can prevent its process from exiting. [`opened`] therefore forks a child for the open
//! and takes the descriptor from it over a socket. The tool waits for the child's answer for a
//! bounded time and can exit while the child remains blocked. A child that remains blocked has
//! closed each standard descriptor other than `dir` or the reply socket. The child exits when its
//! open returns.
//!
//! Between `fork` and `_exit` the child calls `close`, `openat`, `sendmsg` and `_exit` alone, which
//! are async-signal-safe, and reads `errno`. It allocates nothing and takes no lock, so the fork is
//! sound in a process with other threads.

use std::ffi::CStr;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

#[cfg(test)]
#[path = "apart_tests.rs"]
mod tests;

/// How long [`opened`] polls for the end of a child it killed at its bound. `opened` reaps the child
/// if it exits within `REAP_WAIT`; otherwise `opened` stops waiting.
const REAP_WAIT: Duration = Duration::from_secs(1);

/// The space of one control message that carries one descriptor, in units of `u64` for its alignment.
const CONTROL_WORDS: usize = 4;

/// `opened` runs `openat(dir, name, flags)` in a child process and returns the descriptor the child
/// got, with its close-on-exec flag set. `dir` is a descriptor the caller holds open across the call,
/// or `AT_FDCWD`. Before `openat`, the child closes each standard descriptor other than `dir` or
/// the reply socket.
///
/// If the child has not answered by `limit`, `opened` sends SIGKILL to its unreaped child and reaps
/// it where it ends within [`REAP_WAIT`]. A child that has not ended then stays in its open until
/// the kernel answers. After the tool exits, the adopting process reaps the child.
///
/// # Errors
///
/// `opened` returns the child's `openat` error; `TimedOut` if the child has not answered within
/// `limit`; the error of the socket pair, the fork, the poll, the receive or the reap; and an error
/// if the answer lacks a valid error number or carries multiple descriptors.
pub(super) fn opened(
    limit: Duration,
    dir: libc::c_int,
    name: &CStr,
    flags: libc::c_int,
) -> io::Result<OwnedFd> {
    let (ours, theirs) = UnixStream::pair()?;
    let to = theirs.as_raw_fd();
    // SAFETY: the child runs `answer` alone, which calls only async-signal-safe functions on
    // values the fork copied, and never returns. `name` outlives the call in both processes.
    let child = unsafe { libc::fork() };
    if child < 0 {
        return Err(io::Error::last_os_error());
    }
    if child == 0 {
        // SAFETY: the child inherits `to` and any open descriptor supplied as `dir`. `dir` may
        // also be `AT_FDCWD`. `name` is a NUL-terminated string the fork copied.
        unsafe { answer(dir, name.as_ptr(), flags, to) }
    }
    drop(theirs);
    match received(&ours, limit) {
        Ok(answered) => {
            reap(child, None)?;
            answered
        }
        Err(unanswered) => match abandon(child) {
            Ok(()) => Err(unanswered),
            Err(failed) => Err(io::Error::new(
                unanswered.kind(),
                format!("{unanswered}; the stop of the child of the open failed: {failed}"),
            )),
        },
    }
}

/// `answer` is the child's whole run: it closes each standard stream that is neither `dir` nor `to`,
/// opens `name`, sends the error number of the open, 0 for none, with the descriptor where the open
/// gave one, and exits.
///
/// # Safety
///
/// `name` is a NUL-terminated string, and the caller is the forked child.
unsafe fn answer(
    dir: libc::c_int,
    name: *const libc::c_char,
    flags: libc::c_int,
    to: libc::c_int,
) -> ! {
    // SAFETY: the message buffers outlive `sendmsg`; `openat` reads `name`, the caller's
    // NUL-terminated string. A control message of one `c_int` fits `control`.
    unsafe {
        for stream in 0..3 {
            if stream != dir && stream != to {
                libc::close(stream);
            }
        }
        let fd = libc::openat(dir, name, flags);
        let mut errno: libc::c_int = if fd < 0 {
            io::Error::last_os_error()
                .raw_os_error()
                .unwrap_or(libc::EIO)
        } else {
            0
        };
        let mut part = libc::iovec {
            iov_base: (&raw mut errno).cast(),
            iov_len: size_of::<libc::c_int>(),
        };
        let mut control = [0u64; CONTROL_WORDS];
        let mut message: libc::msghdr = std::mem::zeroed();
        message.msg_iov = &raw mut part;
        message.msg_iovlen = 1;
        if fd >= 0 {
            message.msg_control = control.as_mut_ptr().cast();
            message.msg_controllen = libc::CMSG_SPACE(size_of::<libc::c_int>() as u32) as _;
            let header = libc::CMSG_FIRSTHDR(&raw const message);
            (*header).cmsg_level = libc::SOL_SOCKET;
            (*header).cmsg_type = libc::SCM_RIGHTS;
            (*header).cmsg_len = libc::CMSG_LEN(size_of::<libc::c_int>() as u32) as _;
            libc::CMSG_DATA(header)
                .cast::<libc::c_int>()
                .write_unaligned(fd);
        }
        libc::sendmsg(to, &raw const message, libc::MSG_NOSIGNAL);
        libc::_exit(0)
    }
}

/// `received` waits up to `limit` for the child's answer on `from` and reads it. The inner result is
/// the child's answer: the one descriptor it sent, or the error of its open.
///
/// # Errors
///
/// `received` returns `TimedOut` when the poll times out at `limit`. It also returns poll, receive,
/// and invalid-reply errors in the outer result. A valid reply contains exactly one `c_int` and has
/// both truncation flags clear. Zero requires exactly one descriptor; a positive errno requires zero
/// descriptors.
fn received(from: &UnixStream, limit: Duration) -> io::Result<io::Result<OwnedFd>> {
    let start = Instant::now();
    loop {
        let rest = limit.saturating_sub(start.elapsed());
        let timeout = libc::c_int::try_from(rest.as_millis()).unwrap_or(libc::c_int::MAX);
        let mut state = libc::pollfd {
            fd: from.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: `state` is one initialized `pollfd` that outlives the call, and the count is 1.
        let ready = unsafe { libc::poll(&raw mut state, 1, timeout) };
        if ready > 0 {
            break;
        }
        if ready < 0 {
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        } else if start.elapsed() >= limit {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!(
                    "the open has not returned within {} seconds, as at an automount point whose \
                     daemon gives no answer or on a filesystem whose server gives none; push again \
                     once the entry is mounted, or set TMPDIR to a directory on another file system",
                    limit.as_secs()
                ),
            ));
        }
    }
    let mut errno: libc::c_int = 0;
    let mut part = libc::iovec {
        iov_base: (&raw mut errno).cast(),
        iov_len: size_of::<libc::c_int>(),
    };
    let mut control = [0u64; CONTROL_WORDS];
    // SAFETY: the zeroed bytes are a valid `msghdr`, whose pointers are set below to locals that
    // outlive the call.
    let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
    message.msg_iov = &raw mut part;
    message.msg_iovlen = 1;
    message.msg_control = control.as_mut_ptr().cast();
    message.msg_controllen = size_of_val(&control) as _;
    let read = loop {
        // SAFETY: `message` names one buffer of a `c_int` and one control buffer, both live.
        let read =
            unsafe { libc::recvmsg(from.as_raw_fd(), &raw mut message, libc::MSG_CMSG_CLOEXEC) };
        if read >= 0 {
            break read;
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    };
    // SAFETY: the kernel filled `message` and `control`; the macros walk the control messages
    // within `msg_controllen`, and each descriptor read is one the kernel installed for this
    // process, which this call alone owns.
    let sent: Vec<OwnedFd> = unsafe {
        let mut sent = Vec::new();
        let mut header = libc::CMSG_FIRSTHDR(&raw const message);
        while !header.is_null() {
            let rights =
                (*header).cmsg_level == libc::SOL_SOCKET && (*header).cmsg_type == libc::SCM_RIGHTS;
            let carried = ((*header).cmsg_len as usize).saturating_sub(libc::CMSG_LEN(0) as usize)
                / size_of::<libc::c_int>();
            for at in 0..if rights { carried } else { 0 } {
                let fd = libc::CMSG_DATA(header)
                    .cast::<libc::c_int>()
                    .add(at)
                    .read_unaligned();
                sent.push(OwnedFd::from_raw_fd(fd));
            }
            header = libc::CMSG_NXTHDR(&raw const message, header);
        }
        sent
    };
    let whole = usize::try_from(read).is_ok_and(|read| read == size_of::<libc::c_int>())
        && message.msg_flags & (libc::MSG_TRUNC | libc::MSG_CTRUNC) == 0;
    let mut sent = sent.into_iter();
    match (whole, errno, sent.next(), sent.next()) {
        (true, 0, Some(fd), None) => Ok(Ok(fd)),
        (true, errno, None, None) if errno > 0 => Ok(Err(io::Error::from_raw_os_error(errno))),
        _ => Err(io::Error::other(
            "the child of the open ended with no answer, or with one of another form",
        )),
    }
}

/// `reap` waits for `child`, this process's unreaped child, to end and reaps it. With `within` it
/// polls for that long at most and returns whether the child was reaped.
fn reap(child: libc::pid_t, within: Option<Duration>) -> io::Result<bool> {
    let start = Instant::now();
    let options = if within.is_some() { libc::WNOHANG } else { 0 };
    loop {
        // SAFETY: `waitpid` accepts a null status pointer to discard the status.
        let reaped = unsafe { libc::waitpid(child, std::ptr::null_mut(), options) };
        if reaped == child {
            return Ok(true);
        }
        if reaped < 0 {
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        } else if within.is_none_or(|within| start.elapsed() >= within) {
            return Ok(false);
        } else {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

/// `abandon` sends SIGKILL to `child`, this process's unreaped child whose answer did not come, and
/// reaps it where it ends within [`REAP_WAIT`]. A child still in its open then is left to the process
/// that adopts it.
fn abandon(child: libc::pid_t) -> io::Result<()> {
    // SAFETY: `kill` takes two integers; `child` is this process's child and is not yet reaped, so
    // its id names it.
    if unsafe { libc::kill(child, libc::SIGKILL) } != 0 {
        return Err(io::Error::last_os_error());
    }
    reap(child, Some(REAP_WAIT)).map(drop)
}
