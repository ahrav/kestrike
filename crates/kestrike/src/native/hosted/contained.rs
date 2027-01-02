//! The hosted client's containment: the supervisor a start hands its bring-up, which tells a containment to every caller ahead of the supervisor the start was given.
//!
//! Invariants owned by this module:
//!
//! - WAKE FIRST, THEN HOLD: asked to contain, [`Containing`] first sets SIGINT, SIGHUP and SIGQUIT ignored for the process and then publishes the containment through [`Shell::contain`]. The setting is the call's first statement and waits for nobody: it takes the lock of the signals' latch, makes three `signal` calls and allocates nothing. NO HOLDER WAITS UNDER THE LATCH'S LOCK: its three holders, the function that sets the three and the install and the drop of the serving guard, make calls that set or read a signal's action or the calling thread's mask and nothing else, and a later holder keeps to that, since every caller's answer here stands behind the lock. So no start and no stop returns on this notice while one of the three can still end the process, and no caller's answer stands behind a wait. The table is contained under its lock, so every request that has no terminal ends `Contained`, every later lend, get, invalidate, put and rekey is refused `Contained`, a published terminal stays readable and every waiter is woken, a rekey's caller among them; the notice then wakes a start or a stop that waits on the polling thread. Only then does it call the supervisor the start was given, on the asking thread. That supervisor may never return, the parking one by its rule and the controller one where no acknowledgement comes, so nothing a caller waits on stands behind its call.
//! - NO RELEASE BEHIND A CONTAINMENT: this module releases nothing, unmaps nothing and ends no process. What a release does behind a supervisor that returned is the bring-up's rule: no stage behind an unproven stop runs, and a stage the teardown watchdog expired ahead of does not begin.
//! - ONE POLICY: the supervisor asked is the one the start was given, by its configuration or its rig, and what that supervisor verified is passed through unchanged.

use std::sync::Arc;

use super::super::watchdog::Supervisor;
use super::handle::Shell;
#[cfg(test)]
use super::runtime::{Plant, planted};

/// The supervisor of one hosted start: the shell's publication of a containment, and behind it the supervisor the start was given.
struct Containing {
    shell: Arc<Shell>,
    given: Arc<dyn Supervisor>,
    /// A negative control's planted defect, read on the polling thread, which builds this value: the containment is told to no caller.
    #[cfg(test)]
    silent: bool,
}

/// The supervisor a start over `shell` hands its bring-up in the place of `given`, the one its rig holds: the port, the recovery's watchdog and the teardown watchdog each ask it, on the polling thread or on a watchdog's own.
pub(super) fn over(shell: &Arc<Shell>, given: Arc<dyn Supervisor>) -> Arc<dyn Supervisor> {
    Arc::new(Containing {
        shell: Arc::clone(shell),
        given,
        #[cfg(test)]
        silent: planted(Plant::OmitsTheWake),
    })
}

impl Supervisor for Containing {
    /// WAKE FIRST, THEN HOLD: the three terminal signals are ignored before any caller has its answer, and every caller has its answer before the given supervisor is asked.
    fn contain(&self) {
        // Ahead of the telling and of the given supervisor, whichever that is: the supervisors set the three for themselves as well, for the programs that ask one with no shell over it.
        crate::net::serving::ignore_terminal_signals();
        #[cfg(test)]
        if self.silent {
            return self.given.contain();
        }
        self.shell.contain();
        self.given.contain();
    }

    fn verified(&self) -> bool {
        self.given.verified()
    }
}
