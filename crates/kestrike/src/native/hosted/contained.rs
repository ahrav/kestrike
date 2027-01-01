//! The hosted client's containment: the supervisor a start hands its bring-up, which tells a containment to every caller ahead of the supervisor the start was given.
//!
//! Invariants owned by this module:
//!
//! - WAKE FIRST, THEN HOLD: asked to contain, [`Containing`] first publishes the containment through [`Shell::contain`]. The table is contained under its lock, so every request that has no terminal ends `Contained`, every later lend, get, invalidate, put and rekey is refused `Contained`, a published terminal stays readable and every waiter is woken, a rekey's caller among them; the notice then wakes a start or a stop that waits on the polling thread. Only then does it call the supervisor the start was given, on the asking thread. That supervisor may never return, the parking one by its rule and the controller one where no acknowledgement comes, so nothing a caller waits on stands behind its call.
//! - NO RELEASE BEHIND A CONTAINMENT: this module releases nothing, unmaps nothing and ends no process. What a release does behind a supervisor that returned is the bring-up's rule: no stage behind an unproven stop runs, and a stage the teardown watchdog expired ahead of does not begin.
//! - THE PROGRAM'S SIGNALS FIRST: for a start of the client program, [`Containing`] sets the terminal's interrupt, hangup and quit ignored ahead of that publication, so none of them ends the process between the request to contain and the park.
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
    /// Whether the start is the client program's, which ignores the terminal's signals ahead of the wake.
    program: bool,
    /// A negative control's planted defect, read on the polling thread, which builds this value: the containment is told to no caller.
    #[cfg(test)]
    silent: bool,
}

/// The supervisor a start over `shell` hands its bring-up in the place of `given`, the one its rig holds: the port, the recovery's watchdog and the teardown watchdog each ask it, on the polling thread or on a watchdog's own. `program` says whether the start is the client program's, whose containment ignores the terminal's signals ahead of its wake.
pub(super) fn over(
    shell: &Arc<Shell>,
    given: Arc<dyn Supervisor>,
    program: bool,
) -> Arc<dyn Supervisor> {
    Arc::new(Containing {
        shell: Arc::clone(shell),
        given,
        program,
        #[cfg(test)]
        silent: planted(Plant::OmitsTheWake),
    })
}

impl Supervisor for Containing {
    /// WAKE FIRST, THEN HOLD: every caller has its answer before the given supervisor is asked.
    fn contain(&self) {
        #[cfg(test)]
        if self.silent {
            return self.given.contain();
        }
        // THE TERMINAL'S SIGNALS ARE IGNORED AHEAD OF THE WAKE, for the client program. The table's walk and the notice stand between the request and the given supervisor's park, and the program's supervisor ignores the signals only where it is asked, behind both. The quit key's default action inside that stretch would end the process with its device's stop unproven. A service that hosts the client through the library keeps the actions it gave the signals until the park.
        if self.program {
            crate::net::serving::ignore_terminal_signals();
        }
        self.shell.contain();
        self.given.contain();
    }

    fn verified(&self) -> bool {
        self.given.verified()
    }
}
