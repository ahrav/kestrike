//! For place-based eviction, order `4` of [`outside_order`](super::outside_order) selects victims from the lowest-cost window of one full-extent charge. Order `6` selects the hand candidate whose eviction yields the longest free run. [`TRACE`] records headroom activity across orders.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

use super::evict::{Commit, EvictReport, Victim, retention};
use super::held::Held;
use super::maintain::DomainReport;
use super::outside_order::{clear, visited};
use super::owner::Pool;
use super::policy::{POLICY_NONE, PolicySlot};
use super::tables::Tables;
use super::word;

const NONE: u64 = u64::MAX;
const MODE_UNITS: u8 = 1;
const MODE_RUNS: u8 = 2;

thread_local! {
    pub(crate) static TRACE: Cell<Trace> = const { Cell::new(Trace::ZERO) };
    pub(crate) static UNITS: Cell<u64> = const { Cell::new(0) };
    pub(crate) static YOUNG: Cell<u64> = const { Cell::new(0) };
    pub(crate) static SCAN: Cell<usize> = const { Cell::new(4096) };
    pub(crate) static PEEK: Cell<usize> = const { Cell::new(8) };
    static PLACE: RefCell<Place> = const { RefCell::new(Place::EMPTY) };
    static MODE: Cell<u8> = const { Cell::new(0) };
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Trace {
    pub short_calls: u64,
    pub run_calls: u64,
    pub run_victims: u64,
    pub run_units: u64,
    pub unit_victims: u64,
    pub unit_units: u64,
    pub visited: u64,
    pub cleared: u64,
    pub placed: u64,
    pub placed_costly: u64,
    pub scans: u64,
    pub unfound: u64,
    pub waited: u64,
    pub peeks: u64,
}

impl Trace {
    const ZERO: Self = Self {
        short_calls: 0,
        run_calls: 0,
        run_victims: 0,
        run_units: 0,
        unit_victims: 0,
        unit_units: 0,
        visited: 0,
        cleared: 0,
        placed: 0,
        placed_costly: 0,
        scans: 0,
        unfound: 0,
        waited: 0,
        peeks: 0,
    };
}

fn trace(add: impl FnOnce(&mut Trace)) {
    let mut counts = TRACE.get();
    add(&mut counts);
    TRACE.set(counts);
}

struct Place {
    on: bool,
    start_of: Vec<u64>,
    born: Vec<u64>,
    held: BTreeMap<u64, (u32, u32)>,
    pending: Vec<(u32, u64)>,
    leaving: BTreeMap<u64, (u32, u64)>,
    links: u64,
    plan: Vec<(u32, u64)>,
    cursor: u64,
    last: Option<(u32, u64)>,
}

impl Place {
    const EMPTY: Self = Self {
        on: false,
        start_of: Vec::new(),
        born: Vec::new(),
        held: BTreeMap::new(),
        pending: Vec::new(),
        leaving: BTreeMap::new(),
        links: 0,
        plan: Vec::new(),
        cursor: 0,
        last: None,
    };
}

pub(crate) fn set(order: u8, share: u64, young: u64, scan: usize) {
    TRACE.set(Trace::ZERO);
    UNITS.set(if order == 4 || order == 7 { share } else { 0 });
    PEEK.set(if order == 6 {
        (share as usize).max(1)
    } else {
        8
    });
    YOUNG.set(young);
    SCAN.set(scan.max(1));
    MODE.set(0);
    PLACE.with_borrow_mut(|place| {
        *place = Place::EMPTY;
        place.on = order == 4;
    });
}

pub(crate) fn read() -> Trace {
    TRACE.get()
}

pub(super) fn linked(slot: usize) {
    PLACE.with_borrow_mut(|place| {
        if !place.on {
            return;
        }
        place.links += 1;
        if place.start_of.len() <= slot {
            place.start_of.resize(slot + 1, NONE);
            place.born.resize(slot + 1, 0);
        }
        place.born[slot] = place.links;
        place.pending.push((slot as u32, place.links));
    });
}

pub(super) fn unlinked(slot: usize) {
    PLACE.with_borrow_mut(|place| {
        if !place.on {
            return;
        }
        match place.start_of.get(slot).copied() {
            Some(start) if start != NONE => {
                if let Some((_, units)) = place.held.remove(&start) {
                    place.leaving.insert(start, (units, place.links));
                }
                place.start_of[slot] = NONE;
            }
            _ => {
                if let Some(stamp) = place.born.get_mut(slot) {
                    *stamp = 0;
                }
            }
        }
    });
}

/// The retired allowance refused `slot`: whether it was chosen by place, in which case the hand stays where it is.
pub(super) fn refused(slot: u32) -> bool {
    PLACE.with_borrow(|place| place.last.is_some_and(|(last, _)| last == slot))
}

pub(super) fn short(read: &DomainReport, present: bool) -> bool {
    let order = super::outside_order::ORDER.get();
    let free = read.free_units.saturating_sub(read.escrow_units) + read.in_flight_units;
    let units = UNITS.get();
    let mode = if (order == 4 || order == 7) && units > 0 && read.members > 0 && free < units {
        MODE_UNITS
    } else if present && free >= read.low_units {
        MODE_RUNS
    } else if present {
        MODE_UNITS
    } else {
        0
    };
    MODE.set(mode);
    if mode != 0 {
        trace(|counts| {
            counts.short_calls += 1;
            counts.run_calls += u64::from(mode == MODE_RUNS);
        });
    }
    mode != 0
}

pub(super) fn stepped(evicted: &EvictReport) {
    let mode = MODE.get();
    let committed = matches!(evicted.commit, Some(Commit::Evicted { .. }));
    trace(|counts| {
        counts.visited += evicted.visited as u64;
        counts.cleared += evicted.cleared as u64;
        if committed {
            let (victims, units) = match mode {
                MODE_RUNS => (&mut counts.run_victims, &mut counts.run_units),
                _ => (&mut counts.unit_victims, &mut counts.unit_units),
            };
            *victims += 1;
            *units += evicted.units as u64;
        }
    });
    PLACE.with_borrow_mut(|place| {
        if let Some(last) = place.last.take()
            && !committed
            && place.on
        {
            place.plan.push(last);
        }
    });
}

fn settle(place: &mut Place, tables: &mut Tables<'_>) {
    for (slot, stamp) in std::mem::take(&mut place.pending) {
        if place.born[slot as usize] != stamp {
            continue;
        }
        if let Held::Direct(locator) = tables.held(slot as usize) {
            let (start, units) = (locator.start_unit(), locator.len_units());
            let stale: Vec<u64> = (place
                .leaving
                .range(start.saturating_sub(64)..start + u64::from(units)))
            .filter(|&(&at, &(len, _))| at + u64::from(len) > start)
            .map(|(&at, _)| at)
            .collect();
            stale.iter().for_each(|at| {
                place.leaving.remove(at);
            });
            place.start_of[slot as usize] = start;
            place.held.insert(start, (slot, units));
        }
    }
    let extents = tables.extents();
    let links = place.links;
    (place.leaving)
        .retain(|&start, &mut (_, stamp)| !extents.is_free(start) && links - stamp < 256);
}

#[derive(Clone, Copy)]
enum Kind {
    /// Free units or units on their way to free, with the placeable units the free part already counts.
    Free(u64),
    Resident(u32, bool),
    Wall,
}

#[derive(Clone, Copy)]
struct Item {
    start: u64,
    len: u64,
    kind: Kind,
}

fn push_free(items: &mut Vec<Item>, start: u64, len: u64, counted: u64) {
    match items.last_mut() {
        Some(Item {
            start: at,
            len: run,
            kind: Kind::Free(was),
        }) if *at + *run == start => {
            *run += len;
            *was += counted;
        }
        _ => items.push(Item {
            start,
            len,
            kind: Kind::Free(counted),
        }),
    }
}

fn gap(
    extents: &super::extent::ExtentAllocator<'_>,
    leaving: &BTreeMap<u64, (u32, u64)>,
    from: u64,
    to: u64,
    items: &mut Vec<Item>,
) {
    let c = extents.charge();
    let mut at = from;
    let wall = |items: &mut Vec<Item>, at: u64| {
        if !matches!(
            items.last(),
            Some(Item {
                kind: Kind::Wall,
                ..
            })
        ) {
            items.push(Item {
                start: at,
                len: 0,
                kind: Kind::Wall,
            });
        }
    };
    if to - at > 8 * c {
        wall(items, at);
        at = to - 8 * c;
    }
    while at < to {
        if extents.is_free(at) {
            let mut len = 1;
            while at + len < to && extents.is_free(at + len) {
                len += 1;
            }
            push_free(items, at, len, len / c * c);
            at += len;
        } else if let Some(&(units, _)) = leaving.get(&at) {
            let len = u64::from(units).min(to - at);
            push_free(items, at, len, 0);
            at += len;
        } else {
            wall(items, at);
            at += 1;
        }
    }
}

/// The residents of the window that adds one charge of placeable units at the least cost, among the windows over the next [`SCAN`] residents from the cursor; an empty list where units on their way to free already add it.
fn scan(place: &mut Place, tables: &mut Tables<'_>, live: &Pool) -> Option<Vec<(u32, u64)>> {
    let records = live.records();
    let extents = tables.extents();
    let c = extents.charge();
    let young = YOUNG.get() * place.held.len() as u64 / 100;
    let (links, limit) = (place.links, SCAN.get());
    let mut items: Vec<Item> = Vec::with_capacity(2 * limit);
    let (mut at, mut read) = (place.cursor, 0);
    for (&start, &(slot, units)) in place.held.range(place.cursor..).take(limit) {
        gap(&extents, &place.leaving, at, start.max(at), &mut items);
        let current = records[slot as usize].word();
        let kind = match retention(current) {
            Some(_) => Kind::Wall,
            None => {
                let fresh = links - place.born[slot as usize] < young;
                Kind::Resident(slot, visited(current) || fresh)
            }
        };
        items.push(Item {
            start,
            len: u64::from(units),
            kind,
        });
        at = start + u64::from(units);
        read += 1;
    }
    if read < limit {
        gap(&extents, &place.leaving, at, at + 2 * c, &mut items);
    }
    place.cursor = if read < limit { 0 } else { at };
    let mut best: Option<((u64, u64), usize, usize)> = None;
    for i in 0..items.len() {
        let (mut total, mut old, mut costly, mut residents) = (0u64, 0u64, 0u64, 0u64);
        for (j, item) in items.iter().enumerate().skip(i).take(96) {
            match item.kind {
                Kind::Wall => break,
                Kind::Free(was) => old += was,
                Kind::Resident(_, cost) => {
                    residents += 1;
                    costly += u64::from(cost);
                }
            }
            total += item.len;
            if total / c * c >= old + c {
                if best.is_none_or(|(least, ..)| (costly, residents) < least) {
                    best = Some(((costly, residents), i, j));
                }
                break;
            }
        }
    }
    trace(|counts| counts.scans += 1);
    let (_, i, j) = best?;
    Some(
        (items[i..=j].iter())
            .filter_map(|item| match item.kind {
                Kind::Resident(slot, _) => Some((slot, item.start)),
                _ => None,
            })
            .collect(),
    )
}

/// The hand's walk of one SIEVE selection with no victim taken: visited bits are cleared up to the first unvisited member, and the hand rests past it.
fn age(tables: &mut Tables<'_>, live: &Pool, report: &mut EvictReport) {
    let records = live.records();
    let mut queue = tables.queue();
    let most = 2 * queue.members_len() + 1;
    let (mut at, mut made) = (queue.start(), 0);
    while at != POLICY_NONE && made < most {
        made += 1;
        let record = &records[at as usize];
        let current = record.word();
        let newer = record.prev();
        if retention(current).is_none() {
            if !visited(current) {
                at = newer;
                break;
            }
            clear(record);
            report.cleared += 1;
        }
        at = match newer {
            POLICY_NONE => queue.tail(),
            newer => newer,
        };
    }
    queue.set_hand(at);
    report.visited += made;
}

/// Order `4`. `None` leaves the selection to the SIEVE walk: while the volume is short of free units under [`UNITS`], and where no window stands.
pub(super) fn by_window(
    tables: &mut Tables<'_>,
    live: &Pool,
    report: &mut EvictReport,
) -> Option<Option<Victim>> {
    if UNITS.get() > 0 && MODE.get() != MODE_RUNS {
        PLACE.with_borrow_mut(|place| {
            if place.pending.len() > 1 << 16 {
                settle(place, tables);
            }
        });
        return None;
    }
    let chosen = PLACE.with_borrow_mut(|place| {
        place.last = None;
        settle(place, tables);
        let records = live.records();
        for round in 0..2 {
            while let Some((slot, start)) = place.plan.pop() {
                if place.start_of.get(slot as usize) != Some(&start) {
                    continue;
                }
                let current = records[slot as usize].word();
                if retention(current).is_some() {
                    continue;
                }
                trace(|counts| {
                    counts.placed += 1;
                    counts.placed_costly += u64::from(visited(current));
                });
                place.last = Some((slot, start));
                let incarnation = word::incarnation(current);
                return Some(Some(Victim::read(live, slot as usize, incarnation)));
            }
            if round == 1 {
                break;
            }
            match scan(place, tables, live) {
                Some(plan) if plan.is_empty() => {
                    trace(|counts| counts.waited += 1);
                    return Some(None);
                }
                Some(plan) => place.plan = plan,
                None => break,
            }
        }
        trace(|counts| counts.unfound += 1);
        None
    });
    match chosen {
        Some(Some(_)) if UNITS.get() == 0 => age(tables, live, report),
        Some(_) => report.visited += 1,
        None => {}
    }
    chosen
}

/// Order `6`. The hand walks to its first unvisited member as the SIEVE walk does and rests on it. That member and the next unvisited members past it, [`PEEK`] in all and read with no bit cleared, are compared by the placeable units and then the free run that each one's eviction leaves; the first wins a tie. The hand moves past its member only when that member is the victim.
pub(super) fn best_of(
    tables: &mut Tables<'_>,
    live: &Pool,
    visits: usize,
    report: &mut EvictReport,
    ahead: &mut u32,
) -> Option<Victim> {
    use super::evict::{Kept, Retained};
    let records = live.records();
    let most_found = PEEK.get();
    let mut found: Vec<(u32, u32)> = Vec::with_capacity(most_found);
    PLACE.with_borrow_mut(|place| place.last = None);
    {
        let mut queue = tables.queue();
        let most = visits.min(2 * queue.members_len() + 1);
        let (mut at, mut made) = (queue.start(), 0);
        while at != POLICY_NONE {
            if made == most {
                report.budget_exhausted |= made == visits;
                report.blocked_by_readers_or_io |= made < visits;
                break;
            }
            made += 1;
            let record = &records[at as usize];
            let current = record.word();
            let newer = record.prev();
            let next = match newer {
                POLICY_NONE => queue.tail(),
                newer => newer,
            };
            match retention(current) {
                Some(Kept::Detach) => {
                    queue.detach(at as usize);
                    report.detached_seen += 1;
                    at = match queue.members_len() {
                        0 => POLICY_NONE,
                        _ => next,
                    };
                }
                Some(Kept::Retain(Retained::Held)) => {
                    report.held += 1;
                    at = next;
                }
                Some(Kept::Retain(Retained::Unpublished)) => {
                    report.unpublished += 1;
                    at = next;
                }
                None if visited(current) => {
                    clear(record);
                    report.cleared += 1;
                    at = next;
                }
                None => {
                    found.push((at, newer));
                    break;
                }
            }
        }
        report.visited += made;
        queue.set_hand(at);
        let &(first, newer) = found.first()?;
        let mut at = match newer {
            POLICY_NONE => queue.tail(),
            newer => newer,
        };
        let mut peeked = 0;
        while found.len() < most_found && peeked < 16 * most_found && at != first {
            peeked += 1;
            let record = &records[at as usize];
            let current = record.word();
            let newer = record.prev();
            if retention(current).is_none() && !visited(current) {
                found.push((at, newer));
            }
            at = match newer {
                POLICY_NONE => queue.tail(),
                newer => newer,
            };
        }
        trace(|counts| counts.peeks += peeked as u64);
    }
    let spans: Vec<(u64, u64)> = (found.iter())
        .map(|&(slot, _)| match tables.held(slot as usize) {
            Held::Direct(locator) => (locator.start_unit(), u64::from(locator.len_units())),
            Held::Sequence { .. } => (NONE, 0),
        })
        .collect();
    let mut best = (0, (0, 0));
    {
        let extents = tables.extents();
        let c = extents.charge();
        for (index, &(start, len)) in spans.iter().enumerate() {
            let score = match start {
                NONE => (0, 0),
                start => {
                    let (below, above) = extents.free_beside(start, len, 2 * c);
                    let merged = below + len + above;
                    (merged / c * c - below / c * c - above / c * c, merged)
                }
            };
            if index == 0 || score > best.1 {
                best = (index, score);
            }
        }
    }
    let (slot, newer) = found[best.0];
    let current = records[slot as usize].word();
    if best.0 == 0 {
        tables.queue().set_hand(newer);
        *ahead = newer;
    } else {
        trace(|counts| counts.placed += 1);
        PLACE.with_borrow_mut(|place| place.last = Some((slot, NONE)));
    }
    Some(Victim::read(
        live,
        slot as usize,
        word::incarnation(current),
    ))
}
