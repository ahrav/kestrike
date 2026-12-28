use std::cell::{Cell, RefCell};
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use super::cell::binding::{Records, attach, bounded, compared, shape_admitted};
use super::cell::device::{QUEUE_SHORT, Spdk, granted, io_shape, polled, queued};
use super::cell::owner::{CellRig, Cut, Refused, Shape, variant};
use super::cell::shape::{Dry, Planner};
use super::cell::sim::Sim;
use super::input::Member;
use super::plan::watermarked;
use crate::native::ArenaRegistration;
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_cycle::{Captured, Patience, Rig, RigVolume, warmed};
use crate::storage::{
    BufferArena, Disk, EngineBudget, PlacementConfig, ReadEvent, ServingAuthority, Storage, Volume,
};

pub(super) trait Budgeted<'a>: CellRig<'a> {
    fn attach_under<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
        budget: usize,
    ) -> Result<RigVolume<'s, 'a, Self::Disk>, Refused>;
}

impl<'a> Budgeted<'a> for Sim<'a> {
    fn attach_under<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
        budget: usize,
    ) -> Result<RigVolume<'s, 'a, Self::Disk>, Refused> {
        self.budget = budget;
        UNDER.with_borrow_mut(|under| under.push(budget));
        self.try_attach(storage, authority)
    }
}

pub(super) fn attached_under() -> Vec<usize> {
    UNDER.take()
}

impl<'a, 'l> Budgeted<'a> for Spdk<'a, 'l> {
    fn attach_under<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
        budget: usize,
    ) -> Result<RigVolume<'s, 'a, Self::Disk>, Refused> {
        let disk = self.start_under(&authority, ArenaRegistration::register, attach)?;
        let Planner {
            table_depth, tick, ..
        } = self.planner();
        let reserved = disk
            .reservation_limits()
            .map_or(0, |limits| limits.commands());
        let io = polled(io_shape(storage, self.arena, table_depth, reserved), tick);
        let (io, short) = queued(io, granted(disk.attach_facts()));
        self.io = Some(io);
        if short {
            let _ = self.stop_driver(disk);
            return Err(Refused::new(QUEUE_SHORT));
        }
        let clock = ScriptedClock::trusted();
        let mut budget = EngineBudget::new(budget);
        match Volume::attach(
            storage,
            self.arena,
            disk,
            clock,
            authority,
            table_depth,
            tick,
            &mut budget,
        ) {
            Ok(volume) => Ok(volume),
            Err((error, disk)) => {
                let _ = self.stop_driver(disk);
                Err(Refused::new(variant(&error)))
            }
        }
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
) -> Result<&'static Storage<TestPlatform>, Refused> {
    let refused = |reason: String| Refused {
        reason: Some(reason),
        ..Refused::new("shape")
    };
    let planned = watermarked(shape, warm, retired_units, spare_slots).map_err(refused)?;
    let placement = PlacementConfig { control_home: 0 };
    let storage = Storage::initialize_indexed(
        &planned.config,
        planned.index,
        &placement,
        TestPlatform::heap(4096),
    )
    .map_err(|failure| refused(format!("storage: {:?}", failure.error)))?;
    storage.platform.ticks(&[Some(1)]);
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
    warm: bool,
    drawn: bool,
    made: Option<(bool, &'static Storage<TestPlatform>)>,
    attached: Option<&'static Storage<TestPlatform>>,
    pub(super) compared: Option<(serde_json::Value, serde_json::Value)>,
    /// Whether every attach so far held the product's shape, as the plain measure's record states it.
    pub(super) selected: Option<bool>,
}

impl<'r, R> Composed<'r, R> {
    pub(super) fn over(rig: &'r mut R, shape: &'r Shape, member: Member) -> Self {
        Self {
            rig,
            shape,
            member,
            warm: false,
            drawn: false,
            made: None,
            attached: None,
            compared: None,
            selected: None,
        }
    }

    pub(super) fn attached(&self) -> Option<&'static Storage<TestPlatform>> {
        self.attached
    }

    fn make(&mut self, warm: bool) -> Result<&'static Storage<TestPlatform>, Refused> {
        let marks = (self.member.retired_units, self.member.spare_slots);
        substitute(self.shape, warm, marks)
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
        mut authority: ServingAuthority,
    ) -> Result<RigVolume<'s, 'a, Self::Disk>, Refused> {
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
        let budget = self.member.attach_budget;
        let mut volume: RigVolume<'static, 'a, Self::Disk> =
            self.rig.attach_under(storage, authority, budget)?;
        let (rated, arena) = (self.shape.rated(), self.rig.arena());
        if self.shape.bounded() {
            // A shape of the host's plan holds the plan's open writes, at the rates the run states.
            bounded(&mut volume, rated);
        }
        let same = |(ran, product): &(serde_json::Value, serde_json::Value)| ran == product;
        if self.compared.as_ref().is_none_or(same) {
            self.compared = compared(&mut volume, arena, rated);
        }
        let depth = self.rig.planner().table_depth;
        let admitted = shape_admitted(storage, arena, &Dry::attached(&mut volume), depth, rated);
        let earlier = self.selected.unwrap_or(true);
        self.selected = admitted.map(|admitted| admitted && earlier);
        Ok(volume)
    }

    fn driver(&mut self) -> Result<Self::Disk, Refused> {
        self.rig.driver()
    }

    fn device_dir(&self) -> Result<&Path, Refused> {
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
