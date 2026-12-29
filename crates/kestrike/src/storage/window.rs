//! Headroom forms the kept run by evicting residents from one window.
//!
//! MOVE: a window whose storage's caller asked it to move ([`Window::moves`]), and no other window, leaves in place
//! a victim whose word holds `VISITED`, the mark of a read, lists it as a [`Mover`] with the units of the position
//! the window makes its run in, and ends the step [`Stepped::Moving`]. The caller copies the object: it reads it,
//! writes it to a new extent clear of that position and publishes that as the key's replacement, which retires the
//! listed incarnation, and the window then waits for the units as it waits for a victim's. The window lists a
//! holder once: a holder that still stands evictable at the window's next step is its victim, read or not, so a
//! caller that copies nothing gets the eviction one step later, and a window lists no holder while [`MOVERS`]
//! stand untaken. The caller's copy is no part of this module. A copy inside the position is a new resident
//! there, which the window that listed it does not hold, so the caller gives such a reservation back and copies
//! nothing.

use std::sync::atomic::Ordering;

use super::evict::{Victim, room_beside};
use super::extent::PARTS;
use super::held::{DIRECT_UNITS, Held};
use super::owner::Pool;
use super::place::{PlaceLists, REGION_UNITS};
use super::runs::Ahead;
use super::slot::Record;
use super::tables::{SlotState, Tables};
use super::word::{self, ABANDONED, EVICTED, RESERVED, STATE, VISITED, WRITE_MARKS};

const SPAN: usize = 2 * DIRECT_UNITS as usize;

pub(crate) const PASS: usize = 512;

pub(super) const ROUND: u32 = 4;

pub(super) const REST_CALLS: u32 = 12;

const LISTED: u32 = 2 * REGION_UNITS as u32;

const _: () = assert!(SPAN + DIRECT_UNITS as usize - 1 <= REGION_UNITS as usize);

const UNNAMED: u8 = u8::MAX;

const FIXED: u8 = u8::MAX - 1;

/// The movers a window lists at most while its caller has taken none (MOVE).
pub(crate) const MOVERS: usize = 8;

/// A read resident a window left to its caller's copy (MOVE): the slot and incarnation the window read, the
/// fingerprint of its key, the units of its extent, and the window's position, its first unit and the unit behind
/// its last, which the copy's extent stands clear of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mover {
    pub slot: u32,
    pub incarnation: u32,
    pub fingerprint: u64,
    pub units: u32,
    pub position: (u64, u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stepped {
    Passing,
    Named,
    /// The step listed a mover and took no victim (MOVE).
    Moving,
    Waiting,
    Allowance,
    Resting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Idle,
    Pass,
    Commit,
    Wait,
    Rest,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Passed {
    Paused,
    Whole,
    Refused,
}

#[derive(Debug, Clone, Copy, Default)]
struct Holder {
    slot: u32,
    incarnation: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Standing {
    Evictable,
    InFlight,
    Held,
    Gone,
}

fn standing(current: u64, incarnation: u32) -> Standing {
    if word::incarnation(current) != incarnation {
        return Standing::Gone;
    }
    let resident = current & STATE == SlotState::Resident.bits();
    if current & STATE == SlotState::Retired.bits() || (resident && current & ABANDONED != 0) {
        Standing::InFlight
    } else if resident && current & (RESERVED | WRITE_MARKS) == 0 && word::refs(current) == 1 {
        Standing::Evictable
    } else if resident || current & STATE == SlotState::Filling.bits() {
        Standing::Held
    } else {
        Standing::Gone
    }
}

fn returns(current: u64) -> bool {
    current & STATE != SlotState::Retired.bits() || current & EVICTED != 0
}

#[derive(Debug)]
pub(super) struct Window {
    phase: Phase,
    units: u32,
    start: u64,
    len: u32,
    cursor: usize,
    paused: u32,
    listed: u32,
    class: [u8; SPAN],
    holders: [Holder; SPAN],
    count: usize,
    payload: u64,
    victims: u128,
    chosen: u128,
    tried: u32,
    rotor: u64,
    turn: u32,
    part: Option<u32>,
    places: [u64; PARTS as usize],
    opened: Option<u64>,
    rest: u32,
    origin: (u32, u32),
    spared: bool,
    yielding: bool,
    begun: bool,
    barren: u64,
    goes: bool,
    /// The first unit of the chosen position, counted from the span's start.
    at: u32,
    /// The holders of the chosen position that the window listed as movers.
    offered: u128,
    moves: bool,
    movers: [Mover; MOVERS],
    moving: usize,
    pub(super) ahead: Ahead,
}

impl Window {
    pub(super) const fn idle() -> Self {
        Self {
            phase: Phase::Idle,
            units: 0,
            start: 0,
            len: 0,
            cursor: 0,
            paused: 0,
            listed: 0,
            class: [UNNAMED; SPAN],
            holders: [Holder {
                slot: 0,
                incarnation: 0,
            }; SPAN],
            count: 0,
            payload: 0,
            victims: 0,
            chosen: 0,
            tried: 0,
            rotor: 0,
            turn: 0,
            part: None,
            places: [0; PARTS as usize],
            opened: None,
            rest: 0,
            origin: (0, 0),
            spared: false,
            yielding: false,
            begun: false,
            barren: 0,
            goes: false,
            at: 0,
            offered: 0,
            moves: false,
            movers: [Mover {
                slot: 0,
                incarnation: 0,
                fingerprint: 0,
                units: 0,
                position: (0, 0),
            }; MOVERS],
            moving: 0,
            ahead: Ahead::none(),
        }
    }

    /// Whether the window lists read residents as movers (MOVE). A window lists none until a caller asks.
    pub(super) fn moves(&mut self, on: bool) {
        self.moves = on;
    }

    /// The mover the window listed first among those its caller has not taken.
    pub(super) fn take_mover(&mut self) -> Option<Mover> {
        if self.moving == 0 {
            return None;
        }
        let first = self.movers[0];
        self.movers.copy_within(1..self.moving, 0);
        self.moving -= 1;
        Some(first)
    }

    pub(super) fn begun(&self) -> bool {
        self.phase == Phase::Commit && self.begun
    }

    pub(super) fn chosen(&self) -> bool {
        matches!(self.phase, Phase::Commit | Phase::Wait)
    }

    pub(super) fn resting(&self) -> bool {
        self.phase == Phase::Rest
    }

    pub(super) fn rested(&mut self) {
        self.rest = self.rest.saturating_sub(1);
        if self.rest == 0 {
            self.end();
        }
    }

    pub(super) fn end(&mut self) {
        self.phase = Phase::Idle;
        self.tried = 0;
        (self.spared, self.yielding) = (false, false);
    }

    pub(super) fn leave(&mut self) {
        if self.phase == Phase::Commit {
            self.end();
        }
    }

    pub(super) fn refuse(&mut self) {
        self.victims = 0;
        self.chosen = 0;
        self.rest();
    }
}

/// The span of a window that makes a kept run of `wide` units beside the free run of `run` units at `at`: its first unit and its length. `low..high` is the part that holds the run and at least `wide` units. The span holds every position of `wide` units that takes a unit of the run's first `wide` units and lies inside the part, so the run the window makes joins no unit across a part's edge.
pub(super) fn span_around(at: u64, run: u64, wide: u64, (low, high): (u64, u64)) -> (u64, u32) {
    let run = run.min(wide);
    let start = (at + run).saturating_sub(wide).max(low);
    let last = at.min(high - wide);
    (start, (last + wide - start) as u32)
}

/// The first unit of the rotor's next span of `wide` units: `rotor`, or `high`, the end of the rotor's part and the first unit of the next, where the span at `rotor` would cross it.
pub(super) fn rotor_span(rotor: u64, wide: u64, high: u64) -> u64 {
    if rotor + wide > high { high } else { rotor }
}

impl Window {
    fn span(&mut self, start: u64, len: u32) {
        (self.start, self.len) = (start, len);
        self.origin = (0, 0);
        self.begun = false;
        self.offered = 0;
        self.class = [UNNAMED; SPAN];
        (self.count, self.cursor, self.listed) = (0, 0, 0);
        self.phase = Phase::Pass;
    }

    fn rest(&mut self) {
        self.phase = Phase::Rest;
        self.tried = 0;
        (self.spared, self.yielding) = (false, false);
        self.rest = REST_CALLS;
        self.barren = 0;
    }

    fn open(&mut self, tables: &mut Tables<'_>, slots: usize, units: u32, again: bool) {
        let mut extents = tables.extents();
        let payload = extents.payload_units();
        let wide = u64::from(units);
        (self.units, self.payload, self.tried) = (units, payload, 0);
        if units == 0 || units > DIRECT_UNITS || wide > payload || slots == 0 {
            self.rest();
            return;
        }
        self.goes = self.ahead.lacks() > 0;
        if self.goes {
            (self.part, self.opened) = (None, None);
            self.forward(tables);
            return;
        }
        let Some(turned) = extents.turn_part(self.turn as usize) else {
            let (at, run) = extents.longest_run_at().unwrap_or((0, 0));
            self.part = None;
            self.opened = None;
            self.beside((at, run), wide, extents.part_of(at));
            return;
        };
        let part = match self.part {
            Some(part) if again => part,
            _ => turned as u32,
        };
        let (range, longest) = extents.part_longest(u64::from(part));
        let opened = self.opened.filter(|_| again && self.part == Some(part));
        (self.part, self.turn) = (Some(part), part + 1);
        if let Some((at, run)) = longest
            && run > 1
        {
            self.opened = None;
            self.beside((at, run), wide, range);
            return;
        }
        let start = match opened {
            Some(start) => start,
            None => self.place(part, wide, range),
        };
        self.opened = Some(start);
        self.span(start, units);
    }

    fn place(&mut self, part: u32, wide: u64, (low, high): (u64, u64)) -> u64 {
        let place = &mut self.places[part as usize];
        if *place < low || *place + wide > high {
            *place = low;
        }
        let start = *place;
        *place = start + wide;
        start
    }

    fn beside(&mut self, (at, run): (u64, u64), wide: u64, part: (u64, u64)) {
        let (start, len) = span_around(at, run, wide, part);
        self.span(start, len);
        let low = (at - start) as u32;
        self.origin = (low, low + run.min(wide) as u32);
    }

    fn forward(&mut self, tables: &mut Tables<'_>) {
        let wide = u64::from(self.units);
        if self.rotor.saturating_add(wide) > self.payload {
            self.rotor = 0;
        }
        let extents = tables.extents();
        let mut start = rotor_span(self.rotor, wide, extents.part_of(self.rotor).1);
        if start + wide > self.payload {
            start = 0;
        }
        let high = extents.part_of(start).1;
        let len = (2 * wide - 1).min(high - start) as u32;
        self.rotor = start + wide;
        self.span(start, len);
    }

    fn pass_over(&mut self, tables: &mut Tables<'_>, slots: usize) {
        self.tried += 1;
        if self.goes {
            self.barren += u64::from(self.units);
            if self.barren >= self.payload {
                self.rest();
                return;
            }
            self.yielding |= self.spared && self.tried >= ROUND;
            self.forward(tables);
            return;
        }
        if self.tried >= ROUND {
            if self.spared && !self.yielding {
                (self.spared, self.yielding) = (false, true);
                self.open(tables, slots, self.units, true);
                return;
            }
            self.rest();
            return;
        }
        let wide = u64::from(self.units);
        if let Some(part) = self.part {
            let range = tables.extents().part_of(self.start);
            let start = self.place(part, wide, range);
            self.span(start, self.units);
            return;
        }
        if self.rotor.saturating_add(wide) > self.payload {
            self.rotor = 0;
        }
        let high = tables.extents().part_of(self.rotor).1;
        let start = rotor_span(self.rotor, wide, high);
        self.rotor = start + wide;
        self.span(start, self.units);
    }

    fn pass(&mut self, live: &Pool, run: usize) -> (usize, Passed) {
        let (records, place) = (live.records(), &live.place);
        let mut read = 0;
        if !place.built() {
            let Some(built) = place.build(records, run) else {
                return (0, Passed::Refused);
            };
            read = built;
            if !place.built() {
                return (read, Passed::Paused);
            }
        }
        let end = self.start + u64::from(self.len);
        let reach = self.start.saturating_sub(u64::from(DIRECT_UNITS) - 1);
        let (first, last) = (PlaceLists::region(reach), PlaceLists::region(end - 1));
        let mut region = first + (self.cursor >> 32);
        let mut member = match self.cursor & (u32::MAX as usize) {
            0 => place.first(region),
            named => {
                let slot = named - 1;
                let current = records[slot].ident.load(Ordering::Relaxed);
                if word::incarnation(current) == self.paused && place.holds(slot, region) {
                    Some(slot)
                } else {
                    self.class = [UNNAMED; SPAN];
                    (self.count, self.listed) = (0, 0);
                    region = first;
                    place.first(first)
                }
            }
        };
        loop {
            let Some(slot) = member else {
                if region >= last {
                    self.order();
                    return (read, Passed::Whole);
                }
                region += 1;
                member = place.first(region);
                continue;
            };
            if self.listed == LISTED {
                return (read, Passed::Refused);
            }
            if read == run {
                self.cursor = (region - first) << 32 | (slot + 1);
                self.paused = word::incarnation(records[slot].ident.load(Ordering::Relaxed));
                return (read, Passed::Paused);
            }
            read += 1;
            self.listed += 1;
            self.sight(slot, &records[slot], end);
            member = place.behind(slot);
        }
    }

    fn sight(&mut self, slot: usize, record: &Record, end: u64) {
        let current = record.ident.load(Ordering::Relaxed);
        let state = current & STATE;
        if state == SlotState::Free.bits() || state == SlotState::Quarantined.bits() {
            return;
        }
        let Some(Held::Direct(extent)) = Held::decode(record.locator()) else {
            return;
        };
        let first = extent.start_unit();
        let low = first.max(self.start);
        let high = (first + u64::from(extent.len_units())).min(end);
        if low >= high {
            return;
        }
        let incarnation = word::incarnation(current);
        let named = matches!(
            standing(current, incarnation),
            Standing::Evictable | Standing::InFlight
        );
        let class = if named && self.count < SPAN {
            self.holders[self.count] = Holder {
                slot: slot as u32,
                incarnation,
            };
            self.count += 1;
            (self.count - 1) as u8
        } else {
            FIXED
        };
        for unit in low..high {
            self.class[(unit - self.start) as usize] = class;
        }
    }

    fn order(&mut self) {
        let count = self.count;
        let mut by_slot: [u8; SPAN] = std::array::from_fn(|index| index as u8);
        by_slot[..count].sort_unstable_by_key(|&index| self.holders[usize::from(index)].slot);
        let mut renamed = [0u8; SPAN];
        let held = self.holders;
        for (index, &was) in by_slot[..count].iter().enumerate() {
            renamed[usize::from(was)] = index as u8;
            self.holders[index] = held[usize::from(was)];
        }
        for class in &mut self.class {
            if usize::from(*class) < SPAN {
                *class = renamed[usize::from(*class)];
            }
        }
    }
}

impl Window {
    fn decide(
        &mut self,
        tables: &mut Tables<'_>,
        live: &Pool,
        (old, barred): (u64, &dyn Fn(u64) -> bool),
    ) {
        let (records, steps) = (live.records(), live.steps());
        let free = tables.extents().free_in(self.start, self.len);
        let (mut evictable, mut in_flight, mut read) = (0u128, 0u128, 0u128);
        let (mut young, mut spared) = ([0u64; SPAN], false);
        for (index, holder) in self.holders[..self.count].iter().enumerate() {
            let slot = holder.slot as usize;
            let record = &records[slot];
            let current = record.ident.load(Ordering::Relaxed);
            let step = steps[slot].load(Ordering::Relaxed);
            match standing(current, holder.incarnation) {
                Standing::Evictable if barred(record.fingerprint()) => {}
                Standing::Evictable if step > old => {
                    if self.yielding {
                        evictable |= 1 << index;
                        young[index] = step;
                    } else {
                        spared = true;
                    }
                }
                Standing::Evictable => evictable |= 1 << index,
                Standing::InFlight if returns(current) => in_flight |= 1 << index,
                Standing::InFlight | Standing::Held | Standing::Gone => {}
            }
            if current & VISITED != 0 {
                read |= 1 << index;
            }
        }
        self.spared |= spared;
        let ahead = self.goes;
        let wide = self.units as usize;
        let mut best: Option<((u64, u32, u32, usize), u128)> = None;
        for position in 0..=self.len as usize - wide {
            let mut holders = 0u128;
            let fixed = (position..position + wide).any(|unit| {
                if free >> unit & 1 == 1 {
                    return false;
                }
                let class = usize::from(self.class[unit]);
                if class >= SPAN || (evictable | in_flight) >> class & 1 == 0 {
                    return true;
                }
                holders |= 1 << class;
                false
            });
            if fixed || (ahead && holders == 0) {
                continue;
            }
            let victims = holders & evictable;
            let youngest = (0..self.count)
                .filter(|index| victims >> index & 1 == 1)
                .map(|index| young[index])
                .max()
                .unwrap_or(0);
            let cost = (
                youngest,
                victims.count_ones(),
                (victims & read).count_ones(),
                position,
            );
            if best.is_none_or(|(least, _)| cost < least) {
                best = Some((cost, holders));
            }
        }
        let Some((cost, holders)) = best else {
            self.pass_over(tables, records.len());
            return;
        };
        (self.chosen, self.victims, self.tried) = (holders, holders & evictable, 0);
        (self.at, self.offered) = (cost.3 as u32, 0);
        if ahead {
            self.rotor = self.start + (cost.3 + wide) as u64;
            self.barren = 0;
        }
        self.phase = if self.victims == 0 {
            Phase::Wait
        } else {
            Phase::Commit
        };
    }

    fn nearest(&self) -> u32 {
        let (low, high) = (self.origin.0 as usize, self.origin.1 as usize);
        let len = self.len as usize;
        let victim = |unit: usize| {
            let class = usize::from(self.class[unit]);
            (class < SPAN && self.victims >> class & 1 == 1).then_some(class as u32)
        };
        (0..len)
            .flat_map(|step| {
                let below = low.checked_sub(step + 1);
                let above = Some(high + step).filter(|&unit| unit < len);
                [below, above]
            })
            .flatten()
            .find_map(victim)
            .unwrap_or_else(|| self.victims.trailing_zeros())
    }

    fn name(
        &mut self,
        tables: &mut Tables<'_>,
        live: &Pool,
    ) -> Option<(Stepped, Option<(Victim, u32)>)> {
        let records = live.records();
        while self.victims != 0 {
            let index = self.nearest();
            let holder = self.holders[index as usize];
            let slot = holder.slot as usize;
            let current = records[slot].ident.load(Ordering::Relaxed);
            match standing(current, holder.incarnation) {
                Standing::Evictable => {
                    let units = tables.held_units(slot);
                    if self.leaves(index, current) {
                        let low = self.start + u64::from(self.at);
                        self.offered |= 1 << index;
                        self.movers[self.moving] = Mover {
                            slot: holder.slot,
                            incarnation: holder.incarnation,
                            fingerprint: records[slot].fingerprint(),
                            units,
                            position: (low, low + u64::from(self.units)),
                        };
                        self.moving += 1;
                        return Some((Stepped::Moving, None));
                    }
                    let room = room_beside(live.image.retired_limit, tables.domain.retired_units);
                    if room.is_none_or(|room| u64::from(units) > room) {
                        return Some((Stepped::Allowance, None));
                    }
                    self.begun = true;
                    let victim = Victim::read(live, slot, holder.incarnation);
                    return Some((Stepped::Named, Some((victim, units))));
                }
                Standing::InFlight | Standing::Gone => self.victims &= !(1 << index),
                Standing::Held => self.victims = 0,
            }
        }
        self.phase = Phase::Wait;
        None
    }

    /// Whether the window lists the evictable holder `index` as a mover in place of naming it its victim (MOVE):
    /// the holder was read, the window has not listed it, and fewer than [`MOVERS`] stand untaken.
    fn leaves(&self, index: u32, current: u64) -> bool {
        self.moves
            && current & VISITED != 0
            && self.offered >> index & 1 == 0
            && self.moving < MOVERS
    }

    fn in_flight(&self, live: &Pool) -> bool {
        let records = live.records();
        self.holders[..self.count]
            .iter()
            .enumerate()
            .any(|(index, holder)| {
                let current = records[holder.slot as usize].ident.load(Ordering::Relaxed);
                self.chosen >> index & 1 == 1
                    && standing(current, holder.incarnation) == Standing::InFlight
            })
    }

    pub(super) fn step(
        &mut self,
        tables: &mut Tables<'_>,
        live: &Pool,
        units: u32,
        steps: usize,
        held: (u64, &dyn Fn(u64) -> bool),
    ) -> (Stepped, usize, Option<(Victim, u32)>) {
        let slots = live.records().len();
        if self.units != units {
            self.end();
        }
        let mut scanned = 0;
        loop {
            match self.phase {
                Phase::Idle => self.open(tables, slots, units, false),
                Phase::Pass => {
                    if self.goes && scanned >= steps {
                        return (Stepped::Passing, scanned, None);
                    }
                    let (read, passed) = self.pass(live, steps - scanned);
                    scanned += read.max(usize::from(self.goes));
                    match passed {
                        Passed::Paused => return (Stepped::Passing, scanned, None),
                        Passed::Whole => self.decide(tables, live, held),
                        Passed::Refused => self.rest(),
                    }
                }
                Phase::Commit => {
                    if let Some((stepped, named)) = self.name(tables, live) {
                        return (stepped, scanned, named);
                    }
                }
                Phase::Wait => {
                    let tail = live.suffix_tail.load(Ordering::Acquire);
                    if (self.goes || self.ahead.lacks() > 0) && tail > 0 {
                        self.ahead.named(tail);
                        self.end();
                        if self.ahead.lacks() == 0 {
                            return (Stepped::Waiting, scanned, None);
                        }
                        continue;
                    }
                    if self.in_flight(live) || scanned == steps {
                        return (Stepped::Waiting, scanned, None);
                    }
                    // A position that names no holder is free already: its window has no victim and no return to wait for, so the step ends with the window. The index of a volume of several parts can have dropped such a run.
                    let free = self.chosen == 0;
                    self.end();
                    if free {
                        return (Stepped::Waiting, scanned, None);
                    }
                }
                Phase::Rest => {
                    self.rested();
                    return (Stepped::Resting, scanned, None);
                }
            }
        }
    }
}
