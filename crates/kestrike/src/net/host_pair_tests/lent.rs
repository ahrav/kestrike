//! [`Place`] is a stage's place for its controller driver, and [`Lent`] is
//! that driver in the hands of the body's volume: a [`Disk`] that owns the
//! driver, forwards each method to it, and puts it back into the place
//! where it drops.
//!
//! Invariants owned by this module:
//!
//! - The driver is in its stage's place on every exit of the body that lent
//!   it. A volume owns its driver and gives it back only once it has
//!   quiesced, so a body that gave the volume the driver itself would lose
//!   it with the volume where a check of the body unwinds, and the stage's
//!   stop, which alone proves the controller disabled, would have no driver
//!   to ask. The lent value returns the driver where the volume drops it,
//!   by the body's return, by a refused attach of the volume, which hands
//!   its driver back, and by an unwind. Commands the volume left in flight
//!   stay the driver's: the stage's stop disables the controller under
//!   them.
//! - No command of a loan is reported through the place or through a later
//!   loan (I9 of [`Disk`]). A driver that came back may hold such commands,
//!   so the place lends it to nobody again and gives it to nobody, by
//!   reference or by value, ahead of a quiesce through the place that read
//!   [`QuiesceStatus::Stopped`]: behind that read the driver reports no
//!   command it accepted before (I6).

use std::mem::ManuallyDrop;

use crate::storage::{
    AttachFacts, CommandToken, CompletionSink, DeviceGeometry, DeviceRange, Disk, DmaRange, Fenced,
    LossWord, QuiesceStatus, ReportError, ReservationCommand, ReservationLimits, SingleReach,
    SubmitRefusal,
};

/// A stage's place for its driver: it holds no driver, a driver that was
/// never lent, or a driver that came back from a loan. The place is the one
/// way to a driver it holds. The stage's check borrows a driver that was
/// never lent, [`lent`] takes such a driver and no other, and the stage's
/// stop quiesces the driver in each state. A driver that came back leaves
/// the place, by reference or by value, only behind a quiesce through the
/// place that read `Stopped`.
pub(crate) struct Place<D>(Option<Held<D>>);

/// A place's driver with what the place knows of it.
struct Held<D> {
    disk: D,
    /// Whether a [`Lent`] gave the driver back, so that commands of that
    /// loan may be outstanding in it.
    lent: bool,
    /// Whether a quiesce through the place read `Stopped`.
    stopped: bool,
}

/// Why a detach through a [`Place`] ended no driver.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Undetached {
    /// The place holds no driver.
    Absent,
    /// The place holds the driver, in the state it had: the place withheld
    /// a driver that came back from a loan and that no quiesce through the
    /// place read `Stopped`, or the detach returned the driver.
    Kept,
}

impl<D> Place<D> {
    /// A place that holds no driver.
    pub(crate) const fn empty() -> Self {
        Self(None)
    }

    /// Stores `disk`, which its stage attached, as a driver that was never
    /// lent. A driver the place held drops.
    pub(crate) fn store(&mut self, disk: D) {
        self.0 = Some(Held {
            disk,
            lent: false,
            stopped: false,
        });
    }

    /// The driver for its stage's check, while it was never lent; `None`
    /// where the place holds no driver or one that came back from a loan.
    pub(crate) fn fresh(&mut self) -> Option<&mut D> {
        let held = self.0.as_mut().filter(|held| !held.lent)?;
        Some(&mut held.disk)
    }

    /// The driver for its stop proof, once a quiesce through the place
    /// read `Stopped`; `None` ahead of that read and where the place holds
    /// no driver.
    pub(crate) fn stopped(&mut self) -> Option<&mut D> {
        let held = self.0.as_mut().filter(|held| held.stopped)?;
        Some(&mut held.disk)
    }

    /// Hands the driver by value to `detach`, which ends it or returns it.
    /// The place hands over a driver that was never lent and one that a
    /// quiesce through the place read `Stopped`, and no other.
    ///
    /// # Errors
    ///
    /// [`Undetached::Absent`] where the place holds no driver, and
    /// [`Undetached::Kept`] where the place withheld its driver and where
    /// `detach` returned it: the place then holds the driver in the state
    /// it had.
    pub(crate) fn detach(&mut self, detach: impl FnOnce(D) -> Option<D>) -> Result<(), Undetached> {
        let Some(held) = self.0.take_if(|held| held.stopped || !held.lent) else {
            return Err(match self.0 {
                Some(_) => Undetached::Kept,
                None => Undetached::Absent,
            });
        };
        let Held {
            disk,
            lent,
            stopped,
        } = held;
        let Some(disk) = detach(disk) else {
            return Ok(());
        };
        self.0 = Some(Held {
            disk,
            lent,
            stopped,
        });
        Err(Undetached::Kept)
    }
}

impl<D: Disk> Place<D> {
    /// One quiesce of the driver, in each state of it, for its stage's
    /// stop; `None` where the place holds no driver. A `Stopped` read opens
    /// [`stopped`](Self::stopped) for the driver, and [`detach`](Self::detach)
    /// for one that came back from a loan.
    pub(crate) fn quiesce(&mut self) -> Option<QuiesceStatus> {
        let held = self.0.as_mut()?;
        let status = held.disk.quiesce();
        held.stopped |= status == QuiesceStatus::Stopped;
        Some(status)
    }
}

/// A stage's driver while the body's volume holds it. It owns the driver
/// from [`lent`] to its drop, which moves the driver back into the stage's
/// place as one that came back from a loan, so the place is empty exactly
/// while this value lives. The driver stands in the value with its own
/// layout, so a call through the value reaches it with no check on the way.
pub(crate) struct Lent<'c, D> {
    /// The driver, which the drop alone takes.
    disk: ManuallyDrop<D>,
    /// The stage's place for its driver.
    home: &'c mut Place<D>,
}

/// Takes the driver out of `stage` for the body's volume; `None` where the
/// place holds no driver or one that came back from a loan.
pub(crate) fn lent<D>(stage: &mut Place<D>) -> Option<Lent<'_, D>> {
    let Held { disk, .. } = stage.0.take_if(|held| !held.lent)?;
    let disk = ManuallyDrop::new(disk);
    Some(Lent { disk, home: stage })
}

impl<D> Drop for Lent<'_, D> {
    fn drop(&mut self) {
        // SAFETY: a drop runs once, and nothing reads `disk` behind this take: the value is gone with the drop.
        let disk = unsafe { ManuallyDrop::take(&mut self.disk) };
        self.home.0 = Some(Held {
            disk,
            lent: true,
            stopped: false,
        });
    }
}

// SAFETY: `Lent<D>` owns its driver until its drop and passes each call and each unsafe submission's arguments
// unchanged to it, so the caller's `Disk` obligations cover the inner call and a command accepted through this value
// is reported through it alone. The drop hands the driver to its `Place` as one that came back from a loan: the place
// lends it to no later value and gives it to nobody ahead of a quiesce that read `Stopped`, behind which the driver
// reports no command it accepted before (I6). So no command of this value is reported through the place or through a
// later value (I9).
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
        let stage = Box::leak(Box::new(Place::empty()));
        stage.store(disk);
        let lent = lent(stage).expect("the place holds the driver");
        Subject::simulated(lent, control)
    });
}

/// A driver that came back from a loan with a read outstanding is lent to nobody again. The body's hold of the lent
/// driver is a command table over it, as its volume's is, which drops with its read in flight. The place then
/// refuses a second loan and the check's borrow, keeps the driver from a detach while no quiesce through the place
/// read `Stopped`, and hands it to the detach behind that read, where the driver's own pick reports nothing: the read
/// the loan left is reported through no value. A detach that gives the driver back leaves it in the place as it was,
/// stopped and lent to nobody. The case rejects a place that lends a driver twice, under which the second loan's
/// pick reports the first loan's token; one that lends the check a driver that came back; one that hands a detach a
/// driver whose stop is not proven; and one that takes a driver a detach gave back for one that was never lent.
#[test]
fn a_driver_that_came_back_from_a_loan_is_lent_to_nobody_and_leaves_behind_a_stop_alone() {
    use crate::storage::device::sim::QuiesceMode;
    use crate::storage::volume_fixture::{BUFFER, DEPTH, arena, attached, config_for};
    use crate::storage::{CommandTable, EngineBudget, PoolKind};
    let arena = arena();
    let (disk, control) = attached(config_for(7));
    let mut stage = Place::empty();
    stage.store(disk);
    assert!(
        stage.fresh().is_some(),
        "the check borrows a driver that was never lent"
    );
    let first = lent(&mut stage).expect("the place holds a driver that was never lent");
    let mut table = CommandTable::new(first, &arena, DEPTH, &mut EngineBudget::new(usize::MAX))
        .map_err(|(error, _)| error)
        .unwrap();
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    let token = table
        .submit_read(buffer, DeviceRange::new(0, BUFFER).unwrap())
        .unwrap();
    drop(table);
    assert_eq!(
        control.outstanding(),
        1,
        "the read is outstanding where the loan drops"
    );
    // The device ends the read behind the loan, so a pick of the driver would report it.
    control.post(token);
    if let Some(mut second) = lent(&mut stage) {
        let mut picked = Vec::with_capacity(1);
        second.pick_completions(&mut CompletionSink::new(&mut picked, 1));
        panic!("a second loan stands, and its pick reports {picked:?}");
    }
    assert!(
        stage.fresh().is_none(),
        "the check borrows no driver that came back"
    );
    // A quiesce that proves nothing opens nothing.
    assert_eq!(stage.quiesce(), Some(QuiesceStatus::Pending));
    assert!(stage.stopped().is_none(), "no stop is proven");
    assert_eq!(
        stage.detach(|_| None),
        Err(Undetached::Kept),
        "no detach takes the driver ahead of its stop"
    );
    control.set_quiesce(QuiesceMode::Reset);
    assert_eq!(stage.quiesce(), Some(QuiesceStatus::Stopped));
    assert!(
        control.stopped(),
        "the stop through the place stopped the device"
    );
    // A refused detach gives the driver back as it was: stopped, and lent to nobody.
    assert_eq!(stage.detach(Some), Err(Undetached::Kept));
    assert!(lent(&mut stage).is_none() && stage.fresh().is_none());
    assert!(
        stage.stopped().is_some(),
        "the stop's proof reaches the stopped driver"
    );
    let mut picked = Vec::with_capacity(1);
    let detached = stage.detach(|mut disk| {
        disk.pick_completions(&mut CompletionSink::new(&mut picked, 1));
        None
    });
    assert_eq!((detached, picked), (Ok(()), Vec::new()));
    assert_eq!(stage.detach(|_| None), Err(Undetached::Absent));
}

/// A body that unwinds with the driver lent and a read outstanding leaves the driver in the stage's place: the
/// stage's stop finds it there, and the detach takes it behind that stop alone. A detach of a driver that was never
/// lent needs no stop, and one that gives such a driver back leaves it to be lent. The case rejects a lending that
/// keeps the driver where the body unwinds, under which the stop has no driver to ask, and a place that hands the
/// detach a driver whose loan may still be reported.
#[test]
fn a_body_that_unwinds_over_an_outstanding_read_leaves_its_driver_to_the_stage_s_stop() {
    use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

    use crate::storage::device::sim::QuiesceMode;
    use crate::storage::volume_fixture::{BUFFER, DEPTH, arena, attached, config_for};
    use crate::storage::{CommandTable, EngineBudget, PoolKind};
    let arena = arena();
    let (disk, control) = attached(config_for(7));
    let mut stage = Place::empty();
    stage.store(disk);
    // A refused detach of a driver that was never lent leaves it as it was, and the body lends it.
    assert_eq!(stage.detach(Some), Err(Undetached::Kept));
    let body = catch_unwind(AssertUnwindSafe(|| {
        let disk = lent(&mut stage).expect("the place holds a driver that was never lent");
        let mut table = CommandTable::new(disk, &arena, DEPTH, &mut EngineBudget::new(usize::MAX))
            .map_err(|(error, _)| error)
            .unwrap();
        let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
        let read = table.submit_read(buffer, DeviceRange::new(0, BUFFER).unwrap());
        read.unwrap();
        resume_unwind(Box::new("the body's check fails"));
    }));
    assert!(body.is_err(), "the body unwound");
    assert_eq!(
        control.outstanding(),
        1,
        "the read is outstanding behind the unwind"
    );
    assert_eq!(
        stage.detach(|_| None),
        Err(Undetached::Kept),
        "no detach takes the driver ahead of its stop"
    );
    control.set_quiesce(QuiesceMode::Reset);
    assert_eq!(
        stage.quiesce(),
        Some(QuiesceStatus::Stopped),
        "the stop finds the driver"
    );
    assert_eq!(control.outstanding(), 0, "the stop ended the read");
    assert_eq!(
        stage.detach(|_| None),
        Ok(()),
        "the detach takes the stopped driver"
    );
    assert_eq!(
        stage.quiesce(),
        None,
        "the place holds no driver behind its detach"
    );
}
