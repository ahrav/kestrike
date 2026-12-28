//! Storage cases for a full volume that joins its writes.
//!
//! `Fills` drives the storage's reservation, publication and eviction calls over a volume of `UNITS` payload units
//! with objects of 2, 3, 4 and 59 units. It evicts ahead of each placement until `FREE` units are free.
//! `Fills` publishes each object within `LATE` placements of reserving it, so the queue's order and the order of
//! placement differ by at most `LATE` places in either direction.
//!
//! Once the hand has taken `q` members, every member placed among the first `q - LATE` is gone, and at most
//! `2 * LATE` of the evicted members fall outside that placement prefix. Each occupies at most 59 units. The free
//! units that adjoin in ring order are therefore at least `FREE - 2 * LATE * 59`, which is `6 * 59`. The units
//! before the payload's end that a wrap leaves, and the units before each of two pinned extents, take at most 58
//! each from that count, so at least `3 * 59` adjoin, and on one side of the payload's end at least 59, the
//! largest object. So each placement adjoins the placement before it until the cursor reaches the payload's end,
//! a leased member or an open reservation.
//! A stretch is a row of adjoining placements. Two laps of `UNITS` units pass the payload's end at most three
//! times, so with `pins` passes of a leased member or an open reservation they form at most `4 + pins` stretches,
//! and the mean stretch is at least `2 * UNITS / (4 + pins)` units. With `pins = 0`, the lower bound is 4096
//! units (16 MiB).
//! The device joins adjacent writes starting at 32 KiB (8 units). The cases count the stretches under 8 units,
//! leaving out the last stretch, which the end of the measurement cuts.

use std::collections::BTreeMap;

use super::allocation::ExtentReservation;
use super::budget::WorkBudget;
use super::config::StorageConfig;
use super::evict::{Commit, EvictReport, SELECT_CONTROLS, SELECT_PER_VISIT};
use super::evict_tests::{drain, generous};
use super::layout::IO_UNIT;
use super::lookup_tests::lookup;
use super::owner::Storage;
use super::owner_fixture::held_units;
use super::publish_tests::{PAGE, RETRIES, TRIES, index_config, storage_config, storage_from};
use super::seeded::SplitMix64;
use super::test_platform::TestPlatform;
use super::{AllocationId, ExtentLease};
use crate::index::{IndexConfig, Key};

const UNITS: usize = 8192;
const SLOTS: usize = 1024;
const LATE: u64 = 4;
const FREE: u64 = (2 * LATE + 6) * 59;
/// Body lengths whose records take 2, 3, 4 and 59 units.
const BODIES: [usize; 4] = [6000, 10_000, 14_000, 239_000];
const DEADLINE: u64 = u64::MAX;

fn storage() -> Storage<TestPlatform> {
    let mut config = StorageConfig {
        body_cap: BODIES[3],
        lease_limit: 4 * SLOTS,
        engine_budget: 1 << 28,
        ..storage_config(SLOTS)
    };
    config.volume = crate::storage::test_volume(UNITS * IO_UNIT, SLOTS);
    config.volume.write_join = (64 * IO_UNIT) as u32;
    let (limits, fills) = ([SLOTS], [2usize]);
    let index = IndexConfig {
        fills: &fills,
        ..index_config(&limits, (1, 1), 1)
    };
    let storage = storage_from(&config, &index, TestPlatform::heap(PAGE));
    storage.platform.ticks(&[Some(1)]);
    storage
}

fn key(n: u32) -> Key {
    let mut key = [0; 32];
    key[..4].copy_from_slice(&n.to_le_bytes());
    key
}

fn free_units(storage: &Storage<TestPlatform>) -> u64 {
    let ledger = (storage.pool_report()).and_then(|report| report.ledger);
    (ledger.expect("a live storage").raw.free / IO_UNIT) as u64
}

fn victim(report: &EvictReport) -> Option<AllocationId> {
    match report.commit {
        Some(Commit::Evicted { victim, .. }) => Some(victim),
        _ => None,
    }
}

/// A placement's first unit and its units.
type Placed = (u64, u32);

struct Open<'s> {
    number: u32,
    due: u64,
    reservation: ExtentReservation<'s, TestPlatform>,
}

/// The fills of one case: the open reservations, each member's number by slot, every placement in order and
/// every victim in order.
struct Fills<'s> {
    storage: &'s Storage<TestPlatform>,
    rng: SplitMix64,
    open: Vec<Open<'s>>,
    members: BTreeMap<usize, u32>,
    placed: Vec<Placed>,
    count: u64,
    evicted: Vec<u32>,
}

impl<'s> Fills<'s> {
    fn new(storage: &'s Storage<TestPlatform>, seed: u64) -> Self {
        Self {
            storage,
            rng: SplitMix64::new(seed),
            open: Vec::new(),
            members: BTreeMap::new(),
            placed: Vec::new(),
            count: 0,
            evicted: Vec::new(),
        }
    }

    fn evict(&mut self) -> u32 {
        let report = (self.storage)
            .evict_step(&mut generous(), |_, _| true)
            .expect("premise: an eviction step");
        let victim = victim(&report).expect("premise: a full volume names a victim");
        let number = (self.members)
            .remove(&victim.slot_index())
            .expect("premise: the victim is a member");
        self.evicted.push(number);
        drain(self.storage);
        number
    }

    fn reserve(&mut self, class: usize, late: u64) -> Placed {
        while free_units(self.storage) < FREE {
            self.evict();
        }
        let reservation = (self.storage)
            .reserve(Some(4), Some(BODIES[class]), &mut generous())
            .expect("premise: the reservation");
        let at = held_units(self.storage, reservation.id());
        self.placed.push(at);
        self.count += 1;
        self.open.push(Open {
            number: self.count as u32,
            due: self.count.saturating_add(late),
            reservation,
        });
        at
    }

    /// Places one object of a drawn size. The largest publishes up to `LATE` placements behind its own and a
    /// smaller one up to one.
    fn fill(&mut self) {
        let class = self.rng.below(4) as usize;
        let late = self.rng.below(if class == 3 { LATE + 1 } else { 2 });
        self.reserve(class, late);
        self.publish_due();
    }

    fn publish_due(&mut self) {
        self.open.sort_by_key(|open| (open.due, open.number));
        let due = self.open.partition_point(|open| open.due <= self.count);
        for open in self.open.drain(..due) {
            let mut reservation = open.reservation;
            reservation.mark_written();
            let completed = reservation.complete(key(open.number), DEADLINE, &mut generous());
            let Ok(completed) = completed else {
                panic!("premise: the completion");
            };
            let id = completed
                .publish(TRIES, &mut generous())
                .expect("premise: the publication");
            self.members.insert(id.slot_index(), open.number);
        }
    }

    /// Fills until the first eviction and then one lap more, so the measured laps start on a full volume whose
    /// every member was placed beside evictions.
    fn fill_volume(&mut self) {
        while self.evicted.is_empty() {
            self.fill();
        }
        self.laps(1, |_| {});
    }

    /// Fills `laps` times the payload's units, running `each` ahead of every fill, and returns the placements.
    fn laps(&mut self, laps: usize, mut each: impl FnMut(&mut Self)) -> Vec<Placed> {
        let from = self.placed.len();
        let mut units = 0;
        while units < laps * UNITS {
            each(self);
            self.fill();
            units += self.placed.last().expect("a placement").1 as usize;
        }
        self.placed[from..].to_vec()
    }
}

/// The units of each stretch: a placement that starts where the one before it ended joins its stretch.
fn stretches(placed: &[Placed]) -> Vec<u64> {
    let mut stretches: Vec<u64> = Vec::new();
    let mut end = None;
    for &(start, units) in placed {
        match stretches.last_mut() {
            Some(stretch) if end == Some(start) => *stretch += u64::from(units),
            _ => stretches.push(u64::from(units)),
        }
        end = Some(start + u64::from(units));
    }
    stretches
}

/// Placements that start below the one before them.
fn wraps(placed: &[Placed]) -> usize {
    placed
        .windows(2)
        .filter(|pair| pair[1].0 < pair[0].0)
        .count()
}

/// Asserts the bound of the module's head over two measured laps with `pins` passes of a pinned extent.
fn assert_whole(placed: &[Placed], pins: usize, case: &str) {
    let (stretches, wraps) = (stretches(placed), wraps(placed));
    let units: u64 = stretches.iter().sum();
    assert!(
        units / stretches.len() as u64 >= (2 * UNITS / (4 + pins)) as u64,
        "{case}: a mean stretch of {} units over {} stretches",
        units / stretches.len() as u64,
        stretches.len()
    );
    assert!(
        wraps <= 3,
        "{case}: two laps pass the payload's end {wraps} times"
    );
    assert!(
        stretches.len() <= 1 + wraps + pins,
        "{case}: {} stretches over {wraps} wraps and {pins} pins: {stretches:?}",
        stretches.len()
    );
    let whole = &stretches[..stretches.len() - 1];
    let short = whole.iter().filter(|&&stretch| stretch < 8).count();
    assert!(
        short <= pins,
        "{case}: {short} stretches under 32 KiB: {stretches:?}"
    );
}

#[test]
fn the_records_take_the_units_the_bound_is_worked_from() {
    let storage = storage();
    let mut fills = Fills::new(&storage, 1);
    let units: Vec<u32> = (0..4).map(|class| fills.reserve(class, 0).1).collect();
    assert_eq!(units, [2, 3, 4, 59]);
}

#[test]
fn two_laps_behind_a_load_in_order_fill_whole_stretches() {
    for seed in 1..=3 {
        let storage = storage();
        let mut fills = Fills::new(&storage, seed);
        fills.fill_volume();
        let placed = fills.laps(2, |_| {});
        assert_whole(&placed, 0, &format!("seed {seed}"));
    }
}

/// Ahead of the measured laps one member in six is read, and ahead of every fill four members are read, so the
/// hand meets read members throughout.
#[test]
fn two_laps_behind_reads_fill_whole_stretches() {
    for seed in 1..=3 {
        let storage = storage();
        let mut reader = storage.register().expect("premise: a reader");
        let mut read = |number: u32| {
            drop(lookup(&mut reader, &key(number), RETRIES).expect("premise: a hit"));
        };
        let mut fills = Fills::new(&storage, seed);
        fills.fill_volume();
        let members: Vec<u32> = fills.members.values().copied().collect();
        for &number in members.iter().step_by(6) {
            read(number);
        }
        let mut draws = SplitMix64::new(seed ^ 0x5eed);
        let placed = fills.laps(2, |fills| {
            let members: Vec<u32> = fills.members.values().copied().collect();
            for _ in 0..4 {
                read(members[draws.below(members.len() as u64) as usize]);
            }
        });
        assert_whole(&placed, 0, &format!("seed {seed}"));
    }
}

/// The oldest member is leased across the first measured lap and a reservation stays open across both. The
/// cursor passes the leased member once and the open reservation at most twice. The step behind the lease's end
/// takes the leased member.
#[test]
fn a_leased_member_and_an_open_reservation_each_cut_one_stretch_a_pass() {
    let storage = storage();
    let mut reader = storage.register().expect("premise: a reader");
    let mut fills = Fills::new(&storage, 1);
    fills.fill_volume();
    let oldest = *fills.members.values().min().expect("premise: a member");
    let lease = lookup(&mut reader, &key(oldest), RETRIES).expect("premise: a hit");
    let open = fills.reserve(0, u64::MAX);
    let first = fills.laps(1, |_| {});
    assert!(
        fills.members.values().any(|&number| number == oldest),
        "the leased member stays through the lap"
    );
    drop(lease);
    assert_eq!(fills.evict(), oldest, "the step behind the lease's end");
    let second = fills.laps(1, |_| {});
    let placed = [first, second].concat();
    assert_whole(&placed, 3, "a lease and an open reservation");
    let (start, units) = open;
    assert!(
        placed
            .iter()
            .all(|&(at, len)| at + u64::from(len) <= start || start + u64::from(units) <= at),
        "no placement takes a unit of the open reservation"
    );
}

/// The hundred oldest members are leased and a step's allowance funds sixteen visits. Six steps visit sixteen
/// leased members each and name no victim, and the seventh visits the last four and takes the next member. The
/// hand then starts at the tail again, so the next victim takes seven steps as well.
#[test]
fn a_step_keeps_its_allowance_past_a_hundred_leased_members() {
    let storage = storage();
    let mut reader = storage.register().expect("premise: a reader");
    let mut fills = Fills::new(&storage, 1);
    fills.fill_volume();
    let queue = {
        let live = storage.live_pool().expect("a live storage");
        let mut access = live.lock().expect("the pool gate");
        let members = access.tables().queue().members();
        access.release();
        members
    };
    let oldest: Vec<usize> = queue.iter().rev().copied().collect();
    let leases: Vec<ExtentLease<'_, TestPlatform>> = oldest[..100]
        .iter()
        .map(|slot| {
            lookup(&mut reader, &key(fills.members[slot]), RETRIES).expect("premise: a hit")
        })
        .collect();
    let funded = 16;
    let allowance = SELECT_CONTROLS + storage.commit_bundle() + funded * SELECT_PER_VISIT;
    for next in [oldest[100], oldest[101]] {
        for step in 1..=7 {
            let report = storage
                .evict_step(&mut WorkBudget::new(allowance), |_, _| true)
                .expect("premise: an eviction step");
            if step < 7 {
                assert_eq!(
                    (report.visited, report.held),
                    (funded, funded),
                    "step {step}"
                );
                assert!(
                    report.budget_exhausted && report.commit.is_none(),
                    "step {step}"
                );
            } else {
                assert_eq!((report.visited, report.held), (5, 4));
                assert_eq!(
                    victim(&report).map(|victim| victim.slot_index()),
                    Some(next)
                );
            }
        }
        drain(&storage);
    }
    drop(leases);
}
