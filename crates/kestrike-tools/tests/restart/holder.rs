//! A forked holder keeps each descriptor it inherits, except its copy of the release pipe's write
//! end, until `_exit`.

use std::io::{self, Write as _};
use std::os::fd::AsRawFd;

/// `Holder` models another test thread's child between `fork` and `execve`. The child exits when
/// its read from the release pipe returns a byte or EOF.
pub(crate) struct Holder {
    id: libc::pid_t,
    release: Option<io::PipeWriter>,
}

impl Holder {
    pub(crate) fn forked() -> Self {
        let (wait, release) = io::pipe().expect("the pipe is made");
        let (wait_fd, release_fd) = (wait.as_raw_fd(), release.as_raw_fd());
        // SAFETY: after `fork`, the child makes async-signal-safe calls alone until its
        // `_exit`.
        let id = unsafe { libc::fork() };
        if id == 0 {
            // SAFETY: `close`, `read` and `_exit` are async-signal-safe. The descriptors are
            // the child's inherited copies and the byte is on its own stack. On this path
            // `last_os_error` reads `errno` and allocates nothing. `_exit` bypasses inherited
            // exit handlers.
            unsafe {
                libc::close(release_fd);
                let mut byte = 0u8;
                while libc::read(wait_fd, (&raw mut byte).cast(), 1) < 0
                    && io::Error::last_os_error().raw_os_error() == Some(libc::EINTR)
                {
                }
                libc::_exit(0);
            }
        }
        assert!(
            id > 0,
            "the holder is forked: {}",
            io::Error::last_os_error()
        );
        Self {
            id,
            release: Some(release),
        }
    }

    /// `release` records whether `Holder` still owes a wait. Taking `release` makes
    /// subsequent `reap` calls return `None`. `reap` attempts a one-byte write before closing
    /// the pipe's write end. A later holder inherits the write end, so the reader can observe
    /// EOF only after every copy closes.
    fn reap(&mut self) -> Option<libc::c_int> {
        let mut release = self.release.take()?;
        let _a_holder_that_has_ended_takes_no_byte = release.write(&[0]);
        drop(release);
        let mut status = 0;
        loop {
            // SAFETY: `waitpid` writes the status into a local of this frame; the holder is
            // this process's child and stands unreaped while `release` is held.
            let reaped = unsafe { libc::waitpid(self.id, &mut status, 0) };
            if reaped == self.id {
                return Some(status);
            }
            if io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
                return None;
            }
        }
    }

    /// `released` reads whether the holder still runs, closes this process's write end of the
    /// release pipe and reaps the holder.
    ///
    /// # Panics
    ///
    /// `released` panics for a holder that had ended before the call and for one that exits
    /// with a status other than 0.
    pub(crate) fn released(mut self) {
        let id = libc::id_t::try_from(self.id).expect("a process id is positive");
        // SAFETY: all-zero bytes are a valid `siginfo_t`, which `waitid` fills through a
        // pointer to a local. `WNOHANG` returns at once and `WNOWAIT` leaves the holder
        // waitable, so `si_pid` reads 0 for a running holder.
        let running = unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            let options = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
            libc::waitid(libc::P_PID, id, &mut info, options) == 0 && info.si_pid() == 0
        };
        let status = self.reap();
        assert!(running, "the holder stood until its release");
        assert_eq!(status, Some(0), "the released holder exits 0");
    }
}

impl Drop for Holder {
    fn drop(&mut self) {
        self.reap();
    }
}
