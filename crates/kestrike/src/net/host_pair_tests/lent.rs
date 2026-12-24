//! [`Lent`] is the owner's controller driver in the hands of the body's
//! volume: a [`Disk`] that owns the driver, forwards each method to it, and
//! puts it back into its stage's place where it drops.
//!
//! Invariant owned by this module: the driver is in its stage's place on
//! every exit of the body that lent it. A volume owns its driver and gives
//! it back only once it has quiesced, so a body that gave the volume the
//! driver itself would lose it with the volume where a check of the body
//! unwinds, and the stage's stop, which alone proves the controller
//! disabled, would have no driver to ask. The lent value returns the driver
//! where the volume drops it, by the body's return, by a refused attach of
//! the volume, which hands its driver back, and by an unwind. Commands the
//! volume left in flight stay the driver's: the stage's stop disables the
//! controller under them.

use crate::storage::{
    AttachFacts, CommandToken, CompletionSink, DeviceGeometry, DeviceRange, Disk, DmaRange, Fenced,
    LossWord, QuiesceStatus, ReportError, ReservationCommand, ReservationLimits, SingleReach,
    SubmitRefusal,
};

/// A stage's driver while the body's volume holds it. It owns the driver
/// from [`lent`] to its drop, which moves the driver back into the stage's
/// place, so the place is empty exactly while this value lives.
pub(crate) struct Lent<'c, D> {
    /// The driver, which the drop alone takes.
    disk: Option<D>,
    /// The stage's place for its driver.
    home: &'c mut Option<D>,
}

/// Takes the driver out of `stage`'s place for the body's volume; `None`
/// where the place holds no driver.
pub(crate) fn lent<D>(stage: &mut Option<D>) -> Option<Lent<'_, D>> {
    let disk = Some(stage.take()?);
    Some(Lent { disk, home: stage })
}

impl<D> Lent<'_, D> {
    fn driver(&self) -> &D {
        self.disk.as_ref().expect("the drop alone takes the driver")
    }

    fn driver_mut(&mut self) -> &mut D {
        self.disk.as_mut().expect("the drop alone takes the driver")
    }
}

impl<D> Drop for Lent<'_, D> {
    fn drop(&mut self) {
        *self.home = self.disk.take();
    }
}

// SAFETY: `Lent<D>` owns its driver until its drop and passes each call and each unsafe submission's arguments
// unchanged to it, so the caller's `Disk` obligations cover the inner call and a command accepted through this value
// is reported through it alone. The drop hands the driver to its stage, which submits nothing and picks nothing: it
// stops the driver and detaches it.
unsafe impl<D: Disk> Disk for Lent<'_, D> {
    fn geometry(&self) -> DeviceGeometry {
        self.driver().geometry()
    }

    unsafe fn submit_read(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: The caller must satisfy the inner driver's `submit_read` preconditions for the unchanged `token`, `device`, and `memory`.
        unsafe { self.driver_mut().submit_read(token, device, memory) }
    }

    unsafe fn submit_write(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: The caller must satisfy the inner driver's `submit_write` preconditions for the unchanged `token`, `device`, and `memory`.
        unsafe { self.driver_mut().submit_write(token, device, memory) }
    }

    fn reservation_limits(&self) -> Option<ReservationLimits> {
        self.driver().reservation_limits()
    }

    fn single_reach(&self) -> Option<SingleReach<'_>> {
        self.driver().single_reach()
    }

    fn check_reservation_report(&self, bytes: &[u8]) -> Result<(), ReportError> {
        self.driver().check_reservation_report(bytes)
    }

    unsafe fn submit_reservation(
        &mut self,
        token: CommandToken,
        command: ReservationCommand,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: The caller must satisfy the inner driver's `submit_reservation` preconditions for the unchanged `token`, `command`, and `memory`.
        unsafe { self.driver_mut().submit_reservation(token, command, memory) }
    }

    fn pick_completions(&mut self, sink: &mut CompletionSink<'_>) {
        self.driver_mut().pick_completions(sink);
    }

    fn drained(&self) -> bool {
        self.driver().drained()
    }

    fn admit_medium(&mut self, gate: &Fenced) {
        self.driver_mut().admit_medium(gate);
    }

    fn quiesce(&mut self) -> QuiesceStatus {
        self.driver_mut().quiesce()
    }

    fn service(&mut self) {
        self.driver_mut().service();
    }

    fn lost(&self) -> bool {
        self.driver().lost()
    }

    fn loss_word(&self) -> Option<LossWord> {
        self.driver().loss_word()
    }

    fn attach_facts(&self) -> Option<&AttachFacts> {
        self.driver().attach_facts()
    }
}

/// A lent driver answers a device loss as the driver it holds: its `lost` and its loss word read the simulated
/// device's latched loss, ahead of a stop and behind it. The case rejects a lending value that keeps the defaults of
/// `lost` and `loss_word`, under which a volume over a lent driver would never see its device gone.
#[test]
fn the_lent_driver_forwards_its_simulated_device_s_loss_and_word() {
    use crate::storage::device::loss_pairing::{Subject, reports};
    use crate::storage::device::sim::SimDisk;
    use crate::storage::volume_fixture::{attached, config_for};
    reports::<Lent<'_, SimDisk>>(|| {
        let (disk, control) = attached(config_for(7));
        // The stage's place outlives the subject, which the check drops where it ends.
        let stage = Box::leak(Box::new(Some(disk)));
        let lent = lent(stage).expect("the place holds the driver");
        Subject::simulated(lent, control)
    });
}
