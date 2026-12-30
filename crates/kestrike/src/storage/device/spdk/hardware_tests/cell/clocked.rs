//! `KESTRIKE_CELL_CLOCK` selects the clock provider for a measured run's volumes.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ffi::OsString;

use super::binding;
use super::inputs::Reader;
use super::owner::{CellRig, Cut, Refused};
use super::shape::{Dry, Planner};
use crate::storage::test_platform::TestPlatform;
#[cfg(test)]
use crate::storage::warm_cycle::Captured;
use crate::storage::warm_cycle::{Patience, Rig, RigVolume};
use crate::storage::{BufferArena, Disk, PhysicalClock, ReadEvent, ServingAuthority, Storage};

pub(crate) const VARIABLE: &str = "CLOCK";

pub(crate) const UNDRAWN: &str = "the last draw holds no reader for this attach";

type Stopped<'s> = &'s dyn Fn() -> bool;
type Opener = Box<dyn Fn(Stopped<'_>) -> Result<Box<dyn PhysicalClock>, String>>;
type Ticks = Box<dyn Fn() -> Option<u64>>;
type Late = Box<dyn Fn() -> bool>;
/// The bounds a run's owner ran under, then the product's own for the attached device.
type Compared = (serde_json::Value, serde_json::Value);

fn monotonic_ns() -> Option<u64> {
    crate::storage::os::clock_ticks(libc::CLOCK_MONOTONIC)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Provider {
    Scripted,
    Segment,
}

impl Provider {
    pub(crate) fn named(var: &dyn Fn(&str) -> Option<OsString>) -> Result<Self, String> {
        let word = Reader(var).set(VARIABLE)?;
        match binding::clock_segment(word.as_deref()) {
            Some(true) => Ok(Self::Segment),
            Some(false) => Ok(Self::Scripted),
            None => {
                let word = word.unwrap_or_default();
                Err(Reader::refused(VARIABLE, &word, binding::CLOCK_WORDS))
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Note {
    pub(crate) wait_us: Option<u64>,
    pub(crate) label: Option<&'static str>,
}

pub(crate) struct Clocks {
    open: Option<Opener>,
    ticks: Ticks,
    late: Late,
    readers: RefCell<VecDeque<(Box<dyn PhysicalClock>, u64)>>,
    standing: Cell<Option<u64>>,
    notes: RefCell<Vec<Note>>,
    said: RefCell<Option<Result<(), String>>>,
    selected: Cell<Option<bool>>,
    compared: RefCell<Option<Compared>>,
    /// The plan's grant for the rates stated of the run's volume, under which each attach is bounded and judged.
    rated: Option<binding::Rated>,
}

impl Clocks {
    pub(crate) fn scripted() -> Self {
        Self::of(None, Box::new(monotonic_ns))
    }

    pub(crate) fn over(open: Opener, ticks: Ticks) -> Self {
        Self::of(Some(open), ticks)
    }

    fn of(open: Option<Opener>, ticks: Ticks) -> Self {
        Self {
            open,
            ticks,
            late: Box::new(|| false),
            readers: RefCell::new(VecDeque::new()),
            standing: Cell::new(None),
            notes: RefCell::new(Vec::new()),
            said: RefCell::new(None),
            selected: Cell::new(None),
            compared: RefCell::new(None),
            rated: None,
        }
    }

    pub(crate) fn under(provider: Provider, late: Late) -> Self {
        match provider {
            Provider::Scripted => Self::scripted(),
            Provider::Segment => {
                Self::over(Box::new(binding::segment), Box::new(monotonic_ns)).until(late)
            }
        }
    }

    pub(crate) fn until(self, late: Late) -> Self {
        Self { late, ..self }
    }

    pub(crate) fn rated(self, rated: Option<binding::Rated>) -> Self {
        Self { rated, ..self }
    }

    pub(crate) fn shipped(&self) -> bool {
        self.open.is_some()
    }

    /// When `self.open` is `None`, `ahead` returns `Ok(())` immediately. For a shipped provider, `ahead` opens one reader and checks the trust of its first reading.
    ///
    /// # Errors
    ///
    /// `ahead` propagates the opener's error unchanged. For `Trust::Untrusted(cause)`, it returns `cause` formatted with `Debug`.
    pub(crate) fn ahead(&self) -> Result<(), String> {
        let Some(open) = &self.open else {
            return Ok(());
        };
        let mut clock = open(&*self.late)?;
        match clock.read().trust {
            crate::storage::Trust::Trusted => Ok(()),
            crate::storage::Trust::Untrusted(cause) => Err(format!("{cause:?}")),
        }
    }

    pub(crate) fn draw(&self, opens: usize) -> Result<(), Cut> {
        let mut readers = self.readers.borrow_mut();
        readers.clear();
        let Some(open) = &self.open else {
            return Ok(());
        };
        for _ in 0..opens.saturating_mul(2) {
            if (self.late)() {
                return Err(Cut::new("limit"));
            }
            let ahead = (self.ticks)();
            let opened = open(&*self.late);
            let mut clock = opened.map_err(|why| Cut::new(format!("clock-provider: {why}")))?;
            let _ = clock.read();
            let waited = ahead.zip((self.ticks)());
            let waited = waited.and_then(|(ahead, behind)| behind.checked_sub(ahead));
            let wait_us = waited.ok_or_else(|| Cut::new("clock"))? / 1_000;
            readers.push_back((clock, wait_us));
        }
        match (self.late)() {
            true => Err(Cut::new("limit")),
            false => Ok(()),
        }
    }

    pub(crate) fn noted(&self, label: Option<&'static str>) {
        let wait_us = self.standing.take().filter(|_| label.is_some());
        self.notes.borrow_mut().push(Note { wait_us, label });
    }

    pub(crate) fn read<D: Disk>(&self, volume: &RigVolume<'_, '_, D>, closed: bool) {
        if !self.shipped() {
            return;
        }
        let read = binding::clock_said(&volume.report().clock);
        if read.is_ok() && !closed {
            return;
        }
        let mut said = self.said.borrow_mut();
        *said = match said.take() {
            Some(Err(first)) => Some(Err(first)),
            _ => Some(read),
        };
    }

    pub(crate) fn refused<D: Disk>(&self, volume: &RigVolume<'_, '_, D>) {
        let cause = binding::warm_clock(volume).filter(|_| self.shipped());
        let mut said = self.said.borrow_mut();
        if let (Some(cause), None | Some(Ok(()))) = (cause, &*said) {
            *said = Some(Err(cause));
        }
    }

    pub(crate) fn word(&self) -> &'static str {
        match (self.shipped(), &*self.said.borrow()) {
            (false, _) => "scripted",
            (true, Some(Ok(()))) => "segment",
            (true, _) => "segment-untrusted",
        }
    }

    pub(crate) fn cause(&self) -> Option<String> {
        match (self.shipped(), &*self.said.borrow()) {
            (false, _) | (true, Some(Ok(()))) => None,
            (true, Some(Err(cause))) => Some(cause.clone()),
            (true, None) => Some("unread".to_owned()),
        }
    }

    pub(crate) fn selected(&self) -> Option<bool> {
        self.selected.get()
    }

    /// The objects of the run's last attach, or of the first attach whose two objects differ.
    pub(crate) fn compared(&self) -> Option<Compared> {
        self.compared.borrow().clone()
    }

    pub(crate) fn notes(&self) -> Vec<Note> {
        self.notes.borrow().clone()
    }

    pub(crate) fn contracted(&self, mut storage: Storage<TestPlatform>) -> Storage<TestPlatform> {
        if self.shipped() {
            storage.clock = binding::CLOCK;
            storage.platform.ticks(&[(self.ticks)()]);
        }
        storage
    }
}

pub(crate) struct Clocked<'c, 'r, R> {
    rig: &'r mut R,
    clocks: &'c Clocks,
    now_us: u64,
}

impl<'c, 'r, R> Clocked<'c, 'r, R> {
    pub(crate) fn over(rig: &'r mut R, clocks: &'c Clocks) -> Self {
        Self {
            rig,
            clocks,
            now_us: 0,
        }
    }

    #[cfg(test)]
    pub(crate) fn rig(&mut self) -> &mut R {
        self.rig
    }
}

impl<'a, R: CellRig<'a>> Rig<'a> for Clocked<'_, '_, R> {
    type Disk = R::Disk;

    const PATIENCE: Patience = R::PATIENCE;

    #[cfg(test)]
    fn attach<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> RigVolume<'s, 'a, Self::Disk> {
        self.try_attach(storage, authority).expect("attach")
    }

    fn step(&mut self, volume: &mut RigVolume<'_, 'a, Self::Disk>, out: &mut Vec<ReadEvent<'a>>) {
        if !self.clocks.shipped() {
            return self.rig.step(volume, out);
        }
        let ticks = (self.clocks.ticks)();
        volume.storage().platform.ticks(&[ticks]);
        self.now_us = ticks.map_or(self.now_us, |ticks| self.now_us.max(ticks / 1_000));
        self.rig.step_at(volume, out, self.now_us);
    }

    fn read_failure(&self) -> Option<String> {
        self.rig.read_failure()
    }

    #[cfg(test)]
    fn fault(&mut self, volume: RigVolume<'_, 'a, Self::Disk>, captured: Captured) {
        self.rig.fault(volume, captured);
    }

    #[cfg(test)]
    fn close(&mut self, volume: RigVolume<'_, 'a, Self::Disk>) {
        self.rig.close(volume);
    }
}

impl<'a, R: CellRig<'a>> CellRig<'a> for Clocked<'_, '_, R> {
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
        self.rig.planner()
    }

    fn authority(&mut self) -> Result<ServingAuthority, Refused> {
        self.rig.authority()
    }

    fn records(&mut self) -> Option<&mut binding::Records> {
        self.rig.records()
    }

    fn try_attach<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> Result<RigVolume<'s, 'a, Self::Disk>, Refused> {
        let mut volume = match self.clocks.shipped() {
            false => self.rig.try_attach(storage, authority)?,
            true => {
                let drawn = self.clocks.readers.borrow_mut().pop_front();
                let (clock, wait_us) = drawn.ok_or_else(|| Refused {
                    reason: Some(UNDRAWN.to_owned()),
                    ..Refused::new("clock-provider")
                })?;
                let volume = self.rig.try_attach_under(storage, authority, clock)?;
                self.clocks.standing.set(Some(wait_us));
                volume
            }
        };
        let depth = self.rig.planner().table_depth;
        let (rated, arena) = (self.clocks.rated.as_ref(), self.rig.arena());
        if let Some(rated) = rated {
            binding::rebounded(&mut volume, rated);
        }
        let mut compared = self.clocks.compared.borrow_mut();
        if (compared.as_ref()).is_none_or(|(ran, product)| ran == product) {
            *compared = binding::compared(&mut volume, arena, rated);
        }
        drop(compared);
        let attached = Dry::attached(&mut volume);
        let admitted = binding::shape_admitted(storage, arena, &attached, depth, rated);
        let earlier = self.clocks.selected.get().unwrap_or(true);
        self.clocks
            .selected
            .set(admitted.map(|admitted| admitted && earlier));
        Ok(volume)
    }

    fn device_dir(&self) -> Result<super::owner::AdmittedDevice<'_>, Refused> {
        self.rig.device_dir()
    }

    fn driver(&mut self) -> Result<Self::Disk, Refused> {
        self.rig.driver()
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

    fn refusing(&mut self, volume: &RigVolume<'_, 'a, Self::Disk>) {
        self.clocks.refused(volume);
        self.rig.refusing(volume);
    }

    fn contracted(&self, storage: Storage<TestPlatform>) -> Storage<TestPlatform> {
        self.rig.contracted(self.clocks.contracted(storage))
    }

    fn try_attach_under<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
        clock: Box<dyn PhysicalClock>,
    ) -> Result<RigVolume<'s, 'a, Self::Disk>, Refused> {
        self.rig.try_attach_under(storage, authority, clock)
    }

    fn step_at(
        &mut self,
        volume: &mut RigVolume<'_, 'a, Self::Disk>,
        out: &mut Vec<ReadEvent<'a>>,
        now_us: u64,
    ) {
        self.rig.step_at(volume, out, now_us);
    }
}
