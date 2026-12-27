//! The processes that `fio-run` leaves behind its exit.
//!
//! - CHILDREN-ENDED: `fio-run` can exit 0 with a job of fio still at work. The driver's process adopts each descendant whose parent ends in the driver's own PID namespace, so a wait until it has no child covers every process that the run started there. It covers no process that another service started for the run, and none that a launcher started in a PID namespace that stood ahead of the run, whose init adopts it: the operator names fio itself, or a launcher that enters no such namespace.

use super::super::cell::measure::{MARK_PAUSE, inside};
use super::super::cell::tools::Clock;

/// This process as the one that adopts what `fio-run` leaves. [`adopting`] alone makes one, so no wait stands for the run's end without the adoption.
pub(super) struct Adopting(());

/// Makes this process the parent of each descendant whose own parent ends, as [CHILDREN-ENDED](self) states. It holds for the process's life and covers the processes that end behind the call.
pub(super) fn adopting() -> Result<Adopting, String> {
    let (on, unused): (libc::c_ulong, libc::c_ulong) = (1, 0);
    // SAFETY: `prctl` reads its arguments by value for `PR_SET_CHILD_SUBREAPER`.
    match unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, on, unused, unused, unused) } {
        0 => Ok(Adopting(())),
        _ => Err(format!(
            "the process adopts no process that fio-run leaves: {:?}",
            std::io::Error::last_os_error().kind()
        )),
    }
}

impl Adopting {
    /// Waits until this process has no child, with one look at least and none behind the first that the limit has passed at. It takes the end of every child, so its process has no other part that waits for one.
    ///
    /// # Errors
    ///
    /// A child that is left at the limit, or a wait that failed: a process of the run can live on.
    pub(super) fn childless(&self, (clock, limit_us): Clock<'_>) -> Result<(), String> {
        loop {
            let late = !inside(clock(), limit_us);
            let mut status: libc::c_int = 0;
            // SAFETY: `status` is a live `c_int` that `waitpid` writes for a child whose end it takes.
            let ended = unsafe { libc::waitpid(-1, &mut status, libc::WNOHANG | libc::__WALL) };
            if ended < 0 {
                let error = std::io::Error::last_os_error();
                return match error.raw_os_error() {
                    Some(libc::ECHILD) => Ok(()),
                    _ => Err(format!(
                        "the wait for what fio-run left: {:?}",
                        error.kind()
                    )),
                };
            }
            if late {
                return Err(
                    "a process that fio-run left is not known to have ended by the limit"
                        .to_owned(),
                );
            }
            if ended == 0 {
                std::thread::sleep(MARK_PAUSE / 10);
            }
        }
    }
}
