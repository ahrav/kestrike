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
use std::sync::atomic::Ordering;

use super::allocation::ExtentReservation;
use super::attempt_tests::{begin, invalidate, service};
use super::budget::WorkBudget;
use super::config::StorageConfig;
use super::evict::{Commit, EvictReport, SELECT_CONTROLS, SELECT_PER_VISIT};
use super::evict_tests::{drain, generous};
use super::layout::{IO_UNIT, record_len};
use super::lookup_tests::{key as small_key, lookup, publish};
use super::maintain::MaintainReport;
use super::maintain_tests::{behind_wide, maintain};
use super::owner::Storage;
use super::owner_fixture::{floor_marks, held_units, largest_charge};
use super::portable::PortableExpiry;
use super::publish::{Pair, publish_restored};
use super::publish_tests::{PAGE, RETRIES, TRIES, index_config, storage_config, storage_from};
use super::reserve::Restored;
use super::seeded::SplitMix64;
use super::tables::{Ordered, SlotIndex, Walk};
use super::test_platform::TestPlatform;
use super::word;
use super::{AllocationId, ExtentLease, VolumeWatermarks};
use crate::index::{IndexConfig, Key};

const UNITS: usize = 8192;
const SLOTS: usize = 1024;
const LATE: u64 = 4;
const FREE: u64 = (2 * LATE + 6) * 59;
/// Body lengths whose records take 2, 3, 4 and 59 units.
const BODIES: [usize; 4] = [6000, 10_000, 14_000, 239_000];
const DEADLINE: u64 = u64::MAX;

fn storage() -> Storage<TestPlatform> {
    joining(false, false)
}

fn maintained() -> Storage<TestPlatform> {
    joining(false, true)
}

fn joining(best_fit: bool, marked: bool) -> Storage<TestPlatform> {
    let mut config = StorageConfig {
        body_cap: BODIES[3],
        lease_limit: 4 * SLOTS,
        engine_budget: 1 << 28,
        ..storage_config(SLOTS)
    };
    config.volume = crate::storage::test_volume(UNITS * IO_UNIT, SLOTS);
    config.volume.write_join = (64 * IO_UNIT) as u32;
    config.volume.best_fit = best_fit;
    if marked {
        let largest = largest_charge(&config);
        config.volume.maintenance = Some(VolumeWatermarks {
            low_units: FREE,
            ..floor_marks(&config, 1, largest)
        });
    }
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

/// The fills of one case: the open reservations, each member's number by slot, every placement in order, every
/// publication in order and every victim in order.
struct Fills<'s> {
    storage: &'s Storage<TestPlatform>,
    rng: SplitMix64,
    open: Vec<Open<'s>>,
    members: BTreeMap<usize, u32>,
    placed: Vec<Placed>,
    published: Vec<u32>,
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
            published: Vec::new(),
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

    fn make_room(&mut self) {
        loop {
            let (mut report, mut victims) = (MaintainReport::default(), Vec::new());
            let call = (self.storage).maintain_into(&mut generous(), &mut report, |removed| {
                victims.push(removed.allocation);
            });
            assert!(
                matches!(call, Ok(None)),
                "premise: an open maintenance call"
            );
            for victim in &victims {
                let number = (self.members)
                    .remove(&victim.slot_index())
                    .expect("premise: the victim is a member");
                self.evicted.push(number);
            }
            drain(self.storage);
            if victims.is_empty() {
                break;
            }
        }
        let free = free_units(self.storage);
        assert!(
            free >= FREE,
            "premise: maintenance leaves the low-unit mark of {FREE} units free: {free}"
        );
    }

    fn reserve(&mut self, class: usize, late: u64) -> Placed {
        match (self.storage.live_pool()).and_then(|pool| pool.watermarks()) {
            Some(_) => self.make_room(),
            None => {
                while free_units(self.storage) < FREE {
                    self.evict();
                }
            }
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
            self.published.push(open.number);
        }
    }

    /// The members' slots from the oldest publication to the newest, which is the queue from its tail.
    fn oldest(&self) -> Vec<usize> {
        let slots: BTreeMap<u32, usize> = (self.members.iter())
            .map(|(&slot, &number)| (number, slot))
            .collect();
        (self.published.iter())
            .filter_map(|number| slots.get(number).copied())
            .collect()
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
        let storage = maintained();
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
        let storage = maintained();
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
    let storage = maintained();
    let mut reader = storage.register().expect("premise: a reader");
    let mut fills = Fills::new(&storage, 1);
    fills.fill_volume();
    let oldest = *fills.members.values().min().expect("premise: a member");
    let lease = lookup(&mut reader, &key(oldest), RETRIES).expect("premise: a hit");
    let leased = held_units(&storage, lease.id());
    let open = fills.reserve(0, u64::MAX);
    let first = fills.laps(1, |_| {});
    assert!(
        fills.members.values().any(|&number| number == oldest),
        "the leased member stays through the lap"
    );
    let apart = |&(at, len): &Placed| {
        at + u64::from(len) <= leased.0 || leased.0 + u64::from(leased.1) <= at
    };
    assert!(
        first.iter().all(apart),
        "no placement of the lap takes a unit of the leased member"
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
    let oldest = fills.oldest();
    let leases: Vec<ExtentLease<'_, TestPlatform>> = oldest[..100]
        .iter()
        .map(|slot| {
            lookup(&mut reader, &key(fills.members[slot]), RETRIES).expect("premise: a hit")
        })
        .collect();
    // The member behind the hundred was read, and the walk that passes the hundred still takes it.
    drop(lookup(&mut reader, &key(fills.members[&oldest[100]]), RETRIES).expect("premise: a hit"));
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

const RESTORED_SESSION: u64 = (1 << 32) | 2;
const WRITER: u64 = (1 << 32) | 4;

/// A warm load of `from`'s members into a new storage, by the load's own steps: the allocator restored with the
/// members' extents held, each member installed in slot order through one lane, the fold of the load's last
/// install tick, and the members' pairs published. Open reservations are not members, so their units are free.
/// Each member takes a slot drawn at random, as a key's hash gives a slot; the reservations of `Fills` name no
/// key and take their slots in placement order.
fn restart<'s>(mut from: Fills<'_>, into: &'s Storage<TestPlatform>) -> Fills<'s> {
    let source = from.storage.live_pool().expect("a live storage");
    let mut restored = Vec::new();
    let (mut held, mut units_held, mut payload_held) = (Vec::new(), 0, 0);
    let mut drawn: Vec<usize> = (0..SLOTS).collect();
    for at in (1..SLOTS).rev() {
        drawn.swap(at, from.rng.below(at as u64 + 1) as usize);
    }
    let (mut members, mut numbers) = (BTreeMap::new(), BTreeMap::new());
    {
        let mut access = source.lock().expect("the pool gate");
        let tables = access.tables();
        for ((&slot, &number), &drawn) in from.members.iter().zip(&drawn) {
            let locator = tables.held_locator(slot);
            let (start, units) = (locator.start_unit(), locator.len_units());
            let tail = tables.tails[slot];
            let payload = (source.image.record)
                .payload_of(record_len(units, tail))
                .expect("premise: a member's record length names its payload");
            let word = source.records()[slot].ident.load(Ordering::Relaxed);
            let route = into.route(&key(number)).expect("premise: an index");
            held.push((start, start + u64::from(units)));
            units_held += units as usize;
            payload_held += payload as usize;
            members.insert(drawn, number);
            numbers.insert(start, number);
            restored.push(Restored {
                id: AllocationId::new(SlotIndex(drawn), word::incarnation(word)),
                session: RESTORED_SESSION,
                version: 1,
                key: key(number),
                fingerprint: route.fingerprint(),
                expiry: PortableExpiry {
                    deadline_ns: 1 << 40,
                    lifetime_ms: 1000,
                },
                expires_at_s: 1 << 30,
                locator,
                tail,
                visited: false,
            });
        }
        access.release();
    }
    held.sort_unstable();
    restored.sort_unstable_by_key(|binding| binding.id.slot_index());
    let live = into.live_pool().expect("a live storage");
    let mut access = live.lock().expect("the pool gate");
    let mut tables = access.tables();
    assert!(
        tables.restore_runs(held.iter().copied(), (units_held, payload_held)),
        "premise: the members' extents restore"
    );
    let capture = live.capture_lock().expect("the capture lock");
    let reserve = [restored.len() as u64];
    let mut lane = tables
        .lanes(live, &capture, SLOTS, &reserve, None)
        .next()
        .expect("one lane");
    for binding in &restored {
        lane.install(binding, WRITER).expect("premise: the install");
    }
    let folds = vec![lane.done()];
    if tables.fold_lanes(live, &capture, folds, None) {
        live.publish_deadline_bound(tables.state.earliest_deadline);
    }
    drop(capture);
    let (mut walk, mut steps) = (Walk::default(), 0);
    while tables.order_by_place(live, &mut walk, 32) != Ordered::Whole {
        steps += 1;
        assert_eq!(
            tables.queue().members().len(),
            restored.len(),
            "step {steps} ends with every member linked"
        );
    }
    assert!(
        steps > restored.len() / (32 + 256),
        "{steps} steps over {} members",
        restored.len()
    );
    // The lowest longest gap between the held extents is where the allocator goes on, and the queue runs from the
    // first member behind that gap's start to the last member before it, by first unit.
    let ends = held.iter().map(|&(_, end)| end);
    let starts = held.iter().map(|&(start, _)| start);
    let gaps = std::iter::once(0)
        .chain(ends)
        .zip(starts.chain([UNITS as u64]));
    let (_, cursor) = gaps.fold((0, 0), |longest, (low, high)| {
        if high - low > longest.0 {
            (high - low, low)
        } else {
            longest
        }
    });
    let oldest = held.partition_point(|&(start, _)| start < cursor) % held.len();
    let expected: Vec<u64> = (held[oldest..].iter().chain(&held[..oldest]))
        .map(|&(start, _)| start)
        .collect();
    let queue: Vec<u64> = (tables.queue().members().iter().rev())
        .map(|&slot| tables.held_locator(slot).start_unit())
        .collect();
    assert_eq!(queue, expected, "the restored queue from its tail");
    access.release();
    let pairs: Vec<Pair> = restored
        .iter()
        .map(|binding| Pair {
            fingerprint: binding.fingerprint,
            tag: binding.id.record_tag(),
        })
        .collect();
    publish_restored(into, &pairs, &mut WorkBudget::new(1 << 24)).expect("premise: the pairs");
    Fills {
        storage: into,
        rng: from.rng,
        open: Vec::new(),
        members,
        placed: Vec::new(),
        published: expected.iter().map(|start| numbers[start]).collect(),
        count: from.count,
        evicted: from.evicted,
    }
}

/// The restored queue takes the members by their extents' first units from the cursor on, so the fills behind a
/// warm load meet the bound of the load in order.
#[test]
fn two_laps_behind_a_warm_restart_fill_whole_stretches() {
    for seed in 1..=3 {
        let (first, second) = (maintained(), maintained());
        let mut fills = Fills::new(&first, seed);
        fills.fill_volume();
        let mut fills = restart(fills, &second);
        let placed = fills.laps(2, |_| {});
        assert_whole(&placed, 0, &format!("seed {seed}"));
    }
}

/// The oldest member's key has an open fill attempt, so its commit is refused `Replacing` and it stays a member.
/// The step behind the refusal takes the next member. The step behind that eviction starts at the tail and
/// meets the refused member again, and the one behind it takes the third. With the attempt ended, the step
/// behind the third eviction takes the oldest member.
#[test]
fn a_refused_commit_leaves_its_member_to_the_step_behind_the_next_eviction() {
    let storage = storage();
    let mut fills = Fills::new(&storage, 1);
    fills.fill_volume();
    let oldest = fills.oldest();
    let attempt = begin(&storage, &key(fills.members[&oldest[0]])).expect("premise: the attempt");
    let step = || {
        let report = storage
            .evict_step(&mut generous(), |_, _| true)
            .expect("premise: an eviction step");
        (
            report.commit,
            victim(&report).map(|victim| victim.slot_index()),
        )
    };
    assert_eq!(step(), (Some(Commit::Replacing), None));
    assert_eq!(step().1, Some(oldest[1]));
    assert_eq!(step(), (Some(Commit::Replacing), None));
    assert_eq!(step().1, Some(oldest[2]));
    attempt.abort();
    service(&storage);
    assert_eq!(step().1, Some(oldest[0]));
}

/// The volume holds a two-unit member at the tail and one-unit members behind it. The newest member is
/// invalidated under a lease, so one unit stands retired and the allowance of three units leaves room for one:
/// the step passes the two-unit member and prices the members behind it. The first of them was read. On an
/// address-ordered volume it is the victim, where the SIEVE pass holds it back as its second choice and takes
/// the unread member behind it.
#[test]
fn the_pass_behind_a_refused_member_takes_a_read_member_in_queue_order() {
    let (storage, keys) = behind_wide(4, 3);
    {
        let live = storage.live_pool().expect("a live storage");
        let mut access = live.lock().expect("the pool gate");
        access.tables().extents().place_in_order(1);
        access.release();
    }
    let mut reader = storage.register().expect("premise: a reader");
    let newest = small_key(*keys.last().expect("premise: members"));
    let lease = lookup(&mut reader, &newest, RETRIES).expect("premise: a hit");
    invalidate(&storage, &newest).expect("premise: the invalidation");
    drop(lookup(&mut reader, &small_key(keys[0]), RETRIES).expect("premise: a hit"));
    let report = storage
        .evict_step(&mut generous(), |_, _| true)
        .expect("premise: an eviction step");
    assert_eq!(
        report.passed_over, 1,
        "premise: the two-unit member is refused"
    );
    let read = storage.route(&small_key(keys[0])).expect("an index");
    let evicted = match report.commit {
        Some(Commit::Evicted { fingerprint, .. }) => Some(fingerprint),
        _ => None,
    };
    assert_eq!(evicted, Some(read.fingerprint()));
    drop(lease);
}

/// Every fourth object is read four fills behind its publication while the fills go on, over twelve laps of a
/// full volume. The hand takes the oldest member, and an object four fills old has every older member of the
/// volume ahead of it in the queue, so each of these reads finds its object. A hand that passes read members
/// reaches the newest objects within these laps and takes some of them ahead of their read.
#[test]
fn an_object_read_four_fills_behind_its_publication_is_there() {
    let storage = storage();
    let mut reader = storage.register().expect("premise: a reader");
    let mut fills = Fills::new(&storage, 1);
    fills.fill_volume();
    let mut due: Vec<(u64, u32)> = Vec::new();
    let (mut seen, mut hits, mut misses) = (fills.published.len(), 0, 0);
    fills.laps(12, |fills| {
        for &number in &fills.published[seen..] {
            if number % 4 == 0 {
                due.push((fills.count + 4, number));
            }
        }
        seen = fills.published.len();
        due.retain(|&(at, number)| {
            if at > fills.count {
                return true;
            }
            match lookup(&mut reader, &key(number), RETRIES) {
                Ok(lease) => {
                    drop(lease);
                    hits += 1;
                }
                Err(_) => misses += 1,
            }
            false
        });
    });
    assert!(hits >= 1200, "premise: twelve laps read {hits} objects");
    assert_eq!(misses, 0, "of {} reads", hits + misses);
}

#[test]
fn a_joining_volume_of_best_fit_passes_a_read_member_and_fills_the_hole_its_victim_left() {
    for best_fit in [false, true] {
        let storage = joining(best_fit, false);
        let places = {
            let live = storage.live_pool().expect("a live storage");
            let mut access = live.lock().expect("the pool gate");
            let places = access.tables().places();
            access.release();
            places
        };
        assert_eq!(places, u64::from(!best_fit), "best fit {best_fit}");
        let mut reader = storage.register().expect("premise: a reader");
        let mut fills = Fills::new(&storage, 1);
        for _ in 0..3 {
            fills.reserve(0, 0);
            fills.publish_due();
        }
        assert_eq!(
            fills.placed,
            [(0, 2), (2, 2), (4, 2)],
            "premise: three objects of two units side by side"
        );
        drop(lookup(&mut reader, &key(1), RETRIES).expect("premise: a hit of the oldest"));
        let victim = fills.evict();
        let hole = fills.reserve(0, 0);
        let expected = if best_fit { (2, (2, 2)) } else { (1, (6, 2)) };
        assert_eq!(
            (victim, hole),
            expected,
            "best fit {best_fit}: the victim beside a read oldest member, and the place of the next two units"
        );
    }
}

#[test]
fn a_member_whose_read_command_is_open_at_the_device_keeps_its_units_through_a_lap_and_goes_behind_the_terminal()
 {
    use super::device::sim::Event;
    use super::volume::{ReadEvent, ReadStatus};
    use super::volume_fixture::{DEPTH, attach_sized, maintenance_len, pools_on};
    let storage = maintained();
    let geometry = storage.pool().descriptor().geometry;
    let capacity = (geometry.metadata_units() + geometry.payload_units()) * IO_UNIT as u64;
    let join = (64 * IO_UNIT) as u32;
    let arena = pools_on(
        TestPlatform::heap(PAGE),
        (4, join),
        (9, join),
        maintenance_len(),
    );
    let (mut volume, control) =
        attach_sized(&storage, &arena, DEPTH, join, capacity).expect("premise: the attach");
    let mut reader = storage.register().expect("premise: a reader");
    let mut fills = Fills::new(&storage, 1);
    fills.fill_volume();
    let oldest = *fills.members.values().min().expect("premise: a member");
    let lease = lookup(&mut reader, &key(oldest), RETRIES).expect("premise: a hit");
    let leased = held_units(&storage, lease.id());
    let op = volume
        .read(lease, u64::MAX)
        .expect("premise: the read is admitted");
    let submitted = |event: &Event| match event {
        Event::Submitted(token, _) => Some(*token),
        _ => None,
    };
    let token = (control.events().iter().rev())
        .find_map(submitted)
        .expect("premise: the read's command is at the device");
    control.hold(token);
    let mut out = Vec::with_capacity(8);
    let first = fills.laps(1, |_| {
        control.tick(8);
        let _ = volume.poll_storage(0, &mut out);
    });
    assert!(out.is_empty(), "the held command delivers no event");
    assert!(
        fills.members.values().any(|&number| number == oldest),
        "the member stays through the lap"
    );
    let apart = |&(at, len): &Placed| {
        at + u64::from(len) <= leased.0 || leased.0 + u64::from(leased.1) <= at
    };
    assert!(
        first.iter().all(apart),
        "no placement of the lap takes a unit under the open command"
    );
    volume.cancel_read(op).expect("premise: a live read");
    control.tick(8);
    let _ = volume.poll_storage(0, &mut out);
    let done = |event: ReadEvent<'_>| match event {
        ReadEvent::Done { op, status, .. } => Some((op, status)),
        ReadEvent::Chunk { .. } => None,
    };
    let ended: Vec<_> = out.drain(..).filter_map(done).collect();
    assert_eq!(
        ended,
        [(op, ReadStatus::Cancelled)],
        "the cancel ends the read with its command at the device"
    );
    assert_ne!(
        fills.evict(),
        oldest,
        "the step behind the cancel passes the member whose command is open"
    );
    control.release(token);
    for _ in 0..4 {
        control.tick(8);
        let _ = volume.poll_storage(0, &mut out);
    }
    assert!(
        out.is_empty(),
        "the terminal of the cancelled read delivers no event"
    );
    assert_eq!(
        fills.evict(),
        oldest,
        "the step behind the command's terminal"
    );
    let second = fills.laps(1, |_| {});
    let placed = [first, second].concat();
    assert_whole(&placed, 2, "a read command open across a lap");
}

const PACKED_UNITS: usize = 2048;
const PACKED_FREE: usize = 40;

fn packed() -> Storage<TestPlatform> {
    packed_joining((64 * IO_UNIT) as u32)
}

/// [`packed`] on a volume that joins writes of `write_join` bytes: of none, it places by best fit.
fn packed_joining(write_join: u32) -> Storage<TestPlatform> {
    let slots = PACKED_UNITS + 64;
    let mut config = StorageConfig {
        body_cap: BODIES[3],
        engine_budget: 1 << 28,
        ..storage_config(slots)
    };
    config.volume = crate::storage::test_volume(PACKED_UNITS * IO_UNIT, slots);
    config.volume.write_join = write_join;
    let charge = largest_charge(&config);
    config.volume.maintenance = Some(floor_marks(&config, 1, 4 * charge));
    let (limits, fills) = ([slots], [2usize]);
    let index = IndexConfig {
        fills: &fills,
        ..index_config(&limits, (1, 1), 1)
    };
    let storage = storage_from(&config, &index, TestPlatform::heap(PAGE));
    storage.platform.ticks(&[Some(1)]);
    for n in 0..(PACKED_UNITS - PACKED_FREE) as u32 {
        publish(&storage, key(n), DEADLINE, &[7; 100]);
    }
    storage
}

/// One upload waits for a run on a full volume of one-unit objects that places by best fit, the low-unit mark asks for
/// more than the units that may wait for their return, and the store has answered for no removal. The window makes the
/// run first. A device kind that names its runs then counts it as on its way, so the same calls evict on toward the
/// mark, up to that limit; any other kind waits for the run's units ahead of a further eviction.
#[test]
fn a_kind_that_names_its_runs_evicts_on_toward_the_low_unit_mark_ahead_of_the_stores_answer() {
    for names in [true, false] {
        let storage = packed_joining(0);
        let start = storage.domain_report().expect("a volume with watermarks");
        let (charge, limit) = (start.charge_units, start.retired_limit);
        assert!(
            !start.ordered
                && start.placeable_units == 0
                && start.low_units > start.free_units + limit
                && limit > 3 * charge,
            "premise: no whole run is free, and the mark asks for more than the removals may hold: {start:?}"
        );
        let live = storage.live_pool().expect("a live storage");
        live.suffix_tail.store((1 << 16) + 1, Ordering::Release);
        storage.names_runs(names);
        storage.await_runs(1, charge, 0);
        for _ in 0..2_000 {
            maintain(&storage);
        }
        let asked = storage.domain_report().expect("a volume with watermarks");
        assert_eq!(
            asked.free_units, start.free_units,
            "premise: the store has answered for no removal: {asked:?}"
        );
        let coming = asked.in_flight_units;
        assert!(
            match names {
                true => coming + 1 >= limit,
                false => (1..=charge).contains(&coming),
            },
            "names its runs: {names}: {coming} units are on their way, where a run is {charge} and {limit} may wait \
             for their return: {asked:?}"
        );
    }
}

#[test]
fn two_uploads_that_wait_on_a_full_address_ordered_volume_get_two_whole_runs_behind_the_stores_answer()
 {
    let storage = packed();
    let start = storage.domain_report().expect("a volume with watermarks");
    let charge = start.charge_units;
    assert!(
        start.ordered && start.free_units <= PACKED_UNITS as u64 / 32 && start.placeable_units == 0,
        "premise: the full volume places by address and holds no whole run: {start:?}"
    );
    let live = storage.live_pool().expect("a live storage");
    live.suffix_tail.store((1 << 16) + 1, Ordering::Release);
    storage.await_runs(2, charge, 0);
    for _ in 0..400 {
        maintain(&storage);
    }
    let asked = storage.domain_report().expect("a volume with watermarks");
    let evicted = start.members - asked.members;
    assert!(
        evicted as u64 >= 2 * charge && asked.free_units == start.free_units,
        "premise: the stage removed two runs' units or more and the store has answered for none: {asked:?}"
    );
    live.journal_words().prefix.store(2, Ordering::Release);
    storage.returns.certain.store(2, Ordering::Release);
    for _ in 0..8 {
        storage.service(&mut generous()).expect("a live storage");
    }
    let answered = storage.domain_report().expect("a volume with watermarks");
    assert!(
        answered.placeable_units >= 2 * charge,
        "the {evicted} one-unit residents removed for two waiting uploads leave {} units in whole runs of \
         {charge} behind the answer, the longest free run {}: {answered:?}",
        answered.placeable_units,
        answered.longest_run
    );
}
