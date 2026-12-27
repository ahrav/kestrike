//! The processes that `fio-run` leaves behind its exit.
//!
//! - CHILDREN-ENDED: `fio-run` can exit 0 with a job of fio still at work, in a session of its own. The driver's process adopts each descendant whose parent ends, so a wait until it has no child covers every process that the run started, but for one that another service started for it.

use super::super::cell::measure::{MARK_PAUSE, inside};
use super::super::cell::tools::Clock;

/// Makes this process the parent of each descendant whose own parent ends. It holds for the process's life and covers the processes that end behind the call.
pub(super) fn adopting() -> Result<(), String> {
    let (on, unused): (libc::c_ulong, libc::c_ulong) = (1, 0);
    // SAFETY: `prctl` reads its arguments by value for `PR_SET_CHILD_SUBREAPER`.
    match unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, on, unused, unused, unused) } {
        0 => Ok(()),
        _ => Err(format!(
            "the process adopts no process that fio-run leaves: {:?}",
            std::io::Error::last_os_error().kind()
        )),
    }
}

/// Waits until this process has no child, which it reads at least once, at most until the limit. It takes the end of every child, so its process has no other part that waits for one.
///
/// # Errors
///
/// A child that still runs at the limit, or a wait that failed: a process of the run can live on.
pub(super) fn childless((clock, limit_us): Clock<'_>) -> Result<(), String> {
    loop {
        let mut status: libc::c_int = 0;
        // SAFETY: `status` is a live `c_int` that `waitpid` writes for a child whose end it takes.
        let ended = unsafe { libc::waitpid(-1, &mut status, libc::WNOHANG | libc::__WALL) };
        match ended {
            0 if inside(clock(), limit_us) => std::thread::sleep(MARK_PAUSE / 10),
            0 => return Err("a process that fio-run left still runs at the limit".to_owned()),
            -1 => {
                let error = std::io::Error::last_os_error();
                return match error.raw_os_error() {
                    Some(libc::ECHILD) => Ok(()),
                    _ => Err(format!(
                        "the wait for what fio-run left: {:?}",
                        error.kind()
                    )),
                };
            }
            _ => {}
        }
    }
}
