//! The opener: a child process that runs `openat` calls for the tool, with a bound on the wait for
//! each.
//!
//! An open can wait in the kernel with no limit: at an automount point for the automount daemon, on a
//! FUSE or network filesystem for its server. Some of those waits end on no signal, and a thread that
//! waits there can prevent its process from exiting. [`opened`] therefore sends each open to a child
//! process over a socket and takes the descriptor back over it. The tool waits for an answer for a
//! bounded time and can exit while the child remains blocked.
//!
//! [`opened`] forks on the first call and on the next call after an unanswered request. The child
//! first closes every descriptor but its end of the socket, so it holds no stream, lock or entry of
//! the tool's. When a request carries a directory descriptor, the child closes it after replying. For
//! `AT_FDCWD`, the child uses its inherited working directory.
//! Between `fork` and `_exit` the child calls `close_range`, `close`, `recvmsg`, `openat`, `sendmsg`
//! and `_exit` alone, which are async-signal-safe, and reads `errno`. It allocates nothing and takes
//! no lock, so the fork is sound in a process with other threads.

use std::ffi::CStr;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

#[cfg(test)]
#[path = "apart_tests.rs"]
mod tests;

/// How long the tool polls for the end of an opener it killed. It reaps the opener if it exits
/// within `REAP_WAIT`; otherwise it stops waiting.
const REAP_WAIT: Duration = Duration::from_secs(1);

/// The space of one control message that carries one descriptor, in units of `u64` for its alignment.
const CONTROL_WORDS: usize = 4;

/// The most bytes of a name in one request, its final NUL included: the kernel refuses a longer path.
const NAME_LIMIT: usize = libc::PATH_MAX.unsigned_abs() as usize;

/// The bytes of a request ahead of its name: the flags of the open.
const FLAG_BYTES: usize = size_of::<libc::c_int>();

/// The child that runs the opens, this process's unreaped child, and this process's end of the socket.
struct Opener {
    socket: OwnedFd,
    child: libc::pid_t,
}

/// `opened` retains the opener for reuse after a valid reply, including an `openat` error.
static OPENER: Mutex<Option<Opener>> = Mutex::new(None);

/// `opened` has the opener run `openat(dir, name, flags)` and returns the descriptor it got, with its
/// close-on-exec flag set. `dir` is a descriptor the caller holds open across the call, or
/// `AT_FDCWD`, which names the working directory the opener inherited at its fork.
///
/// If the opener has not answered by `limit`, `opened` sends it SIGKILL and reaps it where it ends
/// within [`REAP_WAIT`]. An opener that has not ended then stays in its open until the kernel
/// answers. The next call forks a new opener.
///
/// # Errors
///
/// `opened` returns the opener's `openat` error; `TimedOut` if the opener has not answered within
/// `limit`; socket-pair, fork, send, poll, or receive errors (if stopping the opener also fails,
/// `opened` preserves the original error kind and reports both failures); and an error if the
/// answer lacks a valid error number or carries multiple descriptors.
pub(super) fn opened(
    limit: Duration,
    dir: libc::c_int,
    name: &CStr,
    flags: libc::c_int,
) -> io::Result<OwnedFd> {
    let mut running = OPENER.lock().unwrap_or_else(PoisonError::into_inner);
    let opener = match running.take() {
        Some(opener) => opener,
        None => Opener::start()?,
    };
    match opener.asked(limit, dir, name, flags) {
        Ok(answered) => {
            *running = Some(opener);
            answered
        }
        Err(unanswered) => match opener.stop() {
            Ok(()) => Err(unanswered),
            Err(failed) => Err(io::Error::new(
                unanswered.kind(),
                format!("{unanswered}; the stop of the opener failed: {failed}"),
            )),
        },
    }
}

/// The tool calls `finish` before exit. If `OPENER` holds an opener, `finish` takes it and returns
/// `Opener::stop`'s result; otherwise it returns `Ok(())`.
pub(super) fn finish() -> io::Result<()> {
    let opener = OPENER.lock().unwrap_or_else(PoisonError::into_inner).take();
    opener.map_or(Ok(()), Opener::stop)
}

impl Opener {
    /// `start` makes the socket pair and forks the child, which runs [`serve`].
    fn start() -> io::Result<Self> {
        let mut pair = [0; 2];
        let kind = libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC;
        // SAFETY: `pair` is writable for the two descriptors `socketpair` returns.
        if unsafe { libc::socketpair(libc::AF_UNIX, kind, 0, pair.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `socketpair` returned two new descriptors that this call alone owns.
        let (ours, theirs) =
            unsafe { (OwnedFd::from_raw_fd(pair[0]), OwnedFd::from_raw_fd(pair[1])) };
        let mut limit = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: `limit` is writable for one `rlimit`, which `getrlimit` fills.
        if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &raw mut limit) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let descriptors = libc::c_int::try_from(limit.rlim_cur).unwrap_or(libc::c_int::MAX);
        // SAFETY: the child runs `serve` alone, which calls only async-signal-safe functions on
        // values the fork copied, and never returns.
        let child = unsafe { libc::fork() };
        if child < 0 {
            return Err(io::Error::last_os_error());
        }
        if child == 0 {
            // SAFETY: the caller is the forked child, and `theirs` is open in it.
            unsafe { serve(theirs.as_raw_fd(), descriptors) }
        }
        Ok(Self {
            socket: ours,
            child,
        })
    }

    /// `asked` sends one request, the flags and the name with the descriptor `dir` unless it is
    /// `AT_FDCWD`, and reads the answer. The inner result is the opener's answer: the one descriptor
    /// it sent, or its `openat` error. If the name exceeds [`NAME_LIMIT`] bytes including its final
    /// NUL, `asked` returns `ENAMETOOLONG` in the inner result and sends no request.
    ///
    /// # Errors
    ///
    /// The outer result reports send errors, an error for a partial send, and any error from
    /// [`received`].
    fn asked(
        &self,
        limit: Duration,
        dir: libc::c_int,
        name: &CStr,
        flags: libc::c_int,
    ) -> io::Result<io::Result<OwnedFd>> {
        let name = name.to_bytes_with_nul();
        if name.len() > NAME_LIMIT {
            return Ok(Err(io::Error::from_raw_os_error(libc::ENAMETOOLONG)));
        }
        let mut flags = flags;
        let mut parts = [
            libc::iovec {
                iov_base: (&raw mut flags).cast(),
                iov_len: FLAG_BYTES,
            },
            libc::iovec {
                iov_base: name.as_ptr().cast_mut().cast(),
                iov_len: name.len(),
            },
        ];
        let mut control = [0u64; CONTROL_WORDS];
        // SAFETY: the zeroed bytes are a valid `msghdr`; its pointers are set to locals and to
        // `name`, which outlive the send, and `sendmsg` reads through them alone. A control
        // message of one `c_int` fits `control`.
        let sent = unsafe {
            let mut message: libc::msghdr = std::mem::zeroed();
            message.msg_iov = parts.as_mut_ptr();
            message.msg_iovlen = parts.len() as _;
            if dir != libc::AT_FDCWD {
                carry(&mut message, &mut control, dir);
            }
            loop {
                let sent = libc::sendmsg(
                    self.socket.as_raw_fd(),
                    &raw const message,
                    libc::MSG_NOSIGNAL,
                );
                if sent >= 0 || io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
                    break sent;
                }
            }
        };
        if sent < 0 {
            return Err(io::Error::last_os_error());
        }
        if usize::try_from(sent).ok() != Some(FLAG_BYTES + name.len()) {
            return Err(io::Error::other(
                "the request to the opener was sent in part",
            ));
        }
        received(&self.socket, limit)
    }

    /// `stop` sends SIGKILL to this process's unreaped child and reaps it if it exits within
    /// [`REAP_WAIT`]. If the child remains blocked in `openat` after that interval, its eventual
    /// adopter must reap it.
    fn stop(self) -> io::Result<()> {
        // SAFETY: `kill` takes two integers; the child is this process's child and is not yet
        // reaped, so its id names it.
        if unsafe { libc::kill(self.child, libc::SIGKILL) } != 0 {
            return Err(io::Error::last_os_error());
        }
        reap(self.child, REAP_WAIT).map(drop)
    }
}

/// `carry` adds to `message` one control message that carries the descriptor `fd`, in `control`.
///
/// # Safety
///
/// `control` must outlive every use of `message`. On entry, `message.msg_control` must be null or
/// point to `control`.
unsafe fn carry(message: &mut libc::msghdr, control: &mut [u64; CONTROL_WORDS], fd: libc::c_int) {
    let size = size_of::<libc::c_int>() as libc::c_uint;
    // SAFETY: `control` holds `CMSG_SPACE` of one `c_int`, so the header and its data lie in it.
    unsafe {
        message.msg_control = control.as_mut_ptr().cast();
        message.msg_controllen = libc::CMSG_SPACE(size) as _;
        let header = libc::CMSG_FIRSTHDR(&raw const *message);
        (*header).cmsg_level = libc::SOL_SOCKET;
        (*header).cmsg_type = libc::SCM_RIGHTS;
        (*header).cmsg_len = libc::CMSG_LEN(size) as _;
        libc::CMSG_DATA(header)
            .cast::<libc::c_int>()
            .write_unaligned(fd);
    }
}

/// `carried` returns the first descriptor that the control messages of `message` carry, and the
/// count of the further ones, each of which it closes.
///
/// # Safety
///
/// The kernel filled `message` and its control buffer in a `recvmsg` that has returned.
unsafe fn carried(message: &libc::msghdr) -> (Option<libc::c_int>, usize) {
    let (mut first, mut further) = (None, 0);
    // SAFETY: the macros walk the control messages within `msg_controllen`, and each descriptor
    // read is one the kernel installed for this process.
    unsafe {
        let mut header = libc::CMSG_FIRSTHDR(&raw const *message);
        while !header.is_null() {
            let rights =
                (*header).cmsg_level == libc::SOL_SOCKET && (*header).cmsg_type == libc::SCM_RIGHTS;
            let count = ((*header).cmsg_len as usize).saturating_sub(libc::CMSG_LEN(0) as usize)
                / size_of::<libc::c_int>();
            for at in 0..if rights { count } else { 0 } {
                let fd = libc::CMSG_DATA(header)
                    .cast::<libc::c_int>()
                    .add(at)
                    .read_unaligned();
                if first.is_none() {
                    first = Some(fd);
                } else {
                    libc::close(fd);
                    further += 1;
                }
            }
            header = libc::CMSG_NXTHDR(&raw const *message, header);
        }
    }
    (first, further)
}

/// `serve` is the child's whole run. It closes every descriptor but `socket`, then answers each
/// request: it opens the name with the flags of the request, at the descriptor the request carries
/// or at `AT_FDCWD`, sends the error number of the open, 0 for none, with the descriptor where the
/// open gave one, and closes both descriptors. `serve` exits with status 0 if `recvmsg` yields at
/// most `FLAG_BYTES` bytes after interruption retries, the last byte is nonzero, the request carries
/// multiple descriptors, or `msg_flags` contains `MSG_TRUNC` or `MSG_CTRUNC`, and if the answer's
/// send fails. `descriptors` is the exclusive upper bound of the fallback loop, which skips
/// `socket`. `serve` uses the fallback if either attempted `close_range` call fails.
///
/// # Safety
///
/// The caller is the forked child, and `socket` is open in it.
unsafe fn serve(socket: libc::c_int, descriptors: libc::c_int) -> ! {
    // SAFETY: Each local buffer and message structure remains live for the call that uses it. The
    // checked trailing NUL bounds the name read by `openat`; an earlier NUL ends the name sooner.
    unsafe {
        let last = libc::c_uint::MAX;
        let below = socket == 0 || libc::syscall(libc::SYS_close_range, 0, socket - 1, 0) == 0;
        let above = libc::syscall(libc::SYS_close_range, socket + 1, last, 0) == 0;
        if !(below && above) {
            for descriptor in (0..descriptors).filter(|descriptor| *descriptor != socket) {
                libc::close(descriptor);
            }
        }
        let mut request = [0u8; FLAG_BYTES + NAME_LIMIT];
        loop {
            let mut part = libc::iovec {
                iov_base: request.as_mut_ptr().cast(),
                iov_len: request.len(),
            };
            let mut control = [0u64; CONTROL_WORDS];
            let mut message: libc::msghdr = std::mem::zeroed();
            message.msg_iov = &raw mut part;
            message.msg_iovlen = 1;
            message.msg_control = control.as_mut_ptr().cast();
            message.msg_controllen = size_of_val(&control) as _;
            let read = libc::recvmsg(socket, &raw mut message, libc::MSG_CMSG_CLOEXEC);
            if read < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            if read <= 0 {
                libc::_exit(0);
            }
            let (dir, further) = carried(&message);
            let length = usize::try_from(read).unwrap_or(0);
            let formed = length > FLAG_BYTES
                && request[length - 1] == 0
                && further == 0
                && message.msg_flags & (libc::MSG_TRUNC | libc::MSG_CTRUNC) == 0;
            if !formed {
                libc::_exit(0);
            }
            let flags = request.as_ptr().cast::<libc::c_int>().read_unaligned();
            let name = request.as_ptr().add(FLAG_BYTES).cast::<libc::c_char>();
            let fd = libc::openat(dir.unwrap_or(libc::AT_FDCWD), name, flags);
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
            let mut answer: libc::msghdr = std::mem::zeroed();
            answer.msg_iov = &raw mut part;
            answer.msg_iovlen = 1;
            if fd >= 0 {
                carry(&mut answer, &mut control, fd);
            }
            let sent = libc::sendmsg(socket, &raw const answer, libc::MSG_NOSIGNAL);
            if fd >= 0 {
                libc::close(fd);
            }
            if let Some(dir) = dir {
                libc::close(dir);
            }
            if sent < 0 {
                libc::_exit(0);
            }
        }
    }
}

/// `received` waits up to `limit` for the opener's answer on `from` and reads it. The inner result
/// is the opener's answer: the one descriptor it sent, or the error of its open.
///
/// # Errors
///
/// `received` returns `TimedOut` when the poll times out at `limit`. It also returns poll, receive,
/// and invalid-reply errors in the outer result. A valid reply contains exactly one `c_int` and has
/// both truncation flags clear. Zero requires exactly one descriptor; a positive errno requires zero
/// descriptors.
fn received(from: &OwnedFd, limit: Duration) -> io::Result<io::Result<OwnedFd>> {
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
    // SAFETY: the kernel filled `message` and `control` in the `recvmsg` above, and the descriptor
    // `carried` returns is one the kernel installed for this process, which this call alone owns.
    let (sent, further) = unsafe {
        let (sent, further) = carried(&message);
        (sent.map(|fd| OwnedFd::from_raw_fd(fd)), further)
    };
    let whole = usize::try_from(read).is_ok_and(|read| read == size_of::<libc::c_int>())
        && message.msg_flags & (libc::MSG_TRUNC | libc::MSG_CTRUNC) == 0
        && further == 0;
    match (whole, errno, sent) {
        (true, 0, Some(fd)) => Ok(Ok(fd)),
        (true, errno, None) if errno > 0 => Ok(Err(io::Error::from_raw_os_error(errno))),
        _ => Err(io::Error::other(
            "the opener ended with no answer, or with one of another form",
        )),
    }
}

/// `reap` polls for `child`, this process's unreaped child. It returns `Ok(false)` when `waitpid`
/// returns 0 and at least `within` has elapsed.
fn reap(child: libc::pid_t, within: Duration) -> io::Result<bool> {
    let start = Instant::now();
    let mut pause = Duration::from_micros(50);
    loop {
        // SAFETY: `waitpid` accepts a null status pointer to discard the status.
        let reaped = unsafe { libc::waitpid(child, std::ptr::null_mut(), libc::WNOHANG) };
        if reaped == child {
            return Ok(true);
        }
        if reaped < 0 {
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        } else if start.elapsed() >= within {
            return Ok(false);
        } else {
            std::thread::sleep(pause);
            pause = (pause * 2).min(Duration::from_millis(10));
        }
    }
}
