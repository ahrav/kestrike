//! The owner role's stage of the dataplane bring-up: the volume's controller beside the port, on the one
//! registration.
//!
//! Up, ahead of every acquisition, the stage takes the bound claim of the mapped device entry and keeps it for
//! its attach.
//!
//! Up, behind the registration and ahead of the port's attach, a stage whose claim held runs the withheld attach
//! under it: it resets and connects this host's own controller with no authority and the medium withheld,
//! ahead of the ownership sequence's records, and sends no reservation command and no read or write. The
//! sequence's connect takes the handle from the stage's place and installs its authority on it, once. The
//! attach reads no canary and holds no canary buffer, so no buffer of the arena is forgotten behind a read
//! that timed out: the arena is released on one path alone, behind the controller's proven stop, and on the
//! other path, a stop that stays unproven, it is held with the process.
//!
//! Down, every end that releases the controller for a halt gives it to one stop, and the stop has one of
//! two callers. An end whose volume did not quiesce or whose owner did not shut down releases nothing for
//! a halt: the incarnation's stop holds the process with that custody whole. The incarnation's
//! own stop, where one runs, takes the driver or the fencer's table it is handed, or the handle of the
//! withheld attach where it is handed the transport alone, as ahead of an exit's park, or in the custody
//! of a connect that ran and refused, or in the custody of an unwind where no connect took the handle, and
//! leaves the stopped controller in the stage's place. The custody of an unwind ends there in one of four
//! ways. Ahead of a connect's take of the handle, a halt of it that is proven is followed by the port's
//! stop and the stop's return, and the run goes on to its release; a halt that returns its error does not
//! return from the incarnation's stop, and neither does a stop of the port that stays unproven behind it.
//! Behind the take the stage holds no handle, since the driver dropped with the frame that unwound: what
//! reaches the stop there is the obligation to prove a stop and no controller, and the stop does not
//! return. A stop that does not return never comes back to the release: on a host whose
//! IOMMU contains its devices the process is kept in the stop itself, and on a host that may run without
//! one the process ends there with the status of an unproven stop, the start's files and the mark of the
//! boot standing (`hold`). Where no stop of the incarnation ran, as behind a bring-up
//! that ended ahead of its body or a standby's run that returned its transport, the handle is still the
//! stage's, and the stage stops it where the release asks for its proof. That stop, where it stays
//! unproven, is returned to the release as the stage's refusal, which ends the release there with the port
//! running or stopped as it stands, every pool allocated and the arena mapped, and `run` then keeps the
//! process or, on a host that may run without an IOMMU, ends it with the start's files and the mark of the
//! boot standing. The release detaches the stopped controller against the proof of the registration's undo.

use std::cell::Cell;
use std::time::Duration;

use kestrike::bind::{Host, Mappings, OwnerLock};
use kestrike::host::lab::{LabHanded, LabPending, LabStopped, lab_withheld_attach};
use kestrike::native::{ArenaRegistration, CallerStage, DeviceStopped, Unregistered, marked_eni};
use kestrike::storage::device::BoundClaim;
use kestrike::storage::{BufferArena, LinuxPlatform, ReservationLimits, SpdkConfig};

/// How long a stop of the controller keeps polling for its proof.
const PATIENCE: Duration = Duration::from_secs(30);

/// The owner role's stage: what the withheld attach is called with, and the controller's one place from its
/// attach to its detach.
pub(crate) struct Stage<'l> {
    host: &'l Host,
    /// The owner lock the attach borrowed, which the connect reads a restart's local record through.
    pub(crate) lock: &'l OwnerLock,
    inventory: &'l Mappings,
    spdk: SpdkConfig,
    limits: ReservationLimits,
    /// The bound claim of the inventory's device entry, from the stage's claim until its attach takes it.
    claim: Option<BoundClaim>,
    /// The handle of the withheld attach, until a connect or a stop takes it.
    pending: Cell<Option<LabPending<'l>>>,
    /// The controller behind its proven stop, until the release detaches it.
    stopped: Cell<Option<LabStopped<'l>>>,
}

impl<'l> Stage<'l> {
    pub(crate) fn new(
        host: &'l Host,
        lock: &'l OwnerLock,
        inventory: &'l Mappings,
        spdk: SpdkConfig,
        limits: ReservationLimits,
    ) -> Self {
        Self {
            host,
            lock,
            inventory,
            spdk,
            limits,
            claim: None,
            pending: Cell::new(None),
            stopped: Cell::new(None),
        }
    }

    /// The handle of the withheld attach, for the connect that installs its authority or for the stop of a
    /// controller no connect took. `None` once either took it.
    pub(crate) fn take(&self) -> Option<LabPending<'l>> {
        self.pending.take()
    }

    /// Runs `body` over the handle of the withheld attach, which stays with the stage. `None` once a connect or a stop took it.
    pub(crate) fn lent<T>(&self, body: impl FnOnce(&LabPending<'l>) -> T) -> Option<T> {
        let pending = self.pending.take()?;
        let value = body(&pending);
        self.pending.set(Some(pending));
        Some(value)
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
                self.stopped.set(Some(stopped));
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

/// The stop of the allowed functions that a release makes for a start refused with no port attached reads and
/// writes no controller. Behind an attach, the release goes past this stage's stop only with the controller's
/// own disable read back, and behind a refused attach only where the registration counts no lease of it.
impl<'l> CallerStage<LinuxPlatform> for Stage<'l> {
    type Error = String;

    /// The stage brings the volume's controller, so its start runs over an owner's inventory.
    fn brings_device(&self) -> bool {
        true
    }

    fn claim(&mut self) -> Result<(), String> {
        let Some(entry) = self.inventory.nvme.as_ref() else {
            return Err("the bound claim: the mappings record no device entry".to_owned());
        };
        let claimed = BoundClaim::acquire(self.host, entry, self.inventory.marks.nvme);
        let claimed = claimed.map_err(|error| format!("the bound claim: {error:?}"))?;
        let interface = marked_eni(self.host, self.inventory);
        interface.map_err(|error| format!("the network interface's mark: {error:?}"))?;
        self.claim = Some(claimed);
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
            self.spdk,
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
        // A controller that no end of the incarnation stopped: the handle that no connect took.
        if let Some(pending) = self.pending.take() {
            self.halt(LabHanded::Pending(pending))?;
        }
        let stopped = self.stopped.get_mut();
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
