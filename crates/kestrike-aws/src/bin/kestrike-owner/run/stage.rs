//! The owner role's stage of the dataplane bring-up: the volume's controller beside the port, on the one
//! registration.
//!
//! Up, ahead of every acquisition, the stage takes the bound claim of the mapped device entry and keeps it for
//! its attach; the mappings file's format holds no mark of the instance a bind bound, so the claim of an entry
//! read from it is refused, and a `run` ends there on every host with `StartError::CallerClaim` and nothing
//! acquired.
//!
//! Up, behind the registration and ahead of the port's attach, a stage whose claim held runs the withheld attach
//! under it: it resets
//! and connects this host's own controller with no authority and the medium withheld, ahead of the ownership
//! sequence's records, and sends no reservation command and no read or write. The sequence's connect takes
//! the handle from the stage's place and installs its authority on it, once. Where the records name this host
//! standby, the handle stays in that place through the wait and no call of this stage reaches the controller:
//! a takeover's connect takes it, behind that takeover's acknowledged write, and a wait that ends with no
//! takeover leaves it for the stage's stop. The attach reads no canary and
//! holds no canary buffer, so no buffer of the arena is forgotten behind a read that timed out: the arena is
//! released on one path alone, behind the controller's proven stop, and on the other path, a stop that stays
//! unproven, it is held with the process.
//!
//! Down, every end gives the controller to one stop. The incarnation's own stop takes the driver or the
//! fencer's table it is handed and leaves the stopped controller in the stage's place; a controller no
//! connect took is still the stage's, and the stage stops it where the release asks for its proof. The
//! release detaches the stopped controller against the proof of the registration's undo. A stop that stays
//! unproven is returned to the release as the stage's refusal, which ends the release there with the port
//! running or stopped as it stands, every pool allocated and the arena mapped, and `run` then keeps the
//! process.

use std::cell::{Cell, RefCell};
use std::time::Duration;

use kestrike::bind::{Host, Mappings, OwnerLock};
use kestrike::host::lab::{LabHanded, LabPending, LabStopped, lab_withheld_attach};
use kestrike::host::plan;
use kestrike::native::{ArenaRegistration, CallerStage, DeviceStopped, Unregistered};
use kestrike::storage::device::BoundClaim;
use kestrike::storage::{BufferArena, LinuxPlatform, ReservationLimits};

/// How long a stop of the controller keeps polling for its proof.
pub(crate) const PATIENCE: Duration = Duration::from_secs(30);

/// The owner role's stage: what the withheld attach is called with, and the controller's one place from its
/// attach to its detach.
pub(crate) struct Stage<'l> {
    pub(crate) host: &'l Host,
    pub(crate) lock: &'l OwnerLock,
    pub(crate) inventory: &'l Mappings,
    pub(crate) limits: ReservationLimits,
    /// The bound claim of the inventory's device entry, from the stage's claim until its attach takes it.
    claim: Option<BoundClaim>,
    /// The handle of the withheld attach, until a connect or a stop takes it.
    pending: Cell<Option<LabPending<'l>>>,
    /// The controller behind its proven stop, until the release detaches it.
    stopped: RefCell<Option<LabStopped<'l>>>,
}

impl<'l> Stage<'l> {
    pub(crate) fn new(
        host: &'l Host,
        lock: &'l OwnerLock,
        inventory: &'l Mappings,
        limits: ReservationLimits,
    ) -> Self {
        Self {
            host,
            lock,
            inventory,
            limits,
            claim: None,
            pending: Cell::new(None),
            stopped: RefCell::new(None),
        }
    }

    /// The handle of the withheld attach, for the connect that installs its authority or for the stop of a
    /// controller no connect took. `None` once either took it.
    pub(crate) fn take(&self) -> Option<LabPending<'l>> {
        self.pending.take()
    }

    /// Puts back a handle that a connect took and ran no install on, for the stage's stop.
    pub(crate) fn put(&self, pending: LabPending<'l>) {
        self.pending.set(Some(pending));
    }

    /// Stops what `handed` holds to its proven stop and keeps the stopped controller for the release.
    ///
    /// # Errors
    ///
    /// The cause of a stop that stayed unproven, in its own words. What the stop held stays allocated and is
    /// never dropped: the controller may still reach it.
    pub(crate) fn halt(&self, handed: LabHanded<'_, 'l>) -> Result<(), String> {
        match handed.stop(PATIENCE) {
            Ok(stopped) => {
                *self.stopped.borrow_mut() = Some(stopped);
                Ok(())
            }
            Err(unproven) => {
                let cause = unproven.cause.to_string();
                std::mem::forget(unproven);
                Err(cause)
            }
        }
    }
}

impl<'l> CallerStage<LinuxPlatform> for Stage<'l> {
    type Error = String;

    fn claim(&mut self) -> Result<(), String> {
        let Some(entry) = self.inventory.nvme.as_ref() else {
            return Err("the bound claim: the mappings record no device entry".to_owned());
        };
        // An entry read from the mappings file carries no mark of the instance its bind bound.
        let claimed = BoundClaim::acquire(self.host, entry, None);
        self.claim = Some(claimed.map_err(|error| format!("the bound claim: {error:?}"))?);
        Ok(())
    }

    fn attach(&mut self, registration: &mut ArenaRegistration<'_>) -> Result<(), String> {
        let Some(claim) = self.claim.take() else {
            return Err("the withheld attach: the stage holds no bound claim".to_owned());
        };
        let attached = lab_withheld_attach(
            self.host,
            self.lock,
            registration,
            plan::SPDK,
            self.inventory,
            self.limits,
            claim,
        );
        let pending = attached.map_err(|error| format!("the withheld attach: {error:?}"))?;
        self.pending.set(Some(pending));
        Ok(())
    }

    fn check(
        &mut self,
        registration: &ArenaRegistration<'_>,
        _: &BufferArena<LinuxPlatform>,
    ) -> Result<(), String> {
        let Some(pending) = self.pending.get_mut() else {
            return Err("the withheld attach left no handle to check".to_owned());
        };
        let checked = pending.check(registration);
        checked.map_err(|error| format!("the verified registration: {error:?}"))
    }

    fn stop(&mut self) -> Result<Option<DeviceStopped>, String> {
        // A controller that no end of the incarnation stopped: the handle of a connect that never ran.
        if let Some(pending) = self.pending.take() {
            self.halt(LabHanded::Pending(pending))?;
        }
        let mut stopped = self.stopped.borrow_mut();
        Ok(stopped.as_mut().and_then(LabStopped::proof))
    }

    fn detach(&mut self, undone: &Unregistered<'_>) -> Result<(), String> {
        let Some(stopped) = self.stopped.get_mut().take() else {
            return Ok(());
        };
        stopped.detach(undone).map_err(|kept| {
            *self.stopped.get_mut() = Some(kept);
            "the stopped controller stayed attached".to_owned()
        })
    }
}
