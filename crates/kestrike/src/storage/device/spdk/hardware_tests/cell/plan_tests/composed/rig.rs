use std::cell::{Cell, RefCell};
use std::sync::{Mutex, PoisonError};

use super::cell::binding::{OwnerTurn, Records};
use super::cell::clocked::{Clocked, Clocks};
use super::cell::device::Spdk;
use super::cell::owner::{CellRig, Cut, Refused, Shape};
use super::cell::shape::Planner;
use super::cell::sim::Sim;
use super::input::Member;
use super::plan::marked;
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_cycle::{Captured, Patience, Rig, RigVolume, warmed};
use crate::storage::{BufferArena, PhysicalClock, ReadEvent, ServingAuthority, Storage};

type Provided = Option<Box<dyn PhysicalClock>>;

pub(super) trait Budgeted<'a>: CellRig<'a> {
    fn budgeted(&mut self, budget: usize);

    fn attach_under<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
        (budget, clock): (usize, Provided),
    ) -> Result<RigVolume<'s, 'a, Self::Disk>, Refused> {
        self.budgeted(budget);
        match clock {
            Some(clock) => self.try_attach_under(storage, authority, clock),
            None => self.try_attach(storage, authority),
        }
    }
}

impl<'a> Budgeted<'a> for Sim<'a> {
    fn budgeted(&mut self, budget: usize) {
        self.budget = budget;
        UNDER.with_borrow_mut(|under| under.push(budget));
    }
}

pub(super) fn attached_under() -> Vec<usize> {
    UNDER.take()
}

impl<'a, 'l> Budgeted<'a> for Spdk<'a, 'l> {
    fn budgeted(&mut self, budget: usize) {
        self.budget = budget;
    }
}

static SUBSTITUTES: Mutex<Vec<&'static Storage<TestPlatform>>> = Mutex::new(Vec::new());

thread_local! {
    static MADE: Cell<u64> = const { Cell::new(0) };
    static UNDER: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn made() -> u64 {
    MADE.get()
}

pub(super) fn substitute(
    shape: &Shape,
    warm: bool,
    (retired_units, spare_slots): (u64, usize),
    (turn, clocks): (Option<&OwnerTurn>, Option<&Clocks>),
) -> Result<&'static Storage<TestPlatform>, Refused> {
    let refused = |reason: String| Refused {
        reason: Some(reason),
        ..Refused::new("shape")
    };
    let planned = marked(shape, warm, (retired_units, spare_slots), turn).map_err(refused)?;
    let placement = shape.placement();
    let storage =
        Storage::initialize_indexed(&planned.config, planned.index, &placement, shape.platform())
            .map_err(|failure| refused(format!("storage: {:?}", failure.error)))?;
    super::cell::binding::rested(&storage, planned.rest)
        .map_err(|failure| refused(format!("rest: {failure:?}")))?;
    storage.platform.ticks(&[Some(1)]);
    let storage = match clocks {
        Some(clocks) => clocks.contracted(storage),
        None => storage,
    };
    let storage: &'static Storage<TestPlatform> = Box::leak(Box::new(storage));
    let mut kept = SUBSTITUTES.lock().unwrap_or_else(PoisonError::into_inner);
    kept.push(storage);
    MADE.set(MADE.get() + 1);
    Ok(storage)
}

pub(super) struct Composed<'r, R> {
    rig: &'r mut R,
    shape: &'r Shape,
    member: Member,
    /// The planned turn whose watermarks each storage of the rig holds, or `None` for the member's own.
    pub(super) turn: Option<OwnerTurn>,
    warm: bool,
    drawn: bool,
    made: Option<(bool, &'static Storage<TestPlatform>)>,
    attached: Option<&'static Storage<TestPlatform>>,
    clocks: Option<&'r Clocks>,
}

impl<'r, R> Composed<'r, R> {
    pub(super) fn over(rig: &'r mut R, shape: &'r Shape, member: Member) -> Self {
        Self {
            rig,
            shape,
            member,
            turn: None,
            warm: false,
            drawn: false,
            made: None,
            attached: None,
            clocks: None,
        }
    }

    pub(super) fn clocked(self, clocks: Option<&'r Clocks>) -> Self {
        Self { clocks, ..self }
    }

    pub(super) fn attached(&self) -> Option<&'static Storage<TestPlatform>> {
        self.attached
    }

    fn make(&mut self, warm: bool) -> Result<&'static Storage<TestPlatform>, Refused> {
        let marks = (self.member.retired_units, self.member.spare_slots);
        substitute(self.shape, warm, marks, (self.turn.as_ref(), self.clocks))
    }
}

pub(super) trait Opening {
    fn opening(&mut self, _warm: bool) {}
}

impl Opening for Sim<'_> {}

impl Opening for Spdk<'_, '_> {}

impl<R> Opening for Composed<'_, R> {
    fn opening(&mut self, warm: bool) {
        (self.warm, self.drawn) = (warm, false);
        self.made = None;
    }
}

impl<'a, R: Budgeted<'a>> Rig<'a> for Composed<'_, R> {
    type Disk = R::Disk;

    const PATIENCE: Patience = R::PATIENCE;

    fn attach<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> RigVolume<'s, 'a, Self::Disk> {
        self.try_attach(storage, authority).expect("attach")
    }

    fn step(&mut self, volume: &mut RigVolume<'_, 'a, Self::Disk>, out: &mut Vec<ReadEvent<'a>>) {
        self.rig.step(volume, out);
    }

    fn read_failure(&self) -> Option<String> {
        self.rig.read_failure()
    }

    fn fault(&mut self, volume: RigVolume<'_, 'a, Self::Disk>, captured: Captured) {
        self.rig.fault(volume, captured);
    }

    fn close(&mut self, volume: RigVolume<'_, 'a, Self::Disk>) {
        self.rig.close(volume);
    }
}

impl<'a, R: Budgeted<'a>> Composed<'_, R> {
    fn attached_under<'s>(
        &mut self,
        mut authority: ServingAuthority,
        clock: Provided,
    ) -> Result<RigVolume<'s, 'a, R::Disk>, Refused> {
        let source = authority.take_warm();
        let warm = source.is_some();
        if let Some(source) = source {
            authority = warmed(authority, *source);
        }
        let storage = match self.made.take() {
            Some((made, storage)) if made == warm => storage,
            _ => self.make(warm)?,
        };
        self.attached = Some(storage);
        let under = (self.member.attach_budget, clock);
        let volume: RigVolume<'static, 'a, R::Disk> =
            self.rig.attach_under(storage, authority, under)?;
        Ok(volume)
    }
}

impl<R: Opening> Opening for Clocked<'_, '_, R> {
    fn opening(&mut self, warm: bool) {
        self.rig().opening(warm);
    }
}

impl<'a, R: Budgeted<'a>> CellRig<'a> for Composed<'_, R> {
    fn arena(&self) -> &'a BufferArena<TestPlatform> {
        self.rig.arena()
    }

    fn serial(&self) -> &str {
        self.rig.serial()
    }

    fn cap(&self) -> u64 {
        self.rig.cap()
    }

    fn scope(&self) -> (&str, u64) {
        self.rig.scope()
    }

    fn planner(&self) -> Planner {
        Planner {
            budget: self.member.attach_budget,
            ..self.rig.planner()
        }
    }

    fn authority(&mut self) -> Result<ServingAuthority, Refused> {
        if !std::mem::replace(&mut self.drawn, true) {
            let guarded = self.shape.guard().ok().flatten().is_some();
            let warm = self.warm && guarded;
            self.made = Some((warm, self.make(warm)?));
        }
        self.rig.authority()
    }

    fn records(&mut self) -> Option<&mut Records> {
        self.rig.records()
    }

    fn try_attach<'s>(
        &mut self,
        _: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> Result<RigVolume<'s, 'a, Self::Disk>, Refused> {
        self.attached_under(authority, None)
    }

    fn try_attach_under<'s>(
        &mut self,
        _: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
        clock: Box<dyn PhysicalClock>,
    ) -> Result<RigVolume<'s, 'a, Self::Disk>, Refused> {
        self.attached_under(authority, Some(clock))
    }

    fn step_at(
        &mut self,
        volume: &mut RigVolume<'_, 'a, Self::Disk>,
        out: &mut Vec<ReadEvent<'a>>,
        now_us: u64,
    ) {
        self.rig.step_at(volume, out, now_us);
    }

    fn refusing(&mut self, volume: &RigVolume<'_, 'a, Self::Disk>) {
        self.rig.refusing(volume);
    }

    fn driver(&mut self) -> Result<Self::Disk, Refused> {
        self.rig.driver()
    }

    fn device_dir(&self) -> Result<super::cell::owner::AdmittedDevice<'_>, Refused> {
        self.rig.device_dir()
    }

    fn service(&mut self) {
        self.rig.service();
    }

    fn stop_driver(&mut self, disk: Self::Disk) -> Result<(), Cut> {
        self.rig.stop_driver(disk)
    }

    fn contain<T>(&mut self, held: T) {
        self.rig.contain(held);
    }
}
