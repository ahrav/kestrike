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

use std::mem::ManuallyDrop;

use crate::storage::{
    AttachFacts, CommandToken, CompletionSink, DeviceGeometry, DeviceRange, Disk, DmaRange, Fenced,
    LossWord, QuiesceStatus, ReportError, ReservationCommand, ReservationLimits, SingleReach,
    SubmitRefusal,
};

/// A stage's driver while the body's volume holds it. It owns the driver
/// from [`lent`] to its drop, which moves the driver back into the stage's
/// place, so the place is empty exactly while this value lives. The driver
/// stands in the value with its own layout, so a call through the value
/// reaches it with no check on the way.
pub(crate) struct Lent<'c, D> {
    /// The driver, which the drop alone takes.
    disk: ManuallyDrop<D>,
    /// The stage's place for its driver.
    home: &'c mut Option<D>,
}

/// Takes the driver out of `stage`'s place for the body's volume; `None`
/// where the place holds no driver.
pub(crate) fn lent<D>(stage: &mut Option<D>) -> Option<Lent<'_, D>> {
    let disk = ManuallyDrop::new(stage.take()?);
    Some(Lent { disk, home: stage })
}

impl<D> Drop for Lent<'_, D> {
    fn drop(&mut self) {
        // SAFETY: a drop runs once, and nothing reads `disk` behind this take: the value is gone with the drop.
        *self.home = Some(unsafe { ManuallyDrop::take(&mut self.disk) });
    }
}

// SAFETY: `Lent<D>` owns its driver until its drop and passes each call and each unsafe submission's arguments
// unchanged to it, so the caller's `Disk` obligations cover the inner call and a command accepted through this value
// is reported through it alone. The drop hands the driver to its stage, which submits nothing and picks nothing: it
// stops the driver and detaches it.
unsafe impl<D: Disk> Disk for Lent<'_, D> {
    fn geometry(&self) -> DeviceGeometry {
        self.disk.geometry()
    }

    fn long_write(&self) -> u32 {
        self.disk.long_write()
    }

    fn long_read(&self) -> u32 {
        self.disk.long_read()
    }

    unsafe fn submit_read(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: The caller must satisfy the inner driver's `submit_read` preconditions for the unchanged `token`, `device`, and `memory`.
        unsafe { self.disk.submit_read(token, device, memory) }
    }

    unsafe fn submit_write(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: The caller must satisfy the inner driver's `submit_write` preconditions for the unchanged `token`, `device`, and `memory`.
        unsafe { self.disk.submit_write(token, device, memory) }
    }

    fn reservation_limits(&self) -> Option<ReservationLimits> {
        self.disk.reservation_limits()
    }

    fn single_reach(&self) -> Option<SingleReach<'_>> {
        self.disk.single_reach()
    }

    fn check_reservation_report(&self, bytes: &[u8]) -> Result<(), ReportError> {
        self.disk.check_reservation_report(bytes)
    }

    unsafe fn submit_reservation(
        &mut self,
        token: CommandToken,
        command: ReservationCommand,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: The caller must satisfy the inner driver's `submit_reservation` preconditions for the unchanged `token`, `command`, and `memory`.
        unsafe { self.disk.submit_reservation(token, command, memory) }
    }

    fn pick_completions(&mut self, sink: &mut CompletionSink<'_>) {
        self.disk.pick_completions(sink);
    }

    fn drained(&self) -> bool {
        self.disk.drained()
    }

    fn admit_medium(&mut self, gate: &Fenced) {
        self.disk.admit_medium(gate);
    }

    fn quiesce(&mut self) -> QuiesceStatus {
        self.disk.quiesce()
    }

    fn service(&mut self) {
        self.disk.service();
    }

    fn ring(&mut self) -> u32 {
        self.disk.ring()
    }

    fn lost(&self) -> bool {
        self.disk.lost()
    }

    fn loss_word(&self) -> Option<LossWord> {
        self.disk.loss_word()
    }

    fn attach_facts(&self) -> Option<&AttachFacts> {
        self.disk.attach_facts()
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
