//! [`held`] asks `waitid` with `WNOWAIT` for the state of a child of this process, so the child stays
//! waitable and its PID stays reserved for this process. The lane reads a leader's end through it
//! and keeps the leader for its ending step.

use std::io;

/// [`held`] reports the child's state and preserves any exit status for its reaper.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Held {
    /// `held` returns `Gone` when `waitid` reports `ECHILD` for the requested PID.
    Gone,
    /// The child reported no end; a stopped or traced child included.
    Running,
    /// The child ended: its exit code, or the negated number of the signal that ended it.
    Ended(i32),
}

/// `held` asks `waitid` with `WEXITED`, `WNOHANG` and `WNOWAIT` for the end of the child `pid`, so the
/// child stays waitable and its PID stays reserved for this process.
///
/// # Errors
///
/// `waitid` fails with an error other than `ECHILD` and `EINTR`.
pub(super) fn held(pid: u32) -> io::Result<Held> {
    let id = libc::id_t::from(pid);
    loop {
        // SAFETY: all-zero bytes are a valid `siginfo_t`; `waitid` writes only `info`, which outlives
        // the call.
        let (found, info) = unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            let options = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
            let found = libc::waitid(libc::P_PID, id, &mut info, options);
            (found, info)
        };
        if found == 0 {
            // SAFETY: `waitid` filled `info` for an end of the child, or left the zeros, whose `si_pid`
            // reads 0.
            let (child, status) = unsafe { (info.si_pid(), info.si_status()) };
            return Ok(match info.si_code {
                _ if child == 0 => Held::Running,
                libc::CLD_EXITED => Held::Ended(status),
                libc::CLD_KILLED | libc::CLD_DUMPED => Held::Ended(status.saturating_neg()),
                _ => Held::Running,
            });
        }
        let error = io::Error::last_os_error();
        match error.raw_os_error() {
            Some(libc::ECHILD) => return Ok(Held::Gone),
            Some(libc::EINTR) => {}
            _ => return Err(error),
        }
    }
}
