//! A measurement beside one case: `a_skewed_load_over_a_full_volume_by_rule` prints its figures and asserts
//! none, and runs only where `SKEW_RULES` names its rules.
//!
//! The question is what a skewed load loses on a volume that joins its writes, where the hand takes the oldest
//! member whether it was read or not, and what copying a read member forward gives back. Copying forward is
//! the cleaner's rule of a log-structured file system (Rosenblum and Ousterhout, *The Design and Implementation
//! of a Log-Structured File System*, SOSP 1991) and the survivor's move of a copying collector: a live block of
//! the segment about to be reused is written again at the log's head. On this volume the log's head is the
//! allocator's cursor and the segment about to be reused is the free run ahead of it.
//!
//! `Load` drives the storage's lookup, reservation, publication and eviction calls with requests drawn from a
//! Zipf law over `keys` keys. A miss fills its key. Ahead of each placement the load evicts until `FREE` units
//! are free, as the fills of `ordered_volume_tests` do, and evicts once more behind each refused reservation.
//! The rules:
//!
//! - `Sieve`: a volume of no place, best fit and the read marks. It is the reference for the hits and it does
//!   not keep its placements adjoining.
//! - `Ordered`: the volume that joins its writes, as built.
//! - `OrderedRun`: `Ordered` with the load's eviction held to the free run ahead of the cursor in ring order
//!   in place of the free units, a control for the trigger `OnHit` runs under.
//! - `OnHit(h)`: `OrderedRun`, and a hit whose object starts within `h` units ahead of the cursor in ring order
//!   is published again at the cursor through `Completed::replace`. The bytes are the ones the read holds, so
//!   the rule adds no read. The units of the copy's incumbent come free ahead of the cursor, apart from the
//!   run at it, which is why the rule needs the trigger on that run.
//! - `AtFront { small, large }`: `Ordered`, and a victim that was read `small` times or more since its last
//!   placement, or `large` times or more where its record takes more than `SMALL` units, is placed again at the
//!   cursor. On a device its bytes come from a read of the units just ahead of the cursor, in address order.
//! - `MarkAtFront(n)`: `Ordered`, and ahead of an eviction the member the hand takes next is published again
//!   at the cursor through `Completed::replace` where the storage's own read mark stands on it and it holds at
//!   most `n` units. The replacement retires the incumbent, so its units come free where an eviction would
//!   have freed them. The rule reads no count of the load's, so it is `AtFront { small: 1, large: 1 }` held to
//!   `n` units, on the mark the storage keeps.
//!
//! Beside a rule a run may hold an admission at the second miss: a miss fills its key only where an earlier
//! miss of it is remembered, by an exact ghost of `ghost` keys in the order of their first misses or by the
//! `SecondMiss` filter of `turn` keys a generation.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::Ordering;

use super::budget::WorkBudget;
use super::config::StorageConfig;
use super::evict::Commit;
use super::evict_tests::{drain, generous};
use super::layout::IO_UNIT;
use super::lookup::LookupError;
use super::lookup_tests::lookup;
use super::owner::Storage;
use super::owner_fixture::held_units;
use super::policy::POLICY_NONE;
use super::publish::PublishError;
use super::publish_tests::{PAGE, RETRIES, TRIES, index_config, storage_config, storage_from};
use super::reserve::ReserveError;
use super::second_miss::SecondMiss;
use super::seeded::SplitMix64;
use super::test_platform::TestPlatform;
use super::word::VISITED;
use super::{AllocationId, Decision, ExtentReservation, Registration};
use crate::index::{IndexConfig, Key};

/// Units the load keeps free ahead of each placement, the `FREE` of `ordered_volume_tests`.
const FREE: u64 = 14 * 59;
/// Body lengths whose records take 2, 3, 4 and 59 units.
const BODIES: [usize; 4] = [6000, 10_000, 14_000, 239_000];
/// The units of the largest record.
const LARGEST: u64 = 59;
/// The most units of a record that `AtFront` judges by its `small` count.
const SMALL: u64 = 4;
const DEADLINE: u64 = u64::MAX;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rule {
    Sieve,
    Ordered,
    OrderedRun,
    OnHit(u64),
    AtFront { small: u32, large: u32 },
    MarkAtFront(u32),
}

/// The sizes of a run: the payload's units, the slots, the keys and how many keys in sixteen are of the
/// largest class. The other keys take the three small classes in turn.
#[derive(Debug, Clone, Copy)]
struct Shape {
    units: usize,
    slots: usize,
    keys: u32,
    large_in_16: u64,
    alpha: f64,
    warm: u64,
    measured: u64,
    /// The keys the load remembers a first miss of; 0 fills every miss. A miss of a remembered key fills it,
    /// and any other miss is remembered and fills nothing, so an object is written at its second miss.
    ghost: usize,
    /// The turn of a `SecondMiss` filter that answers each miss in the ghost's place; 0 asks the ghost.
    turn: usize,
    /// The requests between two shifts of the law by one key; 0 keeps each key's rank.
    drift: u64,
    /// Whether the bodies' lengths are spread between 1,000 and 239,000 bytes in place of the four of `BODIES`.
    spread: bool,
    /// The requests in 1,000 that name a key no other request names.
    once_in_1000: u64,
}

fn storage(shape: &Shape, joined: bool) -> Storage<TestPlatform> {
    let mut config = StorageConfig {
        body_cap: BODIES[3],
        lease_limit: 4 * shape.slots,
        engine_budget: 1 << 30,
        ..storage_config(shape.slots)
    };
    config.volume = crate::storage::test_volume(shape.units * IO_UNIT, shape.slots);
    config.volume.alloc_search_words = super::work_bound(shape.units as u64, shape.slots, LARGEST);
    if joined {
        config.volume.write_join = (64 * IO_UNIT) as u32;
    }
    let (limits, fills) = ([shape.slots], [2usize]);
    let index = IndexConfig {
        fills: &fills,
        ..index_config(&limits, (1, 1), 2)
    };
    let storage = storage_from(&config, &index, TestPlatform::heap(PAGE));
    storage.platform.ticks(&[Some(1)]);
    storage
}

fn key(number: u32) -> Key {
    let mut key = [0; 32];
    key[..4].copy_from_slice(&number.to_le_bytes());
    key
}

/// The body length of a key, fixed by its number and independent of its rank. Under `spread` it lies between
/// 1,000 and 239,000 bytes with its logarithm uniform. Otherwise it is one of `BODIES`: the largest for
/// `large_in_16` keys in sixteen, and the three smaller ones in equal shares for the rest.
fn body(shape: &Shape, number: u32) -> usize {
    let mut mix = SplitMix64::new(u64::from(number) ^ 0x0C1A_55E5);
    let draw = mix.next_u64();
    if shape.spread {
        let part = (draw >> 11) as f64 / (1u64 << 53) as f64;
        (1000.0 * 239.0_f64.powf(part)) as usize
    } else if draw % 16 < shape.large_in_16 {
        BODIES[3]
    } else {
        BODIES[((draw >> 8) % 3) as usize]
    }
}

/// The units the record of a body of `body` bytes takes, by the storage's layout.
fn units(storage: &Storage<TestPlatform>, body: usize) -> u64 {
    match storage.decide_admission(Some(4), Some(body)) {
        Decision::Admit(admitted) => admitted.units(),
        other => panic!("premise: the body is admitted: {other:?}"),
    }
}

/// The Zipf law over the keys `1..=keys`: key `k` is drawn with a weight of `k^-alpha`.
struct Zipf {
    sums: Vec<f64>,
}

impl Zipf {
    fn new(keys: u32, alpha: f64) -> Self {
        let mut sums = Vec::with_capacity(keys as usize);
        let mut sum = 0.0;
        for rank in 1..=keys {
            sum += f64::from(rank).powf(-alpha);
            sums.push(sum);
        }
        Self { sums }
    }

    fn draw(&self, rng: &mut SplitMix64) -> u32 {
        let total = *self.sums.last().expect("a key");
        let at = (rng.next_u64() >> 11) as f64 / (1u64 << 53) as f64 * total;
        self.sums.partition_point(|&sum| sum <= at) as u32 + 1
    }
}

fn free_units(storage: &Storage<TestPlatform>) -> u64 {
    let ledger = (storage.pool_report()).and_then(|report| report.ledger);
    (ledger.expect("a live storage").raw.free / IO_UNIT) as u64
}

/// The units from the cursor ahead to `id`'s first unit in ring order, or `None` on a volume of no place.
fn ahead_of_cursor(storage: &Storage<TestPlatform>, id: AllocationId) -> Option<u64> {
    let pool = storage.live_pool().expect("a live storage");
    let mut access = pool.lock().expect("the pool gate");
    let mut tables = access.tables();
    let start = tables.held_locator(id.slot_index()).start_unit();
    let extents = tables.extents();
    let (cursor, payload) = (extents.cursor(), extents.payload_units());
    access.release();
    cursor.map(|cursor| (start + payload - cursor) % payload)
}

/// The free units ahead of the cursor in ring order, up to the first taken unit: a run that reaches the
/// payload's end goes on from unit 0.
fn run_ahead(storage: &Storage<TestPlatform>) -> u64 {
    let pool = storage.live_pool().expect("a live storage");
    let mut access = pool.lock().expect("the pool gate");
    let mut tables = access.tables();
    let extents = tables.extents();
    let cursor = extents
        .cursor()
        .expect("premise: an address-ordered volume");
    let (payload, free) = (extents.payload_units(), extents.free_set());
    access.release();
    let from = |unit: u64| {
        let at = free.partition_point(|&(start, len)| start + len <= unit);
        match free.get(at) {
            Some(&(start, len)) if start <= unit => start + len - unit,
            _ => 0,
        }
    };
    let mut run = from(cursor);
    if cursor + run >= payload {
        run += from(0);
    }
    run.min(payload)
}

/// The counts of one phase of a load.
#[derive(Debug, Default, Clone)]
struct Totals {
    requests: u64,
    hits: u64,
    request_units: u64,
    hit_units: u64,
    fills: u64,
    fill_units: u64,
    copies: u64,
    copy_units: u64,
    evictions: u64,
    refused: u64,
    index_full: u64,
    declined: u64,
    placed: Vec<(u64, u32)>,
}

struct Load<'s> {
    storage: &'s Storage<TestPlatform>,
    reader: Registration<'s, TestPlatform>,
    shape: Shape,
    rule: Rule,
    /// The number of each slot's member.
    numbers: Vec<u32>,
    /// The reads of each member since its last placement, which `AtFront` judges a victim by.
    read: HashMap<u32, u32>,
    saved: Vec<u32>,
    /// The remembered first misses, each with the stamp of its entry in `ghosts`.
    ghost: HashMap<u32, u64>,
    ghosts: VecDeque<(u32, u64)>,
    stamp: u64,
    filter: Option<SecondMiss>,
    totals: Totals,
}

impl<'s> Load<'s> {
    fn new(storage: &'s Storage<TestPlatform>, shape: Shape, rule: Rule) -> Self {
        Self {
            storage,
            reader: storage.register().expect("premise: a reader"),
            shape,
            rule,
            numbers: vec![0; shape.slots],
            read: HashMap::new(),
            saved: Vec::new(),
            ghost: HashMap::new(),
            ghosts: VecDeque::new(),
            stamp: 0,
            filter: (shape.turn > 0).then(|| SecondMiss::new(shape.turn)),
            totals: Totals::default(),
        }
    }

    fn evict(&mut self) {
        if let Rule::MarkAtFront(cap) = self.rule
            && let Some(number) = self.marked_next(cap)
            && self.copy_forward(number)
        {
            return;
        }
        let mut budget = WorkBudget::new(1 << 24);
        let report = (self.storage)
            .evict_step(&mut budget, |_, _| true)
            .expect("premise: an eviction step");
        let Some(Commit::Evicted { victim, .. }) = report.commit else {
            panic!("premise: a full volume names a victim: {report:?}");
        };
        self.totals.evictions += 1;
        let number = self.numbers[victim.slot_index()];
        if let Rule::AtFront { small, large } = self.rule {
            let reads = self.read.remove(&number).unwrap_or(0);
            let least = if units(self.storage, body(&self.shape, number)) > SMALL {
                large
            } else {
                small
            };
            if reads >= least {
                self.saved.push(number);
            }
        }
        drain(self.storage);
    }

    /// The member the hand takes next, where the storage's read mark stands on it and it holds at most `cap`
    /// units.
    fn marked_next(&self, cap: u32) -> Option<u32> {
        let pool = self.storage.live_pool().expect("a live storage");
        let mut access = pool.lock().expect("the pool gate");
        let tables = access.tables();
        let domain = *tables.domain;
        let next = if domain.hand == POLICY_NONE {
            domain.tail
        } else {
            domain.hand
        };
        let marked = (next != POLICY_NONE)
            .then(|| {
                let slot = next as usize;
                let read = pool.records()[slot].ident.load(Ordering::Relaxed) & VISITED != 0;
                (read && tables.held_locator(slot).len_units() <= cap).then_some(self.numbers[slot])
            })
            .flatten();
        access.release();
        marked
    }

    /// Publishes `number` again at the cursor with no eviction ahead of it, which retires its incumbent.
    /// Returns false with nothing placed where the reservation is refused.
    fn copy_forward(&mut self, number: u32) -> bool {
        let body = body(&self.shape, number);
        let reserved = (self.storage).reserve(Some(4), Some(body), &mut generous());
        let Ok(reservation) = reserved else {
            return false;
        };
        assert!(
            self.publish(reservation, number, true),
            "premise: the copy replaces its incumbent"
        );
        true
    }

    /// Completes `reservation` as `number` and publishes it, in place of its incumbent where one stands, and
    /// counts the placement. Returns whether an incumbent stood.
    fn publish(
        &mut self,
        mut reservation: ExtentReservation<'s, TestPlatform>,
        number: u32,
        copy: bool,
    ) -> bool {
        let at = held_units(self.storage, reservation.id());
        self.totals.placed.push(at);
        if copy {
            self.totals.copies += 1;
            self.totals.copy_units += u64::from(at.1);
        } else {
            self.totals.fills += 1;
            self.totals.fill_units += u64::from(at.1);
        }
        reservation.mark_written();
        let completed = reservation.complete(key(number), DEADLINE, &mut generous());
        let Ok(completed) = completed else {
            panic!("premise: the completion");
        };
        match completed.replace(TRIES, &mut generous()) {
            Ok(replacement) => {
                self.numbers[replacement.id.slot_index()] = number;
                self.read.remove(&number);
                if replacement.replaced.is_some() {
                    drain(self.storage);
                }
                replacement.replaced.is_some()
            }
            Err((owner, PublishError::IndexFull)) => {
                self.totals.index_full += 1;
                drop(owner);
                drain(self.storage);
                false
            }
            Err((_, other)) => panic!("premise: the publication: {other:?}"),
        }
    }

    /// Whether the load evicts ahead of a placement: `FREE` units are not free, or under `OrderedRun` and
    /// `OnHit` not free in one run ahead of the cursor.
    fn short(&self) -> bool {
        match self.rule {
            Rule::OrderedRun | Rule::OnHit(_) => run_ahead(self.storage) < FREE,
            _ => free_units(self.storage) < FREE,
        }
    }

    /// Places `number` where the allocator puts it and publishes it, in place of its incumbent where one
    /// stands, then places again each read victim the placement's evictions saved.
    fn place(&mut self, number: u32, copy: bool) {
        let body = body(&self.shape, number);
        let reservation = loop {
            while self.short() {
                self.evict();
            }
            match (self.storage).reserve(Some(4), Some(body), &mut generous()) {
                Ok(reservation) => break reservation,
                Err(
                    ReserveError::PayloadFull
                    | ReserveError::ObjectSlotsFull
                    | ReserveError::CleanReserve
                    | ReserveError::RetiredPressure,
                ) => {
                    self.totals.refused += 1;
                    self.evict();
                }
                Err(other) => panic!("premise: the reservation: {other:?}"),
            }
        };
        self.publish(reservation, number, copy);
        while let Some(saved) = self.saved.pop() {
            self.place(saved, true);
        }
    }

    /// Whether a miss of `number` fills it: always with no ghost and no filter, and otherwise where an earlier
    /// miss of it is still remembered.
    fn admits(&mut self, number: u32) -> bool {
        if let Some(filter) = &mut self.filter {
            let route = self.storage.route(&key(number)).expect("an index");
            return filter.admit(route.fingerprint());
        }
        if self.shape.ghost == 0 || self.ghost.remove(&number).is_some() {
            return true;
        }
        self.stamp += 1;
        self.ghost.insert(number, self.stamp);
        self.ghosts.push_back((number, self.stamp));
        while self.ghost.len() > self.shape.ghost {
            let (old, stamp) = self
                .ghosts
                .pop_front()
                .expect("an entry for each remembered key");
            if self.ghost.get(&old) == Some(&stamp) {
                self.ghost.remove(&old);
            }
        }
        false
    }

    fn request(&mut self, number: u32) {
        let units = units(self.storage, body(&self.shape, number));
        self.totals.requests += 1;
        self.totals.request_units += units;
        match lookup(&mut self.reader, &key(number), RETRIES) {
            Ok(lease) => {
                self.totals.hits += 1;
                self.totals.hit_units += units;
                let near = match self.rule {
                    Rule::OnHit(horizon) => ahead_of_cursor(self.storage, lease.id())
                        .is_some_and(|ahead| ahead < horizon),
                    _ => false,
                };
                drop(lease);
                if matches!(self.rule, Rule::AtFront { .. }) {
                    *self.read.entry(number).or_insert(0) += 1;
                }
                if near {
                    self.place(number, true);
                }
            }
            Err(LookupError::Missing) if self.admits(number) => self.place(number, false),
            Err(LookupError::Missing) => self.totals.declined += 1,
            Err(other) => panic!("premise: a lookup ends in a hit or a miss: {other:?}"),
        }
    }
}

/// The units of each stretch: a placement that starts where the one before it ended joins its stretch.
fn stretches(placed: &[(u64, u32)]) -> Vec<u64> {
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

/// One run: `shape.warm` requests fill and turn the volume, then `shape.measured` requests are counted.
fn run(shape: Shape, rule: Rule, seed: u64) -> String {
    let storage = storage(&shape, rule != Rule::Sieve);
    let zipf = Zipf::new(shape.keys, shape.alpha);
    let mut rng = SplitMix64::new(seed);
    let mut load = Load::new(&storage, shape, rule);
    let mut once = shape.keys;
    let mut number = |at: u64| {
        if shape.once_in_1000 > 0 && rng.next_u64() % 1000 < shape.once_in_1000 {
            once += 1;
            return once;
        }
        let shift = at.checked_div(shape.drift).unwrap_or(0);
        ((u64::from(zipf.draw(&mut rng)) - 1 + shift) % u64::from(shape.keys)) as u32 + 1
    };
    for at in 0..shape.warm {
        load.request(number(at));
    }
    let warm = std::mem::take(&mut load.totals);
    for at in shape.warm..shape.warm + shape.measured {
        load.request(number(at));
    }
    let totals = &load.totals;
    let stretches = stretches(&totals.placed);
    // The start and the end of the counting each cut one stretch, so neither counts as a whole one.
    let whole = (stretches.get(1..stretches.len().saturating_sub(1))).unwrap_or(&[]);
    let short = whole.iter().filter(|&&stretch| stretch < 8).count();
    let commands: u64 = stretches.iter().map(|units| units.div_ceil(256)).sum();
    let written = totals.fill_units + totals.copy_units;
    let per_1000 = |count: u64| count as f64 * 1000.0 / totals.requests as f64;
    let laps = written as f64 / shape.units as f64;
    format!(
        "rule={rule:?} seed={seed} alpha={} large_in_16={} units={} keys={} ghost={} turn={} drift={} \
         spread={} once={} \
         warm_evictions={} \
         requests={} hit_ratio={:.4} unit_hit_ratio={:.4} written_units_per_1000={:.1} \
         copy_units_per_1000={:.1} fills_per_1000={:.2} copies_per_1000={:.2} \
         declined_per_1000={:.2} \
         evictions_per_1000={:.2} laps={laps:.1} stretches={} mean_stretch_units={:.1} \
         short_stretches={short} commands_1mib_per_1000={:.2} refused={} index_full={}",
        shape.alpha,
        shape.large_in_16,
        shape.units,
        shape.keys,
        shape.ghost,
        shape.turn,
        shape.drift,
        shape.spread,
        shape.once_in_1000,
        warm.evictions,
        totals.requests,
        totals.hits as f64 / totals.requests as f64,
        totals.hit_units as f64 / totals.request_units as f64,
        per_1000(written),
        per_1000(totals.copy_units),
        per_1000(totals.fills),
        per_1000(totals.copies),
        per_1000(totals.declined),
        per_1000(totals.evictions),
        stretches.len(),
        written as f64 / stretches.len().max(1) as f64,
        per_1000(commands),
        totals.refused,
        totals.index_full,
    )
}

fn rule(name: &str) -> Rule {
    let parts: Vec<&str> = name.split(':').collect();
    let count = |part: &str| part.parse::<u64>().expect("a count");
    match parts[..] {
        ["sieve"] => Rule::Sieve,
        ["ordered"] => Rule::Ordered,
        ["ordered-run"] => Rule::OrderedRun,
        ["hit", units] => Rule::OnHit(count(units)),
        ["mark", units] => Rule::MarkAtFront(count(units) as u32),
        ["front", small, large] => Rule::AtFront {
            small: count(small) as u32,
            large: count(large) as u32,
        },
        _ => panic!(
            "a rule is sieve, ordered, ordered-run, hit:<units>, mark:<units> or front:<small>:<large>, \
             not {name}"
        ),
    }
}

/// The oldest member of a full volume is read, and the load then makes room once. Under `MarkAtFront` no member
/// is evicted: the read member is published again where the placement before it ended, a lookup finds it, and
/// the room is its incumbent's units. Making room again evicts the member behind it, which was not read. Under
/// `Ordered` the read member is evicted.
#[test]
fn a_read_member_at_the_front_is_copied_to_the_cursor_and_an_unread_one_is_evicted() {
    let shape = Shape {
        units: 8192,
        slots: 4096,
        keys: 4000,
        large_in_16: 0,
        alpha: 0.9,
        warm: 0,
        measured: 0,
        ghost: 0,
        turn: 0,
        drift: 0,
        spread: false,
        once_in_1000: 0,
    };
    for rule in [Rule::MarkAtFront(4), Rule::Ordered] {
        let storage = storage(&shape, true);
        let mut load = Load::new(&storage, shape, rule);
        let mut filled = 0;
        while !load.short() {
            filled += 1;
            load.request(filled);
        }
        assert_eq!(load.totals.evictions, 0, "premise: the fills evict nothing");
        load.request(1);
        assert_eq!(load.totals.hits, 1, "premise: the oldest member is read");
        let end = (load.totals.placed.last()).map(|&(start, units)| start + u64::from(units));
        load.evict();
        let found = lookup(&mut load.reader, &key(1), RETRIES).is_ok();
        if rule == Rule::Ordered {
            assert!(!found, "the read member is evicted in queue order");
            assert_eq!((load.totals.copies, load.totals.evictions), (0, 1));
            continue;
        }
        assert!(found, "the read member is found behind the hand's pass");
        assert_eq!((load.totals.copies, load.totals.evictions), (1, 0));
        assert_eq!(
            load.totals.placed.last().map(|&(start, _)| start),
            end,
            "the copy adjoins the placement before it"
        );
        load.evict();
        assert!(
            lookup(&mut load.reader, &key(2), RETRIES).is_err(),
            "the unread member behind it is evicted"
        );
        assert_eq!((load.totals.copies, load.totals.evictions), (1, 1));
    }
}

/// The measurement: where `SKEW_RULES` names rules, runs each of them under each seed of `SKEW_SEEDS`, one
/// thread a run, and prints one line a run. It asserts nothing, and with `SKEW_RULES` unset it runs nothing.
#[test]
fn a_skewed_load_over_a_full_volume_by_rule() {
    let Ok(rules) = std::env::var("SKEW_RULES") else {
        return;
    };
    let var = |name: &str, default: &str| std::env::var(name).unwrap_or_else(|_| default.into());
    let number =
        |name: &str, default: &str| -> u64 { var(name, default).parse().expect("a number") };
    let shape = Shape {
        units: number("SKEW_UNITS", "65536") as usize,
        slots: number("SKEW_SLOTS", "32768") as usize,
        keys: number("SKEW_KEYS", "40000") as u32,
        large_in_16: number("SKEW_LARGE_IN_16", "4"),
        alpha: var("SKEW_ALPHA", "0.9").parse().expect("an exponent"),
        warm: number("SKEW_WARM", "100000"),
        measured: number("SKEW_MEASURED", "300000"),
        ghost: number("SKEW_GHOST", "0") as usize,
        turn: number("SKEW_TURN", "0") as usize,
        drift: number("SKEW_DRIFT", "0"),
        spread: number("SKEW_SPREAD", "0") != 0,
        once_in_1000: number("SKEW_ONCE", "0"),
    };
    let seeds = var("SKEW_SEEDS", "1");
    let runs: Vec<(Rule, u64)> = (rules.split(','))
        .flat_map(|name| {
            (seeds.split(',')).map(move |seed| (rule(name), seed.parse().expect("a seed")))
        })
        .collect();
    let lines: Vec<String> = std::thread::scope(|scope| {
        let handles: Vec<_> = (runs.iter())
            .map(|&(rule, seed)| scope.spawn(move || run(shape, rule, seed)))
            .collect();
        (handles.into_iter())
            .map(|handle| handle.join().expect("a run"))
            .collect()
    });
    for line in lines {
        println!("{line}");
    }
}
