//! Probe cases for an object above one extent, and a replay of a recorded request stream. Each large-object run pairs a set count of the workload's small objects with large objects of one size, held either as one key whose record spans several extents or as one key for each extent. A replay takes each request's key and response size from a file, in the file's order. It holds each key whose first response spans at most a set count of extents, as one record under its key. Under a device log the replay evicts in write order through the cell's invalidate and fills a hit resident again at its turn.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};

use super::ops::{
    Class, EXPIRES_AT, FILLED, Local, Op, Ops, Outcome, REFUSAL, Request, TURN_EXTENTS, TURN_WAITS,
};
use super::outside_full_pool_tests::{Front, Listed};
use super::outside_probe_tests::{SEED, asked, classes};
use super::owner::{BUDGET, CHUNK_LEN, ENTRIES, GUARD, HEADROOM, Opened, Shape, Storages, open};
use super::owner_tests::Scratch;
use super::shape::Record;
use super::sim::Sim;
use crate::storage::device::sim::{Captured, SimControl};
use crate::storage::outside_deadline;
use crate::storage::outside_order::{self, Standing};
use crate::storage::outside_reuse::{BUCKETS, Read, Sketch};
use crate::storage::outside_small::Small;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::record::header_bytes;
use crate::storage::seeded::SplitMix64;
use crate::storage::{
    DomainReport, EXTENT_PAYLOAD, IO_UNIT, MaintainStage, Maintained, Operation, PoolLedger,
    Storage, StorageCharges, WorkBudget,
};

/// The shape record of 262,144-byte commands with no command read ahead.
const ST1: &str = r#"{"read_ops":8,"read_commands":8,"read_ahead":0,"buffer_bytes":262144,"table_depth":16,"metadata_commands":1}"#;
/// The shape record of 131,072-byte commands with one command read ahead.
const NVME: &str = r#"{"read_ops":8,"read_commands":16,"read_ahead":1,"buffer_bytes":131072,"table_depth":24,"metadata_commands":1}"#;

const METADATA: usize = 48;
const RAISED: usize = 1 << 44;
/// The class index behind the workload's four: the large object, or one part of it.
const LARGE: usize = 4;
const SEQUENCE_KEYS: u64 = 1 << 40;
/// The first key index of the keys with a life under a mixed law.
const LIVE_KEYS: u64 = 1 << 44;
const PART_KEYS: u64 = 2 << 40;
const NANOS: u64 = 1_000_000_000;
/// `POOLS` lists the pool sizes in MiB that each sketch of a run counts against.
const POOLS: [u64; 7] = [256, 512, 1024, 2048, 4096, 8192, 16384];

/// `Reuse` selects the sketches a run feeds with each draw and can fix the window's key groups independently of the pool size.
#[derive(Debug, Clone, Default)]
struct Reuse {
    /// A rate of 1 gets one pair of sketches; each lower rate gets `salts` pairs.
    rates: Vec<f64>,
    salts: u64,
    /// A nonzero value sets the window's key groups; 0 derives them from the pool and the run's `universe`.
    objects: u64,
}

/// `Fed` holds a recency sketch and miniature caches at the same rate. `salt` indexes the pair within that rate; `nanos` tracks elapsed nanoseconds for their respective batch-recording loops.
struct Fed {
    rate: f64,
    salt: u64,
    sketch: Sketch,
    small: Small,
    nanos: (u64, u64),
}

type Pair = (f64, Read, Vec<(u64, f64, f64)>);

thread_local! {
    static REUSE: RefCell<Reuse> = RefCell::new(Reuse::default());
    /// `READS` holds `(rate, recency reading, miniature readings)` for each pair of the last run on this thread.
    static READS: RefCell<Vec<Pair>> = const { RefCell::new(Vec::new()) };
    /// `MEMORY` sets the memory tier's capacity in units. At 0, the replay classifies every hit as a device hit.
    static MEMORY: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// `COMPOSED` selects the record source for `replay_shape`: `true` selects `record: None`; `false` selects the record parsed from `ST1`.
    static COMPOSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// `SERVED` holds the `Served` counts of the last replay on this thread.
    static SERVED: std::cell::Cell<Served> = const { std::cell::Cell::new(Served::new()) };
    static LIFE: std::cell::Cell<Life> = const { std::cell::Cell::new(Life::new()) };
    static SECONDS: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
    static LIVED: std::cell::Cell<Lived> = const { std::cell::Cell::new(Lived::new()) };
    /// The request at whose turn the replay gives the order the state a warm open leaves, and the parts it gives: 1 relinks the members by slot, 2 clears the visited bits, 4 rests the hand. With no part the replay leaves the order as it is.
    static REOPEN: std::cell::Cell<(u64, u8)> = const { std::cell::Cell::new((0, 0)) };
    static REOPEN_EVERY: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// While `STOP` holds `true`, a replay ends with a clean stop and a warm open of its device and leaves what it read there in `REOPENED`.
    static STOP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static REOPENED: RefCell<Option<Reopened>> = const { RefCell::new(None) };
    /// `BY_SIZE` stores the size setting and the seed the replay uses to initialize `SplitMix64`.
    static BY_SIZE: std::cell::Cell<(u64, u64)> = const { std::cell::Cell::new((0, 50)) };
    static TURNED: std::cell::Cell<(u64, u64)> = const { std::cell::Cell::new((0, 0)) };
}

/// A replay's end by a clean stop and a warm open: the order at the stream's end, the order [`outside_order::reopen`] made of it with every part, the order the warm open left, whether the open was warm, and the keys of the stream that hit behind it.
#[derive(Debug, Clone, Default)]
struct Reopened {
    stood: Standing,
    made: Standing,
    opened: Standing,
    warm: bool,
    hits: u64,
}

const WEEK3_SECOND: u32 = 14 * 86_400;

const GAP_SECONDS: [u32; 7] = [10, 60, 300, 1800, 3600, 21_600, 86_400];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Life {
    lifetime_seconds: u64,
    renew: bool,
    keep_seconds: u64,
    rest_seconds: u64,
    rewrite: bool,
    touch: bool,
}

impl Life {
    const fn new() -> Self {
        Self {
            lifetime_seconds: 0,
            renew: false,
            keep_seconds: 0,
            rest_seconds: 0,
            rewrite: false,
            touch: false,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Lived {
    miss_first: u64,
    miss_expired: u64,
    miss_evicted: u64,
    renewed: u64,
    renewed_units: u64,
    expired: u64,
    sweep_visits: u64,
    most_sweep: u64,
    sweep_calls: u64,
    evicted: u64,
    evicted_gone: u64,
    evicted_fresh: u64,
    maintain_calls: u64,
    maintain_nanos: u64,
    again_hit: u64,
    again_lost: u64,
    again_expired: u64,
    rewritten: u64,
    touched: u64,
    fresh_hit_by: [u64; 8],
    fresh_lost_by: [u64; 8],
    again_hit_by: [u64; 8],
    again_lost_by: [u64; 8],
}

impl Lived {
    const fn new() -> Self {
        Self {
            miss_first: 0,
            miss_expired: 0,
            miss_evicted: 0,
            renewed: 0,
            renewed_units: 0,
            expired: 0,
            sweep_visits: 0,
            most_sweep: 0,
            sweep_calls: 0,
            evicted: 0,
            evicted_gone: 0,
            evicted_fresh: 0,
            maintain_calls: 0,
            maintain_nanos: 0,
            again_hit: 0,
            again_lost: 0,
            again_expired: 0,
            rewritten: 0,
            touched: 0,
            fresh_hit_by: [0; 8],
            fresh_lost_by: [0; 8],
            again_hit_by: [0; 8],
            again_lost_by: [0; 8],
        }
    }
}

/// `Served` classifies a replay hit by whether the memory tier holds the requested key.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Served {
    memory_hits: u64,
    device_hits: u64,
    read_commands: u64,
    read_bytes: u64,
    spared_commands: u64,
}

impl Served {
    const fn new() -> Self {
        Self {
            memory_hits: 0,
            device_hits: 0,
            read_commands: 0,
            read_bytes: 0,
            spared_commands: 0,
        }
    }
}

/// A set of keys bounded in units. `order` maps each held key's stamp to the key, so its first entry is the key asked for longest ago.
struct Memory {
    limit: u64,
    used: u64,
    stamp: u64,
    held: HashMap<u64, (u64, u64)>,
    order: std::collections::BTreeMap<u64, u64>,
}

impl Memory {
    fn new(limit: u64) -> Self {
        Self {
            limit,
            used: 0,
            stamp: 0,
            held: HashMap::new(),
            order: std::collections::BTreeMap::new(),
        }
    }

    fn asked(&mut self, key: u64) -> bool {
        let Some(entry) = self.held.get_mut(&key) else {
            return false;
        };
        self.order.remove(&entry.1);
        self.stamp += 1;
        entry.1 = self.stamp;
        self.order.insert(self.stamp, key);
        true
    }

    fn enter(&mut self, key: u64, units: u64) {
        if units > self.limit {
            return;
        }
        self.forget(key);
        self.stamp += 1;
        self.held.insert(key, (units, self.stamp));
        self.order.insert(self.stamp, key);
        self.used += units;
        while self.used > self.limit {
            let (_, oldest) = self.order.pop_first().expect("a held key");
            let (units, _) = self.held.remove(&oldest).expect("the oldest key's entry");
            self.used -= units;
        }
    }

    fn forget(&mut self, key: u64) {
        if let Some((units, stamp)) = self.held.remove(&key) {
            self.order.remove(&stamp);
            self.used -= units;
        }
    }
}

fn offer(sketches: &mut [Fed], batch: &mut Vec<(u64, u64)>) {
    for fed in sketches.iter_mut() {
        let start = std::time::Instant::now();
        for &(key, units) in batch.iter() {
            fed.sketch.record(key, units);
        }
        fed.nanos.0 += start.elapsed().as_nanos() as u64;
        let start = std::time::Instant::now();
        for &(key, units) in batch.iter() {
            fed.small.record(key, units);
        }
        fed.nanos.1 += start.elapsed().as_nanos() as u64;
    }
    batch.clear();
}

fn joined<T: std::fmt::Display>(values: impl Iterator<Item = T>) -> String {
    let texts: Vec<String> = values.map(|value| value.to_string()).collect();
    texts.join(",")
}

fn setting<T: std::str::FromStr>(name: &str, default: T) -> T {
    let read = std::env::var(name).ok().and_then(|text| text.parse().ok());
    read.unwrap_or(default)
}

/// How a run holds its large object: one key whose record spans several extents, or one key of one full extent for each of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    Sequence,
    Parts,
}

#[derive(Debug, Clone)]
struct Settings {
    mib: u64,
    payloads: f64,
    universe: f64,
    extents: u64,
    small: u64,
    form: Form,
    shape: String,
    seed: u64,
    headroom: (u32, u64),
    waits: u32,
    /// The allocator's `SPAN_FIT` setting for the run.
    fit: u8,
    /// The requests a key gets over its life: the window of keys the draws fall in moves up by one group each `life` draws of each of the group's keys. Under 0 the window stands still.
    life: u64,
    /// Whether the run invalidates each key once the window has moved past it.
    expire: bool,
    flight: usize,
    turn: u32,
    patience: u32,
    fund: bool,
    /// The eviction order of `crate::storage::outside_order` and its probation share in hundredths.
    order: (u8, u64),
    /// The exponent of a power law over the window's keys; under 0 the draws are uniform.
    zipf: f64,
    /// With a power law, the draws between two turns of the ranks by one key.
    drift: u64,
    /// The draws in a thousand that ask for a key of their own.
    once: u64,
    /// The draws the run ends at; under 0 the payloads end it.
    requests: u64,
    /// With a power law, the draws in a thousand that fall on keys with a life of `life` requests, and the pools of such keys alive at a time.
    live: (u64, f64),
    /// The lifetime of a fill and the span the sweep keeps an expired object, both in units of the draws a key's life spans (the keys of the window times `life`, or the keys alone under still keys); a lifetime of 0 gives no deadline.
    ttl: (f64, f64),
    /// Whether a get that finds its object expired gives it a new lifetime in place of a fill.
    renew: bool,
    /// The draws in one second of the storage's clock.
    rate: u64,
    /// The work one maintenance call is funded with.
    work: usize,
    /// The draw at which every earlier fill's deadline falls; 0 for none.
    wave: u64,
    /// Whether a fill's lifetime counts from the draw at which its key entered the window, in place of the fill's own draw.
    anchored: bool,
    /// The span between the end of one pass of the sweep and the start of the next, in the lifetime's unit.
    rest: f64,
}

/// The device ranges of a list of commands, each from its first byte to the byte past its last.
type Ranges = Vec<(u64, u64)>;

/// What a list of command ranges covers: the commands, the breaks between one command's end and the next one's start in list order, the bytes those breaks skip, the runs of adjoining ranges, and the bytes from the lowest start to the highest end.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Laid {
    commands: u64,
    breaks: u64,
    jump: u64,
    runs: u64,
    span: u64,
}

/// Whether a range that starts at `start` adjoins one that ends at `end`: it starts at that end or less than one unit past it.
fn adjoins(end: u64, start: u64) -> bool {
    start >= end && start - end < IO_UNIT as u64
}

fn laid(ranges: &[(u64, u64)]) -> Laid {
    let mut laid = Laid {
        commands: ranges.len() as u64,
        ..Laid::default()
    };
    for pair in ranges.windows(2) {
        if !adjoins(pair[0].1, pair[1].0) {
            laid.breaks += 1;
            laid.jump += pair[1].0.abs_diff(pair[0].1);
        }
    }
    let mut sorted = ranges.to_vec();
    sorted.sort_unstable();
    let mut end = None;
    for &(start, stop) in &sorted {
        if end.is_none_or(|end| start > end && !adjoins(end, start)) {
            laid.runs += 1;
        }
        end = Some(end.map_or(stop, |end: u64| end.max(stop)));
    }
    if let (Some(first), Some(end)) = (sorted.first(), end) {
        laid.span = end - first.0;
    }
    laid
}

/// One window's counts for the large objects and for the small ones.
#[derive(Debug, Default)]
struct Window {
    requests: u64,
    whole: u64,
    partial: u64,
    read: Vec<Laid>,
    peak: u64,
    fills: u64,
    parts_filled: u64,
    written: Vec<Laid>,
    refused: u64,
    refused_fills: u64,
    most_tries: u32,
    turns: u64,
    joined: u64,
    slot_waits: u64,
    small_requests: u64,
    small_hits: u64,
    small_fills: u64,
    small_refused: u64,
    evicted: u64,
    maintain_calls: u64,
    hand_visits: u64,
    most_visits: u64,
    maintain_nanos: u64,
    /// The payload write commands, those that start where the one before ended, and the bytes between the others and the one before.
    payload_writes: u64,
    adjacent_writes: u64,
    joined_writes: u64,
    write_gap: u64,
    live_requests: u64,
    live_hits: u64,
    once_requests: u64,
    once_fills: u64,
    expired: u64,
    sweep_visits: u64,
    most_sweep: u64,
    sweep_calls: u64,
    both: u64,
    evicted_fresh: u64,
    evicted_gone: u64,
    refills: u64,
    renewed: u64,
    reasons: std::collections::BTreeMap<String, u64>,
}

impl Window {
    fn written(&self) -> (u64, u64, u64) {
        (
            self.payload_writes,
            self.adjacent_writes,
            self.joined_writes,
        )
    }
}

struct Run<'s> {
    storage: &'s Storage<TestPlatform>,
    control: SimControl,
    /// The first payload byte of the device: a write below it is a metadata write.
    prefix: u64,
    waits: u32,
    id: u64,
    reads: Ranges,
    writes: Ranges,
    tokens: HashSet<crate::storage::CommandToken>,
    outstanding: u64,
    peak: u64,
    published: u64,
    window: Window,
    others: Vec<(u64, Outcome)>,
    dump: (u32, u32),
    digest: u64,
    /// `last_end` stores the last payload write's end offset and its joined command's byte count.
    last_end: Option<(u64, u64)>,
    /// The storage clock's reading for the request in hand; 0 while no fill carries a deadline.
    now: u64,
    work: usize,
    /// The domain's reading in the last maintenance call that examined it, and that call's evictions, its headroom visits and whether it left work.
    domain: Option<DomainReport>,
    last: (usize, usize, bool),
    lived: Lived,
}

struct Flying {
    id: u64,
    request: Request,
    tries: u32,
}

#[derive(Default)]
struct Flights {
    limit: usize,
    flying: Vec<Flying>,
    placed: HashMap<u64, Ranges>,
    tags: HashMap<u64, u64>,
}

impl Run<'_> {
    fn maintain(&mut self) {
        let mut work = WorkBudget::new(self.work);
        self.window.maintain_calls += 1;
        let start = std::time::Instant::now();
        let maintained = self.storage.maintain(&mut work);
        let nanos = start.elapsed().as_nanos() as u64;
        self.window.maintain_nanos += nanos;
        self.lived.maintain_calls += 1;
        self.lived.maintain_nanos += nanos;
        match maintained {
            Ok(Maintained::Open(report)) => {
                self.lived.expired += report.expired as u64;
                self.lived.sweep_visits += report.expiry.visited as u64;
                self.lived.most_sweep = (self.lived.most_sweep).max(report.expiry.visited as u64);
                self.lived.sweep_calls += u64::from(report.expiry.visited > 0);
                self.lived.evicted += report.evicted as u64;
                self.domain = report.domain.or(self.domain);
                self.last = (report.evicted, report.headroom.visited, report.more_work);
                self.window.evicted += report.evicted as u64;
                self.window.hand_visits += report.headroom.visited as u64;
                self.window.most_visits =
                    (self.window.most_visits).max(report.headroom.visited as u64);
                self.window.expired += report.expired as u64;
                self.window.sweep_visits += report.expiry.visited as u64;
                self.window.most_sweep = (self.window.most_sweep).max(report.expiry.visited as u64);
                self.window.sweep_calls += u64::from(report.expiry.visited > 0);
                self.window.both += u64::from(report.expired > 0 && report.evicted > 0);
                let first = report.expired == 0 || report.started_in == MaintainStage::Headroom;
                let victim = report.removed[usize::from(!first)].filter(|_| report.evicted > 0);
                if let (Some(member), true) = (victim, self.now > 0) {
                    let slot = member.allocation.slot_index();
                    match outside_deadline::gone(self.storage, slot, self.now) {
                        true => {
                            self.window.evicted_gone += 1;
                            self.lived.evicted_gone += 1;
                        }
                        false => {
                            self.window.evicted_fresh += 1;
                            self.lived.evicted_fresh += 1;
                        }
                    }
                }
            }
            Ok(Maintained::Closed(_)) => panic!("the storage closed"),
            Err(_) => {}
        }
    }

    /// Moves the device's captured events into the run's lists: each read command's range, each payload write's range, and the most read commands outstanding at once.
    fn captured(&mut self) {
        let capture = self.control.capture();
        assert!(!capture.overflow, "the capture overflowed");
        crate::storage::outside_flash::settle(self.storage);
        self.control.clear_capture();
        for event in capture.events {
            if let Captured::Submitted {
                operation, device, ..
            } = &event
            {
                let write = *operation == Operation::Write;
                crate::storage::outside_arm::command(write, device.start(), device.end());
            }
            if let Captured::Submitted {
                operation: Operation::Write,
                device,
                ..
            } = &event
            {
                crate::storage::outside_flash::wrote(device.start(), device.end());
            }
            match event {
                Captured::Submitted {
                    token,
                    operation: Operation::Read,
                    device,
                    ..
                } => {
                    self.reads.push((device.start(), device.end()));
                    self.tokens.insert(token);
                    self.outstanding += 1;
                    self.peak = self.peak.max(self.outstanding);
                }
                Captured::Submitted {
                    operation: Operation::Write,
                    device,
                    ..
                } if device.start() >= self.prefix => {
                    self.writes.push((device.start(), device.end()));
                    self.published += device.end() - device.start();
                    self.window.payload_writes += 1;
                    let bytes = device.end() - device.start();
                    let joined = match self.last_end {
                        Some((end, held)) if adjoins(end, device.start()) => {
                            self.window.adjacent_writes += 1;
                            Some(held + bytes).filter(|&joined| joined <= 1 << 20)
                        }
                        Some((end, _)) => {
                            self.window.write_gap += device.start().abs_diff(end);
                            None
                        }
                        None => None,
                    };
                    self.window.joined_writes += u64::from(joined.is_none());
                    self.last_end = Some((device.end(), joined.unwrap_or(bytes)));
                    for word in [device.start(), device.end()] {
                        self.digest = (self.digest ^ word).wrapping_mul(0x0000_0100_0000_01b3);
                    }
                }
                Captured::Delivered { token, .. } if self.tokens.remove(&token) => {
                    self.outstanding -= 1;
                }
                _ => {}
            }
        }
    }

    /// One request from its start to its end, with one maintenance call ahead of the start and one ahead of each poll.
    fn one(&mut self, ops: &mut impl Ops, request: Request) -> Outcome {
        self.id += 1;
        let id = self.id;
        let mut ended = Vec::new();
        self.maintain();
        ended.extend(ops.start(id, request).map(|outcome| (id, outcome)));
        let mut rounds = 0u32;
        let outcome = loop {
            if let Some(at) = ended.iter().position(|&(ended, _)| ended == id) {
                break ended.swap_remove(at).1;
            }
            rounds += 1;
            assert!(rounds < 1 << 22, "{request:?}");
            self.maintain();
            ops.poll();
            ops.settle(&mut ended);
            self.captured();
        };
        self.others.append(&mut ended);
        self.captured();
        self.reasons();
        crate::storage::outside_arm::request();
        outcome
    }

    fn reasons(&mut self) {
        for reason in REFUSAL.with(|refusal| std::mem::take(&mut *refusal.borrow_mut())) {
            *self.window.reasons.entry(reason).or_default() += 1;
        }
    }

    fn launch(&mut self, ops: &mut impl Ops, flights: &mut Flights, request: Request, tries: u32) {
        let mut tries = tries;
        loop {
            self.id += 1;
            let id = self.id;
            self.maintain();
            match ops.start(id, request) {
                None => {
                    flights.flying.push(Flying { id, request, tries });
                    return;
                }
                Some(Outcome::Refused) => {
                    tries += 1;
                    assert!(
                        tries <= self.waits,
                        "fill {request:?}: refused {tries} times; {:?}",
                        self.window.reasons
                    );
                    self.idle(ops);
                }
                Some(other) => panic!("fill {request:?}: {other:?}"),
            }
        }
    }

    fn harvest(&mut self, ops: &mut impl Ops, flights: &mut Flights) {
        let unit = IO_UNIT as u64;
        let placed = crate::storage::extent::SPAN_LOG
            .with(|log| std::mem::take(&mut log.borrow_mut().placed));
        for (tag, start, units) in placed {
            let range = (start * unit, (start + units) * unit);
            flights.placed.entry(tag).or_default().push(range);
        }
        for (key, tag) in FILLED.with(|filled| std::mem::take(&mut *filled.borrow_mut())) {
            flights.tags.insert(key, tag);
        }
        for (id, outcome) in std::mem::take(&mut self.others) {
            let at = (flights.flying.iter())
                .position(|flying| flying.id == id)
                .unwrap_or_else(|| panic!("request {id} ended {outcome:?} with no fill in flight"));
            let Flying { request, tries, .. } = flights.flying.swap_remove(at);
            match outcome {
                Outcome::Acked => {
                    let tag = flights
                        .tags
                        .remove(&request.key)
                        .expect("a filled key's tag");
                    let runs = flights.placed.remove(&tag).expect("a filled object's runs");
                    self.window.fills += 1;
                    self.window.parts_filled += 1;
                    if self.dump.0 > 0 {
                        self.dump.0 -= 1;
                        let units: Vec<(u64, u64)> = (runs.iter())
                            .map(|&(start, end)| (start / unit, (end - start) / unit))
                            .collect();
                        println!("LOFILL key={} tries={tries} runs={units:?}", request.key);
                    }
                    self.window.written.push(laid(&runs));
                    self.window.refused += u64::from(tries);
                    self.window.refused_fills += u64::from(tries > 0);
                    self.window.most_tries = self.window.most_tries.max(tries);
                }
                Outcome::Refused => self.launch(ops, flights, request, tries + 1),
                other => panic!("fill {request:?}: {other:?}"),
            }
        }
    }

    /// One turn with no request started: a maintenance call and a poll.
    fn idle(&mut self, ops: &mut impl Ops) {
        self.window.turns += 1;
        self.maintain();
        ops.poll();
        let mut ended = Vec::new();
        ops.settle(&mut ended);
        self.others.append(&mut ended);
        self.captured();
        self.reasons();
    }

    /// Fills `request`, with one idle turn behind each refusal, and returns the refusals it took.
    fn fill(&mut self, ops: &mut impl Ops, request: Request) -> u32 {
        let mut tries = 0u32;
        loop {
            match self.one(ops, request) {
                Outcome::Acked => return tries,
                Outcome::Refused => {
                    tries += 1;
                    assert!(
                        tries <= self.waits,
                        "fill {request:?}: refused {tries} times; {:?}",
                        self.window.reasons
                    );
                    self.idle(ops);
                }
                other => panic!("fill {request:?}: {other:?}"),
            }
        }
    }

    /// The read ranges, the payload write ranges and the most read commands outstanding since the last take.
    fn take(&mut self) -> (Ranges, Ranges, u64) {
        let peak = std::mem::take(&mut self.peak);
        let reads = std::mem::take(&mut self.reads);
        (reads, std::mem::take(&mut self.writes), peak)
    }

    fn print(&mut self, name: &str, payload: u64) -> Reading {
        let window = std::mem::take(&mut self.window);
        self.dump.0 = self.dump.1;
        let ledger: PoolLedger = (self.storage.pool_report())
            .and_then(|report| report.ledger)
            .expect("the pool's ledger");
        let share = |bytes: usize| 100.0 * bytes as f64 / payload as f64;
        let mean = |list: &[Laid], of: fn(&Laid) -> u64| {
            list.iter().map(of).sum::<u64>() as f64 / list.len().max(1) as f64
        };
        let quantile = |list: &[Laid], q: f64| {
            let mut runs: Vec<u64> = list.iter().map(|laid| laid.runs).collect();
            runs.sort_unstable();
            let at = ((runs.len() as f64 - 1.0).max(0.0) * q).round() as usize;
            runs.get(at).copied().unwrap_or(0)
        };
        let span =
            crate::storage::extent::SPAN_LOG.with(|log| std::mem::take(&mut *log.borrow_mut()));
        let breaks: u64 = window.read.iter().map(|laid| laid.breaks).sum();
        let jump: u64 = window.read.iter().map(|laid| laid.jump).sum();
        let counts = crate::storage::outside_order::take();
        let reading = Reading {
            requests: window.requests,
            whole: window.whole,
            read_commands: mean(&window.read, |laid| laid.commands),
            read_breaks: mean(&window.read, |laid| laid.breaks),
            written_runs: quantile(&window.written, 0.5),
            fills: window.fills,
            refused: window.refused,
            peak: window.peak,
            passes: span.passes,
            digest: self.digest,
            all: (
                window.requests + window.small_requests,
                window.whole + window.small_hits,
                window.fills + window.small_fills,
            ),
            left: (window.expired, window.evicted, window.renewed),
        };
        println!(
            "LO {name} published_payloads={:.2} large requests={} whole={} partial={} whole_share={:.4} read_commands={:.2} read_breaks={:.2} read_runs_p50={} read_runs_p90={} read_runs_max={} break_jump_of_payload={:.5} read_span_of_payload={:.5} peak_reads={}",
            self.published as f64 / payload as f64,
            window.requests,
            window.whole,
            window.partial,
            window.whole as f64 / window.requests.max(1) as f64,
            reading.read_commands,
            reading.read_breaks,
            quantile(&window.read, 0.5),
            quantile(&window.read, 0.9),
            quantile(&window.read, 1.0),
            jump as f64 / breaks.max(1) as f64 / payload as f64,
            mean(&window.read, |laid| laid.span) / payload as f64,
            window.peak,
        );
        println!(
            "LO {name} fills={} parts_filled={} write_commands={:.2} written_runs_p50={} written_runs_p90={} written_runs_max={} written_span_of_payload={:.5} refused={} refused_fills={} most_tries={} idle_turns={} reasons={:?}",
            window.fills,
            window.parts_filled,
            mean(&window.written, |laid| laid.commands),
            reading.written_runs,
            quantile(&window.written, 0.9),
            quantile(&window.written, 1.0),
            mean(&window.written, |laid| laid.span) / payload as f64,
            window.refused,
            window.refused_fills,
            window.most_tries,
            window.turns,
            window.reasons,
        );
        println!(
            "LO {name} span passes={} visits={} limits={} most_visits={} most_limit={} goal={} keyed={} longest={} missed={} joined={} slot_waits={}",
            span.passes,
            span.visits,
            span.limits,
            span.most.0,
            span.most.1,
            span.goal,
            span.keyed,
            span.longest,
            span.missed,
            window.joined,
            window.slot_waits,
        );
        println!(
            "LO {name} small requests={} hits={} fills={} refused={} evicted={} maintain_calls={} ledger resident={:.2} waste={:.2} free={:.2} retired={:.2} reserved={:.2} slots_resident={} index_drops={}",
            window.small_requests,
            window.small_hits,
            window.small_fills,
            window.small_refused,
            window.evicted,
            window.maintain_calls,
            share(ledger.raw.resident),
            share(ledger.raw.waste),
            share(ledger.raw.free),
            share(ledger.raw.retired),
            share(ledger.raw.reserved),
            ledger.slots.resident,
            ledger.index_drops,
        );
        println!(
            "LO {name} order hand_visits={} most_visits={} maintain_nanos={} payload_writes={} adjacent_writes={} write_gap_units={} live_requests={} live_hits={} moves={} promoted={} at_hand={} at_tail={} refused_victims={} once_requests={} once_fills={}",
            window.hand_visits,
            window.most_visits,
            window.maintain_nanos,
            window.payload_writes,
            window.adjacent_writes,
            window.write_gap / IO_UNIT as u64,
            window.live_requests,
            window.live_hits,
            counts.moves,
            counts.promoted,
            counts.small,
            counts.main,
            counts.refused,
            window.once_requests,
            window.once_fills,
        );
        let (residents, gone) = match self.now {
            0 => (0, 0),
            now => outside_deadline::standing(self.storage, now),
        };
        println!(
            "LO {name} deadline expired={} sweep_visits={} most_sweep={} sweep_calls={} both={} evicted_fresh={} evicted_gone={} refills={} renewed={} residents={residents} standing_gone={gone} now_s={}",
            window.expired,
            window.sweep_visits,
            window.most_sweep,
            window.sweep_calls,
            window.both,
            window.evicted_fresh,
            window.evicted_gone,
            window.refills,
            window.renewed,
            self.now / NANOS,
        );
        reading
    }
}

/// One window's reading for the large objects: the requests and the whole hits, the mean read commands and breaks of a whole hit, the median runs a whole fill's writes cover, the fills, their refusals, and the most read commands outstanding at once.
#[derive(Debug, Clone, Copy)]
struct Reading {
    requests: u64,
    whole: u64,
    read_commands: f64,
    read_breaks: f64,
    written_runs: u64,
    fills: u64,
    refused: u64,
    peak: u64,
    passes: u64,
    digest: u64,
    /// The requests, the hits and the fills of every class.
    all: (u64, u64, u64),
    /// The residents the sweep removed, the eviction's victims, and the renewals.
    left: (u64, u64, u64),
}

/// The bytes a record of one extent charges: its bytes and its header, in whole units.
fn charged(class: &Class) -> u64 {
    (class.staged() + 116).next_multiple_of(IO_UNIT) as u64
}

fn version(versions: &mut HashMap<u64, u64>, key: u64) -> u64 {
    let version = versions.entry(key).or_insert(0);
    *version += 1;
    *version
}

/// Runs `settings` from an empty pool until the payload writes reach `payloads` payloads, and returns each half payload's reading.
fn large_objects(settings: &Settings) -> Vec<Reading> {
    let &Settings {
        mib,
        payloads,
        universe,
        extents,
        small,
        form,
        seed,
        headroom,
        waits,
        fit,
        life,
        expire,
        flight,
        turn,
        patience,
        fund,
        order,
        zipf,
        drift,
        once,
        requests,
        live,
        ttl,
        renew,
        rate,
        work,
        wave,
        anchored,
        rest,
        ..
    } = settings;
    let body = |extents: u64| (extents * EXTENT_PAYLOAD) as usize - METADATA;
    let mut set = classes();
    set.push(Class {
        metadata: METADATA,
        body: match form {
            Form::Sequence => body(extents),
            Form::Parts => body(1),
        },
    });
    let record = match settings.shape.as_str() {
        "cell" => None,
        "st1" => Some(ST1),
        "nvme" => Some(NVME),
        other => panic!("shape: {other}"),
    };
    let small_mean = classes().iter().map(charged).sum::<u64>() / 4;
    let large = extents
        * charged(&Class {
            metadata: METADATA,
            body: body(1),
        });
    let group = large + small * small_mean;
    let bytes = mib << 20;
    let slots = small
        + match form {
            Form::Sequence => 1,
            Form::Parts => extents,
        };
    let shaped = |bytes: u64| Shape {
        bytes,
        keys: (bytes / group + 1) * slots * 3 / 2 + 256,
        classes: set.clone(),
        concurrency: (flight as u32 + 2).max(8),
        record: record.map(|text| Record::parse(text.as_bytes()).expect("a shape record")),
        cpus: None,
    };
    let shape = shaped(bytes);
    let reuse = REUSE.with(|reuse| reuse.borrow().clone());
    BUDGET.with(|budget| budget.set(Some(RAISED)));
    GUARD.with(|guard| guard.set(Some(RAISED)));
    HEADROOM.with(|marks| marks.set(Some(headroom)));
    crate::storage::outside_order::set(order.0, order.1);
    crate::storage::extent::SPAN_FIT.with(|setting| setting.set(fit));
    crate::storage::extent::SPAN_FUND.with(|setting| setting.set(fund));
    TURN_EXTENTS.with(|setting| setting.set(turn));
    TURN_WAITS.with(|setting| setting.set(patience));
    FILLED.with(|filled| filled.borrow_mut().clear());
    crate::storage::extent::SPAN_LOG.with(|log| std::mem::take(&mut *log.borrow_mut()));
    let layout = shape.admitted().expect("an admitted layout");
    let payload = shape.payload(&layout).expect("a payload") as u64;
    let objects = match reuse.objects {
        0 => (((payload / group) as f64 * universe) as u64).max(1),
        objects => objects,
    };
    let name = format!(
        "mib={mib} extents={extents} small={small} form={form:?} shape={} seed={seed} promises={} allowance={} fit={fit} life={life} expire={expire} flight={flight} turn={turn} patience={patience} fund={fund} order={} share={} zipf={zipf} drift={drift} once={once} live={} live_pools={} ttl={} keep={} renew={renew} rate={rate} work={work} wave={wave} anchored={anchored} rest={rest} universe={objects}",
        settings.shape, headroom.0, headroom.1, order.0, order.1, live.0, live.1, ttl.0, ttl.1,
    );
    let (_, validated, index) = shape.plan(false).expect("a plan");
    let charges = StorageCharges::of(&validated, Some(&index)).expect("the plan's charges");
    println!(
        "LO {name} payload_bytes={payload} slots={} large_bytes={large} group_bytes={group} prefix_units={} charge_root={} charge_control={} charge_index={} charge_startup={} block_roots={}",
        shape.keys + 1,
        { layout.units },
        charges.root,
        charges.control,
        charges.index,
        charges.startup,
        shape.roots().expect("the sequence arena's roots"),
    );
    let scratch = Scratch::new();
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &shape);
    rig.budget = RAISED;
    super::owner::zero(&mut rig, scratch.path(), &shape, &mut || Ok(())).unwrap();
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    assert_eq!(record.open, Opened::Cold, "{record:?}");
    let control = rig.control().cloned().expect("an attached disk");
    control.clear_capture();
    let storage = tenure.volume().storage();
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &set).expect("a reader");
    let mut run = Run {
        storage,
        control,
        prefix: layout.units * IO_UNIT as u64,
        waits,
        id: 0,
        reads: Vec::new(),
        writes: Vec::new(),
        tokens: HashSet::new(),
        outstanding: 0,
        peak: 0,
        published: 0,
        window: Window::default(),
        others: Vec::new(),
        dump: (0, setting("OUTSIDE_LO_DUMP", 0)),
        digest: 0,
        last_end: None,
        now: 0,
        work,
        domain: None,
        last: (0, 0, false),
        lived: Lived::default(),
    };
    let mut flights = Flights {
        limit: flight,
        ..Flights::default()
    };
    assert!(
        flight == 0 || form == Form::Sequence,
        "fills in flight hold the sequence form"
    );
    let mut draws = SplitMix64::new(seed);
    let mut versions = HashMap::new();
    let (step, goal) = (payload / 2, (payloads * payload as f64) as u64);
    let (mut due, mut readings) = (step, Vec::new());
    let (mut drawn, mut swept) = (0u64, 0u64);
    let keys = objects * (small + 1);
    assert!(zipf <= 0.0 || !keys.is_multiple_of(7919), "{keys} keys");
    let mut sum = 0.0;
    let cdf: Vec<f64> = match zipf > 0.0 {
        true => {
            let weights: Vec<f64> = (1..=keys).map(|rank| (rank as f64).powf(-zipf)).collect();
            let total: f64 = weights.iter().sum();
            (weights.iter())
                .map(|weight| {
                    sum += weight / total;
                    sum
                })
                .collect()
        }
        false => Vec::new(),
    };
    let mut chance = SplitMix64::new(seed ^ 0x0ce_0ce);
    let mut fresh = keys;
    let live_keys = ((((payload / group) as f64 * live.1) as u64).max(1)) * (small + 1);
    let mut live_drawn = 0u64;
    let unit = keys * life.max(1);
    let ticks = |spans: f64| ((spans * unit as f64) as u64).saturating_mul(NANOS) / rate;
    let (lifetime, keep) = (ticks(ttl.0), ticks(ttl.1));
    let timed = lifetime > 0 || wave > 0;
    outside_deadline::set(keep, if renew { lifetime } else { 0 }, ticks(rest));
    EXPIRES_AT.with(|at| at.set(u64::MAX));
    println!(
        "LO {name} clock unit_draws={unit} lifetime_draws={} keep_draws={} keys={keys}",
        lifetime / (NANOS / rate),
        keep / (NANOS / rate),
    );
    let pools: Vec<u64> = match reuse.rates.is_empty() {
        true => Vec::new(),
        false => (POOLS.iter())
            .map(|&mib| {
                let other = shaped(mib << 20);
                let layout = other.admitted().expect("an admitted layout");
                other.payload(&layout).expect("a payload") as u64 / IO_UNIT as u64
            })
            .collect(),
    };
    let mut sketches: Vec<Fed> = Vec::new();
    for &rate in &reuse.rates {
        let salts = match rate < 1.0 {
            true => reuse.salts.max(1),
            false => 1,
        };
        sketches.extend((0..salts).map(|salt| Fed {
            rate,
            salt,
            sketch: Sketch::new(rate, seed.wrapping_mul(1 << 20) + salt + 1, &pools),
            small: Small::new(rate, seed.wrapping_mul(1 << 20) + salt + 1, &pools),
            nanos: (0, 0),
        }));
    }
    let mut batch: Vec<(u64, u64)> = Vec::with_capacity(1 << 12);
    while run.published < goal && (requests == 0 || drawn < requests) {
        if !sketches.is_empty() && drawn == requests / 2 {
            offer(&mut sketches, &mut batch);
            for fed in &mut sketches {
                fed.sketch.count();
                fed.small.count();
            }
        }
        if timed {
            run.now = NANOS + drawn * NANOS / rate;
            run.storage.platform.ticks(&[Some(run.now)]);
            let deadline = match (lifetime, drawn < wave) {
                (0, true) => NANOS + wave * NANOS / rate,
                (0, false) => u64::MAX,
                (lifetime, _) => run.now + lifetime,
            };
            EXPIRES_AT.with(|at| at.set(deadline));
        }
        let alone = once > 0 && chance.next_u64() % 1000 < once;
        let lively = live.0 > 0 && !alone && !cdf.is_empty() && chance.next_u64() % 1000 < live.0;
        let draw = match (alone, cdf.is_empty()) {
            _ if lively => {
                live_drawn += 1;
                let moved = (live_drawn - 1) / (life * (small + 1)) * (small + 1);
                LIVE_KEYS + moved + draws.next_u64() % live_keys
            }
            (true, _) => {
                fresh += 1;
                fresh - 1
            }
            (false, true) => draws.next_u64() % keys,
            (false, false) => {
                let unit = (draws.next_u64() >> 11) as f64 / (1u64 << 53) as f64;
                let rank = (cdf.partition_point(|&sum| sum < unit) as u64).min(keys - 1);
                let steps = match drift {
                    0 => 0,
                    drift => (drawn / drift) % keys,
                };
                ((rank + keys - steps) % keys * 7919) % keys
            }
        };
        let base = match life {
            0 => 0,
            _ if !cdf.is_empty() => 0,
            life => drawn / (life * (small + 1)),
        };
        drawn += 1;
        while expire && swept < base {
            let mut gone: Vec<(u64, usize)> = (0..small)
                .map(|place| (swept * (small + 1) + place, (place % 4) as usize))
                .collect();
            gone.extend(
                large_keys(form, extents, swept)
                    .into_iter()
                    .map(|key| (key, LARGE)),
            );
            for (key, class) in gone {
                let invalidate = Request {
                    op: Op::Invalidate,
                    key,
                    version: 1,
                    class,
                };
                let outcome = run.one(&mut ops, invalidate);
                assert_eq!(outcome, Outcome::Acked, "invalidate {key}");
            }
            run.take();
            swept += 1;
        }
        let (object, place) = (base + draw / (small + 1), draw % (small + 1));
        if !sketches.is_empty() {
            let bytes = match place < small {
                true => charged(&set[(place % 4) as usize]),
                false => large,
            };
            batch.push((object * (small + 1) + place, bytes / IO_UNIT as u64));
            if batch.len() == batch.capacity() {
                offer(&mut sketches, &mut batch);
            }
        }
        if anchored && lifetime > 0 {
            let born = object.saturating_sub(objects - 1) * life * (small + 1);
            EXPIRES_AT.with(|at| at.set(NANOS + born * NANOS / rate + lifetime));
        }
        if place < small {
            let class = (place % 4) as usize;
            let key = object * (small + 1) + place;
            let get = Request {
                op: Op::Get,
                key,
                version: 1,
                class,
            };
            run.window.small_requests += 1;
            run.window.once_requests += u64::from(alone);
            run.window.live_requests += u64::from(lively);
            match run.one(&mut ops, get) {
                Outcome::Hit => {
                    run.window.small_hits += 1;
                    run.window.live_hits += u64::from(lively);
                }
                Outcome::Miss if outside_deadline::take_renewed() > 0 => {
                    run.window.renewed += 1;
                }
                Outcome::Miss => {
                    run.window.once_fills += u64::from(alone);
                    run.window.refills += u64::from(versions.contains_key(&key));
                    let fill = Request {
                        op: Op::Fill,
                        version: version(&mut versions, key),
                        ..get
                    };
                    run.window.small_refused += u64::from(run.fill(&mut ops, fill));
                    run.window.small_fills += 1;
                }
                other => panic!("get {key}: {other:?}"),
            }
            run.take();
        } else if flight == 0 {
            large_request(&mut run, &mut ops, &mut versions, (form, extents, object));
        } else {
            large_flying(&mut run, &mut ops, &mut versions, &mut flights, object);
        }
        if flight > 0 {
            run.harvest(&mut ops, &mut flights);
        }
        if run.published >= due {
            due += step;
            readings.push(run.print(&name, payload));
        }
    }
    let mut rounds = 0u32;
    while !flights.flying.is_empty() {
        rounds += 1;
        assert!(rounds < 1 << 22, "fills in flight at the run's end");
        run.idle(&mut ops);
        run.harvest(&mut ops, &mut flights);
    }
    if requests > 0 {
        readings.push(run.print(&name, payload));
    }
    offer(&mut sketches, &mut batch);
    let mut reads = Vec::new();
    for fed in &sketches {
        let (read, small) = (fed.sketch.read(), fed.small.read());
        println!(
            "LO {name} reuse rate={} salt={} draws={drawn} offered={} sampled={} most_keys={} nanos_a_draw={:.2} sieve_nanos_a_draw={:.2} pools_mib={} units={} raw={} adjusted={} sieve_raw={} sieve_adjusted={} left={}",
            fed.rate,
            fed.salt,
            read.requests.0,
            read.requests.1,
            read.most,
            fed.nanos.0 as f64 / drawn.max(1) as f64,
            fed.nanos.1 as f64 / drawn.max(1) as f64,
            joined(POOLS.iter()),
            joined(read.shares.iter().map(|share| share.0)),
            joined(read.shares.iter().map(|share| format!("{:.5}", share.1))),
            joined(read.shares.iter().map(|share| format!("{:.5}", share.2))),
            joined(small.iter().map(|share| format!("{:.5}", share.1))),
            joined(small.iter().map(|share| format!("{:.5}", share.2))),
            joined(read.left.iter()),
        );
        reads.push((fed.rate, read, small));
    }
    READS.with(|last| *last.borrow_mut() = reads);
    TURN_EXTENTS.with(|setting| setting.set(0));
    crate::storage::extent::SPAN_FUND.with(|setting| setting.set(false));
    crate::storage::outside_order::set(0, 20);
    outside_deadline::set(0, 0, 0);
    EXPIRES_AT.with(|at| at.set(u64::MAX));
    readings
}

fn large_flying(
    run: &mut Run<'_>,
    ops: &mut impl Ops,
    versions: &mut HashMap<u64, u64>,
    flights: &mut Flights,
    object: u64,
) {
    let key = SEQUENCE_KEYS + object;
    run.window.requests += 1;
    if (flights.flying.iter()).any(|flying| flying.request.key == key) {
        run.window.joined += 1;
        return;
    }
    let get = Request {
        op: Op::Get,
        key,
        version: 1,
        class: LARGE,
    };
    let outcome = run.one(ops, get);
    let (reads, _, peak) = run.take();
    match outcome {
        Outcome::Hit => {
            run.window.whole += 1;
            run.window.read.push(laid(&reads));
            run.window.peak = run.window.peak.max(peak);
        }
        Outcome::Miss => {
            while flights.flying.len() >= flights.limit {
                run.window.slot_waits += 1;
                run.idle(ops);
                run.harvest(ops, flights);
            }
            let fill = Request {
                op: Op::Fill,
                version: version(versions, key),
                ..get
            };
            run.launch(ops, flights, fill, 0);
        }
        other => panic!("get {key}: {other:?}"),
    }
}

/// The keys of the large object `object`: its one key, or one for each part.
fn large_keys(form: Form, extents: u64, object: u64) -> Vec<u64> {
    match form {
        Form::Sequence => vec![SEQUENCE_KEYS + object],
        Form::Parts => (0..extents)
            .map(|part| PART_KEYS + object * extents + part)
            .collect(),
    }
}

/// One request for the large object `object`: a get of its key, or of each of its parts in order. A whole hit counts what its read commands cover. Otherwise each missing key is filled, and where every key was missing the window counts what the fills' writes cover.
fn large_request(
    run: &mut Run<'_>,
    ops: &mut impl Ops,
    versions: &mut HashMap<u64, u64>,
    (form, extents, object): (Form, u64, u64),
) {
    let keys = large_keys(form, extents, object);
    let request = |op, key, version| Request {
        op,
        key,
        version,
        class: LARGE,
    };
    run.window.requests += 1;
    let mut missing = Vec::new();
    let mut renewed = 0;
    for &key in &keys {
        match run.one(ops, request(Op::Get, key, 1)) {
            Outcome::Hit => {}
            Outcome::Miss if outside_deadline::take_renewed() > 0 => renewed += 1,
            Outcome::Miss => missing.push(key),
            other => panic!("get {key}: {other:?}"),
        }
    }
    let (reads, _, peak) = run.take();
    run.window.renewed += renewed;
    if missing.is_empty() && renewed > 0 {
        return;
    }
    if missing.is_empty() {
        run.window.whole += 1;
        run.window.read.push(laid(&reads));
        run.window.peak = run.window.peak.max(peak);
        return;
    }
    run.window.partial += u64::from(missing.len() < keys.len());
    let mut tries = 0;
    for &key in &missing {
        run.window.refills += u64::from(versions.contains_key(&key));
        let fill = request(Op::Fill, key, version(versions, key));
        tries += run.fill(ops, fill);
    }
    let (_, writes, _) = run.take();
    run.window.fills += 1;
    run.window.parts_filled += missing.len() as u64;
    if missing.len() == keys.len() {
        run.window.written.push(laid(&writes));
    }
    run.window.refused += u64::from(tries);
    run.window.refused_fills += u64::from(tries > 0);
    run.window.most_tries = run.window.most_tries.max(tries);
}

fn form(name: &str) -> Form {
    match name {
        "sequence" => Form::Sequence,
        "parts" => Form::Parts,
        other => panic!("form: {other}"),
    }
}

/// Runs the settings the environment names; each has a default.
#[test]
fn outside_probe_runs_large_objects() {
    if !asked() {
        return;
    }
    let rates = setting("OUTSIDE_LO_REUSE", String::new());
    REUSE.with(|reuse| {
        *reuse.borrow_mut() = Reuse {
            rates: (rates.split(',').filter(|rate| !rate.is_empty()))
                .map(|rate| rate.parse().expect("a rate"))
                .collect(),
            salts: setting("OUTSIDE_LO_REUSE_SALTS", 3),
            objects: setting("OUTSIDE_LO_OBJECTS", 0),
        };
    });
    large_objects(&Settings {
        mib: setting("OUTSIDE_LO_MIB", 2048),
        payloads: setting("OUTSIDE_LO_PAYLOADS", 6.0),
        universe: setting("OUTSIDE_LO_UNIVERSE", 2.0),
        extents: setting("OUTSIDE_LO_EXTENTS", 17),
        small: setting("OUTSIDE_LO_SMALL", 4),
        form: form(&setting("OUTSIDE_LO_FORM", "sequence".to_owned())),
        shape: setting("OUTSIDE_LO_SHAPE", "st1".to_owned()),
        seed: setting("OUTSIDE_LO_SEED", SEED),
        headroom: (
            setting("OUTSIDE_LO_PROMISES", 1),
            setting("OUTSIDE_LO_ALLOWANCE", 1),
        ),
        waits: setting("OUTSIDE_LO_WAITS", 4096),
        fit: setting("OUTSIDE_LO_FIT", 0),
        life: setting("OUTSIDE_LO_LIFE", 0),
        expire: setting("OUTSIDE_LO_EXPIRE", false),
        flight: setting("OUTSIDE_LO_FLIGHT", 0),
        turn: setting("OUTSIDE_LO_TURN", 0),
        patience: setting("OUTSIDE_LO_PATIENCE", 256),
        fund: setting("OUTSIDE_LO_FUND", false),
        order: (
            setting("OUTSIDE_LO_ORDER", 0),
            setting("OUTSIDE_LO_SHARE", 20),
        ),
        zipf: setting("OUTSIDE_LO_ZIPF", 0.0),
        drift: setting("OUTSIDE_LO_DRIFT", 0),
        once: setting("OUTSIDE_LO_ONCE", 0),
        requests: setting("OUTSIDE_LO_REQUESTS", 0),
        live: (
            setting("OUTSIDE_LO_LIVE", 0),
            setting("OUTSIDE_LO_LIVE_POOLS", 0.3),
        ),
        ttl: (
            setting("OUTSIDE_LO_TTL", 0.0),
            setting("OUTSIDE_LO_KEEP", 0.0),
        ),
        renew: setting("OUTSIDE_LO_RENEW", false),
        rate: setting("OUTSIDE_LO_RATE", 1),
        work: setting("OUTSIDE_LO_WORK", 1 << 20),
        wave: setting("OUTSIDE_LO_WAVE", 0),
        anchored: setting("OUTSIDE_LO_ANCHORED", false),
        rest: setting("OUTSIDE_LO_REST", 0.0),
    });
}

/// One request from its start to its end.
fn ended(ops: &mut impl Ops, id: u64, request: Request) -> Outcome {
    let mut ended = Vec::new();
    ended.extend(ops.start(id, request).map(|outcome| (id, outcome)));
    for _ in 0..65536 {
        if !ended.is_empty() {
            break;
        }
        ops.step(&mut ended);
    }
    let &(_, outcome) = ended.first().expect("the request ends");
    outcome
}

/// Forty small objects stand beside one large object of two extents. Behind a clean stop, the pool that holds the large object as a sequence opens cold by the fallback and every key misses; the pool that holds it as two parts opens warm and every key hits.
#[test]
fn outside_probe_one_sequence_object_turns_the_next_open_cold() {
    for (form, opened, kept) in [
        (Form::Sequence, Opened::Cold, 0),
        (Form::Parts, Opened::Warm, 42),
    ] {
        let (extents, keys) = match form {
            Form::Sequence => (2, vec![SEQUENCE_KEYS]),
            Form::Parts => (1, vec![PART_KEYS, PART_KEYS + 1]),
        };
        let mut set = classes();
        set.push(Class {
            metadata: METADATA,
            body: (extents * EXTENT_PAYLOAD) as usize - METADATA,
        });
        let shape = Shape {
            bytes: 64 << 20,
            keys: 256,
            classes: set.clone(),
            concurrency: 8,
            record: None,
            cpus: None,
        };
        let fill = |key, class| Request {
            op: Op::Fill,
            key,
            version: 1,
            class,
        };
        let mut requests: Vec<Request> = (0..40).map(|key| fill(key, (key % 4) as usize)).collect();
        requests.extend(keys.iter().map(|&key| fill(key, LARGE)));
        let scratch = Scratch::new();
        let arena = shape.arena(TestPlatform::heap(4096));
        let mut rig = Sim::shaped(&arena, &shape);
        super::owner::zero(&mut rig, scratch.path(), &shape, &mut || Ok(())).unwrap();
        let storages = Storages::default();
        let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
        let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
        {
            let mut ops = Local::new(&mut rig, &mut tenure, SEED, &set).expect("a reader");
            for (id, &request) in requests.iter().enumerate() {
                let outcome = ended(&mut ops, id as u64, request);
                assert_eq!(outcome, Outcome::Acked, "{form:?} {request:?}");
            }
        }
        super::owner::clean_stop(&mut rig, tenure, &mut || Ok(()))
            .unwrap_or_else(|cut| panic!("{}", cut.what));
        let storages = Storages::default();
        let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
        let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
        println!(
            "LORESTART form={form:?} open={:?} reason={} fallback={}",
            record.open, record.reason_code, record.fallback
        );
        let sequence = form == Form::Sequence;
        assert_eq!(
            (record.open, record.fallback),
            (opened, sequence),
            "{form:?} {record:?}"
        );
        let mut ops = Local::new(&mut rig, &mut tenure, SEED, &set).expect("a reader");
        let mut hits = 0;
        for (id, &request) in requests.iter().enumerate() {
            let get = Request {
                op: Op::Get,
                ..request
            };
            hits += usize::from(ended(&mut ops, 1000 + id as u64, get) == Outcome::Hit);
        }
        assert_eq!(hits, kept, "{form:?}");
    }
}

/// A pool of 512 MiB holds objects of eight extents beside the workload's four classes, under uniform keys over twice what the pool holds. In the first window each fill's writes cover one run. In the last of five payloads the present fit rule leaves a fill's extents in six runs or more at the median, and the span fit's second setting in three or fewer with fewer breaks in a whole hit's reads. Under both, a whole hit issues eight read commands one at a time, the whole hits are within a tenth of each other, and the fills take fewer refusals than half their count.
#[test]
fn outside_probe_a_full_pool_scatters_a_sequences_extents_and_the_span_fit_joins_them() {
    let settings = |fit| Settings {
        mib: 512,
        payloads: 5.0,
        universe: 2.0,
        extents: 8,
        small: 4,
        form: Form::Sequence,
        shape: "st1".to_owned(),
        seed: SEED,
        headroom: (1, 1),
        waits: 4096,
        fit,
        life: 0,
        expire: false,
        flight: 0,
        turn: 0,
        patience: 256,
        fund: false,
        order: (0, 20),
        zipf: 0.0,
        drift: 0,
        once: 0,
        requests: 0,
        live: (0, 0.3),
        ttl: (0.0, 0.0),
        renew: false,
        rate: 1,
        work: 1 << 20,
        wave: 0,
        anchored: false,
        rest: 0.0,
    };
    let present = large_objects(&settings(0));
    let spanned = large_objects(&settings(2));
    crate::storage::extent::SPAN_FIT.with(|setting| setting.set(0));
    assert_eq!(present[0].written_runs, 1, "{:?}", present[0]);
    let (last, joined) = (present[present.len() - 1], spanned[spanned.len() - 1]);
    assert!(last.written_runs >= 6, "{last:?}");
    assert!(joined.written_runs <= 3, "{joined:?}");
    assert!(joined.read_breaks < last.read_breaks, "{joined:?} {last:?}");
    let share = |reading: &Reading| reading.whole as f64 / reading.requests as f64;
    assert!(
        (share(&last) - share(&joined)).abs() < 0.1,
        "{joined:?} {last:?}"
    );
    for reading in [last, joined] {
        assert_eq!(
            (reading.read_commands, reading.peak),
            (8.0, 1),
            "{reading:?}"
        );
        assert!(reading.refused * 2 < reading.fills, "{reading:?}");
    }
}

fn turned(fit: u8, fund: bool) -> Settings {
    Settings {
        mib: 512,
        payloads: 5.0,
        universe: 2.0,
        extents: 8,
        small: 4,
        form: Form::Sequence,
        shape: "st1".to_owned(),
        seed: SEED,
        headroom: (4, 1),
        waits: 4096,
        fit,
        life: 0,
        expire: false,
        flight: 4,
        turn: 1,
        patience: 256,
        fund,
        order: (0, 20),
        zipf: 0.0,
        drift: 0,
        once: 0,
        requests: 0,
        live: (0, 0.3),
        ttl: (0.0, 0.0),
        renew: false,
        rate: 1,
        work: 1 << 20,
        wave: 0,
        anchored: false,
        rest: 0.0,
    }
}

/// With four eight-extent fills in flight, enabling `SPAN_FUND` and raising `SPAN_FIT` from 0 to 4 reduces median write runs per fill from at least six to one in the first window.
#[test]
fn outside_probe_fills_in_flight_interleave_and_a_pass_funded_by_its_span_joins_them() {
    let present = large_objects(&turned(0, false));
    let funded = large_objects(&turned(4, true));
    crate::storage::extent::SPAN_FIT.with(|setting| setting.set(0));
    assert!(present[0].written_runs >= 6, "{:?}", present[0]);
    assert_eq!(funded[0].written_runs, 1, "{:?}", funded[0]);
    let (last, joined) = (present[present.len() - 1], funded[funded.len() - 1]);
    assert!(last.written_runs >= 6, "{last:?}");
    assert!(joined.written_runs <= 3, "{joined:?}");
    assert!(
        joined.read_breaks * 2.0 < last.read_breaks,
        "{joined:?} {last:?}"
    );
    let share = |reading: &Reading| reading.whole as f64 / reading.requests as f64;
    assert!(
        (share(&last) - share(&joined)).abs() < 0.1,
        "{joined:?} {last:?}"
    );
}

/// For one-extent objects, enabling `SPAN_FUND` and raising `SPAN_FIT` from 0 to 4 preserves each window's `digest` and keeps `passes` at zero.
#[test]
fn outside_probe_objects_of_one_extent_are_placed_alike_under_the_span_fit() {
    let settings = |fit, fund| Settings {
        payloads: 3.0,
        extents: 1,
        headroom: (1, 1),
        flight: 0,
        turn: 0,
        ..turned(fit, fund)
    };
    let present = large_objects(&settings(0, false));
    let spanned = large_objects(&settings(4, true));
    crate::storage::extent::SPAN_FIT.with(|setting| setting.set(0));
    assert!(present.len() >= 5, "{present:?}");
    assert_eq!(present.len(), spanned.len());
    for (before, after) in present.iter().zip(&spanned) {
        assert_eq!(
            (before.passes, after.passes),
            (0, 0),
            "{before:?} {after:?}"
        );
        assert_eq!(before.digest, after.digest, "{before:?} {after:?}");
        assert_eq!(
            (before.requests, before.whole, before.fills, before.refused),
            (after.requests, after.whole, after.fills, after.refused),
        );
    }
}

/// On a pool of 256 MiB with keys asked for 10 times over their life and one pool of live keys, from 4 payloads on: the SIEVE order hits under 0.65 of the requests and one half-payload window under 0.45; the clock order and the split order each hit 0.75 or more with every window at 0.70 or more, and fill at most half as often.
#[test]
fn outside_probe_keys_with_a_life_hit_under_the_clock_and_the_split_orders() {
    let run = |order: u8| {
        let readings = large_objects(&Settings {
            mib: 256,
            payloads: 12.0,
            universe: 1.0,
            extents: 1,
            headroom: (1, 1),
            flight: 0,
            turn: 0,
            life: 10,
            order: (order, 20),
            ..turned(0, false)
        });
        let from = &readings[7..];
        let sum = |of: fn(&Reading) -> u64| from.iter().map(of).sum::<u64>() as f64;
        let (asked, hits, fills) = (
            sum(|reading| reading.all.0),
            sum(|reading| reading.all.1),
            sum(|reading| reading.all.2),
        );
        let lowest = (from.iter())
            .map(|reading| reading.all.1 as f64 / reading.all.0 as f64)
            .fold(1.0, f64::min);
        (hits / asked, lowest, fills / asked)
    };
    let sieve = run(0);
    assert!(sieve.0 < 0.65 && sieve.1 < 0.45, "{sieve:?}");
    for order in [1, 3] {
        let other = run(order);
        assert!(
            other.0 >= 0.75 && other.1 >= 0.70,
            "order {order}: {other:?}"
        );
        assert!(
            other.2 * 2.0 <= sieve.2,
            "order {order}: {other:?} {sieve:?}"
        );
    }
}

/// The share of the requests that hit, the fills a request, and the sweep's removals, the evictions and the renewals a request, over the later half of a run's windows.
fn later_half(readings: &[Reading]) -> (f64, f64, [f64; 3]) {
    let from = &readings[readings.len() / 2..];
    let sum = |of: fn(&Reading) -> u64| from.iter().map(of).sum::<u64>() as f64;
    let asked = sum(|reading| reading.all.0);
    (
        sum(|reading| reading.all.1) / asked,
        sum(|reading| reading.all.2) / asked,
        [
            sum(|reading| reading.left.0) / asked,
            sum(|reading| reading.left.1) / asked,
            sum(|reading| reading.left.2) / asked,
        ],
    )
}

/// On a pool of 256 MiB with keys asked for 10 times over their life and one pool of live keys, over the later half of twelve spans of a key's life: a lifetime of one span counted from the draw at which the key entered the window hits 0.88 or more with no eviction; the same lifetime counted from each fill hits under 0.80 and evicts; and a lifetime of one and a half spans from the key's entry hits under 0.70.
#[test]
fn outside_probe_a_lifetime_carries_keys_with_a_life_only_from_the_key() {
    let run = |spans: f64, anchored: bool| {
        later_half(&large_objects(&Settings {
            mib: 256,
            payloads: 1.0e6,
            requests: 12 * 10 * 2480,
            universe: 1.0,
            extents: 1,
            headroom: (1, 1),
            flight: 0,
            turn: 0,
            life: 10,
            ttl: (spans, 0.0),
            anchored,
            ..turned(0, false)
        }))
    };
    let from_key = run(1.0, true);
    assert!(from_key.0 >= 0.88 && from_key.2[1] == 0.0, "{from_key:?}");
    assert!(from_key.2[0] > 0.09, "{from_key:?}");
    let from_fill = run(1.0, false);
    assert!(from_fill.0 < 0.80 && from_fill.2[1] > 0.05, "{from_fill:?}");
    let long = run(1.5, true);
    assert!(long.0 < 0.70 && long.2[1] > 0.05, "{long:?}");
}

/// On a pool of 256 MiB that holds every one of its still, uniform keys, over 300,000 requests with a lifetime of four mean requests a key: the storage as it stands fills 0.15 times a request or more, and with a renewal at the lookup that finds its object expired, the sweep never run, each key is filled once and the hits are the same within 0.005.
#[test]
fn outside_probe_a_renewal_writes_no_object_again_on_a_pool_that_holds_its_keys() {
    let run = |renew: bool| {
        let readings = large_objects(&Settings {
            mib: 256,
            payloads: 1.0e6,
            requests: 300_000,
            universe: 0.8,
            extents: 1,
            headroom: (1, 1),
            flight: 0,
            turn: 0,
            ttl: (4.0, if renew { 1.0e9 } else { 0.0 }),
            renew,
            ..turned(0, false)
        });
        let sum = |of: fn(&Reading) -> u64| readings.iter().map(of).sum::<u64>();
        (
            sum(|reading| reading.all.0),
            sum(|reading| reading.all.1),
            sum(|reading| reading.all.2),
            sum(|reading| reading.left.2),
        )
    };
    let (asked, hits, fills, renewed) = run(false);
    assert!(
        renewed == 0 && fills * 100 >= asked * 15,
        "{fills} of {asked}"
    );
    let kept = run(true);
    assert_eq!(kept.0, asked);
    assert!(
        kept.2 * 100 <= asked && kept.2 + kept.3 + kept.1 == asked,
        "{kept:?}"
    );
    assert!(kept.1.abs_diff(hits) * 200 <= asked, "{kept:?} {hits}");
    assert!(kept.3 * 100 >= asked * 15, "{kept:?}");
}

/// Across the first five tested sizes, the half-rate recency sketch estimates hit fractions within 0.03 of the full-rate sketch’s estimates.
#[test]
fn outside_probe_half_of_the_keys_reads_a_recency_orders_hits_and_the_present_order_stands_under_them()
 {
    let run = |order: u8, rates: &[f64]| {
        REUSE.with(|reuse| {
            *reuse.borrow_mut() = Reuse {
                rates: rates.to_vec(),
                salts: 1,
                objects: 0,
            };
        });
        let readings = large_objects(&Settings {
            mib: 256,
            payloads: 1.0e6,
            requests: 12 * 10 * 2480,
            universe: 1.0,
            extents: 1,
            headroom: (1, 1),
            flight: 0,
            turn: 0,
            life: 10,
            order: (order, 20),
            ..turned(0, false)
        });
        REUSE.with(|reuse| *reuse.borrow_mut() = Reuse::default());
        (later_half(&readings).0, READS.with(RefCell::take))
    };
    let (present, reads) = run(0, &[1.0, 0.5]);
    let [(_, whole, all), (_, sample, _)] = &reads[..] else {
        panic!("{reads:?}");
    };
    for at in 0..5 {
        let (count, estimate) = (whole.shares[at].2, sample.shares[at].2);
        assert!((count - estimate).abs() < 0.03, "{at} {count} {estimate}");
    }
    let own = whole.shares[0].2;
    assert!(own >= 0.75 && whole.shares[1].2 >= 0.89, "{whole:?}");
    assert!(present + 0.30 <= own, "{present} {own}");
    assert!((present - all[0].2).abs() <= 0.05, "{present} {all:?}");
    let (split, _) = run(3, &[]);
    assert!((split - own).abs() <= 0.10, "{split} {own}");
}

/// The pool sizes in MiB that the sketches of a replay count against.
const REPLAY_POOLS: [u64; 10] = [
    256, 512, 1024, 2048, 4096, 8192, 16384, 32768, 65536, 131_072,
];
/// The upper bounds of the unit groups of [`Law::sized`]: the units of one extent by doubling, then 4, 17 and 66 extents and every count above.
const SIZED: [u64; 11] = [1, 2, 4, 8, 16, 32, 63, 252, 1071, 4158, u64::MAX];

/// Counts of one span of a recorded stream. A key takes the size of its first response in the span, and a key whose record passes the replay's cap of extents is counted in `above` and `above_units` alone.
#[derive(Debug, Clone, Default, PartialEq)]
struct Law {
    lines: u64,
    bytes: u64,
    /// The keys above the cap, their requests and those requests' bytes.
    above: (u64, u64, u64),
    /// The units the requests above the cap would charge.
    above_units: u64,
    /// The held keys above one extent, their requests, the units those requests ask for, the units those keys charge, the keys among them asked for once, and the requests among theirs whose response differs in size from the key's first.
    spanning: (u64, u64, u64, u64, u64, u64),
    /// The requests whose response differs in size from their key's first.
    resized: u64,
    keys: u64,
    key_units: u64,
    request_units: u64,
    /// The keys by their requests in the span (1, 2, 3 to 4, and on by doubling to 65 or more), and the requests of the keys of each group.
    asked: [(u64, u64); BUCKETS],
    /// The requests by the units their key charges, grouped by [`SIZED`], and the units of each group's requests.
    sized: [(u64, u64); 11],
}

/// The requests of one span of a recorded stream in file order, each a key and its class index, with the span's counts.
struct Recorded {
    requests: Vec<(u64, u16)>,
    law: Law,
}

/// The units one extent charges for `payload` bytes of metadata and body: the record's header and the payload in whole units.
fn extent_units(payload: u64) -> u64 {
    (header_bytes(payload, u64::from(CHUNK_LEN)) + payload).div_ceil(IO_UNIT as u64)
}

/// The extents and the units a response of `bytes` charges as one record with the workload's metadata: each extent but the last carries a full payload, and the last charges its own header and what is left.
fn charge_of(bytes: u64) -> (u64, u64) {
    let payload = bytes.saturating_add(METADATA as u64);
    let extents = payload.div_ceil(EXTENT_PAYLOAD).max(1);
    let tail = payload - (extents - 1) * EXTENT_PAYLOAD;
    let full = extent_units(EXTENT_PAYLOAD);
    (extents, (extents - 1) * full + extent_units(tail))
}

/// The units a response of `bytes` charges under a cap of `cap` extents, or `None` for a record above the cap. The class index of a held response is its units less one.
fn units_of(bytes: u64, cap: u64) -> Option<u64> {
    let (extents, units) = charge_of(bytes);
    (extents <= cap).then_some(units)
}

/// Reads `count` lines of the file at `path` behind its first `skip` lines, holding each key whose first response spans at most `cap` extents. Each line holds a key as a signed decimal and a response size in bytes, with one space between them.
fn recorded(path: &std::path::Path, skip: u64, count: u64, cap: u64) -> Recorded {
    use std::io::BufRead;
    let file = std::fs::File::open(path).unwrap_or_else(|error| panic!("{path:?}: {error}"));
    let lines = std::io::BufReader::with_capacity(1 << 20, file).lines();
    let mut law = Law::default();
    let mut first: HashMap<u64, (u64, u64)> = HashMap::new();
    let mut requests = Vec::new();
    let mut seconds = Vec::new();
    let one = extent_units(EXTENT_PAYLOAD);
    for (at, line) in lines.enumerate().skip(skip as usize).take(count as usize) {
        let line = line.unwrap_or_else(|error| panic!("line {}: {error}", at + 1));
        let mut words = line.split(' ');
        let (Some(key), Some(bytes), second, None) =
            (words.next(), words.next(), words.next(), words.next())
        else {
            panic!("line {}: {line:?}", at + 1);
        };
        let (Ok(key), Ok(bytes)) = (key.parse::<i64>(), bytes.parse::<u64>()) else {
            panic!("line {}: {line:?}", at + 1);
        };
        let second = second.map(|word| {
            (word.parse::<u32>()).unwrap_or_else(|_| panic!("line {}: {line:?}", at + 1))
        });
        let key = key as u64;
        law.lines += 1;
        law.bytes = law.bytes.saturating_add(bytes);
        let entry = first.entry(key).or_insert((bytes, 0));
        entry.1 += 1;
        law.resized += u64::from(entry.0 != bytes);
        let Some(units) = units_of(entry.0, cap) else {
            law.above.1 += 1;
            law.above.2 = law.above.2.saturating_add(bytes);
            law.above_units += charge_of(entry.0).1;
            continue;
        };
        requests.push((key, u16::try_from(units - 1).expect("a class index")));
        seconds.extend(second);
        law.request_units += units;
        let group = &mut law.sized[SIZED.partition_point(|&bound| bound < units)];
        *group = (group.0 + 1, group.1 + units);
        if units > one {
            law.spanning.1 += 1;
            law.spanning.2 += units;
            law.spanning.5 += u64::from(entry.0 != bytes);
        }
    }
    assert_eq!(law.lines, count, "{path:?} behind {skip} lines");
    assert!(
        seconds.is_empty() || seconds.len() == requests.len(),
        "{path:?}: {} seconds for {} requests",
        seconds.len(),
        requests.len()
    );
    assert!(
        seconds.windows(2).all(|pair| pair[0] <= pair[1]),
        "{path:?}: a second below the one before"
    );
    SECONDS.with(|held| *held.borrow_mut() = seconds);
    for &(bytes, asked) in first.values() {
        let Some(units) = units_of(bytes, cap) else {
            law.above.0 += 1;
            continue;
        };
        law.keys += 1;
        law.key_units += units;
        if units > one {
            law.spanning.0 += 1;
            law.spanning.3 += units;
            law.spanning.4 += u64::from(asked == 1);
        }
        let group = asked.saturating_sub(1).checked_ilog2();
        let group = group.map_or(0, |bits| bits as usize + 1).min(BUCKETS - 1);
        law.asked[group].0 += 1;
        law.asked[group].1 += asked;
    }
    Recorded { requests, law }
}

impl Law {
    fn print(&self, name: &str) {
        let requests = self.lines - self.above.1;
        let share = |part: u64, whole: u64| part as f64 / whole.max(1) as f64;
        println!(
            "RS {name} law lines={} bytes={} above_keys={} above_requests={} above_bytes={} above_request_share={:.5} above_byte_share={:.5} resized={} requests={requests} keys={} key_units={} request_units={} units_a_key={:.3} units_a_request={:.3} requests_a_key={:.3}",
            self.lines,
            self.bytes,
            self.above.0,
            self.above.1,
            self.above.2,
            share(self.above.1, self.lines),
            share(self.above.2, self.bytes),
            self.resized,
            self.keys,
            self.key_units,
            self.request_units,
            share(self.key_units, self.keys),
            share(self.request_units, requests),
            share(requests, self.keys),
        );
        println!(
            "RS {name} law asked_keys={} asked_requests={} key_shares={} request_shares={} sized={} sized_shares={}",
            joined(self.asked.iter().map(|group| group.0)),
            joined(self.asked.iter().map(|group| group.1)),
            joined((self.asked.iter()).map(|group| format!("{:.5}", share(group.0, self.keys)))),
            joined((self.asked.iter()).map(|group| format!("{:.5}", share(group.1, requests)))),
            joined(self.sized.iter().map(|sized| sized.0)),
            joined((self.sized.iter()).map(|sized| format!("{:.5}", share(sized.0, requests)))),
        );
        println!(
            "RS {name} law above_units={} sized_units={} spanning_keys={} spanning_requests={} spanning_request_units={} spanning_key_units={} spanning_once_keys={} spanning_resized={}",
            self.above_units,
            joined(self.sized.iter().map(|sized| sized.1)),
            self.spanning.0,
            self.spanning.1,
            self.spanning.2,
            self.spanning.3,
            self.spanning.4,
            self.spanning.5,
        );
    }
}

/// The settings of one replay of a recorded stream.
#[derive(Debug, Clone)]
struct Replay {
    path: std::path::PathBuf,
    skip: u64,
    requests: u64,
    /// The pool in MiB; 0 runs no storage.
    mib: u64,
    /// The eviction order of `crate::storage::outside_order` and its probation share in hundredths.
    order: (u8, u64),
    /// An in-memory queue ahead of the device in thousandths of the payload, and a list of refused keys as a multiple of the keys the payload holds at the stream's mean charge. With neither, every miss is filled; with the list alone, a miss is filled at its key's second miss while listed.
    admit: (u64, f64),
    /// The rates of the sketches fed with the stream, and the sketches at each rate below 1.
    rates: Vec<f64>,
    salts: u64,
    /// The idle turns a refused fill is tried again behind, one a refusal; the refusal behind the last gives the fill up.
    waits: u32,
    /// The most extents a held object spans; 1 holds the objects of one extent alone.
    cap: u64,
    /// The allocator's `SPAN_FIT` and `SPAN_FUND` settings, and the extents a fill above one extent places a turn (0 places them in the fill's one call).
    fit: (u8, bool, u32),
    /// The refusals the run prints with the domain's reading at each.
    trace: u64,
    /// Under the list, whether a key above one extent is filled at its third miss while listed, in place of its second.
    late: bool,
    /// With `log.0 = 0`, storage controls eviction. With `log.0 > 0`, a resident needs at least `log.0` hits since its last write to qualify for a rewrite at its turn.
    log: (u32, u64),
    /// The pool and the list start empty at request `from`. The full span sets each key's size and the law.
    from: u64,
    /// When `open` is true, a miss under the list alone proceeds to a fill attempt until the pool's first eviction. The list decides from the request after that eviction on.
    open: bool,
    /// When `heard` is true, the list records each miss that proceeds to a fill attempt while the pool is open.
    heard: bool,
    /// The replay prints step counts at one-based multiples of `every` measured from the span's start. Zero leaves the tenth-span reporting active.
    every: u64,
}

/// One half of a replay: the requests, the hits (those served from the queue among them), the units asked for and hit, the fills that were placed and their units, the payload bytes written to the device, the refusals the fills took, the fills given up and their units, the placed and the given-up fills above 32 units, the objects that left the queue for the device and those it dropped, and the eviction's victims.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Tally {
    requests: u64,
    hits: u64,
    front_hits: u64,
    asked_units: u64,
    hit_units: u64,
    fills: u64,
    fill_units: u64,
    written: u64,
    refused: u64,
    unfilled: u64,
    unfilled_units: u64,
    large: (u64, u64),
    promoted: u64,
    dropped: u64,
    evicted: u64,
    /// The requests for keys above one extent, their hits, the units they ask for and the units hit.
    spanning: (u64, u64, u64, u64),
    /// The fills above one extent that were placed, their units, those given up, their units, and the payload bytes that fills above one extent wrote in tries that ended refused.
    spanning_fills: (u64, u64, u64, u64, u64),
    /// The ledger's free payload bytes at 100 points of the half: their sum, the readings, the least and the most.
    free: (u64, u64, u64, u64),
    /// `writes` counts payload write commands, commands starting where the preceding command ended, and commands after merging adjacent writes up to 1 MiB, respectively.
    writes: (u64, u64, u64),
    log: Turned,
}

impl Tally {
    fn print(&self, name: &str, part: &str) {
        let of = |part: u64, whole: u64| part as f64 / whole.max(1) as f64;
        println!(
            "RS {name} {part} requests={} hits={} front_hits={} hit_share={:.5} unit_hit_share={:.5} fills={} fills_a_request={:.5} fill_units={} written={} written_a_request={:.1} refused={} unfilled={} unfilled_units={} large_fills={} large_unfilled={} promoted={} dropped={} evicted={}",
            self.requests,
            self.hits,
            self.front_hits,
            of(self.hits, self.requests),
            of(self.hit_units, self.asked_units),
            self.fills,
            of(self.fills, self.requests),
            self.fill_units,
            self.written,
            of(self.written, self.requests),
            self.refused,
            self.unfilled,
            self.unfilled_units,
            self.large.0,
            self.large.1,
            self.promoted,
            self.dropped,
            self.evicted,
        );
        println!(
            "RS {name} {part} spanning requests={} hits={} hit_share={:.5} asked_units={} hit_units={} fills={} fill_units={} unfilled={} unfilled_units={} refused_bytes={} asked_units_all={} hit_units_all={} free_readings={} free_mean_bytes={} free_least_bytes={} free_most_bytes={}",
            self.spanning.0,
            self.spanning.1,
            of(self.spanning.1, self.spanning.0),
            self.spanning.2,
            self.spanning.3,
            self.spanning_fills.0,
            self.spanning_fills.1,
            self.spanning_fills.2,
            self.spanning_fills.3,
            self.spanning_fills.4,
            self.asked_units,
            self.hit_units,
            self.free.1,
            self.free.0 / self.free.1.max(1),
            self.free.2,
            self.free.3,
        );
        println!(
            "RS {name} {part} log payload_writes={} adjacent_writes={} joined_writes={} removed={} rewritten={} rewritten_units={} reread_commands={} lost={} unplaced={}",
            self.writes.0,
            self.writes.1,
            self.writes.2,
            self.log.removed,
            self.log.rewritten,
            self.log.rewritten_units,
            self.log.reread,
            self.log.lost,
            self.log.unplaced,
        );
    }
}

/// `lost` counts residents the storage evicted before their turn; `unplaced` counts abandoned rewrites. `reread` counts read commands, and `rewritten_units` counts units written.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Turned {
    removed: u64,
    rewritten: u64,
    rewritten_units: u64,
    reread: u64,
    lost: u64,
    unplaced: u64,
}

impl Turned {
    fn add(&mut self, other: Self) {
        self.removed += other.removed;
        self.rewritten += other.rewritten;
        self.rewritten_units += other.rewritten_units;
        self.reread += other.reread;
        self.lost += other.lost;
        self.unplaced += other.unplaced;
    }
}

/// The log processes residents in write order. At each turn, it invalidates a resident with fewer than `keep` hits since its last write. Otherwise, it attempts to reread and refill the resident; a successful rewrite returns the resident to the back of the queue.
struct DeviceLog {
    keep: u32,
    scale: u64,
    stamp: u64,
    order: VecDeque<(u64, u64)>,
    /// Each resident's stamp and its hits since its write.
    live: HashMap<u64, (u64, u32)>,
}

impl DeviceLog {
    fn new(keep: u32, scale: u64) -> Self {
        Self {
            keep,
            scale,
            stamp: 0,
            order: VecDeque::new(),
            live: HashMap::new(),
        }
    }

    fn wrote(&mut self, key: u64) {
        self.stamp += 1;
        self.live.insert(key, (self.stamp, 0));
        self.order.push_back((key, self.stamp));
    }

    fn hit(&mut self, key: u64) {
        if let Some(resident) = self.live.get_mut(&key) {
            resident.1 = resident.1.saturating_add(1);
        }
    }

    fn forget(&mut self, key: u64) -> bool {
        self.live.remove(&key).is_some()
    }

    fn oldest(&mut self) -> Option<(u64, u32)> {
        loop {
            let (key, stamp) = self.order.pop_front()?;
            if let Some(&(live, hits)) = self.live.get(&key)
                && live == stamp
            {
                self.live.remove(&key);
                return Some((key, hits));
            }
        }
    }

    /// The log processes residents in write order until the pool ledger reports at least `units` free units or the log is empty.
    fn room(
        &mut self,
        run: &mut Run<'_>,
        ops: &mut impl Ops,
        units: u64,
        classes: &HashMap<u64, u16>,
        versions: &mut HashMap<u64, u64>,
    ) -> Turned {
        let mut turned = Turned::default();
        for _ in 0..2 * self.order.len() {
            if free_units(run.storage) >= units {
                break;
            }
            let Some((key, hits)) = self.oldest() else {
                break;
            };
            let class = usize::from(classes[&key]);
            let request = |op: Op, version: u64| Request {
                op,
                key,
                version,
                class,
            };
            let sized = self.scale == 0 || u64::from(hits) * self.scale > class as u64;
            let keep = hits >= self.keep && sized;
            if keep {
                let outcome = run.one(ops, request(Op::Get, 1));
                let (reads, _, _) = run.take();
                match outcome {
                    Outcome::Hit => turned.reread += reads.len() as u64,
                    Outcome::Miss => {
                        turned.lost += 1;
                        continue;
                    }
                    other => panic!("get {key}: {other:?}"),
                }
            }
            let outcome = run.one(ops, request(Op::Invalidate, 1));
            assert_eq!(outcome, Outcome::Acked, "invalidate {key}");
            if !keep {
                turned.removed += 1;
                continue;
            }
            let fill = request(Op::Fill, version(versions, key));
            let mut tries = 0u32;
            let placed = loop {
                match run.one(ops, fill) {
                    Outcome::Acked => break true,
                    Outcome::Refused if tries == run.waits => break false,
                    Outcome::Refused => {
                        tries += 1;
                        run.idle(ops);
                    }
                    other => panic!("fill {fill:?}: {other:?}"),
                }
            };
            run.take();
            match placed {
                true => {
                    self.wrote(key);
                    turned.rewritten += 1;
                    turned.rewritten_units += class as u64 + 1;
                }
                false => turned.unplaced += 1,
            }
        }
        turned
    }
}

fn free_units(storage: &Storage<TestPlatform>) -> u64 {
    let ledger = (storage.pool_report())
        .and_then(|report| report.ledger)
        .expect("the pool's ledger");
    ledger.raw.free as u64 / IO_UNIT as u64
}

/// The classes of a replay, one for each count of units a record of at most `cap` extents can charge, and the shape of a pool of `bytes` that holds them at one command an extent. The class of `units` units holds the longest body whose record charges that many: full extents and a last extent of the units left.
fn replay_shape(bytes: u64, cap: u64) -> (Vec<Class>, Shape) {
    let unit = IO_UNIT as u64;
    let one = extent_units(EXTENT_PAYLOAD);
    let set: Vec<Class> = (1..=cap * one)
        .map(|units| {
            let full = (units - 1) / one;
            let last = units - full * one;
            let mut payload = (last * unit).min(EXTENT_PAYLOAD);
            while extent_units(payload) > last {
                payload -= 1;
            }
            Class {
                metadata: METADATA,
                body: (full * EXTENT_PAYLOAD + payload) as usize - METADATA,
            }
        })
        .collect();
    let shape = Shape {
        bytes,
        keys: match setting("OUTSIDE_RS_SLOTS", 0u64) {
            0 => bytes / unit / 2 + 256,
            slots => slots - 1,
        },
        classes: set.clone(),
        concurrency: 8,
        record: (!COMPOSED.with(std::cell::Cell::get))
            .then(|| Record::parse(ST1.as_bytes()).expect("a shape record")),
        cpus: None,
    };
    (set, shape)
}

/// Feeds every request to a recency sketch and a set of miniature caches at each of `rates`, counted over the later half, and prints each pair's reading against the pools of [`REPLAY_POOLS`].
fn sketched(name: &str, requests: &[(u64, u16)], rates: &[f64], salts: u64) -> Vec<Pair> {
    BUDGET.with(|budget| budget.set(Some(RAISED)));
    GUARD.with(|guard| guard.set(Some(RAISED)));
    let pools: Vec<u64> = (REPLAY_POOLS.iter())
        .map(|&mib| {
            let (_, shape) = replay_shape(mib << 20, 1);
            let layout = shape.admitted().expect("an admitted layout");
            shape.payload(&layout).expect("a payload") as u64 / IO_UNIT as u64
        })
        .collect();
    let mut sketches: Vec<Fed> = Vec::new();
    for &rate in rates {
        let salts = match rate < 1.0 {
            true => salts.max(1),
            false => 1,
        };
        sketches.extend((0..salts).map(|salt| Fed {
            rate,
            salt,
            sketch: Sketch::new(rate, salt + 1, &pools),
            small: Small::new(rate, salt + 1, &pools),
            nanos: (0, 0),
        }));
    }
    let mut batch: Vec<(u64, u64)> = Vec::with_capacity(1 << 12);
    for (at, &(key, class)) in requests.iter().enumerate() {
        if at == requests.len() / 2 {
            offer(&mut sketches, &mut batch);
            for fed in &mut sketches {
                fed.sketch.count();
                fed.small.count();
            }
        }
        batch.push((key, u64::from(class) + 1));
        if batch.len() == batch.capacity() {
            offer(&mut sketches, &mut batch);
        }
    }
    offer(&mut sketches, &mut batch);
    let draws = requests.len().max(1) as f64;
    let mut reads = Vec::new();
    for fed in &sketches {
        let (read, small) = (fed.sketch.read(), fed.small.read());
        println!(
            "RS {name} reuse rate={} salt={} offered={} sampled={} most_keys={} nanos_a_draw={:.2} sieve_nanos_a_draw={:.2} pools_mib={} units={} raw={} adjusted={} sieve_raw={} sieve_adjusted={} left={}",
            fed.rate,
            fed.salt,
            read.requests.0,
            read.requests.1,
            read.most,
            fed.nanos.0 as f64 / draws,
            fed.nanos.1 as f64 / draws,
            joined(REPLAY_POOLS.iter()),
            joined(read.shares.iter().map(|share| share.0)),
            joined(read.shares.iter().map(|share| format!("{:.5}", share.1))),
            joined(read.shares.iter().map(|share| format!("{:.5}", share.2))),
            joined(small.iter().map(|share| format!("{:.5}", share.1))),
            joined(small.iter().map(|share| format!("{:.5}", share.2))),
            joined(read.left.iter()),
        );
        reads.push((fed.rate, read, small));
    }
    reads
}

/// The replay processes `requests` one at a time on an initially empty `replay.mib` MiB pool and returns separate tallies for each half of `requests`. After a fill refusal, the replay idles one turn before each of up to `replay.waits` retries. Exhausting the retries leaves the key a miss. A miss on a listed key triggers an immediate fill. The queue holds other misses. On dequeue, the replay fills the object if a request arrived for it while queued; otherwise, the replay lists its key. In list-only mode, a miss on an unlisted key adds the key to the list. With `replay.open`, such a miss triggers a fill until the pool's first eviction; `replay.heard` also lists the key during that interval. With `replay.late`, the third miss while listed triggers a fill for an object larger than one extent. `replay.fit` controls the allocator's span fit and the placement of fills larger than one extent across turns. When `replay.every` is nonzero, the replay prints cumulative counts every `replay.every` requests.
fn stored(name: &str, replay: &Replay, requests: &[(u64, u16)], law: &Law) -> [Tally; 2] {
    let unit = IO_UNIT as u64;
    let one = extent_units(EXTENT_PAYLOAD);
    let (set, shape) = replay_shape(replay.mib << 20, replay.cap);
    // The cell's layout holds an entry for each key and each extent of the largest class. A pool that holds objects above one extent takes the entries its payload can hold: two a key and one for each full extent of the payload.
    ENTRIES.with(|entries| {
        entries.set((replay.cap > 1).then(|| 2 * shape.keys + shape.bytes / unit / one));
    });
    BUDGET.with(|budget| budget.set(Some(RAISED)));
    GUARD.with(|guard| guard.set(Some(RAISED)));
    HEADROOM.with(|marks| marks.set(Some((1, 1))));
    crate::storage::outside_order::set(replay.order.0, replay.order.1);
    crate::storage::outside_place::set(
        replay.order.0,
        replay.order.1,
        setting("OUTSIDE_RS_YOUNG", 0),
        setting("OUTSIDE_RS_SCAN", 4096),
    );
    crate::storage::extent::SPAN_FIT.with(|setting| setting.set(replay.fit.0));
    crate::storage::extent::SPAN_FUND.with(|setting| setting.set(replay.fit.1));
    TURN_EXTENTS.with(|setting| setting.set(replay.fit.2));
    TURN_WAITS.with(|setting| setting.set(256));
    FILLED.with(|filled| filled.borrow_mut().clear());
    crate::storage::extent::SPAN_LOG.with(|log| std::mem::take(&mut *log.borrow_mut()));
    let life = LIFE.with(std::cell::Cell::get);
    let seconds = SECONDS.with(|held| std::mem::take(&mut *held.borrow_mut()));
    let clocked = !seconds.is_empty();
    let lifetime = life.lifetime_seconds * NANOS;
    assert!(
        seconds.len() == requests.len() || (seconds.is_empty() && lifetime == 0),
        "{} seconds for {} requests under a lifetime of {} s",
        seconds.len(),
        requests.len(),
        life.lifetime_seconds
    );
    outside_deadline::set(
        life.keep_seconds * NANOS,
        if life.renew { lifetime } else { 0 },
        life.rest_seconds * NANOS,
    );
    outside_deadline::take_renewed();
    EXPIRES_AT.with(|at| at.set(u64::MAX));
    let layout = shape.admitted().expect("an admitted layout");
    let payload = shape.payload(&layout).expect("a payload") as u64;
    let scratch = Scratch::new();
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &shape);
    rig.budget = RAISED;
    super::owner::zero(&mut rig, scratch.path(), &shape, &mut || Ok(())).expect("a zeroed device");
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    assert_eq!(record.open, Opened::Cold, "{record:?}");
    let control = rig.control().cloned().expect("an attached disk");
    control.clear_capture();
    crate::storage::outside_flash::start(shape.bytes, layout.units * unit);
    crate::storage::outside_arm::start(shape.bytes, layout.units * unit);
    let storage = tenure.volume().storage();
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &set).expect("a reader");
    let mut run = Run {
        storage,
        control,
        prefix: layout.units * unit,
        waits: replay.waits,
        id: 0,
        reads: Vec::new(),
        writes: Vec::new(),
        tokens: HashSet::new(),
        outstanding: 0,
        peak: 0,
        published: 0,
        window: Window::default(),
        others: Vec::new(),
        dump: (0, 0),
        digest: 0,
        last_end: None,
        now: 0,
        work: 1 << 20,
        domain: None,
        last: (0, 0, false),
        lived: Lived::default(),
    };
    let mut traced = 0u64;
    let fit = payload / unit * law.keys.max(1) / law.key_units.max(1);
    let mut front = (replay.admit.0 > 0).then(|| Front::new(payload / 1000 * replay.admit.0));
    let mut listed =
        (replay.admit.1 > 0.0).then(|| Listed::new((fit as f64 * replay.admit.1) as usize));
    let mut second = (replay.admit.1 > 0.0 && replay.late)
        .then(|| Listed::new((fit as f64 * replay.admit.1) as usize));
    let mut log = (replay.log.0 > 0).then(|| DeviceLog::new(replay.log.0, replay.log.1));
    let mut memory = Some(MEMORY.with(std::cell::Cell::get))
        .filter(|&limit| limit > 0)
        .map(Memory::new);
    let mut served = Served::default();
    let (by_size, seed) = BY_SIZE.with(std::cell::Cell::get);
    let mut chance = SplitMix64::new(seed);
    let mut turned = (0u64, 0u64);
    println!(
        "RS {name} pool payload_bytes={payload} slots={} prefix_units={} fit_keys={fit} queue_bytes={} list_keys={} memory_units={} composed={}",
        shape.keys + 1,
        { layout.units },
        payload / 1000 * replay.admit.0,
        (fit as f64 * replay.admit.1) as usize,
        MEMORY.with(std::cell::Cell::get),
        COMPOSED.with(std::cell::Cell::get),
    );
    let classes: HashMap<u64, u16> = requests.iter().copied().collect();
    let mut versions = HashMap::new();
    let mut tallies = [Tally::default(); 2];
    let (mut leave, mut gone) = (Vec::new(), Vec::new());
    let (half, tenth) = (requests.len() / 2, (requests.len() / 10).max(1));
    let sample = (requests.len() / 200).max(1);
    let (mut base, mut last) = (0u64, Tally::default());
    let started = std::time::Instant::now();
    let from = (replay.from as usize).min(requests.len());
    let (reopen_at, parts) = REOPEN.with(std::cell::Cell::get);
    let every = REOPEN_EVERY.with(std::cell::Cell::get);
    let mut due = every;
    let mut open = replay.open;
    let mut filled_at: HashMap<u64, u32> = HashMap::new();
    let mut stood: HashMap<u64, u32> = HashMap::new();
    let mut fresh: HashMap<u64, u32> = HashMap::new();
    let waited = |tick: u32, since: u32| GAP_SECONDS.partition_point(|&bound| bound < tick - since);
    let mut marked = false;
    let lived_line = |run: &Run<'_>, tallies: &[Tally; 2], at: usize, second: u32, mark: &str| {
        let sum = |of: fn(&Tally) -> u64| of(&tallies[0]) + of(&tallies[1]);
        let (residents, gone) = match (mark, run.now) {
            ("step", _) | (_, 0) => (0, 0),
            (_, now) => outside_deadline::standing(run.storage, now),
        };
        let lived = run.lived;
        println!(
            "RS {name} life at={at} second={second} requests={} hits={} fills={} fill_units={} unfilled={} refused={} written={} free_units={} renewed={} renewed_units={} miss_first={} miss_expired={} miss_evicted={} expired={} sweep_visits={} most_sweep={} sweep_calls={} evicted={} evicted_gone={} evicted_fresh={} maintain_calls={} maintain_nanos={} again_hit={} again_lost={} again_expired={} rewritten={} touched={} fresh_hit_by={} fresh_lost_by={} again_hit_by={} again_lost_by={} residents={residents} standing_gone={gone} mark={mark}",
            sum(|half| half.requests),
            sum(|half| half.hits),
            sum(|half| half.fills),
            sum(|half| half.fill_units),
            sum(|half| half.unfilled),
            sum(|half| half.refused),
            run.published,
            free_units(run.storage),
            lived.renewed,
            lived.renewed_units,
            lived.miss_first,
            lived.miss_expired,
            lived.miss_evicted,
            lived.expired,
            lived.sweep_visits,
            lived.most_sweep,
            lived.sweep_calls,
            lived.evicted,
            lived.evicted_gone,
            lived.evicted_fresh,
            lived.maintain_calls,
            lived.maintain_nanos,
            lived.again_hit,
            lived.again_lost,
            lived.again_expired,
            lived.rewritten,
            lived.touched,
            joined(lived.fresh_hit_by.iter()),
            joined(lived.fresh_lost_by.iter()),
            joined(lived.again_hit_by.iter()),
            joined(lived.again_lost_by.iter()),
        );
    };
    for (at, &(key, class)) in requests.iter().enumerate().skip(from) {
        if parts != 0 && at as u64 == reopen_at {
            let stood =
                outside_order::reopen(storage, parts & 1 != 0, parts & 2 != 0, parts & 4 != 0);
            println!(
                "RS {name} reopen at={at} parts={parts} members={} visited={} hand={:?}",
                stood.members.len(),
                stood.visited.len(),
                stood.hand,
            );
        }
        let tick = seconds.get(at).copied().unwrap_or(0);
        if parts != 0 && every != 0 && tick >= due {
            let stood =
                outside_order::reopen(storage, parts & 1 != 0, parts & 2 != 0, parts & 4 != 0);
            println!(
                "RS {name} reopen at={at} second={tick} parts={parts} members={} visited={} hand={:?}",
                stood.members.len(),
                stood.visited.len(),
                stood.hand,
            );
            due = tick - tick % every + every;
        }
        if clocked && !marked && tick >= WEEK3_SECOND {
            marked = true;
            lived_line(&run, &tallies, at, tick, "week3");
        }
        if clocked {
            run.now = NANOS * (1 + u64::from(tick));
            run.storage.platform.ticks(&[Some(run.now)]);
        }
        if lifetime > 0 {
            EXPIRES_AT.with(|cell| cell.set(run.now + lifetime));
        }
        let mut rewriting = false;
        if open && run.window.evicted > 0 {
            open = false;
            println!(
                "RS {name} first_eviction at={at} requests={} hits={} fills={} written={} published_payloads={:.3} free_units={}",
                tallies[0].requests + tallies[1].requests,
                tallies[0].hits + tallies[1].hits,
                tallies[0].fills + tallies[1].fills,
                run.published,
                run.published as f64 / payload as f64,
                free_units(storage),
            );
        }
        if at == half {
            tallies[0].written = run.published;
            base = run.published;
            tallies[0].writes = run.window.written();
            tallies[0].evicted = run.print(name, payload).left.1;
        }
        let part = usize::from(at >= half);
        let tally = &mut tallies[part];
        let units = u64::from(class) + 1;
        tally.requests += 1;
        tally.asked_units += units;
        if units > one {
            tally.spanning.0 += 1;
            tally.spanning.2 += units;
            run.window.requests += 1;
        }
        leave.clear();
        if front.as_mut().is_some_and(|front| front.asked(key)) {
            tally.hits += 1;
            tally.front_hits += 1;
            tally.hit_units += units;
        } else {
            let get = Request {
                op: Op::Get,
                key,
                version: 1,
                class: usize::from(class),
            };
            match run.one(&mut ops, get) {
                Outcome::Hit => {
                    if let Some(since) = stood.remove(&key) {
                        run.lived.again_hit += 1;
                        run.lived.again_hit_by[waited(tick, since)] += 1;
                    }
                    if let Some(since) = fresh.remove(&key) {
                        run.lived.fresh_hit_by[waited(tick, since)] += 1;
                    }
                    tally.hits += 1;
                    tally.hit_units += units;
                    let commands = run.reads.len() as u64;
                    if memory.as_mut().is_some_and(|memory| memory.asked(key)) {
                        served.memory_hits += 1;
                        served.spared_commands += commands;
                    } else {
                        served.device_hits += 1;
                        served.read_commands += commands;
                        served.read_bytes += run
                            .reads
                            .iter()
                            .map(|&(start, end)| end - start)
                            .sum::<u64>();
                        if let Some(memory) = memory.as_mut() {
                            memory.enter(key, units);
                        }
                    }
                    if let Some(log) = log.as_mut() {
                        log.hit(key);
                    }
                    if units > one {
                        tally.spanning.1 += 1;
                        tally.spanning.3 += units;
                        let (reads, _, peak) = run.take();
                        run.window.whole += 1;
                        run.window.read.push(laid(&reads));
                        run.window.peak = run.window.peak.max(peak);
                    }
                }
                Outcome::Miss if outside_deadline::take_renewed() > 0 => {
                    run.lived.miss_expired += 1;
                    if stood.remove(&key).is_some() {
                        run.lived.again_expired += 1;
                    }
                    fresh.remove(&key);
                    if life.rewrite {
                        run.take();
                        let invalidate = Request {
                            op: Op::Invalidate,
                            ..get
                        };
                        let outcome = run.one(&mut ops, invalidate);
                        assert_eq!(outcome, Outcome::Acked, "invalidate {key}");
                        run.lived.rewritten += 1;
                        rewriting = true;
                        leave.push(key);
                    } else {
                        run.lived.renewed += 1;
                        run.lived.renewed_units += units;
                        filled_at.insert(key, tick);
                        stood.insert(key, tick);
                    }
                }
                Outcome::Miss => {
                    if let Some(since) = stood.remove(&key) {
                        run.lived.again_lost += 1;
                        run.lived.again_lost_by[waited(tick, since)] += 1;
                    }
                    if let Some(since) = fresh.remove(&key) {
                        run.lived.fresh_lost_by[waited(tick, since)] += 1;
                    }
                    if clocked {
                        let field = match filled_at.get(&key) {
                            None => &mut run.lived.miss_first,
                            Some(&filled)
                                if lifetime > 0
                                    && u64::from(tick - filled) >= life.lifetime_seconds =>
                            {
                                &mut run.lived.miss_expired
                            }
                            Some(_) => &mut run.lived.miss_evicted,
                        };
                        *field += 1;
                    }
                    if log.as_mut().is_some_and(|log| log.forget(key)) {
                        tally.log.lost += 1;
                    }
                    let twice = units > one && second.as_mut().is_some_and(|list| list.take(key));
                    let known = listed.as_mut().is_some_and(|list| list.take(key));
                    match (front.as_mut(), listed.as_mut()) {
                        _ if twice => leave.push(key),
                        _ if known && units > one && second.is_some() => {
                            second.as_mut().expect("the second list").list(key);
                            tally.dropped += 1;
                        }
                        _ if known => leave.push(key),
                        (Some(queue), list) => {
                            gone.clear();
                            queue.missed(key, units * unit, &mut leave, &mut gone);
                            tally.promoted += leave.len() as u64;
                            tally.dropped += gone.len() as u64;
                            if let Some(list) = list {
                                gone.iter().for_each(|&key| list.list(key));
                            }
                        }
                        (None, Some(list)) if open => {
                            if replay.heard {
                                list.list(key);
                            }
                            leave.push(key);
                        }
                        (None, Some(list)) => {
                            list.list(key);
                            tally.dropped += 1;
                        }
                        (None, None) => leave.push(key),
                    }
                    if by_size > 0 && front.is_none() && leave.last() == Some(&key) {
                        let odds = (by_size as f64 / (units * unit) as f64).min(1.0);
                        let draw = (chance.next_u64() >> 11) as f64 / (1u64 << 53) as f64;
                        if draw >= odds {
                            leave.pop();
                            turned = (turned.0 + 1, turned.1 + units);
                            if let Some(list) = listed.as_mut() {
                                list.list(key);
                            }
                        }
                    }
                }
                other => panic!("get {key}: {other:?}"),
            }
            run.take();
        }
        for &key in &leave {
            let class = classes[&key];
            let fill = Request {
                op: Op::Fill,
                key,
                version: version(&mut versions, key),
                class: usize::from(class),
            };
            let units = u64::from(class) + 1;
            if let Some(log) = log.as_mut() {
                let low =
                    (run.domain).map_or(2 * replay.cap * one + one, |domain| domain.low_units);
                // When `replay.cap > 1`, `spare` allows for a gap between `free_units` and `placeable_units`.
                let spare = if replay.cap > 1 { low / 4 } else { 0 };
                let turned = log.room(
                    &mut run,
                    &mut ops,
                    units + low + 3 * one + spare,
                    &classes,
                    &mut versions,
                );
                tally.log.add(turned);
            }
            let evicted = run.window.evicted;
            let mut tries = 0u32;
            let mut lost = 0u64;
            let placed = loop {
                let outcome = run.one(&mut ops, fill);
                if outcome == Outcome::Refused && traced < replay.trace {
                    traced += 1;
                    println!(
                        "RS {name} refused at={at} key={key} units={units} try={tries} reasons={:?} maintained={:?} domain={:?}",
                        run.window.reasons, run.last, run.domain,
                    );
                }
                match outcome {
                    Outcome::Acked => break true,
                    Outcome::Refused if tries == replay.waits => break false,
                    Outcome::Refused => {
                        tries += 1;
                        run.idle(&mut ops);
                        let (_, writes, _) = run.take();
                        lost += writes.iter().map(|&(start, end)| end - start).sum::<u64>();
                    }
                    other => panic!("fill {fill:?}: {other:?}"),
                }
            };
            crate::storage::extent::SPAN_LOG.with(|log| log.borrow_mut().placed.clear());
            if log.is_some() && run.window.evicted > evicted && traced < replay.trace {
                traced += 1;
                println!(
                    "RS {name} evicted at={at} key={key} units={units} victims={} free_units={} maintained={:?} domain={:?}",
                    run.window.evicted - evicted,
                    free_units(storage),
                    run.last,
                    run.domain,
                );
            }
            tally.refused += u64::from(tries) + u64::from(!placed);
            let (_, writes, _) = run.take();
            match placed {
                true => {
                    tally.fills += 1;
                    tally.fill_units += units;
                    tally.large.0 += u64::from(units > 32);
                    if clocked {
                        filled_at.insert(key, tick);
                        fresh.insert(key, tick);
                    }
                    if rewriting {
                        stood.insert(key, tick);
                        if life.touch {
                            let touch = Request {
                                op: Op::Get,
                                version: 1,
                                ..fill
                            };
                            let outcome = run.one(&mut ops, touch);
                            assert_eq!(outcome, Outcome::Hit, "touch {key}");
                            run.take();
                            run.lived.touched += 1;
                        }
                    }
                    if let Some(memory) = memory.as_mut() {
                        memory.enter(key, units);
                    }
                    if let Some(log) = log.as_mut() {
                        log.wrote(key);
                    }
                }
                false => {
                    tally.unfilled += 1;
                    tally.unfilled_units += units;
                    tally.large.1 += u64::from(units > 32);
                    lost += writes.iter().map(|&(start, end)| end - start).sum::<u64>();
                }
            }
            if units > one {
                tally.spanning_fills.4 += lost;
                match placed {
                    true => {
                        tally.spanning_fills.0 += 1;
                        tally.spanning_fills.1 += units;
                        run.window.fills += 1;
                        run.window.parts_filled += 1;
                        run.window.written.push(laid(&writes));
                        run.window.refused += u64::from(tries);
                        run.window.refused_fills += u64::from(tries > 0);
                        run.window.most_tries = run.window.most_tries.max(tries);
                    }
                    false => {
                        tally.spanning_fills.2 += 1;
                        tally.spanning_fills.3 += units;
                    }
                }
            }
        }
        if (at + 1) % sample == 0 {
            let ledger = (storage.pool_report())
                .and_then(|report| report.ledger)
                .expect("the pool's ledger");
            let free = ledger.raw.free as u64;
            let read = &mut tallies[part].free;
            *read = match read.1 {
                0 => (free, 1, free, free),
                _ => (
                    read.0 + free,
                    read.1 + 1,
                    read.2.min(free),
                    read.3.max(free),
                ),
            };
        }
        if (at + 1) % tenth == 0 {
            let mut now = tallies[0];
            for (sum, add) in [
                (&mut now.requests, tallies[1].requests),
                (&mut now.hits, tallies[1].hits),
                (&mut now.fills, tallies[1].fills),
            ] {
                *sum += add;
            }
            now.written = run.published;
            println!(
                "RS {name} tenth={} requests={} hits={} hit_share={:.5} fills={} written={} published_payloads={:.3} seconds={:.1}",
                (at + 1) / tenth,
                now.requests - last.requests,
                now.hits - last.hits,
                (now.hits - last.hits) as f64 / (now.requests - last.requests).max(1) as f64,
                now.fills - last.fills,
                now.written - last.written,
                run.published as f64 / payload as f64,
                started.elapsed().as_secs_f64(),
            );
            last = now;
        }
        if replay.every > 0 && (at as u64 + 1).is_multiple_of(replay.every) {
            if clocked {
                lived_line(&run, &tallies, at + 1, tick, "step");
            }
            let sum = |of: fn(&Tally) -> u64| of(&tallies[0]) + of(&tallies[1]);
            println!(
                "RS {name} step at={} requests={} hits={} fills={} fill_units={} dropped={} refused={} unfilled={} written={} free_units={} open={}",
                at + 1,
                sum(|half| half.requests),
                sum(|half| half.hits),
                sum(|half| half.fills),
                sum(|half| half.fill_units),
                sum(|half| half.dropped),
                sum(|half| half.refused),
                sum(|half| half.unfilled),
                run.published,
                free_units(storage),
                u8::from(open),
            );
            crate::storage::outside_flash::print(name, at + 1);
            crate::storage::outside_arm::print(name, at + 1);
            let order = outside_order::standing(storage);
            println!(
                "RS {name} order at={} members={} visited={} hand={:?}",
                at + 1,
                order.members.len(),
                order.visited.len(),
                order.hand,
            );
            let place = crate::storage::outside_place::read();
            let domain = run.domain;
            println!(
                "RS {name} place at={} short_calls={} run_calls={} run_victims={} run_units={} unit_victims={} unit_units={} visited={} cleared={} placed={} placed_costly={} scans={} unfound={} waited={} peeks={} evicted={} members={} placeable={} longest={}",
                at + 1,
                place.short_calls,
                place.run_calls,
                place.run_victims,
                place.run_units,
                place.unit_victims,
                place.unit_units,
                place.visited,
                place.cleared,
                place.placed,
                place.placed_costly,
                place.scans,
                place.unfound,
                place.waited,
                place.peeks,
                run.window.evicted,
                domain.map_or(0, |domain| domain.members),
                domain.map_or(0, |domain| domain.placeable_units),
                domain.map_or(0, |domain| domain.longest_run),
            );
            println!(
                "RS {name} served at={} memory_hits={} device_hits={} read_commands={} read_bytes={} spared_commands={} memory_keys={} memory_units={} payload_writes={}",
                at + 1,
                served.memory_hits,
                served.device_hits,
                served.read_commands,
                served.read_bytes,
                served.spared_commands,
                memory.as_ref().map_or(0, |memory| memory.held.len()),
                memory.as_ref().map_or(0, |memory| memory.used),
                run.window.payload_writes,
            );
        }
    }
    println!(
        "RS {name} served at=end memory_hits={} device_hits={} read_commands={} read_bytes={} spared_commands={} memory_keys={} memory_units={}",
        served.memory_hits,
        served.device_hits,
        served.read_commands,
        served.read_bytes,
        served.spared_commands,
        memory.as_ref().map_or(0, |memory| memory.held.len()),
        memory.as_ref().map_or(0, |memory| memory.used),
    );
    SERVED.with(|last| last.set(served));
    if clocked {
        let second = seconds.last().copied().unwrap_or(0);
        lived_line(&run, &tallies, requests.len(), second, "end");
    }
    LIVED.with(|last| last.set(run.lived));
    outside_deadline::set(0, 0, 0);
    EXPIRES_AT.with(|at| at.set(u64::MAX));
    tallies[1].written = run.published - base;
    tallies[1].writes = run.window.written();
    tallies[1].evicted = run.print(name, payload).left.1;
    crate::storage::outside_flash::print(name, requests.len());
    crate::storage::outside_arm::print(name, requests.len());
    crate::storage::outside_arm::finish(name);
    if STOP.with(std::cell::Cell::get) {
        let stood = outside_order::standing(storage);
        outside_order::reopen(storage, true, true, true);
        let made = outside_order::standing(storage);
        drop(run);
        drop(ops);
        super::owner::clean_stop(&mut rig, tenure, &mut || Ok(()))
            .unwrap_or_else(|cut| panic!("{}", cut.what));
        let storages = Storages::default();
        let (record, tenure) =
            super::owner::open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
        let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
        let opened = outside_order::standing(tenure.volume().storage());
        let mut ops = Local::new(&mut rig, &mut tenure, SEED, &set).expect("a reader");
        let mut keys: Vec<(u64, u16)> = classes.iter().map(|(&key, &class)| (key, class)).collect();
        keys.sort_unstable();
        let mut hits = 0u64;
        for (id, (key, class)) in keys.into_iter().enumerate() {
            let get = Request {
                op: Op::Get,
                key,
                version: 1,
                class: usize::from(class),
            };
            hits += u64::from(ended(&mut ops, id as u64 + 1, get) == Outcome::Hit);
        }
        println!(
            "RS {name} stop open={:?} reason={} fallback={} members={} visited={} hand={:?} opened_members={} opened_visited={} opened_hand={:?} same_order={} hits={hits}",
            record.open,
            record.reason_code,
            record.fallback,
            stood.members.len(),
            stood.visited.len(),
            stood.hand,
            opened.members.len(),
            opened.visited.len(),
            opened.hand,
            u8::from(made == opened),
        );
        REOPENED.with(|cell| {
            cell.replace(Some(Reopened {
                stood,
                made,
                opened,
                warm: record.open == Opened::Warm,
                hits,
            }))
        });
    }
    crate::storage::outside_order::set(0, 20);
    ENTRIES.with(|entries| entries.set(None));
    TURNED.with(|held| held.set(turned));
    if by_size > 0 {
        println!(
            "RS {name} by_size bytes={by_size} turned_away={} turned_away_units={}",
            turned.0, turned.1,
        );
    }
    crate::storage::extent::SPAN_FIT.with(|setting| setting.set(0));
    crate::storage::extent::SPAN_FUND.with(|setting| setting.set(false));
    TURN_EXTENTS.with(|setting| setting.set(0));
    tallies
}

/// Reads the span `replay` names, prints its law, feeds the sketches and replays the span on the pool, each where `replay` asks for it.
fn replayed(replay: &Replay) -> (Law, [Tally; 2], Vec<Pair>) {
    let Recorded { requests, law } =
        recorded(&replay.path, replay.skip, replay.requests, replay.cap);
    let name = format!(
        "skip={} lines={} mib={} order={} share={} queue={} list={} waits={} cap={} fit={} fund={} turn={} late={} log={} scale={}",
        replay.skip,
        replay.requests,
        replay.mib,
        replay.order.0,
        replay.order.1,
        replay.admit.0,
        replay.admit.1,
        replay.waits,
        replay.cap,
        replay.fit.0,
        replay.fit.1,
        replay.fit.2,
        replay.late,
        replay.log.0,
        replay.log.1,
    );
    law.print(&name);
    let reads = match replay.rates.is_empty() {
        true => Vec::new(),
        false => sketched(&name, &requests, &replay.rates, replay.salts),
    };
    let tallies = match replay.mib {
        0 => {
            SECONDS.with(|held| held.borrow_mut().clear());
            [Tally::default(); 2]
        }
        _ => stored(&name, replay, &requests, &law),
    };
    if replay.mib > 0 {
        tallies[0].print(&name, "first");
        tallies[1].print(&name, "later");
    }
    (law, tallies, reads)
}

/// Replays the recorded stream the environment names; each other setting has a default.
#[test]
fn outside_probe_replays_a_recorded_stream() {
    let path: String = setting("OUTSIDE_RS_PATH", String::new());
    if !asked() || path.is_empty() {
        return;
    }
    crate::storage::outside_flash::ask(&setting("OUTSIDE_RS_FLASH", String::new()));
    crate::storage::outside_arm::ask(&setting("OUTSIDE_RS_ARM", String::new()));
    let rates = setting("OUTSIDE_RS_REUSE", String::new());
    let tier: u64 = setting("OUTSIDE_RS_TIER", 0);
    MEMORY.with(|memory| memory.set((tier << 20) / IO_UNIT as u64));
    COMPOSED.with(|composed| composed.set(setting("OUTSIDE_RS_CELL", false)));
    LIFE.with(|life| {
        life.set(Life {
            lifetime_seconds: setting("OUTSIDE_RS_LIFE", 0),
            renew: setting("OUTSIDE_RS_RENEW", false),
            keep_seconds: setting("OUTSIDE_RS_KEEP", 0),
            rest_seconds: setting("OUTSIDE_RS_REST", 0),
            rewrite: setting("OUTSIDE_RS_REWRITE", false),
            touch: setting("OUTSIDE_RS_TOUCH", false),
        });
    });
    println!("RS life {:?}", LIFE.with(std::cell::Cell::get));
    REOPEN.with(|reopen| {
        reopen.set((
            setting("OUTSIDE_RS_REOPEN_AT", 0),
            setting("OUTSIDE_RS_REOPEN", 0),
        ));
    });
    REOPEN_EVERY.with(|every| every.set(setting("OUTSIDE_RS_REOPEN_EVERY", 0)));
    STOP.with(|stop| stop.set(setting("OUTSIDE_RS_STOP", false)));
    BY_SIZE.with(|by_size| {
        by_size.set((
            setting("OUTSIDE_RS_BYSIZE", 0),
            setting("OUTSIDE_RS_SEED", 50),
        ));
    });
    replayed(&Replay {
        path: path.into(),
        skip: setting("OUTSIDE_RS_SKIP", 0),
        requests: setting("OUTSIDE_RS_REQUESTS", 1_000_000),
        mib: setting("OUTSIDE_RS_MIB", 0),
        order: (
            setting("OUTSIDE_RS_ORDER", 0),
            setting("OUTSIDE_RS_SHARE", 20),
        ),
        admit: (
            setting("OUTSIDE_RS_QUEUE", 0),
            setting("OUTSIDE_RS_LIST", 0.0),
        ),
        rates: (rates.split(',').filter(|rate| !rate.is_empty()))
            .map(|rate| rate.parse().expect("a rate"))
            .collect(),
        salts: setting("OUTSIDE_RS_REUSE_SALTS", 3),
        waits: setting("OUTSIDE_RS_WAITS", 8),
        cap: setting("OUTSIDE_RS_CAP", 1),
        fit: (
            setting("OUTSIDE_RS_FIT", 0),
            setting("OUTSIDE_RS_FUND", false),
            setting("OUTSIDE_RS_TURN", 0),
        ),
        trace: setting("OUTSIDE_RS_TRACE", 0),
        late: setting("OUTSIDE_RS_LATE", false),
        log: (
            setting("OUTSIDE_RS_LOG", 0),
            setting("OUTSIDE_RS_LOG_SCALE", 0),
        ),
        from: setting("OUTSIDE_RS_FROM", 0),
        open: setting("OUTSIDE_RS_OPEN", false),
        heard: setting("OUTSIDE_RS_HEARD", false),
        every: setting("OUTSIDE_RS_EVERY", 0),
    });
}

/// 240,000 requests over 6,000 keys of 1 to 60 units, three in four of them for the first 1,200 keys, on a pool that holds a third of the keys' units. Under the SIEVE walk no victim is chosen by place. Under order `4` every victim is chosen by place with a window found at each search, and under order `6` some are; each holds fewer free bytes over the later half than the walk does, and each hits.
#[test]
fn outside_probe_a_victim_by_place_leaves_fewer_free_units_than_the_walk() {
    use std::io::Write;
    let scratch = Scratch::new();
    let path = scratch.path().join("stream");
    let mut file = (std::fs::OpenOptions::new().write(true).create_new(true))
        .open(&path)
        .expect("a new stream file");
    let lines = 240_000u64;
    let mut draws = SplitMix64::new(23);
    for _ in 0..lines {
        let draw = draws.next_u64();
        let key = match draw % 4 {
            0 => (draw >> 8) % 6000,
            _ => (draw >> 8) % 1200,
        };
        writeln!(file, "{key} {}", (key % 60) * 4096 + 100).expect("a line");
    }
    drop(file);
    let mut read = Vec::new();
    for order in [(0, 20), (4, 0), (6, 8), (7, 2000)] {
        let (_, [first, later], _) = replayed(&Replay {
            path: path.clone(),
            skip: 0,
            requests: lines,
            mib: 256,
            order,
            admit: (0, 0.0),
            rates: Vec::new(),
            salts: 1,
            waits: 8,
            cap: 1,
            fit: (0, false, 0),
            trace: 0,
            late: false,
            log: (0, 0),
            from: 0,
            open: false,
            heard: false,
            every: 0,
        });
        let trace = crate::storage::outside_place::read();
        let commits = trace.run_victims + trace.unit_victims;
        assert_eq!(
            commits,
            first.evicted + later.evicted,
            "{order:?} {trace:?}"
        );
        assert!(later.hits > later.requests / 2, "{order:?} {later:?}");
        read.push((trace, commits, later.free.0 / later.free.1.max(1)));
    }
    let [
        (walk, _, walk_free),
        (window, window_commits, window_free),
        (best, _, best_free),
        (marked, _, _),
    ] = read[..]
    else {
        panic!("four orders");
    };
    assert_eq!((walk.placed, walk.scans, walk.peeks), (0, 0, 0), "{walk:?}");
    assert!(walk.run_victims > 0, "{walk:?}");
    assert!(
        window.placed >= window_commits && window_commits > 0,
        "{window:?}"
    );
    assert_eq!(window.unfound, 0, "{window:?}");
    assert!(best.placed > 0 && best.peeks > 0, "{best:?}");
    assert_eq!((marked.placed, marked.scans), (0, 0), "{marked:?}");
    assert!(marked.unit_victims > 0, "{marked:?}");
    assert!(
        window_free < walk_free && best_free < walk_free,
        "{walk_free} {window_free} {best_free}"
    );
}

#[test]
fn outside_probe_the_flash_models_take_each_payload_write_and_each_released_extent() {
    use std::io::Write;
    let scratch = Scratch::new();
    let path = scratch.path().join("stream");
    let mut file = (std::fs::OpenOptions::new().write(true).create_new(true))
        .open(&path)
        .expect("a new stream file");
    let lines = 120_000u64;
    let mut draws = SplitMix64::new(29);
    for _ in 0..lines {
        let draw = draws.next_u64();
        let key = match draw % 4 {
            0 => (draw >> 8) % 6000,
            _ => (draw >> 8) % 1200,
        };
        writeln!(file, "{key} {}", (key % 60) * 4096 + 100).expect("a line");
    }
    drop(file);
    crate::storage::outside_flash::ask("64/70/1/1,64/70/0/1");
    let (_, [first, later], _) = replayed(&Replay {
        path,
        skip: 0,
        requests: lines,
        mib: 256,
        order: (0, 20),
        admit: (0, 0.0),
        rates: Vec::new(),
        salts: 1,
        waits: 8,
        cap: 1,
        fit: (0, false, 0),
        trace: 0,
        late: false,
        log: (0, 0),
        from: 0,
        open: false,
        heard: false,
        every: 0,
    });
    let [(_, _, drops), (_, _, keeps)] = crate::storage::outside_flash::read()[..] else {
        panic!("two models");
    };
    assert!(later.evicted > 0, "{later:?}");
    assert_eq!(drops.host, keeps.host);
    assert_eq!(keeps.host * IO_UNIT as u64, first.written + later.written);
    assert_eq!(keeps.deallocated, 0);
    assert_eq!(drops.mapped + drops.deallocated, drops.host);
    assert!(drops.mapped < keeps.mapped, "{drops:?} {keeps:?}");
    assert!(drops.moved < keeps.moved, "{drops:?} {keeps:?}");
}

/// A stream of 40 rounds over 300 keys of 1 to 60 units and one key above one extent, on a pool that holds every key: the key above one extent is counted and left out, each other key is filled once at its first request under its first response's size and hit at every later one, and the count at a rate of 1 reads the later half as hits at every pool size.
#[test]
fn outside_probe_a_recorded_stream_that_fits_its_pool_fills_each_key_once_and_hits_after() {
    use std::io::Write;
    let scratch = Scratch::new();
    let path = scratch.path().join("stream");
    let mut file = (std::fs::OpenOptions::new().write(true).create_new(true))
        .open(&path)
        .expect("a new stream file");
    let (keys, rounds) = (300u64, 40u64);
    for round in 0..rounds {
        for key in 0..keys {
            let bytes = match (round + 1 == rounds, key) {
                (true, 0) => 200_000,
                _ => (key % 60) * 4096 + 100,
            };
            writeln!(file, "{} {bytes}", key as i64 - 150).expect("a line");
        }
        writeln!(file, "7000 300000").expect("a line");
    }
    drop(file);
    let lines = rounds * (keys + 1);
    let (law, [first, later], reads) = replayed(&Replay {
        path,
        skip: 0,
        requests: lines,
        mib: 256,
        order: (0, 20),
        admit: (0, 0.0),
        rates: vec![1.0],
        salts: 1,
        waits: 8,
        cap: 1,
        fit: (0, false, 0),
        trace: 0,
        late: false,
        log: (0, 0),
        from: 0,
        open: false,
        heard: false,
        every: 0,
    });
    assert_eq!(law.above, (1, rounds, rounds * 300_000), "{law:?}");
    assert_eq!((law.keys, law.resized), (keys, 1), "{law:?}");
    let units = (0..keys).map(|key| key % 60 + 1).sum::<u64>();
    assert_eq!((law.key_units, law.request_units), (units, rounds * units));
    let half = rounds * keys / 2;
    assert_eq!((first.requests, later.requests), (half, half));
    assert_eq!((first.fills, first.hits), (keys, half - keys), "{first:?}");
    assert_eq!(first.fill_units, units, "{first:?}");
    assert_eq!(first.written, units * IO_UNIT as u64, "{first:?}");
    assert_eq!(
        (later.hits, later.fills, later.written, later.evicted),
        (half, 0, 0, 0),
        "{later:?}"
    );
    assert_eq!(later.hit_units, later.asked_units, "{later:?}");
    let [(_, read, _)] = &reads[..] else {
        panic!("{reads:?}");
    };
    assert_eq!(read.requests, (half, half), "{read:?}");
    assert!(read.shares.iter().all(|share| share.2 == 1.0), "{read:?}");
}

/// A stream of 20 rounds, each 200 keys that every round asks for and 200 keys of its own, on a pool that holds them all. Filling every miss writes each key once. Under the queue with its list the device takes each returning key once and no key asked for once, and every request for a returning key behind its first is a hit. Under the list alone the device takes the same keys, each at its second request, so one more request of each returning key misses.
#[test]
fn outside_probe_the_queue_writes_a_recorded_streams_returning_keys_once_and_no_key_asked_for_once()
{
    use std::io::Write;
    let scratch = Scratch::new();
    let path = scratch.path().join("stream");
    let mut file = (std::fs::OpenOptions::new().write(true).create_new(true))
        .open(&path)
        .expect("a new stream file");
    let (keys, rounds) = (200u64, 20u64);
    for round in 0..rounds {
        for key in 0..keys {
            writeln!(file, "{key} 100").expect("a line");
            writeln!(file, "{} 100", 1000 + round * keys + key).expect("a line");
        }
    }
    drop(file);
    let run = |admit: (u64, f64)| {
        let (_, halves, _) = replayed(&Replay {
            path: path.clone(),
            skip: 0,
            requests: rounds * keys * 2,
            mib: 256,
            order: (0, 20),
            admit,
            rates: Vec::new(),
            salts: 1,
            waits: 8,
            cap: 1,
            fit: (0, false, 0),
            trace: 0,
            late: false,
            log: (0, 0),
            from: 0,
            open: false,
            heard: false,
            every: 0,
        });
        let sum = |of: fn(&Tally) -> u64| halves.iter().map(of).sum::<u64>();
        (
            sum(|half| half.fills),
            sum(|half| half.written),
            sum(|half| half.hits),
            sum(|half| half.front_hits),
            sum(|half| half.dropped),
        )
    };
    let unit = IO_UNIT as u64;
    let returning = (rounds - 1) * keys;
    let all = run((0, 0.0));
    assert_eq!(
        all,
        (
            (rounds + 1) * keys,
            (rounds + 1) * keys * unit,
            returning,
            0,
            0
        )
    );
    let (fills, written, hits, front, dropped) = run((10, 1.0));
    assert_eq!((fills, written, hits), (keys, keys * unit, returning));
    assert!(front >= keys && front < returning, "{front}");
    assert!(dropped > 0 && dropped <= rounds * keys, "{dropped}");
    let second = run((0, 1.0));
    let unfilled = (rounds + 1) * keys;
    assert_eq!(second, (keys, keys * unit, returning - keys, 0, unfilled));
}

/// A response charges the units of its record's header and payload, a payload of one extent is the longest a replay holds, and each class of a replay holds the longest body that charges its units.
#[test]
fn outside_probe_a_replays_classes_charge_the_units_of_the_records_header_and_payload() {
    let metadata = METADATA as u64;
    assert_eq!(units_of(0, 1), Some(1));
    assert_eq!(units_of(3 * 4096 - 120 - metadata, 1), Some(3));
    assert_eq!(units_of(3 * 4096 - 120 - metadata + 1, 1), Some(4));
    assert_eq!(units_of(EXTENT_PAYLOAD - metadata, 1), Some(63));
    assert_eq!(units_of(EXTENT_PAYLOAD - metadata + 1, 1), None);
    assert_eq!(units_of(EXTENT_PAYLOAD - metadata + 1, 2), Some(64));
    assert_eq!(units_of(2 * EXTENT_PAYLOAD - metadata, 2), Some(126));
    assert_eq!(units_of(2 * EXTENT_PAYLOAD - metadata + 1, 2), None);
    assert_eq!(
        charge_of(16 * EXTENT_PAYLOAD + 9000 - metadata),
        (17, 16 * 63 + 3)
    );
    let (set, shape) = replay_shape(256 << 20, 1);
    assert_eq!((set.len(), shape.classes.len()), (63, 63));
    let (set, shape) = replay_shape(256 << 20, 3);
    assert_eq!((set.len(), shape.classes.len()), (189, 189));
    for (at, class) in set.iter().enumerate() {
        let units = at as u64 + 1;
        let body = class.body as u64;
        assert_eq!(class.metadata, METADATA);
        assert_eq!(units_of(body, 3), Some(units), "{class:?}");
        assert_ne!(units_of(body + 1, 3), Some(units), "{class:?}");
    }
}

/// A stream of 30 rounds over 90 keys of one extent, 7 keys of 2 to 16 extents and 3 keys of 20 extents, on a pool that holds every key. Under a cap of 17 extents the replay leaves the 3 keys out and counts them, fills each other key once with the units its record charges, and hits every later request, those for the keys above one extent among them; the span fit holds the same counts. Under the list each held key is filled at its second request, and with the late setting a key above one extent at its third. Under a cap of one extent the replay holds the 90 keys alone.
#[test]
fn outside_probe_a_replay_holds_objects_above_one_extent_up_to_its_cap() {
    use std::io::Write;
    let scratch = Scratch::new();
    let path = scratch.path().join("stream");
    let mut file = (std::fs::OpenOptions::new().write(true).create_new(true))
        .open(&path)
        .expect("a new stream file");
    let (keys, rounds) = (100u64, 30u64);
    let spanning = [
        300_000u64, 600_000, 1_000_000, 2_000_000, 3_000_000, 3_500_000, 4_000_000,
    ];
    let bytes = |key: u64| match key {
        0..90 => (key % 60) * 4096 + 100,
        90..97 => spanning[key as usize - 90],
        _ => 5_000_000,
    };
    for _ in 0..rounds {
        for key in 0..keys {
            writeln!(file, "{key} {}", bytes(key)).expect("a line");
        }
    }
    drop(file);
    let listed = |cap: u64, fit: u8, list: f64, late: bool| {
        replayed(&Replay {
            path: path.clone(),
            skip: 0,
            requests: rounds * keys,
            mib: 256,
            order: (0, 20),
            admit: (0, list),
            rates: Vec::new(),
            salts: 1,
            waits: 8,
            cap,
            fit: (fit, false, 0),
            trace: 0,
            late,
            log: (0, 0),
            from: 0,
            open: false,
            heard: false,
            every: 0,
        })
    };
    let run = |cap: u64, fit: u8| listed(cap, fit, 0.0, false);
    let small = (0..90).map(|key| key % 60 + 1).sum::<u64>();
    let large = spanning
        .iter()
        .map(|&bytes| charge_of(bytes).1)
        .sum::<u64>();
    assert_eq!(charge_of(300_000), (2, 63 + 12));
    assert_eq!(charge_of(4_000_000).0, 16);
    assert_eq!(charge_of(5_000_000).0, 20);
    for fit in [0, 3] {
        let (law, [first, later], _) = run(17, fit);
        assert_eq!(law.above, (3, 3 * rounds, 3 * rounds * 5_000_000));
        assert_eq!(law.above_units, 3 * rounds * charge_of(5_000_000).1);
        assert_eq!((law.keys, law.key_units), (97, small + large), "{law:?}");
        assert_eq!(
            law.spanning,
            (7, 7 * rounds, rounds * large, large, 0, 0),
            "{law:?}"
        );
        let half = rounds * 97 / 2;
        assert_eq!((first.requests, later.requests), (half, half));
        assert_eq!((first.fills, first.unfilled), (97, 0), "{first:?}");
        assert_eq!(first.fill_units, small + large, "{first:?}");
        assert_eq!(first.written, (small + large) * IO_UNIT as u64, "{first:?}");
        assert_eq!(first.spanning_fills, (7, large, 0, 0, 0), "{first:?}");
        assert_eq!(
            (later.hits, later.fills, later.written),
            (half, 0, 0),
            "{later:?}"
        );
        assert_eq!(later.hit_units, later.asked_units, "{later:?}");
        let asked = first.spanning.0 + later.spanning.0;
        assert_eq!(asked, 7 * rounds);
        assert_eq!(first.spanning.1 + later.spanning.1, asked - 7);
        assert_eq!(later.spanning.3, later.spanning.2, "{later:?}");
        assert!(later.spanning.0 > 0, "{later:?}");
    }
    for (late, misses) in [(false, 2), (true, 3)] {
        let (_, [first, later], _) = listed(17, 0, 1.0, late);
        assert_eq!(first.fills + later.fills, 97, "{first:?}");
        assert_eq!(first.spanning_fills.0 + later.spanning_fills.0, 7);
        assert_eq!(
            first.spanning.1 + later.spanning.1,
            7 * (rounds - misses),
            "{late}"
        );
        let hits = first.hits + later.hits;
        assert_eq!(hits, 90 * (rounds - 2) + 7 * (rounds - misses), "{late}");
    }
    let (law, [first, later], _) = run(1, 0);
    assert_eq!(law.above.0, 10, "{law:?}");
    assert_eq!((law.keys, law.key_units), (90, small), "{law:?}");
    assert_eq!(law.spanning, (0, 0, 0, 0, 0, 0), "{law:?}");
    assert_eq!((first.fills, first.fill_units), (90, small), "{first:?}");
    assert_eq!(later.spanning, (0, 0, 0, 0), "{later:?}");
    assert_eq!(first.spanning_fills, (0, 0, 0, 0, 0), "{first:?}");
}

/// A stream of 30 rounds, each 200 keys that every round asks for and 400 keys of its own, on a pool that holds about five rounds. Under the log the storage's order evicts no resident, every later request for a returning key hits, and nine payload writes in ten begin where the one before ended. With a `keep` that no resident reaches, the returning keys leave in write order and miss. With a scale of one unit a hit, the log writes again the returning keys of a few units alone.
#[test]
fn outside_probe_a_device_log_evicts_in_write_order_and_writes_a_hit_resident_again() {
    use std::io::Write;
    let scratch = Scratch::new();
    let path = scratch.path().join("stream");
    let mut file = (std::fs::OpenOptions::new().write(true).create_new(true))
        .open(&path)
        .expect("a new stream file");
    let (returning, rounds) = (200u64, 30u64);
    for round in 0..rounds {
        for place in 0..3 * returning {
            let key = match place % 3 {
                0 => place / 3,
                _ => 1000 + round * 3 * returning + place,
            };
            writeln!(file, "{key} {}", (key % 60) * 4096 + 100).expect("a line");
        }
    }
    drop(file);
    let logged = |keep: u32, scale: u64| {
        let (_, halves, _) = replayed(&Replay {
            path: path.clone(),
            skip: 0,
            requests: rounds * 3 * returning,
            mib: 256,
            order: (0, 20),
            admit: (0, 0.0),
            rates: Vec::new(),
            salts: 1,
            waits: 8,
            cap: 1,
            fit: (0, false, 0),
            trace: 0,
            late: false,
            log: (keep, scale),
            from: 0,
            open: false,
            heard: false,
            every: 0,
        });
        halves
    };
    let asked = returning * rounds / 2;
    let [first, later] = logged(1, 0);
    assert_eq!((first.evicted, later.evicted), (0, 0), "{later:?}");
    assert_eq!((first.unfilled, later.unfilled), (0, 0), "{later:?}");
    assert_eq!(later.hits, asked, "{later:?}");
    assert!(
        later.log.removed > 0 && later.log.rewritten > 0,
        "{later:?}"
    );
    assert_eq!((later.log.lost, later.log.unplaced), (0, 0), "{later:?}");
    assert_eq!(later.log.reread, later.log.rewritten, "{later:?}");
    let (writes, adjacent, joined) = later.writes;
    assert_eq!(writes, later.fills + later.log.rewritten, "{later:?}");
    assert!(adjacent * 10 >= writes * 9, "{later:?}");
    assert!(joined * 4 <= writes, "{later:?}");
    assert!(joined >= later.written >> 20, "{later:?}");
    let units = later.fill_units + later.log.rewritten_units;
    assert_eq!(later.written, units * IO_UNIT as u64, "{later:?}");
    let [_, unkept] = logged(u32::MAX, 0);
    assert_eq!((unkept.evicted, unkept.log.rewritten), (0, 0), "{unkept:?}");
    assert!(unkept.hits < asked && unkept.log.removed > 0, "{unkept:?}");
    let [_, sized] = logged(1, 1);
    assert!(sized.log.rewritten > 0 && sized.hits < asked, "{sized:?}");
    assert!(
        sized.log.rewritten_units < 8 * sized.log.rewritten,
        "{sized:?}"
    );
    let [_, stored] = logged(0, 0);
    assert_eq!((stored.hits, stored.log), (asked, Turned::default()));
    assert!(stored.evicted > 0, "{stored:?}");
}

/// A stream whose first half asks four times for 400 keys that fit a 256 MiB pool and whose later half asks once each for 1,600 keys that overflow it. Under the list alone each key of the first half is filled at its second request. Under the list with `open` the first half reads as it does with every miss filled, and from the pool's first eviction on the list drops the keys asked for once, so the later half takes fewer fills and fewer victims.
#[test]
fn outside_probe_a_list_that_waits_for_the_first_eviction_fills_an_empty_pool_as_every_miss_filled_does()
 {
    use std::io::Write;
    let scratch = Scratch::new();
    let path = scratch.path().join("stream");
    let mut file = (std::fs::OpenOptions::new().write(true).create_new(true))
        .open(&path)
        .expect("a new stream file");
    let (keys, rounds, flood) = (400u64, 4u64, 1_600u64);
    for _ in 0..rounds {
        for key in 0..keys {
            writeln!(file, "{key} 120000").expect("a line");
        }
    }
    for key in 0..flood {
        writeln!(file, "{} 240000", 10_000 + key).expect("a line");
    }
    drop(file);
    let run = |list: f64, open: bool| {
        let (_, halves, _) = replayed(&Replay {
            path: path.clone(),
            skip: 0,
            requests: keys * rounds + flood,
            mib: 256,
            order: (0, 20),
            admit: (0, list),
            rates: Vec::new(),
            salts: 1,
            waits: 8,
            cap: 1,
            fit: (0, false, 0),
            trace: 0,
            late: false,
            log: (0, 0),
            from: 0,
            open,
            heard: false,
            every: 0,
        });
        halves
    };
    let counts = |half: &Tally| {
        (
            half.requests,
            half.hits,
            half.fills,
            half.written,
            half.dropped,
        )
    };
    let half = keys * rounds;
    let [all, flooded] = run(0.0, false);
    assert_eq!((all.requests, flooded.requests), (half, flood));
    assert_eq!((all.fills, all.hits, all.evicted), (keys, half - keys, 0));
    assert!(flooded.evicted > 0, "{flooded:?}");
    assert_eq!(flooded.hits, 0, "{flooded:?}");
    let [listed, _] = run(1.0, false);
    assert_eq!(
        (listed.fills, listed.hits, listed.dropped),
        (keys, half - 2 * keys, keys),
        "{listed:?}"
    );
    let [first, later] = run(1.0, true);
    assert_eq!(counts(&first), counts(&all), "{first:?}");
    assert_eq!(first.dropped, 0, "{first:?}");
    assert!(later.evicted > 0, "{later:?}");
    assert!(later.dropped > 0, "{later:?}");
    assert_eq!(
        later.fills + later.unfilled + later.dropped,
        flood,
        "{later:?}"
    );
    assert!(later.fills < flooded.fills, "{later:?} {flooded:?}");
    assert!(later.evicted < flooded.evicted, "{later:?} {flooded:?}");
}

/// A stream of 20 rounds over 200 keys that a 256 MiB pool holds. Replayed from its start, the later half holds hits alone. Replayed from its middle request, the pool starts empty there: the first half's tally is empty, the later half fills each key once and hits it after, and the law reads the whole span in both.
#[test]
fn outside_probe_a_replay_from_a_later_request_starts_on_an_empty_pool() {
    use std::io::Write;
    let scratch = Scratch::new();
    let path = scratch.path().join("stream");
    let mut file = (std::fs::OpenOptions::new().write(true).create_new(true))
        .open(&path)
        .expect("a new stream file");
    let (keys, rounds) = (200u64, 20u64);
    for _ in 0..rounds {
        for key in 0..keys {
            writeln!(file, "{key} {}", (key % 40) * 4096 + 100).expect("a line");
        }
    }
    drop(file);
    let half = keys * rounds / 2;
    let run = |from: u64| {
        let (law, halves, _) = replayed(&Replay {
            path: path.clone(),
            skip: 0,
            requests: keys * rounds,
            mib: 256,
            order: (0, 20),
            admit: (0, 0.0),
            rates: Vec::new(),
            salts: 1,
            waits: 8,
            cap: 1,
            fit: (0, false, 0),
            trace: 0,
            late: false,
            log: (0, 0),
            from,
            open: false,
            heard: false,
            every: 0,
        });
        (law, halves)
    };
    let (whole, [first, later]) = run(0);
    assert_eq!((first.fills, first.hits), (keys, half - keys), "{first:?}");
    assert_eq!((later.fills, later.hits), (0, half), "{later:?}");
    let (law, [ahead, cold]) = run(half);
    assert_eq!(law, whole);
    assert_eq!(ahead, Tally::default());
    assert_eq!(cold.requests, half, "{cold:?}");
    assert_eq!((cold.fills, cold.hits), (keys, half - keys), "{cold:?}");
    assert_eq!(cold.written, first.written, "{cold:?}");
}

/// A stream in four parts on a 256 MiB pool: 400 keys asked for four times each, 1,600 keys asked for once each that overflow the pool, 400 keys asked for twice in a row whose fills evict residents, and, as the later half, the first 800 of the once-asked keys asked for again in five rounds. The first half reads alike with and without `heard`. Under `open` alone the list drops the first returning request of each key evicted since its fill. Under `open` and `heard` the list holds every one of those keys, so the later half drops no request and fills each evicted key at its next request.
#[test]
fn outside_probe_a_list_that_hears_the_open_pools_misses_fills_a_returning_key_at_its_next_request()
{
    use std::io::Write;
    let scratch = Scratch::new();
    let path = scratch.path().join("stream");
    let mut file = (std::fs::OpenOptions::new().write(true).create_new(true))
        .open(&path)
        .expect("a new stream file");
    let (keys, rounds, flood, pairs, back) = (400u64, 4u64, 1_600u64, 400u64, 800u64);
    for _ in 0..rounds {
        for key in 0..keys {
            writeln!(file, "{key} 120000").expect("a line");
        }
    }
    for key in 0..flood {
        writeln!(file, "{} 240000", 10_000 + key).expect("a line");
    }
    for key in 0..pairs {
        writeln!(file, "{} 240000", 20_000 + key).expect("a line");
        writeln!(file, "{} 240000", 20_000 + key).expect("a line");
    }
    let half = keys * rounds + flood + 2 * pairs;
    assert_eq!(half % back, 0);
    for _ in 0..half / back {
        for key in 0..back {
            writeln!(file, "{} 240000", 10_000 + key).expect("a line");
        }
    }
    drop(file);
    let run = |heard: bool| {
        let (_, halves, _) = replayed(&Replay {
            path: path.clone(),
            skip: 0,
            requests: 2 * half,
            mib: 256,
            order: (0, 20),
            admit: (0, 4.0),
            rates: Vec::new(),
            salts: 1,
            waits: 8,
            cap: 1,
            fit: (0, false, 0),
            trace: 0,
            late: false,
            log: (0, 0),
            from: 0,
            open: true,
            heard,
            every: 0,
        });
        halves
    };
    let counts = |half: &Tally| {
        (
            half.requests,
            half.hits,
            half.fills,
            half.written,
            half.dropped,
            half.evicted,
        )
    };
    let [first, later] = run(false);
    let [heard_first, heard_later] = run(true);
    assert_eq!(counts(&first), counts(&heard_first), "{first:?}");
    assert_eq!(first.requests, half, "{first:?}");
    assert!(first.evicted > pairs / 2, "{first:?}");
    assert!(later.dropped > 0, "{later:?}");
    assert_eq!(later.dropped, later.fills, "{later:?}");
    assert_eq!(heard_later.dropped, 0, "{heard_later:?}");
    assert!(heard_later.fills >= later.fills, "{heard_later:?}");
    assert_eq!(
        heard_later.hits + heard_later.fills + heard_later.unfilled,
        half,
        "{heard_later:?}"
    );
}

fn plain(mib: u64) -> Replay {
    Replay {
        path: std::path::PathBuf::new(),
        skip: 0,
        requests: 0,
        mib,
        order: (0, 20),
        admit: (0, 0.0),
        rates: Vec::new(),
        salts: 1,
        waits: 8,
        cap: 1,
        fit: (0, false, 0),
        trace: 0,
        late: false,
        log: (0, 0),
        from: 0,
        open: false,
        heard: false,
        every: 0,
    }
}

/// Runs `requests` on a pool of `mib` MiB with a memory tier of `memory` units, under the cell's composition when `composed` is set, and returns the halves' tallies with the `Served` counts.
fn served(mib: u64, memory: u64, composed: bool, requests: &[(u64, u16)]) -> ([Tally; 2], Served) {
    let mut first: HashMap<u64, u64> = HashMap::new();
    for &(key, class) in requests {
        first.entry(key).or_insert(u64::from(class) + 1);
    }
    let law = Law {
        keys: first.len() as u64,
        key_units: first.values().sum(),
        ..Law::default()
    };
    MEMORY.with(|limit| limit.set(memory));
    COMPOSED.with(|setting| setting.set(composed));
    let tallies = stored("served", &plain(mib), requests, &law);
    MEMORY.with(|limit| limit.set(0));
    COMPOSED.with(|setting| setting.set(false));
    (tallies, SERVED.with(std::cell::Cell::get))
}

#[test]
fn outside_probe_a_coin_by_size_fills_small_keys_and_turns_large_keys_away() {
    let mut requests = Vec::new();
    for _ in 0..3 {
        for key in 0..1200u64 {
            requests.push((key + 1, if key % 2 == 0 { 0u16 } else { 59 }));
        }
    }
    let law = Law {
        keys: 1200,
        key_units: 600 * 61,
        ..Law::default()
    };
    let run = |c: u64| {
        BY_SIZE.with(|held| held.set((c, 50)));
        let tallies = stored("by-size", &plain(256), &requests, &law);
        BY_SIZE.with(|held| held.set((0, 50)));
        (tallies, TURNED.with(std::cell::Cell::get))
    };
    let ([first, later], turned) = run(0);
    assert_eq!(
        (first.fills + later.fills, first.hits + later.hits, turned),
        (1200, 2400, (0, 0)),
        "{first:?} {later:?}"
    );
    let ([first, later], turned) = run(8192);
    let (fills, hits) = (first.fills + later.fills, first.hits + later.hits);
    let large = first.large.0 + later.large.0;
    assert_eq!(fills + turned.0, 3600 - hits, "{first:?} {later:?}");
    assert_eq!(fills - large, 600, "{fills} fills, {large} large");
    assert!((25..=100).contains(&large), "{large} large fills");
    assert_eq!(turned.1, 60 * turned.0, "{turned:?}");
    assert!(turned.0 >= 1500, "{turned:?}");
}

/// For each class of one extent, on an empty pool, a fill writes and a hit reads one command for each buffer its units span: 16,384-byte buffers under the cell's composition and 262,144-byte buffers under the shape record. The bytes a hit reads end inside the last unit its class charges.
#[test]
fn outside_probe_a_hit_reads_and_a_fill_writes_a_command_for_each_buffer_its_units_span() {
    let unit = IO_UNIT as u64;
    for (composed, buffer) in [(true, 16_384u64), (false, 262_144)] {
        for units in 1..=extent_units(EXTENT_PAYLOAD) {
            let class = u16::try_from(units - 1).expect("a class index");
            let ([first, later], served) = served(64, 0, composed, &[(units, class); 2]);
            let commands = (units * unit).div_ceil(buffer);
            println!(
                "RC composed={composed} units={units} write_commands={} read_commands={} read_bytes={}",
                first.writes.0 + later.writes.0,
                served.read_commands,
                served.read_bytes,
            );
            assert_eq!((first.fills, later.hits), (1, 1), "{first:?} {later:?}");
            assert_eq!(first.writes.0 + later.writes.0, commands, "{units} units");
            assert_eq!(
                (served.device_hits, served.read_commands, served.memory_hits),
                (1, commands, 0),
                "{units} units: {served:?}"
            );
            assert!(
                served.read_bytes > (units - 1) * unit && served.read_bytes <= units * unit,
                "{units} units: {served:?}"
            );
        }
    }
}

/// Three keys of one unit asked for in the order 1, 2, 1, 3, 2, 1 on a pool that holds them all: three fills and three hits with and without a memory tier. A tier of two units holds key 1 at its second request, has dropped key 2 for key 3 at key 2's second request and key 1 at its third, so one hit is a memory hit and two are device hits of one read command each. With no tier the three hits are device hits.
#[test]
fn outside_probe_a_memory_tier_takes_the_hits_of_the_keys_asked_for_last_and_leaves_the_storage_as_it_was()
 {
    let requests = [(1, 0), (2, 0), (1, 0), (3, 0), (2, 0), (1, 0)];
    let (bare, none) = served(64, 0, false, &requests);
    let (tiered, some) = served(64, 2, false, &requests);
    assert_eq!(bare, tiered);
    assert_eq!(bare[0].fills + bare[1].fills, 3, "{bare:?}");
    assert_eq!(bare[0].hits + bare[1].hits, 3, "{bare:?}");
    assert_eq!(
        none,
        Served {
            device_hits: 3,
            read_commands: 3,
            read_bytes: 3 * IO_UNIT as u64,
            ..Served::default()
        }
    );
    assert_eq!(
        some,
        Served {
            memory_hits: 1,
            device_hits: 2,
            read_commands: 2,
            read_bytes: 2 * IO_UNIT as u64,
            spared_commands: 1,
        }
    );
}

/// Fills populate the memory tier, so an immediate repeat hits memory.
#[test]
fn outside_probe_a_fill_enters_the_memory_tier() {
    let (_, filled) = served(64, 2, false, &[(1, 0), (1, 0)]);
    assert_eq!(
        filled,
        Served {
            memory_hits: 1,
            spared_commands: 1,
            ..Served::default()
        }
    );
}

fn lived(path: &std::path::Path, lines: u64, life: Life) -> (Tally, Lived) {
    LIFE.with(|held| held.set(life));
    let (_, [first, later], _) = replayed(&Replay {
        path: path.to_path_buf(),
        requests: lines,
        ..plain(256)
    });
    LIFE.with(|held| held.set(Life::default()));
    let sum = Tally {
        requests: first.requests + later.requests,
        hits: first.hits + later.hits,
        fills: first.fills + later.fills,
        fill_units: first.fill_units + later.fill_units,
        written: first.written + later.written,
        ..Tally::default()
    };
    (sum, LIVED.with(std::cell::Cell::get))
}

/// 40 rounds over 300 keys of 1 to 60 units, one round each 100 seconds, on a pool that holds every key. With no lifetime each key is filled once. Under a lifetime of 1,000 seconds each key's request in rounds 10, 20 and 30 is a miss on an expired object and fills the key again. Under the renewal with the sweep held back those requests are misses that write nothing, and under the rewrite they invalidate the standing object and fill the key again; with the touch set, one get follows each of those fills and is counted as no request.
#[test]
fn outside_probe_a_lifetime_fills_a_held_key_again_each_span_and_a_renewal_writes_none_of_them() {
    use std::io::Write;
    let scratch = Scratch::new();
    let path = scratch.path().join("stream");
    let mut file = (std::fs::OpenOptions::new().write(true).create_new(true))
        .open(&path)
        .expect("a new stream file");
    let (keys, rounds) = (300u64, 40u64);
    for round in 0..rounds {
        for key in 0..keys {
            writeln!(file, "{key} {} {}", (key % 60) * 4096 + 100, round * 100).expect("a line");
        }
    }
    drop(file);
    let lines = keys * rounds;
    let (none, none_lived) = lived(&path, lines, Life::default());
    let (timed, timed_lived) = lived(
        &path,
        lines,
        Life {
            lifetime_seconds: 1000,
            renew: false,
            ..Life::default()
        },
    );
    let (renewed, renewed_lived) = lived(
        &path,
        lines,
        Life {
            lifetime_seconds: 1000,
            renew: true,
            keep_seconds: 1_000_000,
            ..Life::default()
        },
    );
    assert_eq!(
        (none.requests, none.fills, none.hits),
        (lines, keys, lines - keys),
        "{none:?}"
    );
    assert_eq!(
        (
            none_lived.miss_first,
            none_lived.miss_expired,
            none_lived.miss_evicted
        ),
        (keys, 0, 0),
        "{none_lived:?}"
    );
    assert_eq!(
        (none_lived.expired, none_lived.renewed),
        (0, 0),
        "{none_lived:?}"
    );
    assert_eq!(
        (timed.fills, timed.hits, timed.fill_units, timed.written),
        (
            4 * keys,
            lines - 4 * keys,
            4 * none.fill_units,
            4 * none.written
        ),
        "{timed:?} {none:?}"
    );
    assert_eq!(
        (
            timed_lived.miss_first,
            timed_lived.miss_expired,
            timed_lived.miss_evicted
        ),
        (keys, 3 * keys, 0),
        "{timed_lived:?}"
    );
    assert!(
        timed_lived.expired > 0 && timed_lived.expired <= 3 * keys,
        "{timed_lived:?}"
    );
    assert_eq!(timed_lived.renewed, 0, "{timed_lived:?}");
    assert_eq!(
        (
            renewed.fills,
            renewed.hits,
            renewed.fill_units,
            renewed.written
        ),
        (keys, lines - 4 * keys, none.fill_units, none.written),
        "{renewed:?} {none:?}"
    );
    assert_eq!(
        (
            renewed_lived.renewed,
            renewed_lived.miss_expired,
            renewed_lived.expired
        ),
        (3 * keys, 3 * keys, 0),
        "{renewed_lived:?}"
    );
    assert_eq!(
        (
            renewed_lived.again_hit,
            renewed_lived.again_lost,
            renewed_lived.again_expired,
            renewed_lived.rewritten
        ),
        (3 * keys, 0, 0, 0),
        "{renewed_lived:?}"
    );
    let (rewritten, rewritten_lived) = lived(
        &path,
        lines,
        Life {
            lifetime_seconds: 1000,
            renew: true,
            keep_seconds: 1_000_000,
            rewrite: true,
            ..Life::default()
        },
    );
    assert_eq!(
        (rewritten.fills, rewritten.hits, rewritten.written),
        (timed.fills, timed.hits, timed.written),
        "{rewritten:?} {timed:?}"
    );
    assert_eq!(
        (
            rewritten_lived.rewritten,
            rewritten_lived.again_hit,
            rewritten_lived.again_lost,
            rewritten_lived.renewed,
            rewritten_lived.expired
        ),
        (3 * keys, 3 * keys, 0, 0, 0),
        "{rewritten_lived:?}"
    );
    let (touched, touched_lived) = lived(
        &path,
        lines,
        Life {
            lifetime_seconds: 1000,
            renew: true,
            keep_seconds: 1_000_000,
            rewrite: true,
            touch: true,
            ..Life::default()
        },
    );
    assert_eq!(
        (
            touched.requests,
            touched.fills,
            touched.hits,
            touched.written
        ),
        (lines, timed.fills, timed.hits, timed.written),
        "{touched:?} {timed:?}"
    );
    assert_eq!(
        (
            touched_lived.rewritten,
            touched_lived.touched,
            touched_lived.again_hit
        ),
        (3 * keys, 3 * keys, 3 * keys),
        "{touched_lived:?}"
    );
    assert_eq!(rewritten_lived.touched, 0, "{rewritten_lived:?}");
    let at = GAP_SECONDS.partition_point(|&bound| bound < 100);
    let by = |lived: &Lived| {
        (
            lived.fresh_hit_by[at],
            lived.fresh_hit_by.iter().sum::<u64>(),
            lived.fresh_lost_by.iter().sum::<u64>(),
            lived.again_hit_by[at],
            lived.again_lost_by.iter().sum::<u64>(),
        )
    };
    assert_eq!(by(&none_lived), (keys, keys, 0, 0, 0), "{none_lived:?}");
    assert_eq!(
        by(&timed_lived),
        (4 * keys, 4 * keys, 0, 0, 0),
        "{timed_lived:?}"
    );
    assert_eq!(
        by(&renewed_lived),
        (keys, keys, 0, 3 * keys, 0),
        "{renewed_lived:?}"
    );
    assert_eq!(
        by(&rewritten_lived),
        (4 * keys, 4 * keys, 0, 3 * keys, 0),
        "{rewritten_lived:?}"
    );
}

/// A stream on a 256 MiB pool: 3,600 keys of 1 to 40 units, which overflow it; the 800 even keys of the last 1,600, asked for once more; 400 new keys, whose fills evict; and, as the later half, six rounds over the 800. The pool kept as it is hits every request of the later half. So does the pool whose visited bits are cleared with its order kept, and the pool put in slot order with the hand at rest and its bits kept. The pool given all a warm open leaves (slot order, no visited bit, the hand at rest) loses some of the 800 to the hand. Each run then ends with a clean stop and a warm open of its device: the open is warm, holds the residents of the stop in their slots with no visited bit and the hand at rest, and every one of them hits. In a build whose install takes a lane's entries in one tick, the warm open's order is the order the reopen makes.
#[test]
fn outside_probe_a_warm_open_leaves_a_full_pools_residents_in_slot_order_with_no_visited_bit() {
    use std::io::Write;
    let scratch = Scratch::new();
    let path = scratch.path().join("stream");
    let mut file = (std::fs::OpenOptions::new().write(true).create_new(true))
        .open(&path)
        .expect("a new stream file");
    let line = |file: &mut std::fs::File, key: u64| {
        writeln!(file, "{key} {}", (key % 40) * 4096 + 100).expect("a line");
    };
    let held: Vec<u64> = (2000..3600).filter(|key| key % 2 == 0).collect();
    (0..3600).for_each(|key| line(&mut file, key));
    held.iter().for_each(|&key| line(&mut file, key));
    (3600..4000).for_each(|key| line(&mut file, key));
    for _ in 0..6 {
        held.iter().for_each(|&key| line(&mut file, key));
    }
    drop(file);
    let (ahead, later) = (3600 + 800 + 400, 6 * 800);
    let run = |parts: u8| {
        REOPEN.with(|reopen| reopen.set((3600 + 800, parts)));
        STOP.with(|stop| stop.set(true));
        let (_, [_, half], _) = replayed(&Replay {
            path: path.clone(),
            requests: ahead + later,
            ..plain(256)
        });
        REOPEN.with(|reopen| reopen.set((0, 0)));
        STOP.with(|stop| stop.set(false));
        let reopened = REOPENED.with(|cell| cell.take()).expect("a stop");
        (half, reopened)
    };
    let ascends = |standing: &Standing| standing.members.is_sorted();
    let sorted = |standing: &Standing| {
        let mut members = standing.members.clone();
        members.sort_unstable();
        members
    };
    let (kept, kept_stop) = run(0);
    let (bits, _) = run(2);
    let (order, _) = run(5);
    let (all, all_stop) = run(7);
    assert_eq!(kept.requests, later, "{kept:?}");
    assert_eq!((kept.hits, kept.fills), (later, 0), "{kept:?}");
    assert_eq!((bits.hits, bits.fills), (later, 0), "{bits:?}");
    assert_eq!((order.hits, order.fills), (later, 0), "{order:?}");
    assert!(all.hits < later && all.fills > 0, "{all:?}");
    for stop in [&kept_stop, &all_stop] {
        assert!(stop.warm, "a warm open");
        assert!(!stop.stood.visited.is_empty() && stop.stood.hand.is_some());
        assert!(
            !ascends(&stop.stood),
            "premise: the stop's order is not slot order"
        );
        assert!(ascends(&stop.made));
        assert_eq!(sorted(&stop.opened), sorted(&stop.stood));
        assert_eq!(sorted(&stop.made), sorted(&stop.stood));
        assert_eq!((stop.opened.visited.len(), stop.opened.hand), (0, None));
        assert_eq!((stop.made.visited.len(), stop.made.hand), (0, None));
        assert_eq!(stop.hits, stop.stood.members.len() as u64);
        if option_env!("KESTRIKE_MEASURE_INSTALL_RUN").is_some() {
            assert_eq!(stop.opened, stop.made);
        }
    }
}
