//! Every driver from [`Sim`] attaches to the same medium.
//!
//! A driver of the rig states no reservation limits, where each driver of the cell's rig states those of `limits` in
//! `device.rs`. That hides what a command table meets under them: the table's checks of its depth, of the
//! reservation pool and of the Report's length, and the pool's buffers that the table keeps while it stands. So a
//! table that the cell's rig refuses can stand here. A case that is to meet the limits sets [`Sim::limits`].

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::{Rc, Weak};

use super::cap::Capped;
use super::owner::{CellRig, Cut, ENGINE_BUDGET, Refused, Shape, variant};
use super::phases::{Bench, Runner, Stretch};
use super::shape::{Planner, TABLE_DEPTH};
use crate::sim::round::{Act, Actor, round};
use crate::storage::device::sim::{
    Media, QuiesceMode, SimConfig, SimControl, SimDisk, media, sim_attached,
};
use crate::storage::recovery::session_at;
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume_fixture::{TICK, config_for, facts_for};
use crate::storage::warm_cycle::{Captured, Patience, Rig, RigVolume};
use crate::storage::{
    BufferArena, EngineBudget, IO_UNIT, PoolKind, ReadEvent, ReservationLimits, ServingAuthority,
    Storage, TickConfig, Volume,
};

pub(crate) const SERIAL: &str = "vol0simulated";
pub(crate) const RUN: &str = "simulated";
pub(crate) const CYCLE: u64 = 1;

pub(crate) type Watch = Box<dyn FnMut(Option<&SimControl>)>;
pub(crate) type Admission =
    Box<dyn Fn(&std::path::Path) -> Result<Option<super::binding::DeviceDir>, Refused>>;

pub(crate) struct Sim<'a> {
    /// A `Sim` built over a copied medium checks the owner file against the authorization in a device directory of its own.
    pub(crate) media: Media,
    arena: &'a BufferArena<TestPlatform>,
    control: Option<SimControl>,
    pub(crate) bytes: u64,
    /// The command table's depth at each attach.
    pub(crate) depth: u16,
    pub(crate) tick: TickConfig,
    pub(crate) bounded: bool,
    /// The queue depth each driver grants where set; else the larger of the fixture's and `depth`.
    pub(crate) grant: Option<u32>,
    pub(crate) cap: Option<u64>,
    pub(crate) attempts: u32,
    pub(crate) generation: u64,
    pub(crate) serial: String,
    pub(crate) run: String,
    pub(crate) cycle: u64,
    pub(crate) store_refuses: bool,
    /// While set, `authority` takes the front of this queue and refuses with `store` once it is empty.
    pub(crate) drawn: Option<VecDeque<Result<ServingAuthority, Refused>>>,
    pub(crate) halted: bool,
    pub(crate) unlisted: bool,
    pub(crate) quiesce: Option<QuiesceMode>,
    pub(crate) contained: u32,
    pub(crate) driver_refused: Option<Refused>,
    /// The reservation limits that each driver of [`CellRig::driver`] states, for a command table's account alone:
    /// such a driver takes no reservation call ([`Capped::stated`]). A driver of an attach states none.
    pub(crate) limits: Option<ReservationLimits>,
    /// The fewest free buffers of the arena's reservation pool at a [`CellRig::service`] behind the last `None` that
    /// a case set: a command table over a driver that states limits keeps one buffer of that pool for each command
    /// of the limits while it stands.
    pub(crate) reserve_low: Option<u32>,
    pub(crate) facts: Option<fn(u64) -> Option<crate::storage::AttachFacts>>,
    pub(crate) fault: Option<crate::storage::device::sim::Fault>,
    pub(crate) budget: usize,
    /// `dropped`, which `stop_driver` calls, and `close` each add one.
    pub(crate) stops: u32,
    /// While set, `stop_driver` drops its driver, ends the driver's queue, clears `control` and returns the cut `stop-driver`.
    pub(crate) stop_refuses: bool,
    pub(crate) stop_refused_at: Option<u32>,
    pub(crate) polls: Option<Vec<(u64, Option<u64>)>>,
    /// `device` calls `watch` with the control of each driver it hands out, ahead of any command; `dropped` and `close` call it with `None` ahead of dropping a driver.
    pub(crate) watch: Option<Watch>,
    _devices: super::owner_tests::Scratch,
    pub(crate) device_path: std::path::PathBuf,
    pub(crate) admission: Option<Admission>,
    pub(crate) reach: Option<SingleReach<'a>>,
}

pub(crate) struct SingleReach<'a> {
    pub(crate) draw: Box<dyn FnMut() -> super::binding::Tenancy + 'a>,
    pub(crate) pair: crate::failover::evidence::Pair,
    pub(crate) reach: super::binding::Reach,
    pub(crate) records: Option<super::binding::Records>,
    pub(crate) failed: Option<String>,
    /// The consecutive due reads that found the record window closed, which `binding::read_step` counts.
    pub(crate) closed: u32,
    pub(crate) turn: Option<Turn<'a>>,
}

pub(crate) type Turn<'a> = Box<
    dyn for<'s> FnMut(&mut RigVolume<'s, 'a, Capped<SimDisk>>, &mut super::binding::Records) + 'a,
>;

/// The media that [`Sim::new`] made on one thread. The thread's end frees the bytes of each that still stands: a device
/// that [`CellRig::contain`] forgot holds its medium for the rest of the process, and a [`Media`] is no value of
/// another thread, so behind the end of its own nothing reads or writes it.
#[derive(Default)]
struct Made(Vec<Weak<RefCell<Vec<u8>>>>);

impl Made {
    fn medium(bytes: u64) -> Media {
        thread_local!(static MADE: RefCell<Made> = RefCell::default());
        let media = media(bytes);
        MADE.with_borrow_mut(|made| made.0.push(Rc::downgrade(&media)));
        media
    }
}

impl Drop for Made {
    fn drop(&mut self) {
        for media in self.0.iter().filter_map(Weak::upgrade) {
            drop(media.take());
        }
    }
}

impl<'a> Sim<'a> {
    pub(crate) fn new(arena: &'a BufferArena<TestPlatform>, bytes: u64) -> Self {
        let devices = super::owner_tests::Scratch::new();
        Self {
            media: Made::medium(bytes + IO_UNIT as u64),
            arena,
            control: None,
            bytes,
            depth: TABLE_DEPTH,
            tick: TICK,
            bounded: false,
            grant: None,
            cap: None,
            attempts: 1,
            generation: 3,
            serial: SERIAL.to_owned(),
            run: RUN.to_owned(),
            cycle: CYCLE,
            store_refuses: false,
            drawn: None,
            halted: false,
            unlisted: false,
            quiesce: None,
            contained: 0,
            driver_refused: None,
            limits: None,
            reserve_low: None,
            facts: None,
            fault: None,
            budget: ENGINE_BUDGET,
            stops: 0,
            stop_refuses: false,
            stop_refused_at: None,
            polls: None,
            watch: None,
            device_path: devices.path().join("device"),
            admission: None,
            _devices: devices,
            reach: None,
        }
    }

    pub(crate) fn shaped(arena: &'a BufferArena<TestPlatform>, shape: &Shape) -> Self {
        Self {
            depth: shape.values().table_depth,
            tick: shape.tick(),
            bounded: shape.bounded(),
            ..Self::new(arena, shape.bytes)
        }
    }

    pub(crate) fn sessions(&self) -> u32 {
        self.attempts
    }

    pub(crate) fn control(&self) -> Option<&SimControl> {
        self.control.as_ref()
    }

    /// `attached` returns true after `device` succeeds and becomes false when `close` or `dropped` clears `control`, even if `stop_driver` returns a cut.
    pub(crate) fn attached(&self) -> bool {
        self.control.is_some()
    }

    fn device(&mut self) -> Result<Capped<SimDisk>, Refused> {
        let capacity = self.media.borrow().len() as u64;
        let transfer = self.arena.config().pool(PoolKind::ReceiveWrite).buffer_len;
        let base = config_for(7);
        let config = SimConfig {
            capacity,
            max_transfer: transfer,
            queue_depth: (self.grant).unwrap_or(base.queue_depth.max(u32::from(self.depth))),
            ..base
        };
        let facts = match self.facts {
            Some(facts_of) => facts_of(capacity),
            None => Some(facts_for(capacity, transfer)),
        };
        let (disk, control) = match facts {
            Some(facts) => sim_attached(config, Rc::clone(&self.media), facts),
            None => crate::storage::device::sim::sim_over(config, Rc::clone(&self.media)),
        };
        control.set_halted(self.halted);
        if let Some(mode) = self.quiesce {
            control.set_quiesce(mode);
        }
        let mut capped =
            Capped::new(disk, self.bytes).map_err(|(error, _)| Refused::new(variant(&error)))?;
        capped.unlisted = self.unlisted;
        self.watched(Some(&control));
        self.control = Some(control);
        Ok(capped)
    }

    /// `dropped` drops `disk` and returns its control, whose queue still holds each pending command: an end of the driver
    /// that proves no stop.
    pub(crate) fn dropped(&mut self, disk: Capped<SimDisk>) -> Option<SimControl> {
        self.watched(None);
        drop(disk);
        self.stops += 1;
        self.control.take()
    }

    fn watched(&mut self, control: Option<&SimControl>) {
        if let Some(watch) = &mut self.watch {
            watch(control);
        }
    }
}

impl<'a> Rig<'a> for Sim<'a> {
    type Disk = Capped<SimDisk>;

    const PATIENCE: Patience = Patience::Polls(1 << 20);

    fn attach<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> RigVolume<'s, 'a, Self::Disk> {
        self.try_attach(storage, authority).expect("attach")
    }

    fn step(&mut self, volume: &mut RigVolume<'_, 'a, Self::Disk>, out: &mut Vec<ReadEvent<'a>>) {
        self.step_at(volume, out, 0);
    }

    fn read_failure(&self) -> Option<String> {
        self.reach.as_ref().and_then(|reach| reach.failed.clone())
    }

    fn fault(&mut self, volume: RigVolume<'_, 'a, Self::Disk>, _: Captured) {
        self.close(volume);
    }

    fn close(&mut self, volume: RigVolume<'_, 'a, Self::Disk>) {
        self.watched(None);
        drop(volume);
        self.control = None;
        self.stops += 1;
    }
}

impl<'a> CellRig<'a> for Sim<'a> {
    fn arena(&self) -> &'a BufferArena<TestPlatform> {
        self.arena
    }

    fn serial(&self) -> &str {
        &self.serial
    }

    fn cap(&self) -> u64 {
        self.cap.unwrap_or(self.bytes)
    }

    fn scope(&self) -> (&str, u64) {
        (&self.run, self.cycle)
    }

    fn planner(&self) -> Planner {
        Planner {
            table_depth: self.depth,
            tick: self.tick,
            budget: self.budget,
        }
    }

    fn authority(&mut self) -> Result<ServingAuthority, Refused> {
        if self.store_refuses {
            return Err(Refused::new("store"));
        }
        if let Some(reach) = &mut self.reach {
            let drawn = (reach.draw)();
            reach.records = drawn.records;
            reach.closed = 0;
            return Ok(drawn.authority);
        }
        if let Some(drawn) = &mut self.drawn {
            let next = drawn.pop_front();
            return next.unwrap_or_else(|| Err(Refused::new("store")));
        }
        self.attempts += 1;
        Ok(ServingAuthority::fixture_under(session_at(
            self.generation,
            self.attempts,
        )))
    }

    fn records(&mut self) -> Option<&mut super::binding::Records> {
        self.reach.as_mut().and_then(|reach| reach.records.as_mut())
    }

    fn try_attach<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> Result<RigVolume<'s, 'a, Self::Disk>, Refused> {
        let clock = crate::storage::portable::scripted::ScriptedClock::trusted();
        self.try_attach_under(storage, authority, clock)
    }

    fn try_attach_under<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
        clock: Box<dyn crate::storage::PhysicalClock>,
    ) -> Result<RigVolume<'s, 'a, Self::Disk>, Refused> {
        let disk = self.device()?;
        super::binding::head_form! {
            if let (Some(reach), Some(control)) = (&self.reach, &self.control) {
                control.state_single_reach(reach.pair, reach.reach);
            }
        }
        let Planner {
            table_depth,
            tick,
            budget,
        } = self.planner();
        let attached = Volume::attach(
            storage,
            self.arena,
            disk,
            clock,
            authority,
            table_depth,
            tick,
            &mut EngineBudget::new(budget),
        );
        let bounded = self.bounded;
        attached
            .map_err(|(error, disk)| {
                let stopped = self.stop_driver(disk);
                Refused::new(variant(&error)).behind(stopped)
            })
            .map(|mut volume| {
                if bounded {
                    super::binding::bounded(&mut volume, None);
                }
                volume
            })
    }

    fn device_dir(&self) -> Result<super::owner::AdmittedDevice<'_>, Refused> {
        let held = match &self.admission {
            Some(admitted) => admitted(&self.device_path)?,
            None => super::owner::held_device(&self.device_path)?,
        };
        Ok((&self.device_path, held))
    }

    fn driver(&mut self) -> Result<Self::Disk, Refused> {
        if let Some(refused) = self.driver_refused.clone() {
            return Err(refused);
        }
        let mut disk = self.device()?;
        disk.stated = self.limits;
        Ok(disk)
    }

    fn service(&mut self) {
        let free = self.arena.report(PoolKind::Reservation).free;
        self.reserve_low = Some(self.reserve_low.map_or(free, |low| low.min(free)));
        if let Some(control) = &self.control {
            if let Some(fault) = self.fault {
                let stage = crate::storage::device::sim::Stage::Execute;
                for token in control.ready(stage) {
                    control.fault(token, fault);
                }
            }
            control.tick(64);
        }
    }

    fn contain<T>(&mut self, held: T) {
        self.contained += 1;
        std::mem::forget(held);
    }

    fn stop_driver(&mut self, mut disk: Self::Disk) -> Result<(), Cut> {
        // Either answer stands behind the driver's end, so no copy of the control may still hold or run a command of its queue. The start form ends the queue through the driver, ahead of the drop, and the head form through the control, behind it.
        if let Some(control) = &self.control {
            super::binding::queue_reset(control, &mut disk);
        }
        if let Some(control) = self.dropped(disk) {
            super::binding::queue_ended(&control);
        }
        match self.stop_refuses || self.stop_refused_at == Some(self.stops) {
            true => Err(Cut::new("stop-driver")),
            false => Ok(()),
        }
    }

    fn step_at(
        &mut self,
        volume: &mut RigVolume<'_, 'a, Self::Disk>,
        out: &mut Vec<ReadEvent<'a>>,
        now_us: u64,
    ) {
        if let Some(reach) = &mut self.reach
            && reach.failed.is_none()
            && let Some(records) = &mut reach.records
            && let Err(failure) = super::binding::read_step(volume, records, &mut reach.closed)
        {
            reach.failed = Some(format!("{failure:?}"));
            let _ = volume.close();
        }
        let control = self.control.as_ref().expect("an attached disk");
        let mut tick = || control.tick(64);
        let mut poll = || {
            let _ = volume.poll_storage(now_us, out);
        };
        round(&mut [
            Act::new(Actor::Disk(0), &mut tick),
            Act::new(Actor::Volume(0), &mut poll),
        ]);
        if let Some(polls) = &mut self.polls {
            let tick = crate::storage::Platform::now_ticks(&volume.storage().platform);
            polls.push((now_us, tick));
        }
        if let Some(reach) = &mut self.reach
            && let (Some(turn), Some(records)) = (&mut reach.turn, &mut reach.records)
        {
            turn(volume, records);
        }
    }
}

/// The simulated rig is its own bench: every stretch runs over it, and `authority` makes each session at the open that takes it, so a draw has nothing to bring.
impl<'a> Bench<'a> for Sim<'a> {
    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        run: &mut Runner<'_, C>,
        stretch: Stretch,
    ) -> Result<(), Cut> {
        run.stretch(self, stretch)
    }

    fn draw(&mut self, _: usize) -> Result<(), Cut> {
        Ok(())
    }
}
