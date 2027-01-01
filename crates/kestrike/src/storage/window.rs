//! Headroom forms the kept run by evicting residents from one window.

use std::sync::atomic::Ordering;

use super::evict::{Victim, room_beside};
use super::extent::PARTS;
use super::held::{DIRECT_UNITS, Held};
use super::owner::Pool;
use super::place::{PlaceLists, REGION_UNITS};
use super::runs::Ahead;
use super::slot::Record;
use super::tables::{SlotState, Tables};
use super::word::{self, ABANDONED, RESERVED, STATE, VISITED, WRITE_MARKS};

const SPAN: usize = 2 * DIRECT_UNITS as usize;

pub(crate) const PASS: usize = 512;

pub(super) const ROUND: u32 = 4;

pub(super) const REST_CALLS: u32 = 12;

const LISTED: u32 = 2 * REGION_UNITS as u32;

const _: () = assert!(SPAN + DIRECT_UNITS as usize - 1 <= REGION_UNITS as usize);

const UNNAMED: u8 = u8::MAX;

const FIXED: u8 = u8::MAX - 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stepped {
    Passing,
    /// The window ended with its run made or on its way, and the demand decides on the next one.
    Ended,
    Named,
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

/// The youngest victim's step, the count of the victims, those of them that were read, and the position.
type Cost = (u64, u32, u32, usize);

/// What one hold of the pool gate reads of a window: its free units, and by their class the holders that can go, those
/// that are going, those that were read, and the step of each that a yielding window gives up.
struct Found {
    free: u128,
    evictable: u128,
    in_flight: u128,
    read: u128,
    young: [u64; SPAN],
}

#[derive(Debug, Clone, Copy, Default)]
struct Holder {
    slot: u32,
    incarnation: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Standing {
    Evictable,
    /// The object is on its way out, evicted or removed by a client, and nothing holds it: its units come back.
    InFlight,
    /// The units stay, or another object has them.
    Held,
}

fn standing(current: u64, incarnation: u32) -> Standing {
    let resident = current & STATE == SlotState::Resident.bits();
    let leaves =
        current & STATE == SlotState::Retired.bits() || (resident && current & ABANDONED != 0);
    // The units of a failed write stay taken (FAILED-PLACE-KEPT).
    if word::incarnation(current) != incarnation || current & (RESERVED | WRITE_MARKS) != 0 {
        Standing::Held
    } else if leaves && word::unheld(current) {
        Standing::InFlight
    } else if resident && !leaves && word::refs(current) == 1 {
        Standing::Evictable
    } else {
        Standing::Held
    }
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
    /// The first unit of the chosen place in the span, and the units of it that each holder has.
    at: usize,
    met: [u8; SPAN],
    /// The places of this span that were chosen and then lost a unit. The search leaves them out until a window opens
    /// over other units.
    failed: u128,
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
    names: bool,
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
            at: 0,
            met: [0; SPAN],
            failed: 0,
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
            names: false,
            ahead: Ahead::none(),
        }
    }

    pub(super) fn begun(&self) -> bool {
        self.phase == Phase::Commit && self.begun
    }

    pub(super) fn chosen(&self) -> bool {
        matches!(self.phase, Phase::Commit | Phase::Wait)
    }

    pub(super) fn names_runs(&mut self, names: bool) {
        self.names = names;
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
        if (self.start, self.len) != (start, len) {
            self.failed = 0;
        }
        (self.start, self.len) = (start, len);
        self.origin = (0, 0);
        self.begun = false;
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
                Standing::InFlight => in_flight |= 1 << index,
                Standing::Held => {}
            }
            if current & VISITED != 0 {
                read |= 1 << index;
            }
        }
        self.spared |= spared;
        let (ahead, wide) = (self.goes, self.units as usize);
        let found = Found {
            free,
            evictable,
            in_flight,
            read,
            young,
        };
        let best = self.cheapest(&found);
        let Some((cost, holders)) = best else {
            self.pass_over(tables, records.len());
            return;
        };
        (self.chosen, self.victims, self.tried) = (holders, holders & evictable, 0);
        (self.at, self.met) = (cost.3, [0; SPAN]);
        for class in &self.class[self.at..self.at + wide] {
            if let Some(met) = self.met.get_mut(usize::from(*class)) {
                *met += 1;
            }
        }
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

    /// The position of `units` adjoining units whose holders cost least to let go, with that cost and those holders:
    /// first the youngest holder, then the count of victims, then those of them that were read, then the place. `None`
    /// where each position covers a unit whose holder stays.
    ///
    /// One look at each unit: a position differs from the one below it by the unit it gains and the unit it leaves.
    fn cheapest(&self, found: &Found) -> Option<(Cost, u128)> {
        let wide = self.units as usize;
        let goes = found.evictable | found.in_flight;
        let covers =
            |unit: usize| (found.free >> unit & 1 == 0).then_some(usize::from(self.class[unit]));
        let mut best: Option<(Cost, u128)> = None;
        // The adjoining units up to `unit` that are free or go with their holder, counted to `wide`, and the holders that
        // cover one of the last `wide`. A holder's units adjoin, so it leaves with the last of them.
        let (mut open, mut holders) = (0, 0u128);
        for unit in 0..self.len as usize {
            let gained = covers(unit);
            if gained.is_some_and(|class| class >= SPAN || goes >> class & 1 == 0) {
                (open, holders) = (0, 0);
                continue;
            }
            holders |= gained.map_or(0, |class| 1 << class);
            if open < wide {
                open += 1;
            } else if let left @ Some(class) = covers(unit - wide)
                && covers(unit - wide + 1) != left
            {
                holders &= !(1 << class);
            }
            if open < wide
                || (self.goes && holders == 0)
                || self.failed >> (unit + 1 - wide) & 1 == 1
            {
                continue;
            }
            let victims = holders & found.evictable;
            let youngest = match self.yielding {
                true => (0..self.count)
                    .filter(|index| victims >> index & 1 == 1)
                    .map(|index| found.young[index])
                    .max()
                    .unwrap_or(0),
                false => 0,
            };
            let cost = (
                youngest,
                victims.count_ones(),
                (victims & found.read).count_ones(),
                unit + 1 - wide,
            );
            if best.is_none_or(|(least, _)| cost < least) {
                best = Some((cost, holders));
            }
        }
        best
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

    fn name(&mut self, tables: &mut Tables<'_>, live: &Pool) -> (Stepped, Option<(Victim, u32)>) {
        let holder = self.holders[self.nearest() as usize];
        let slot = holder.slot as usize;
        let units = tables.held_units(slot);
        let room = room_beside(live.image.retired_limit, tables.domain.retired_units);
        if room.is_none_or(|room| u64::from(units) > room) {
            return (Stepped::Allowance, None);
        }
        self.begun = true;
        let victim = Victim::read(live, slot, holder.incarnation);
        (Stepped::Named, Some((victim, units)))
    }

    /// One look at the chosen place: its victims that are still to go, and whether a holder of it is out. `None` once
    /// the place cannot come free: a unit of it is not free, and its holder is neither a victim nor out.
    ///
    /// A holder's units are not free while it stands, so the free units and those of the holders that go add up to the
    /// place where they cover it, and there alone.
    fn stands(&self, tables: &mut Tables<'_>, live: &Pool) -> Option<(u128, bool)> {
        let free = (tables.extents()).free_in(self.start + self.at as u64, self.units);
        let (mut covered, mut victims, mut out) = (free.count_ones(), 0, false);
        let mut holders = self.chosen;
        while holders != 0 {
            let index = holders.trailing_zeros() as usize;
            holders &= holders - 1;
            let holder = self.holders[index];
            let current = live.records()[holder.slot as usize]
                .ident
                .load(Ordering::Relaxed);
            match standing(current, holder.incarnation) {
                Standing::Evictable => victims |= 1 << index,
                Standing::InFlight => out = true,
                Standing::Held => continue,
            }
            covered += u32::from(self.met[index]);
        }
        (covered == self.units).then_some((victims, out))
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
                // A window that ends returns, so the next one opens behind a reading of the demand.
                Phase::Commit | Phase::Wait => {
                    let Some((victims, out)) = self.stands(tables, live) else {
                        self.failed |= 1 << self.at;
                        self.end();
                        return (Stepped::Passing, scanned, None);
                    };
                    self.victims = victims;
                    if victims != 0 {
                        let (stepped, named) = self.name(tables, live);
                        return (stepped, scanned, named);
                    }
                    self.phase = Phase::Wait;
                    let tail = live.suffix_tail.load(Ordering::Acquire);
                    let counts = (self.goes || self.names || self.ahead.lacks() > 0) && tail > 0;
                    if out && !counts {
                        return (Stepped::Waiting, scanned, None);
                    }
                    // A run with no holder out is free already, and counts as none on its way.
                    if out {
                        self.ahead.named(tail);
                    }
                    self.end();
                    // A place that names no holder was free when the window chose it. The index of a volume of several parts can have dropped such a run, and another window would choose it again.
                    let more = match counts {
                        true => self.ahead.lacks() > 0,
                        false => self.chosen != 0,
                    };
                    let stepped = if more {
                        Stepped::Ended
                    } else {
                        Stepped::Waiting
                    };
                    return (stepped, scanned, None);
                }
                Phase::Rest => {
                    self.rested();
                    return (Stepped::Resting, scanned, None);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::ops::Range;

    use super::super::seeded::SplitMix64;
    use super::super::word::{
        ABANDONED, ANCHORED, EVICTED, REF, RETIRED, SlotState, VISITED, WRITE_FAILED,
    };
    use super::{Cost, FIXED, Found, SPAN, Standing, UNNAMED, Window, standing};

    /// A resident goes for a window where its anchor alone counts. An object on its way out, its removal parked or
    /// recorded, comes back where its anchor counts at the most, whether the policy marks it as evicted or not. A lease
    /// keeps either one, and a failed write keeps its units for good.
    #[test]
    fn a_holder_of_a_place_goes_or_comes_back_only_where_no_lease_and_no_failed_write_keeps_it() {
        use Standing::{Evictable, Held, InFlight};
        let [free, filling, resident, retired] = [
            SlotState::Free,
            SlotState::Filling,
            SlotState::Resident,
            SlotState::Retired,
        ]
        .map(|state| 7 | state.bits());
        let parked = resident | ABANDONED | ANCHORED;
        let recorded = retired | ABANDONED | RETIRED;
        let rows = [
            (resident | REF, Evictable),
            (resident | REF | VISITED, Evictable),
            (resident | (2 * REF), Held),
            (free, Held),
            (filling | REF, Held),
            (parked | REF, InFlight),
            (parked | (2 * REF), Held),
            (recorded | ANCHORED | REF, InFlight),
            (recorded | ANCHORED | EVICTED | REF, InFlight),
            (recorded | ANCHORED | (2 * REF), Held),
            (recorded | ANCHORED | EVICTED | (2 * REF), Held),
            (recorded, InFlight),
            (recorded | EVICTED, InFlight),
            (recorded | REF, Held),
            (recorded | EVICTED | REF, Held),
            (recorded | WRITE_FAILED, Held),
        ];
        let read = rows.map(|(word, _)| (word, standing(word, 7)));
        assert_eq!(read, rows);
        assert!(
            rows.iter().all(|(word, _)| standing(*word, 8) == Held),
            "a later object of the slot"
        );
    }

    /// What the case laid over a run of units.
    #[derive(Clone, Copy, PartialEq)]
    enum Laid {
        Free,
        /// A unit whose holder stays, or that no slot holds.
        Stays,
        /// The holder of this class goes: with `true` it is a victim, read or not, of this step.
        Goes(usize, bool, bool, u64),
    }

    /// The least cost over every position, each judged by the extents that it meets, and the holders it frees.
    fn judged(window: &Window, laid: &[(Range<usize>, Laid)]) -> Option<(Cost, u128)> {
        let wide = window.units as usize;
        let position = |at: usize| {
            let met = (laid.iter())
                .filter(|(units, _)| units.start < at + wide && at < units.end)
                .map(|(_, what)| *what);
            let (mut cost, mut holders) = ((0, 0, 0, at), 0u128);
            for what in met {
                match what {
                    Laid::Free => {}
                    Laid::Stays => return None,
                    Laid::Goes(class, victim, read, step) => {
                        holders |= 1 << class;
                        if victim {
                            cost.0 = step.max(cost.0);
                            (cost.1, cost.2) = (cost.1 + 1, cost.2 + u32::from(read));
                        }
                    }
                }
            }
            (!window.goes || holders != 0).then_some((cost, holders))
        };
        (0..=window.len as usize - wide)
            .filter_map(position)
            .min_by_key(|(cost, _)| *cost)
    }

    /// 40,000 drawn windows of up to 126 units, of free runs and of extents of 1 to 63 units that stay, are going or can
    /// go. The window's one pass over its units answers as a look at each position by the extents that the case laid. The
    /// form that keeps a holder past its last unit, that drops it ahead of that, that carries a count over a unit that
    /// stays, that ends one position short, or that takes the later of two equal places answers otherwise.
    #[test]
    fn one_pass_over_a_window_finds_the_position_that_a_look_at_each_position_finds() {
        let mut draw = SplitMix64::new(0x5EED);
        let mut below = |most: usize| (draw.next_u64() % most as u64) as usize;
        let mut places = [0; 2];
        for n in 0..40_000 {
            let mut window = Window::idle();
            let len = 1 + below(SPAN);
            (window.len, window.units) = (len as u32, 1 + below(len.min(63)) as u32);
            (window.goes, window.yielding) = (below(4) == 0, below(2) == 0);
            let mut found = Found {
                free: 0,
                evictable: 0,
                in_flight: 0,
                read: 0,
                young: [0; SPAN],
            };
            let (mut laid, mut at) = (Vec::new(), 0);
            while at < len {
                let most = [2, 8, 63][below(3)];
                let units = at..(at + 1 + below(most)).min(len);
                at = units.end;
                let class = window.count;
                let what = match below(16) {
                    0..4 => Laid::Free,
                    4 | 5 => Laid::Stays,
                    kind => {
                        let step = if window.yielding { below(4) as u64 } else { 0 };
                        Laid::Goes(class, kind < 13, below(2) == 0, step)
                    }
                };
                let bits = units.clone().fold(0, |bits, unit| bits | 1u128 << unit);
                let mut named = class as u8;
                match what {
                    Laid::Free => found.free |= bits,
                    Laid::Stays if below(2) == 0 => named = [FIXED, UNNAMED][below(2)],
                    Laid::Stays => window.count += 1,
                    Laid::Goes(_, victim, read, step) => {
                        window.count += 1;
                        match victim {
                            true => {
                                (found.evictable, found.young[class]) =
                                    (found.evictable | 1 << class, step)
                            }
                            false => found.in_flight |= 1 << class,
                        }
                        found.read |= u128::from(read) << class;
                    }
                }
                window.class[units.clone()].fill(named);
                laid.push((units, what));
            }
            let expected = judged(&window, &laid);
            places[usize::from(expected.is_some())] += 1;
            assert_eq!(
                window.cheapest(&found),
                expected,
                "window {n}: {len} units for {} of them",
                window.units
            );
        }
        assert!(
            places.iter().all(|seen| *seen > 3_000),
            "premise: {places:?} without a position and with one"
        );
    }
}
