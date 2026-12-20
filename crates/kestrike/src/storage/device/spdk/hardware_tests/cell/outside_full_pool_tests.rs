//! The probe exercises a full simulated pool with the soak's headroom watermark and a key space larger than the pool. It fills on misses and calls `Storage::maintain` once per turn. For each window of published bytes, it reports ledger shares of payload, free and placeable units, victims per fill, refused fills, write placement, and elapsed time in `Storage::maintain`.
//!
//! A run may open the tenure's suffix log over a delta region of a set length. Each turn then advances the storage's clock by one, so the log's flush interval counts turns, and a stand-in for the store step certifies the durable prefix and reserves blocks past the head. Such a run also reports the delta blocks the log sealed for each fill, and ends when the log's head reaches the tenure's bound. It may seal the log's open block once retired units reach a share of the retired allowance.
//!
//! A run may place an admission control between a miss and its fill: a fill probability, a fill at a key's second miss, or an in-memory queue ahead of the device. Such a run counts its windows in requests and reports the hit share and the device bytes written per request.
//!
//! A run may plant sector faults in the payload ahead of a set request. Until a write command covers a planted sector, each read command that covers it returns an error status or reports success with damaged bytes. The run counts the failed gets of each planted sector. After a failed get, the run's `Mend` decides whether the object stays as the lookup left it, the key is filled again, or the key is invalidated.
//!
//! A run may make the device fail writes from a set request on: every write command that covers one of a set of planted places, or every write command. Reads stay whole. The run counts the fills that failed by class and by window, the failed write commands of each place, the evictions and the objects the pool holds. It may keep the reservation of a fill whose write failed, and it may stop offering fills behind a set count of failed fills in a row.

use std::collections::{HashMap, VecDeque};
use std::time::Instant;

use super::ops::{Class, HOLD_FAILED, JOURNALED, Local, Op, Ops, Outcome, REFUSAL, Request};
use super::outside_probe_tests::{Draws, SEED, asked, classes};
use super::owner::{DELTA, FREE_SLOTS, HEADROOM, Shape, Storages, open};
use super::owner_tests::Scratch;
use super::shape::Record;
use super::sim::Sim;
use crate::failover::records::Suffix;
use crate::storage::device::sim::{Captured, Fault, SimControl, UNWRITABLE};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::recovery::suffix::SuffixLimits;
use crate::storage::seeded::SplitMix64;
use crate::storage::{
    DeviceStatus, DomainReport, IO_UNIT, Maintained, Operation, PoolLedger, Storage, WorkBudget,
};

struct Keys {
    draws: Draws,
    universe: u64,
    cdf: Option<Vec<f64>>,
    /// With positive `drift`, the mapping rotates every `drift` draws: the last rank's key moves to rank 0, and each other rank's key moves to the next rank.
    drift: u64,
    drawn: u64,
    /// `once` sets the chance per draw, in thousandths, of issuing a single-use key. These keys start at `universe` and increase by one.
    once: u64,
    fresh: u64,
    chance: SplitMix64,
}

impl Keys {
    fn new(universe: u64, exponent: Option<f64>, seed: u64, (drift, once): (u64, u64)) -> Self {
        assert!(!universe.is_multiple_of(7919));
        let cdf = exponent.map(|exponent| {
            let weights: Vec<f64> = (1..=universe)
                .map(|rank| (rank as f64).powf(-exponent))
                .collect();
            let total: f64 = weights.iter().sum();
            let mut sum = 0.0;
            weights
                .iter()
                .map(|weight| {
                    sum += weight / total;
                    sum
                })
                .collect()
        });
        Self {
            draws: Draws(SplitMix64::new(seed)),
            universe,
            cdf,
            drift,
            drawn: 0,
            once,
            fresh: universe,
            chance: SplitMix64::new(seed ^ 0x0ce_0ce),
        }
    }

    fn next(&mut self) -> u64 {
        self.drawn += 1;
        if self.once > 0 && self.chance.next_u64() % 1000 < self.once {
            self.fresh += 1;
            return self.fresh - 1;
        }
        match &self.cdf {
            None => self.draws.0.next_u64() % self.universe,
            Some(cdf) => {
                let draw = self.draws.unit();
                let rank = (cdf.partition_point(|&sum| sum < draw) as u64).min(self.universe - 1);
                let steps = match self.drift {
                    0 => 0,
                    drift => (self.drawn / drift) % self.universe,
                };
                ((rank + self.universe - steps) % self.universe * 7919) % self.universe
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Admit {
    /// `Storage::decide_admission` admits every eligible candidate.
    All,
    /// The probability of a fill behind a miss, in thousandths.
    Coin(u64),
    /// The capacity of the list of recently refused keys, as a multiple of the objects the payload holds at the mean charge. A miss is filled when its key is listed; any other miss lists its key.
    Second(f64),
    /// The byte capacity of an in-memory queue, in thousandths of the payload. A miss enters the queue, which serves later requests for its key. An object leaving the queue is written to the device if it was requested while queued.
    Front(u64),
    /// `Both` sizes the `Front` queue in thousandths of payload bytes and the `Second` list in multiples of `fit` keys. A listed miss consumes the listing and triggers an immediate fill. The list records keys that receive no repeat request before queue eviction.
    Both(u64, f64),
}

impl Admit {
    fn parse(text: &str) -> Self {
        let (name, value) = text.split_once(':').unwrap_or((text, ""));
        match name {
            "all" => Self::All,
            "coin" => Self::Coin(value.parse().expect("a coin's thousandths")),
            "second" => Self::Second(value.parse().expect("a list's multiple")),
            "front" => Self::Front(value.parse().expect("a queue's thousandths")),
            "both" => {
                let (queue, list) = value.split_once(':').expect("a queue and a list");
                Self::Both(
                    queue.parse().expect("a queue's thousandths"),
                    list.parse().expect("a list's multiple"),
                )
            }
            other => panic!("admission: {other}"),
        }
    }
}

/// `requests` of zero ends the run by its published bytes. `window` of zero makes a window half a payload of published bytes. `drift` is the key law's draws per rank rotation, and zero disables rotation.
#[derive(Debug, Clone, Copy)]
struct Admission {
    control: Admit,
    requests: u64,
    window: u64,
    drift: u64,
    /// `once` sets the chance per draw, in thousandths, of issuing a single-use key.
    once: u64,
    sectors: Option<Sectors>,
    writes: Option<Writes>,
}

/// `Writes` makes the device fail writes ahead of request `at`: every write command that covers one of `places` sectors drawn uniformly over the payload from `seed`, a place planted by `under`, the delta block `delta` blocks past the next delta block the log writes, or, with `all`, every write command. With `hold`, a fill whose device write failed keeps its reservation, and its key is offered no later fill. With `breaker` above zero, the run offers no fill once that many fills in a row have failed.
#[derive(Debug, Clone, Copy)]
struct Writes {
    places: u64,
    at: u64,
    seed: u64,
    all: bool,
    hold: bool,
    breaker: u64,
    delta: Option<u64>,
    /// Bit `g` of `under` plants a place at the first byte of the next payload write command of class group `g`, behind that command's own success.
    under: u8,
    /// With `until` above zero, the failure of every write command under `all` ends ahead of request `until`.
    until: u64,
}

/// `Mend` selects the run's response to a get whose read failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mend {
    /// `Leave` preserves the state left by the failed lookup.
    Leave,
    /// `Refill` fills the key under its next version.
    Refill,
    /// `Drop` invalidates the key after a failed read.
    Drop,
}

/// `Sectors` plants `count` sectors of 512 bytes at places drawn uniformly over the payload from `seed`, ahead of request `at`. With `lying`, a read command that covers one reports success with damaged bytes; otherwise it returns an error status and moves no byte.
#[derive(Debug, Clone, Copy)]
struct Sectors {
    count: u64,
    at: u64,
    lying: bool,
    mend: Mend,
    seed: u64,
}

impl Sectors {
    fn parse(count: u64, at: u64, kind: &str, mend: &str, seed: u64) -> Option<Self> {
        (count > 0).then(|| Self {
            count,
            at,
            lying: match kind {
                "status" => false,
                "corrupt" => true,
                other => panic!("sector kind: {other}"),
            },
            mend: match mend {
                "leave" => Mend::Leave,
                "refill" => Mend::Refill,
                "drop" => Mend::Drop,
                other => panic!("mend: {other}"),
            },
            seed,
        })
    }
}

/// For one planted sector, `start` is its device byte offset. `struck` counts affected reads; `failed` counts failed gets. `first` and `last` identify the first and last requests with failed gets. `key` holds the latest failing key; `keys` counts changes in that key. `healed` identifies the request whose write covered the sector.
#[derive(Debug, Clone, Copy, Default)]
struct Bad {
    start: u64,
    struck: u64,
    failed: u64,
    first: Option<u64>,
    last: Option<u64>,
    key: Option<u64>,
    keys: u64,
    healed: Option<u64>,
}

impl Default for Admission {
    fn default() -> Self {
        Self {
            control: Admit::All,
            requests: 0,
            window: 0,
            drift: 0,
            once: 0,
            sectors: None,
            writes: None,
        }
    }
}

/// A bounded list of recently refused keys. Eviction removes a key only when the queue entry's stamp matches the key's current stamp.
pub(super) struct Listed {
    most: usize,
    stamps: HashMap<u64, u64>,
    order: VecDeque<(u64, u64)>,
    stamp: u64,
}

impl Listed {
    pub(super) fn new(most: usize) -> Self {
        Self {
            most: most.max(1),
            stamps: HashMap::new(),
            order: VecDeque::new(),
            stamp: 0,
        }
    }

    pub(super) fn take(&mut self, key: u64) -> bool {
        self.stamps.remove(&key).is_some()
    }

    pub(super) fn list(&mut self, key: u64) {
        self.stamp += 1;
        self.stamps.insert(key, self.stamp);
        self.order.push_back((key, self.stamp));
        while self.stamps.len() > self.most {
            let (old, stamp) = self.order.pop_front().expect("a listed key");
            if self.stamps.get(&old) == Some(&stamp) {
                self.stamps.remove(&old);
            }
        }
    }
}

/// An in-memory FIFO of missed objects bounded by `most` charged bytes. `again` records whether each queued key was requested while queued.
pub(super) struct Front {
    most: u64,
    held: u64,
    again: HashMap<u64, bool>,
    order: VecDeque<(u64, u64)>,
}

impl Front {
    pub(super) fn new(most: u64) -> Self {
        Self {
            most,
            held: 0,
            again: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    /// Returns whether `key` is queued, and marks a queued key as requested.
    pub(super) fn asked(&mut self, key: u64) -> bool {
        self.again
            .get_mut(&key)
            .map(|again| *again = true)
            .is_some()
    }

    /// `missed` evicts in FIFO order to keep queued objects within `most` charged bytes. For each eviction, it appends the key to `leave` after a repeat request while queued, or to `gone` otherwise.
    pub(super) fn missed(
        &mut self,
        key: u64,
        bytes: u64,
        leave: &mut Vec<u64>,
        gone: &mut Vec<u64>,
    ) {
        self.again.insert(key, false);
        self.order.push_back((key, bytes));
        self.held += bytes;
        while self.held > self.most {
            let (old, bytes) = self.order.pop_front().expect("a queued object");
            self.held -= bytes;
            if self.again.remove(&old).expect("a queued key") {
                leave.push(old);
            } else {
                gone.push(old);
            }
        }
    }
}

#[derive(Debug, Default)]
struct Window {
    requests: u64,
    hits: [u64; 4],
    misses: [u64; 4],
    /// The counters distinguish front-queue hits, bypassed misses, device writes on queue eviction, and queue drops.
    front_hits: u64,
    declined: u64,
    promoted: u64,
    dropped: u64,
    fills: u64,
    published: u64,
    refused: u64,
    /// The acknowledged fills that were refused at least once.
    refused_fills: u64,
    refused_by_class: [u64; 4],
    waits: u64,
    most_tries: u32,
    stalled: u64,
    wait_evicted: u64,
    settles: u64,
    evicted: u64,
    blocked: u64,
    maintain_calls: u64,
    maintain_refused: u64,
    maintain_ns: u64,
    writes: u64,
    write_commands: [u64; 4],
    read_commands: [u64; 4],
    adjacent: u64,
    backward: u64,
    distances: Vec<u64>,
    jump: u64,
    delta_writes: u64,
    prefix_writes: u64,
    pressure_seals: u64,
    /// `failed` counts gets whose read failed; `mended` counts the fills and invalidations issued after them.
    failed: u64,
    mended: u64,
    /// `unwritten` counts the fills that ended in a failed device write, by class group; `untried` counts the misses the run offered no fill behind a tripped breaker or a held key; `unread` counts the gets that ended in an error with no planted read fault.
    unwritten: [u64; 4],
    untried: u64,
    unread: u64,
}

/// The suffix log of a run: the layout's delta blocks, the flush interval in turns, and the stand-in for the store step, which every `every` turns certifies the durable prefix and reserves `reserve` blocks past the head. With `seal` above zero, a maintenance call that reports retired units at `seal` in a hundred of the retired allowance or more seals the log's open block, so the removals it holds reach the device ahead of the flush interval.
#[derive(Debug, Clone, Copy)]
struct Journal {
    blocks: u64,
    flush: u64,
    every: u64,
    reserve: u64,
    queue: usize,
    uncertified: u64,
    seal: u64,
}

struct Run<'s> {
    storage: &'s Storage<TestPlatform>,
    last_end: Option<u64>,
    domain: Option<DomainReport>,
    window: Window,
    trace: Option<std::io::BufWriter<std::fs::File>>,
    printed: u32,
    short: bool,
    reasons: std::collections::BTreeMap<String, u64>,
    groups: usize,
    written: u64,
    journal: Option<Journal>,
    /// The device bytes of the metadata prefix, and of its part below the delta region.
    prefix: (u64, u64),
    turn: u64,
    fills: u64,
    /// The suffix log's head, durable prefix and bound at the last step, and whether the head reached the bound.
    log: (u64, u64, u64),
    exhausted: bool,
    /// The log's head at the last window's end.
    sealed: u64,
    /// `bad` holds the planted sectors. `seen` counts the capture events `afflict` has read. `struck` indexes the planted sectors the current request's reads covered. `lying` selects damaged bytes reported as success. `drawn` counts the requests drawn.
    bad: Vec<Bad>,
    seen: usize,
    struck: Vec<usize>,
    lying: bool,
    drawn: u64,
    /// The device's count of refused write commands at the last window's end, and whether the run fails writes.
    refused_writes: u64,
    failing: bool,
    /// The class groups whose next payload write command takes a planted place, and for each group the request of its first failed fill.
    under: [bool; 4],
    first_unwritten: [Option<u64>; 4],
    /// The blocks past the next delta block write at which a place is planted.
    ahead: Option<u64>,
    /// The request at which a maintenance call first found the storage closed, in a run that fails writes.
    closed: Option<u64>,
}

impl Run<'_> {
    /// `afflict` attaches a fault to each read command accepted since its last call whose range covers an unhealed planted sector.
    fn afflict(&mut self, control: &SimControl) {
        if self.bad.is_empty() {
            return;
        }
        let capture = control.capture();
        assert!(!capture.overflow);
        for event in capture.events.iter().skip(self.seen) {
            let Captured::Submitted {
                token,
                operation: Operation::Read,
                device,
                ..
            } = *event
            else {
                continue;
            };
            let mut covered = false;
            for (at, bad) in self.bad.iter_mut().enumerate() {
                if bad.healed.is_none() && device.start() <= bad.start && bad.start < device.end() {
                    bad.struck += 1;
                    self.struck.push(at);
                    covered = true;
                }
            }
            if covered {
                let fault = match self.lying {
                    true => Fault::CorruptSuccess,
                    false => Fault::Status(DeviceStatus::Kernel(-5)),
                };
                control.fault(token, fault);
            }
        }
        self.seen = capture.events.len();
    }

    /// `charge` adds a failed get of `key` to each planted sector its reads covered.
    fn charge(&mut self, key: u64) {
        let struck = std::mem::take(&mut self.struck);
        assert!(
            !struck.is_empty(),
            "get {key}: a failed read away from every planted sector"
        );
        for at in struck {
            let bad = &mut self.bad[at];
            if bad.last == Some(self.drawn) {
                continue;
            }
            bad.failed += 1;
            bad.first = bad.first.or(Some(self.drawn));
            bad.last = Some(self.drawn);
            bad.keys += u64::from(bad.key != Some(key));
            bad.key = Some(key);
        }
    }
}

impl Run<'_> {
    /// One turn of a journaled run: the clock reads the turn's number, and each `every` turns the stand-in store step certifies the durable prefix and reserves blocks past the head.
    fn turned(&mut self) {
        let Some(journal) = self.journal else {
            return;
        };
        self.turn += 1;
        self.storage.platform.ticks(&[Some(self.turn)]);
        if !self.turn.is_multiple_of(journal.every) {
            return;
        }
        let read = self.storage.with_suffix(|log| {
            log.certified(log.durable());
            log.extend(log.head().saturating_add(journal.reserve));
            (log.head(), log.durable(), log.bound())
        });
        if let Ok(log) = read {
            self.log = log;
            self.exhausted = log.0 + 1 >= log.2;
        }
    }

    /// Seals the suffix log's open block when `domain` reports retired units at the run's share of the retired allowance or more.
    fn pressed(&mut self, domain: DomainReport) {
        let share = self.journal.map_or(0, |journal| journal.seal);
        if share == 0 || domain.retired_units * 100 < domain.retired_limit * share {
            return;
        }
        let pool = self.storage.pool();
        if let Ok(mut capture) = super::binding::membership(self.storage) {
            let head = capture.suffix.head();
            capture.suffix.seal_cut();
            self.window.pressure_seals += capture.suffix.head() - head;
            pool.suffix_wake(&capture.suffix);
        }
    }

    fn maintain(&mut self) {
        self.turned();
        let mut work = WorkBudget::new(1 << 20);
        let begin = Instant::now();
        let maintained = self.storage.maintain(&mut work);
        self.window.maintain_ns += begin.elapsed().as_nanos() as u64;
        self.window.maintain_calls += 1;
        match maintained {
            Ok(Maintained::Open(report)) => {
                self.window.evicted += report.evicted as u64;
                self.window.blocked += u64::from(report.blocked_by_readers_or_io);
                self.domain = report.domain.or(self.domain);
                self.short = report.more_work;
                if let Some(domain) = report.domain {
                    self.pressed(domain);
                }
            }
            Ok(Maintained::Closed(_)) if self.failing => {
                if self.closed.is_none() {
                    self.closed = Some(self.drawn);
                    println!("WFCLOSED request={}", self.drawn);
                }
            }
            Ok(Maintained::Closed(_)) => panic!("the storage closed"),
            Err(_) => self.window.maintain_refused += 1,
        }
    }

    fn one(
        &mut self,
        ops: &mut impl Ops,
        control: &SimControl,
        id: u64,
        request: Request,
    ) -> Outcome {
        let mut ended = Vec::new();
        self.maintain();
        self.struck.clear();
        ended.extend(ops.start(id, request).map(|outcome| (id, outcome)));
        self.afflict(control);
        let mut rounds = 0u32;
        while ended.is_empty() {
            rounds += 1;
            assert!(rounds < 65536, "{request:?}");
            self.maintain();
            ops.poll();
            self.afflict(control);
            ops.settle(&mut ended);
            self.afflict(control);
        }
        self.captured(control, Some(request.class * 4 / self.groups));
        ended[0].1
    }

    fn captured(&mut self, control: &SimControl, group: Option<usize>) {
        let capture = control.capture();
        assert!(!capture.overflow);
        control.clear_capture();
        self.seen = 0;
        for event in capture.events {
            let Captured::Submitted {
                operation, device, ..
            } = event
            else {
                continue;
            };
            if operation == Operation::Write {
                for bad in &mut self.bad {
                    if bad.healed.is_none()
                        && device.start() <= bad.start
                        && bad.start < device.end()
                    {
                        bad.healed = Some(self.drawn);
                    }
                }
            }
            match operation {
                Operation::Read => {
                    if let Some(group) = group {
                        self.window.read_commands[group] += 1;
                    }
                }
                Operation::Write if device.start() < self.prefix.0 => {
                    if device.start() >= self.prefix.1 {
                        self.window.delta_writes += 1;
                        if let Some(ahead) = self.ahead.take() {
                            let place = device.start() + ahead * IO_UNIT as u64;
                            assert!(place < self.prefix.0, "a place past the delta region");
                            UNWRITABLE.with(|unwritable| {
                                unwritable.borrow_mut().places.push((place, 0));
                            });
                        }
                    } else {
                        self.window.prefix_writes += 1;
                    }
                }
                Operation::Write => {
                    self.window.writes += 1;
                    self.written += device.end() - device.start();
                    if let Some(group) = group {
                        self.window.write_commands[group] += 1;
                        if std::mem::take(&mut self.under[group]) {
                            UNWRITABLE.with(|unwritable| {
                                (unwritable.borrow_mut().places).push((device.start(), 0));
                            });
                        }
                    }
                    if let Some(last) = self.last_end {
                        self.window.adjacent += u64::from(device.start() == last);
                        self.window.backward += u64::from(device.start() < last);
                        self.window.distances.push(device.start().abs_diff(last));
                        self.window.jump += device.start().abs_diff(last);
                    }
                    self.last_end = Some(device.end());
                    if let Some(trace) = self.trace.as_mut() {
                        use std::io::Write;
                        writeln!(
                            trace,
                            "{} {}",
                            device.start() / IO_UNIT as u64,
                            (device.end() - device.start()) / IO_UNIT as u64
                        )
                        .expect("a trace line");
                    }
                }
            }
        }
    }

    fn reasoned(&mut self) {
        for reason in REFUSAL.with(|refusal| std::mem::take(&mut *refusal.borrow_mut())) {
            *self.reasons.entry(reason).or_default() += 1;
        }
    }

    fn settle(&mut self, ops: &mut impl Ops, most: u32) {
        for _ in 0..most {
            self.maintain();
            ops.poll();
            let mut ended = Vec::new();
            ops.settle(&mut ended);
            assert!(ended.is_empty());
            self.window.settles += 1;
            if !self.short {
                break;
            }
        }
    }

    fn idle(&mut self, ops: &mut impl Ops) {
        self.window.waits += 1;
        let evicted = self.window.evicted;
        self.maintain();
        self.window.wait_evicted += self.window.evicted - evicted;
        ops.poll();
        let mut ended = Vec::new();
        ops.settle(&mut ended);
        assert!(ended.is_empty());
    }

    fn print(&mut self, name: &str, payload: u64, total: u64) -> Reading {
        let window = std::mem::take(&mut self.window);
        let ledger: PoolLedger = (self.storage.pool_report())
            .and_then(|report| report.ledger)
            .expect("the pool's ledger");
        let share = |bytes: usize| 100.0 * bytes as f64 / payload as f64;
        let per = |count: u64, of: u64| count as f64 / of.max(1) as f64;
        let hits: u64 = window.hits.iter().sum();
        let by_class = |class: usize| {
            per(
                window.hits[class],
                window.hits[class] + window.misses[class],
            )
        };
        let mut distances = window.distances;
        distances.sort_unstable();
        let quantile = |q: f64| {
            let at = ((distances.len() as f64 - 1.0) * q).round() as usize;
            distances.get(at).copied().unwrap_or(0)
        };
        let near = distances.partition_point(|&distance| distance <= 1 << 20);
        let domain = self.domain.expect("an examined domain");
        println!(
            "FULL {name} published_payloads={:.2} requests={} hit_share={:.4} hit_by_class=[{:.4},{:.4},{:.4},{:.4}] fills={} refused={} refused_fills={} refused_by_class={:?} waits={} most_tries={} stalled_fills={} wait_evicted={} settles={} evicted={} evicted_per_fill={:.3} blocked={}",
            total as f64 / payload as f64,
            window.requests,
            per(hits, window.requests),
            by_class(0),
            by_class(1),
            by_class(2),
            by_class(3),
            window.fills,
            window.refused,
            window.refused_fills,
            window.refused_by_class,
            window.waits,
            window.most_tries,
            window.stalled,
            window.wait_evicted,
            window.settles,
            window.evicted,
            per(window.evicted, window.fills),
            window.blocked,
        );
        println!(
            "FULL {name} ledger resident={:.2} waste={:.2} free={:.2} retired={:.2} reserved={:.2} slots_resident={} index_drops={} domain free_units={} placeable_units={} longest_run={} members={} in_flight_units={} retired_units={} low_units={} free_slots={} in_flight={} min_free_slots={}",
            share(ledger.raw.resident),
            share(ledger.raw.waste),
            share(ledger.raw.free),
            share(ledger.raw.retired),
            share(ledger.raw.reserved),
            ledger.slots.resident,
            ledger.index_drops,
            domain.free_units,
            domain.placeable_units,
            domain.longest_run,
            domain.members,
            domain.in_flight_units,
            domain.retired_units,
            domain.low_units,
            domain.free_slots,
            domain.in_flight,
            domain.min_free_slots,
        );
        println!(
            "FULL {name} writes={} adjacent_share={:.4} backward_share={:.4} within_1mib_share={:.4} distance_p50={} distance_p90={} distance_mean_of_payload={:.5} write_commands={:?} read_commands={:?} maintain_calls_per_fill={:.2} maintain_us_per_fill={:.2} maintain_refused={}",
            window.writes,
            per(window.adjacent, window.writes),
            per(window.backward, window.writes),
            per(near as u64, distances.len() as u64),
            quantile(0.5),
            quantile(0.9),
            per(window.jump, window.writes) / payload as f64,
            window.write_commands,
            window.read_commands,
            per(window.maintain_calls, window.fills),
            window.maintain_ns as f64 / 1e3 / window.fills.max(1) as f64,
            window.maintain_refused,
        );
        let asked = window.requests.max(1) as f64;
        println!(
            "FULL {name} admit requests={} hits_all={:.4} front_hits={} declined={} promoted={} dropped={} fills_per_request={:.5} bytes_per_request={:.1} evicted_per_request={:.5} reads_per_request={:.4} writes_per_request={:.4}",
            window.requests,
            (hits + window.front_hits) as f64 / asked,
            window.front_hits,
            window.declined,
            window.promoted,
            window.dropped,
            window.fills as f64 / asked,
            window.published as f64 / asked,
            window.evicted as f64 / asked,
            window.read_commands.iter().sum::<u64>() as f64 / asked,
            window.write_commands.iter().sum::<u64>() as f64 / asked,
        );
        if !self.bad.is_empty() {
            println!(
                "FULL {name} bad requests={} failed_gets={} mended={} struck_sectors={} healed_sectors={} planted={}",
                self.drawn,
                window.failed,
                window.mended,
                self.bad.iter().filter(|bad| bad.failed > 0).count(),
                self.bad.iter().filter(|bad| bad.healed.is_some()).count(),
                self.bad.len(),
            );
        }
        if self.failing {
            let refused = UNWRITABLE.with(|unwritable| unwritable.borrow().refused);
            println!(
                "WF {name} requests_total={} requests={} hits={} misses={} fills={} failed_fills={:?} failed_share={:.5} untried={} failed_gets={} write_commands={} refused_write_commands={} evicted={} slots_resident={} free_units={} held_share={:.4}",
                self.drawn,
                window.requests,
                hits,
                window.misses.iter().sum::<u64>(),
                window.fills,
                window.unwritten,
                per(
                    window.unwritten.iter().sum(),
                    window.fills + window.unwritten.iter().sum::<u64>()
                ),
                window.untried,
                window.unread,
                window.writes,
                refused - self.refused_writes,
                window.evicted,
                ledger.slots.resident,
                domain.free_units,
                (share(ledger.raw.resident) + share(ledger.raw.waste)) / 100.0,
            );
            self.refused_writes = refused;
        }
        if self.journal.is_some() {
            println!(
                "FULL {name} journal turns={} delta_writes={} prefix_writes={} pressure_seals={} delta_per_fill={:.4} fills_per_block={:.3} head={} durable={} bound={} fills_total={}",
                self.turn,
                window.delta_writes,
                window.prefix_writes,
                window.pressure_seals,
                per(window.delta_writes, window.fills),
                per(window.fills, window.delta_writes),
                self.log.0,
                self.log.1,
                self.log.2,
                self.fills,
            );
        }
        let sealed = self.log.0 - self.sealed;
        self.sealed = self.log.0;
        Reading {
            requests: window.requests,
            hits: hits + window.front_hits,
            bytes: window.published,
            fills: window.fills,
            refused: window.refused,
            sealed,
            exhausted: self.exhausted,
            held_share: (share(ledger.raw.resident) + share(ledger.raw.waste)) / 100.0,
            evicted_per_fill: per(window.evicted, window.fills),
            adjacent_share: per(window.adjacent, window.writes),
            most_tries: window.most_tries,
            failed: window.failed,
            unwritten: window.unwritten.iter().sum(),
            residents: ledger.slots.resident as u64,
            free_share: share(ledger.raw.free) / 100.0,
        }
    }
}

struct Flying {
    key: u64,
    fill: bool,
    tries: u32,
}

/// One window's reading: its acknowledged fills, its refusals (one for each refused try of a fill), the delta blocks the suffix log sealed in it, whether the log's head stands at the tenure's bound, the share of the payload that held extents take, the victims per fill, the share of writes that start at the previous write's end, and the most refusals one fill took.
struct Reading {
    requests: u64,
    /// Window hits include device and front-queue hits.
    hits: u64,
    /// Write bytes count device fills.
    bytes: u64,
    fills: u64,
    refused: u64,
    sealed: u64,
    exhausted: bool,
    held_share: f64,
    evicted_per_fill: f64,
    adjacent_share: f64,
    most_tries: u32,
    /// `failed` counts the window's gets whose read failed.
    failed: u64,
    /// `unwritten` counts the window's fills that ended in a failed device write.
    unwritten: u64,
    /// `residents` counts occupied slots at the window's end.
    residents: u64,
    /// `free_share` is the free fraction of the payload at the window's end.
    free_share: f64,
}

/// The plan counts `units` payload units per object slot, and its watermark keeps `free` slots. A positive `exact` sets the slot count; a positive `keys` sets the key universe.
#[derive(Debug, Clone, Copy)]
struct Slots {
    units: u64,
    free: usize,
    exact: u64,
    keys: u64,
}

thread_local! {
    /// A `SLOTS` value overrides all four `OUTSIDE_FULL_*` slot and key settings for runs on the calling thread.
    static SLOTS: std::cell::Cell<Option<Slots>> = const { std::cell::Cell::new(None) };
    /// A positive `SCAN` value makes runs on the calling thread scan as the same `OUTSIDE_SCAN` value does.
    static SCAN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// The counts of each scan that runs on the calling thread made, in order.
    static SCANS: std::cell::RefCell<Vec<crate::storage::outside_scan::Scan>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

struct Settings {
    mib: u64,
    payloads: f64,
    spread: f64,
    exponent: f64,
    wide: bool,
    waits: u32,
    settle: u32,
    trace: String,
    seed: u64,
    set: String,
    promises: u32,
    allowance: u64,
    flight: usize,
    journal: Option<Journal>,
    admission: Admission,
}

/// The header bytes of a record of one extent, as the workload's fourth class shows: 8,076 body bytes fill two units.
const HEADER: usize = 116;

fn charged(class: &Class) -> u64 {
    ((class.metadata + class.body + HEADER).next_multiple_of(IO_UNIT)) as u64
}

/// The classes of a run: the workload's four, the workload's with its large class at sixteen sizes from 29 to 59 units, one class for each size from 2 to 59 units, or, for `under:` and a list of body lengths, one class with no metadata for each length.
fn class_set(name: &str) -> Vec<Class> {
    let sized = |units: usize| Class {
        metadata: 48,
        body: units * IO_UNIT - 400,
    };
    match name {
        "four" => classes(),
        "jitter" => (0..64)
            .map(|index| match index % 4 {
                2 => sized(29 + 2 * (index / 4)),
                small => classes()[small],
            })
            .collect(),
        "spread" => (2..=59).map(sized).collect(),
        other => match other.strip_prefix("under:") {
            Some(bodies) => (bodies.split(','))
                .map(|body| Class {
                    metadata: 0,
                    body: body.parse().expect("a body length"),
                })
                .collect(),
            None => panic!("classes: {other}"),
        },
    }
}

fn setting<T: std::str::FromStr>(name: &str, default: T) -> T {
    std::env::var(name)
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(default)
}

#[test]
fn outside_probe_runs_a_full_pool() {
    if !asked() {
        return;
    }
    full_pool(Settings {
        mib: setting("OUTSIDE_FULL_MIB", 256),
        payloads: setting("OUTSIDE_FULL_PAYLOADS", 6.0),
        spread: setting("OUTSIDE_FULL_UNIVERSE", 2.0),
        exponent: setting("OUTSIDE_FULL_ZIPF", 0.0),
        wide: setting("OUTSIDE_FULL_WIDE", true),
        waits: setting("OUTSIDE_FULL_WAITS", 64),
        settle: setting("OUTSIDE_FULL_SETTLE", 0),
        trace: setting("OUTSIDE_FULL_TRACE", String::new()),
        seed: setting("OUTSIDE_FULL_SEED", SEED),
        set: setting("OUTSIDE_FULL_CLASSES", "four".to_owned()),
        promises: setting("OUTSIDE_FULL_PROMISES", 1),
        allowance: setting("OUTSIDE_FULL_ALLOWANCE", 1),
        flight: setting("OUTSIDE_FULL_FLIGHT", 1),
        journal: (setting("OUTSIDE_JOURNAL_BLOCKS", 0) > 0).then(|| Journal {
            blocks: setting("OUTSIDE_JOURNAL_BLOCKS", 0),
            flush: setting("OUTSIDE_JOURNAL_FLUSH", 1),
            every: setting("OUTSIDE_JOURNAL_EVERY", 1),
            reserve: setting("OUTSIDE_JOURNAL_RESERVE", u64::MAX),
            queue: setting("OUTSIDE_JOURNAL_QUEUE", 8),
            uncertified: setting("OUTSIDE_JOURNAL_UNCERTIFIED", 64),
            seal: setting("OUTSIDE_JOURNAL_SEAL", 0),
        }),
        admission: Admission {
            control: Admit::parse(&setting("OUTSIDE_ADMIT", "all".to_owned())),
            requests: setting("OUTSIDE_ADMIT_REQUESTS", 0),
            window: setting("OUTSIDE_ADMIT_WINDOW", 0),
            drift: setting("OUTSIDE_ADMIT_DRIFT", 0),
            once: setting("OUTSIDE_ADMIT_ONCE", 0),
            sectors: Sectors::parse(
                setting("OUTSIDE_BAD_SECTORS", 0),
                setting("OUTSIDE_BAD_AT", 0),
                &setting("OUTSIDE_BAD_KIND", "status".to_owned()),
                &setting("OUTSIDE_BAD_MEND", "leave".to_owned()),
                setting("OUTSIDE_BAD_SEED", SEED),
            ),
            writes: (setting("OUTSIDE_WF_AT", 0) > 0).then(|| Writes {
                places: setting("OUTSIDE_WF_PLACES", 0),
                at: setting("OUTSIDE_WF_AT", 0),
                seed: setting("OUTSIDE_WF_SEED", SEED),
                all: setting("OUTSIDE_WF_ALL", false),
                hold: setting("OUTSIDE_WF_HOLD", false),
                breaker: setting("OUTSIDE_WF_BREAK", 0),
                delta: (setting("OUTSIDE_WF_DELTA", u64::MAX) < u64::MAX)
                    .then(|| setting("OUTSIDE_WF_DELTA", 0)),
                under: setting("OUTSIDE_WF_UNDER", 0),
                until: setting("OUTSIDE_WF_UNTIL", 0),
            }),
        },
    });
}

/// On a pool of 256 MiB with the workload's four classes and uniform keys over twice the objects the pool holds, the first window's writes each start at the previous write's end. After four payloads of published bytes, held extents take at least 98% of the payload, each fill evicts one victim on average, fewer than one write in twenty starts at the previous write's end, and each fill is acknowledged within sixteen refusals.
#[test]
fn outside_probe_a_full_pool_holds_its_units_and_scatters_its_writes() {
    let readings = full_pool(Settings {
        mib: 256,
        payloads: 4.0,
        spread: 2.0,
        exponent: 0.0,
        wide: true,
        waits: 64,
        settle: 0,
        trace: String::new(),
        seed: SEED,
        set: "four".to_owned(),
        promises: 1,
        allowance: 1,
        flight: 1,
        journal: None,
        admission: Admission::default(),
    });
    let (first, last) = (&readings[0], &readings[readings.len() - 1]);
    assert!(first.adjacent_share > 0.99, "{}", first.adjacent_share);
    assert!(last.held_share >= 0.98, "{}", last.held_share);
    assert!(
        (0.9..=1.1).contains(&last.evicted_per_fill),
        "{}",
        last.evicted_per_fill
    );
    assert!(last.adjacent_share < 0.05, "{}", last.adjacent_share);
    assert!(readings.iter().all(|reading| reading.most_tries <= 16));
}

/// The settings of a journaled run on a pool of 256 MiB with the workload's four classes, uniform keys over twice the objects the pool holds and one request in flight: a flush interval of one turn, a store stand-in that certifies every turn and reserves the whole region, and the gated suite's queue and uncertified bounds.
fn journaled(payloads: f64, allowance: u64, blocks: u64) -> Settings {
    Settings {
        mib: 256,
        payloads,
        spread: 2.0,
        exponent: 0.0,
        wide: true,
        waits: 1 << 20,
        settle: 0,
        trace: String::new(),
        seed: SEED,
        set: "four".to_owned(),
        promises: 1,
        allowance,
        flight: 1,
        journal: Some(Journal {
            blocks,
            flush: 1,
            every: 1,
            reserve: u64::MAX,
            queue: 8,
            uncertified: 64,
            seal: 0,
        }),
        admission: Admission::default(),
    }
}

/// The fills, the refusals and the sealed delta blocks of the windows from two payloads of published bytes on.
fn full(readings: &[Reading]) -> (u64, u64, u64) {
    let full = readings.get(4..).expect("windows of a full pool");
    let sum = |count: fn(&Reading) -> u64| full.iter().map(count).sum::<u64>();
    (
        sum(|reading| reading.fills),
        sum(|reading| reading.refused),
        sum(|reading| reading.sealed),
    )
}

/// With the suffix log open, a flush interval of one turn and an allowance of four largest objects, a full pool refuses no fill and seals between one and one and a half delta blocks for each fill: the fill's INSERT and its victim's REMOVE fall in one block or in two. The fresh pool's first window seals one block for each fill.
#[test]
fn outside_probe_a_journaled_full_pool_seals_a_delta_block_or_more_for_each_fill() {
    let readings = full_pool(journaled(3.0, 4, 1 << 16));
    let first = &readings[0];
    assert!(first.sealed.abs_diff(first.fills) <= 1, "{}", first.sealed);
    let (fills, refused, sealed) = full(&readings);
    assert_eq!(refused, 0);
    let blocks = sealed as f64 / fills as f64;
    assert!((1.0..=1.5).contains(&blocks), "{blocks}");
    assert!(readings.iter().all(|reading| !reading.exhausted));
}

/// With the suffix log open and the soak's allowance of one largest object, a full pool counts more than one refusal for every ten fills: a retired slot returns its extent only once its REMOVE block is persisted, and a retired object of the largest class holds the whole allowance until then. The same pool with an unopened suffix log counts fewer than one refusal for every twenty fills.
#[test]
fn outside_probe_a_journaled_full_pool_refuses_fills_under_the_soaks_allowance() {
    let (fills, refused, _) = full(&full_pool(journaled(3.0, 1, 1 << 16)));
    assert!(refused * 10 > fills, "{refused} of {fills}");
    let bare = Settings {
        journal: None,
        ..journaled(3.0, 1, 0)
    };
    let (fills, refused, _) = full(&full_pool(bare));
    assert!(refused * 20 < fills, "{refused} of {fills}");
}

/// A tenure's suffix log admits no record past the delta region: over a region of 4,096 blocks the run ends with the log's head at the region's last block, after fewer fills than the region holds blocks twice over.
#[test]
fn outside_probe_a_journaled_tenure_ends_at_its_delta_region() {
    let readings = full_pool(journaled(8.0, 4, 4096));
    let last = readings.last().expect("a reading");
    assert!(last.exhausted);
    let sealed: u64 = readings.iter().map(|reading| reading.sealed).sum();
    let fills: u64 = readings.iter().map(|reading| reading.fills).sum();
    assert!((4095..=4097).contains(&sealed), "{sealed}");
    assert!(fills < 2 * 4096, "{fills}");
    assert!(fills > 4096 / 2, "{fills}");
}

/// Under a flush interval of 64 turns and an allowance of four largest objects, a full pool counts more than one refusal for every ten fills: the removals wait in the open block while their retired units fill the allowance. Sealing the open block once retired units reach half the allowance counts fewer than one refusal for every hundred fills under the same settings, and seals fewer than one delta block for every two fills.
#[test]
fn outside_probe_a_seal_at_half_the_allowance_keeps_the_fills_under_a_long_flush_interval() {
    let long = |seal| {
        let mut settings = journaled(3.0, 4, 1 << 16);
        settings.journal = settings.journal.map(|journal| Journal {
            flush: 64,
            seal,
            ..journal
        });
        full(&full_pool(settings))
    };
    let (fills, refused, _) = long(0);
    assert!(refused * 10 > fills, "{refused} of {fills}");
    let (fills, refused, sealed) = long(50);
    assert!(refused * 100 < fills, "{refused} of {fills}");
    assert!(sealed * 2 < fills, "{sealed} of {fills}");
}

/// On a pool of 256 MiB with a power law of 0.9 over eight times the objects the pool holds, filling a key at its second miss writes less than half of admit-all's device bytes over the last 100,000 of 200,000 requests and serves at least as many hits. When the law's ranks rotate every ten draws, the same control still writes less than half the bytes, and it serves fewer hits than admit-all by more than five for every hundred requests.
#[test]
fn outside_probe_a_fill_at_the_second_miss_halves_the_bytes_and_costs_hits_under_moving_ranks() {
    let last = |control, drift| {
        let readings = full_pool(Settings {
            mib: 256,
            payloads: 0.0,
            spread: 8.0,
            exponent: 0.9,
            wide: true,
            waits: 64,
            settle: 0,
            trace: String::new(),
            seed: SEED,
            set: "four".to_owned(),
            promises: 1,
            allowance: 4,
            flight: 1,
            journal: None,
            admission: Admission {
                control,
                requests: 200_000,
                window: 50_000,
                drift,
                once: 0,
                sectors: None,
                writes: None,
            },
        });
        let half = readings.get(2..).expect("four windows");
        let sum = |count: fn(&Reading) -> u64| half.iter().map(count).sum::<u64>();
        assert_eq!(sum(|reading| reading.requests), 100_000);
        (sum(|reading| reading.hits), sum(|reading| reading.bytes))
    };
    let (all_hits, all_bytes) = last(Admit::All, 0);
    let (hits, bytes) = last(Admit::Second(1.0), 0);
    assert!(bytes * 2 < all_bytes, "{bytes} of {all_bytes}");
    assert!(hits >= all_hits, "{hits} of {all_hits}");
    let (all_hits, all_bytes) = last(Admit::All, 10);
    let (hits, bytes) = last(Admit::Second(1.0), 10);
    assert!(bytes * 2 < all_bytes, "{bytes} of {all_bytes}");
    assert!(hits + 5_000 < all_hits, "{hits} of {all_hits}");
}

/// `Mend::Drop` invalidates the key after a failed get. With `Mend::Leave`, later gets for the same key can encounter the same sector fault.
#[test]
fn outside_probe_a_planted_sector_fails_gets_until_its_key_is_invalidated() {
    let failed = |mend| {
        let readings = full_pool(Settings {
            mib: 256,
            payloads: 0.0,
            spread: 2.0,
            exponent: 0.9,
            wide: true,
            waits: 64,
            settle: 0,
            trace: String::new(),
            seed: SEED,
            set: "four".to_owned(),
            promises: 1,
            allowance: 4,
            flight: 1,
            journal: None,
            admission: Admission {
                requests: 200_000,
                window: 50_000,
                sectors: Some(Sectors {
                    count: 16,
                    at: 100_001,
                    lying: false,
                    mend,
                    seed: SEED,
                }),
                ..Admission::default()
            },
        });
        let half = readings.get(2..).expect("four windows");
        assert_eq!(
            half.iter().map(|reading| reading.requests).sum::<u64>(),
            100_000
        );
        let last = half.last().expect("a last window").failed;
        (half.iter().map(|reading| reading.failed).sum::<u64>(), last)
    };
    let (dropped, _) = failed(Mend::Drop);
    let (left, last) = failed(Mend::Leave);
    assert!(dropped <= 16, "{dropped} failed gets with the invalidation");
    assert!(left > 4 * dropped, "{left} of {dropped}");
    assert!(last > 0, "the last window holds {last} failed gets");
}

/// One place that fails its writes, planted under an object of the large class once the pool is full. With the failed fill's reservation kept, one fill fails and the pool goes on filling. With the extent returned to the free set, the fills of the last quarter of the run fail and none is acknowledged.
#[test]
fn outside_probe_a_place_that_fails_its_writes_stops_the_fills_until_its_extent_is_held() {
    let windows = |hold| {
        let readings = full_pool(Settings {
            mib: 256,
            payloads: 0.0,
            spread: 2.0,
            exponent: 0.9,
            wide: true,
            waits: 64,
            settle: 0,
            trace: String::new(),
            seed: SEED,
            set: "four".to_owned(),
            promises: 1,
            allowance: 4,
            flight: 1,
            journal: None,
            admission: Admission {
                requests: 200_000,
                window: 50_000,
                writes: Some(Writes {
                    places: 0,
                    at: 100_001,
                    seed: SEED,
                    all: false,
                    hold,
                    breaker: 0,
                    delta: None,
                    under: 0b0100,
                    until: 0,
                }),
                ..Admission::default()
            },
        });
        let half = readings.get(2..).expect("four windows");
        let failed: u64 = half.iter().map(|reading| reading.unwritten).sum();
        let last = half.last().expect("a last window");
        (failed, last.fills, last.unwritten)
    };
    let (failed, fills, last) = windows(true);
    assert_eq!(failed, 1, "failed fills with the reservation kept");
    assert!(fills > 1000 && last == 0, "{fills} fills and {last} failed");
    let (failed, fills, last) = windows(false);
    assert!(failed > 1000, "{failed} failed fills");
    assert!(fills == 0 && last > 1000, "{fills} fills and {last} failed");
}

fn full_pool(settings: Settings) -> Vec<Reading> {
    let Settings {
        mib,
        payloads,
        spread,
        exponent,
        wide,
        waits,
        settle,
        trace,
        seed,
        set,
        promises,
        allowance,
        flight,
        journal,
        admission,
    } = settings;
    let Admission {
        control: admit,
        requests,
        window,
        drift,
        once,
        sectors,
        writes,
    } = admission;
    assert!(sectors.is_none() || (flight == 1 && requests > 0));
    assert!(writes.is_none() || (flight == 1 && requests > 0));
    assert!(flight == 1 || (admit == Admit::All && requests == 0));
    let classes = class_set(&set);
    let groups = if set == "four" { 4 } else { classes.len() };
    let record = wide.then_some(
        r#"{"read_ops":8,"read_commands":8,"read_ahead":0,"buffer_bytes":262144,"table_depth":16,"metadata_commands":1}"#,
    );
    let mean = classes.iter().map(charged).sum::<u64>() / classes.len() as u64;
    // A journaled run's device is longer by its delta region past the 32 blocks every layout of the cell holds, so its payload is the unjournaled run's.
    let region = journal.map_or(0, |journal| {
        journal.blocks.saturating_sub(32) * IO_UNIT as u64
    });
    let bytes = (mib << 20) + region;
    DELTA.with(|delta| delta.set(journal.map(|journal| journal.blocks)));
    let slots = SLOTS.with(std::cell::Cell::get).unwrap_or_else(|| Slots {
        units: setting("OUTSIDE_FULL_SLOT_UNITS", 6),
        free: setting("OUTSIDE_FULL_FREE_SLOTS", 1),
        exact: setting("OUTSIDE_FULL_SLOTS", 0),
        keys: setting("OUTSIDE_FULL_KEYS", 0),
    });
    let (slot_units, free_slots) = (slots.units, slots.free);
    FREE_SLOTS.with(|free| free.set(Some(free_slots)));
    let shape = Shape {
        bytes,
        keys: match slots.exact {
            0 => (mib << 20) / IO_UNIT as u64 / slot_units,
            exact => exact - 1,
        },
        classes: classes.clone(),
        // The shape's concurrency sets the executor's fill records and lease credits, which a kept reservation holds.
        concurrency: setting("OUTSIDE_FULL_CONCURRENCY", 8),
        record: record.map(|text| Record::parse(text.as_bytes()).expect("a shape record")),
        cpus: None,
    };
    HEADROOM.with(|headroom| headroom.set(Some((promises, allowance))));
    let payload = shape
        .payload(&shape.layout().expect("a layout"))
        .expect("a payload") as u64;
    let fit = payload / mean;
    let universe = match slots.keys {
        0 => (fit as f64 * spread) as u64,
        keys => keys,
    }
    .next_multiple_of(classes.len() as u64);
    let law = (exponent > 0.0).then_some(exponent);
    let name = format!(
        "mib={mib} law={} universe={universe} shape={} classes={set} seed={seed} promises={promises} allowance={allowance} flight={flight} admit={admit:?} drift={drift} once={once} slot_units={slot_units} free_slots={free_slots} journal={}",
        law.map_or("uniform".to_owned(), |exponent| format!("zipf{exponent}")),
        if wide { "buf256k" } else { "cell" },
        journal.map_or("none".to_owned(), |journal| format!(
            "blocks{}-flush{}-every{}-reserve{}-queue{}-uncertified{}-seal{}",
            journal.blocks,
            journal.flush,
            journal.every,
            journal.reserve,
            journal.queue,
            journal.uncertified,
            journal.seal
        )),
    );
    println!(
        "FULL {name} payload_bytes={payload} payload_units={} slots={} mean_fit_objects={fit}",
        payload / IO_UNIT as u64,
        shape.keys + 1,
    );
    let scratch = Scratch::new();
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &shape);
    super::owner::zero(&mut rig, scratch.path(), &shape, &mut || Ok(())).unwrap();
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let control = rig.control().cloned().expect("an attached disk");
    let storage = tenure.volume().storage();
    let layout = shape.admitted().expect("an admitted layout");
    let prefix = layout.units * IO_UNIT as u64;
    let region = crate::failover::records::delta_blocks(&layout) * IO_UNIT as u64;
    if let Some(journal) = journal {
        let limits = SuffixLimits {
            flush_ns: journal.flush,
            queue_blocks: journal.queue,
            oldest_ns: 1 << 40,
            uncertified: journal.uncertified,
        };
        let opened = storage.with_suffix_attached(|log, attached| {
            let (write, pair) = attached.expect("an attached tenure");
            log.seals(write);
            let (shard, session) = pair.expect("an attached pair");
            let own = Suffix {
                session,
                start: 0,
                certified: 0,
                end: journal.reserve.min(journal.blocks),
            };
            let identity = (crate::storage::Crc32c::detect(), shard);
            log.open(identity, (limits, &layout), own, 0)
        });
        assert_eq!(opened.ok(), Some(true), "the suffix log opens");
        JOURNALED.with(|journaled| journaled.set(true));
        println!(
            "FULL {name} layout units={} slots={} slot_units={} entries={} delta_blocks={}",
            { layout.units },
            { layout.slots },
            { layout.slot_units },
            { layout.entries },
            region / IO_UNIT as u64,
        );
    }
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).expect("a reader");
    let mut run = Run {
        storage,
        last_end: None,
        domain: None,
        window: Window::default(),
        trace: (!trace.is_empty())
            .then(|| std::io::BufWriter::new(std::fs::File::create(&trace).expect("a trace file"))),
        printed: 0,
        short: false,
        reasons: std::collections::BTreeMap::new(),
        groups,
        written: 0,
        journal,
        prefix: (prefix, prefix - region),
        turn: 0,
        fills: 0,
        log: (0, 0, 0),
        exhausted: false,
        sealed: 0,
        bad: Vec::new(),
        seen: 0,
        struck: Vec::new(),
        lying: sectors.is_some_and(|sectors| sectors.lying),
        drawn: 0,
        refused_writes: 0,
        failing: false,
        under: [false; 4],
        first_unwritten: [None; 4],
        ahead: None,
        closed: None,
    };
    let mut keys = Keys::new(universe, law, seed, (drift, once));
    let mut coin = SplitMix64::new(seed ^ 0x5eed_c017);
    let mut listed = match admit {
        Admit::Second(pools) | Admit::Both(_, pools) => {
            Some(Listed::new((fit as f64 * pools) as usize))
        }
        _ => None,
    };
    let mut front = match admit {
        Admit::Front(share) | Admit::Both(share, _) => Some(Front::new(payload / 1000 * share)),
        _ => None,
    };
    let mut gone = Vec::new();
    let (mut streak, mut tripped) = (0u64, false);
    let mut unfilled = std::collections::HashSet::new();
    let (mut drawn, mut next, mut leave) = (0u64, window, Vec::new());
    let mut versions = vec![0u64; universe as usize];
    let (mut total, mut id) = (0u64, 0u64);
    let step = payload / 2;
    let mut due = step;
    let mut readings = Vec::new();
    let began = Instant::now();
    let goal = (payloads * payload as f64) as u64;
    let mut flying: std::collections::HashMap<u64, Flying> = std::collections::HashMap::new();
    let mut busy = std::collections::HashSet::new();
    let (mut starting, mut waiting) = (std::collections::VecDeque::new(), Vec::new());
    while flight > 1
        && !run.exhausted
        && (total < goal || !flying.is_empty() || !waiting.is_empty())
    {
        starting.extend(waiting.drain(..));
        while total < goal && flying.len() + starting.len() < flight {
            let key = keys.next();
            if busy.insert(key) {
                run.window.requests += 1;
                starting.push_back(Flying {
                    key,
                    fill: false,
                    tries: 0,
                });
            }
        }
        run.maintain();
        let mut ended = Vec::new();
        while let Some(start) = starting.pop_front() {
            id += 1;
            let class = (start.key % classes.len() as u64) as usize;
            let request = Request {
                op: if start.fill { Op::Fill } else { Op::Get },
                key: start.key,
                version: versions[start.key as usize].max(1),
                class,
            };
            flying.insert(id, start);
            ended.extend(ops.start(id, request).map(|outcome| (id, outcome)));
        }
        ops.poll();
        ops.settle(&mut ended);
        run.captured(&control, None);
        run.reasoned();
        for (id, outcome) in ended {
            let Flying { key, fill, tries } = flying.remove(&id).expect("a request in flight");
            let group = (key % classes.len() as u64) as usize * 4 / groups;
            match (fill, outcome) {
                (false, Outcome::Hit) => {
                    run.window.hits[group] += 1;
                    busy.remove(&key);
                }
                (false, Outcome::Miss) => {
                    run.window.misses[group] += 1;
                    versions[key as usize] += 1;
                    starting.push_back(Flying {
                        key,
                        fill: true,
                        tries: 0,
                    });
                }
                (true, Outcome::Acked) => {
                    run.window.fills += 1;
                    run.fills += 1;
                    run.window.refused_fills += u64::from(tries > 0);
                    run.window.most_tries = run.window.most_tries.max(tries);
                    run.window.stalled += u64::from(tries > 8);
                    busy.remove(&key);
                }
                (true, Outcome::Refused) => {
                    run.window.refused += 1;
                    run.window.refused_by_class[group] += 1;
                    run.window.waits += 1;
                    assert!(
                        tries < waits,
                        "fill {key}: refused {tries} times; {:?}",
                        run.domain
                    );
                    waiting.push(Flying {
                        key,
                        fill: true,
                        tries: tries + 1,
                    });
                }
                other => panic!("request {key}: {other:?}"),
            }
        }
        run.window.published += run.written - total;
        total = run.written;
        if total >= due {
            due += step;
            readings.push(run.print(&name, payload, total));
            if scanning() > 1 {
                scanned(
                    &name,
                    "flight",
                    storage,
                    &control,
                    (prefix, payload),
                    &versions,
                );
            }
        }
    }
    'requests: while flight == 1
        && !run.exhausted
        && (if requests > 0 {
            drawn < requests
        } else {
            total < goal
        })
    {
        if run.closed.is_some_and(|closed| drawn >= closed + 20_000) {
            break;
        }
        let key = keys.next();
        let class = (key % classes.len() as u64) as usize;
        let group = class * 4 / groups;
        drawn += 1;
        run.drawn = drawn;
        if let Some(sectors) = sectors.filter(|sectors| sectors.at == drawn) {
            let mut places = SplitMix64::new(sectors.seed ^ 0x0bad_5ec7);
            let count = payload / 512;
            while (run.bad.len() as u64) < sectors.count {
                let start = prefix + places.next_u64() % count * 512;
                if run.bad.iter().all(|bad| bad.start != start) {
                    run.bad.push(Bad {
                        start,
                        ..Bad::default()
                    });
                }
            }
            println!(
                "BADPLANT {name} request={drawn} sectors={} kind={} mend={:?}",
                run.bad.len(),
                if sectors.lying { "corrupt" } else { "status" },
                sectors.mend,
            );
        }
        if let Some(writes) = writes.filter(|writes| writes.at == drawn) {
            let mut places = SplitMix64::new(writes.seed ^ 0x0bad_717e);
            let count = payload / 512;
            UNWRITABLE.with(|unwritable| {
                let mut unwritable = unwritable.borrow_mut();
                unwritable.sticky = writes.all;
                while (unwritable.places.len() as u64) < writes.places {
                    let start = prefix + places.next_u64() % count * 512;
                    if unwritable.places.iter().all(|place| place.0 != start) {
                        unwritable.places.push((start, 0));
                    }
                }
            });
            run.ahead = writes.delta;
            HOLD_FAILED.with(|hold| hold.set(writes.hold));
            run.failing = true;
            run.under = std::array::from_fn(|group| writes.under >> group & 1 == 1);
            println!(
                "WFPLANT {name} request={drawn} places={} all={} hold={} breaker={} delta={:?} under={:#06b}",
                writes.places, writes.all, writes.hold, writes.breaker, writes.delta, writes.under,
            );
        }
        if writes.is_some_and(|writes| writes.until == drawn) {
            UNWRITABLE.with(|unwritable| unwritable.borrow_mut().sticky = false);
            println!("WFUNTIL {name} request={drawn}");
        }
        run.window.requests += 1;
        leave.clear();
        if front.as_mut().is_some_and(|front| front.asked(key)) {
            run.window.front_hits += 1;
        } else {
            id += 1;
            let get = Request {
                op: Op::Get,
                key,
                version: 1,
                class,
            };
            match run.one(&mut ops, &control, id, get) {
                Outcome::Hit => run.window.hits[group] += 1,
                Outcome::Miss => {
                    run.window.misses[group] += 1;
                    if let Some(version) = versions.get_mut(key as usize) {
                        *version += 1;
                    }
                    let fill = match admit {
                        Admit::All => true,
                        Admit::Coin(share) => coin.next_u64() % 1000 < share,
                        Admit::Second(_) => {
                            let list = listed.as_mut().expect("a list");
                            let fill = list.take(key);
                            if !fill {
                                list.list(key);
                            }
                            fill
                        }
                        Admit::Front(_) | Admit::Both(..) => {
                            let fill = listed.as_mut().is_some_and(|list| list.take(key));
                            if !fill {
                                gone.clear();
                                let queue = front.as_mut().expect("a queue");
                                let bytes = charged(&classes[class]);
                                queue.missed(key, bytes, &mut leave, &mut gone);
                                run.window.dropped += gone.len() as u64;
                                run.window.promoted += leave.len() as u64;
                                if let Some(list) = listed.as_mut() {
                                    gone.iter().for_each(|&key| list.list(key));
                                }
                            }
                            fill
                        }
                    };
                    if fill && (tripped || unfilled.contains(&key)) {
                        run.window.untried += 1;
                    } else if fill {
                        leave.push(key);
                    } else if front.is_none() {
                        run.window.declined += 1;
                    }
                }
                Outcome::Error if !run.bad.is_empty() => {
                    run.window.failed += 1;
                    run.charge(key);
                    match sectors.map(|sectors| sectors.mend) {
                        Some(Mend::Refill) => {
                            if let Some(version) = versions.get_mut(key as usize) {
                                *version += 1;
                            }
                            run.window.mended += 1;
                            leave.push(key);
                        }
                        Some(Mend::Drop) => {
                            id += 1;
                            let drop = Request {
                                op: Op::Invalidate,
                                key,
                                version: 1,
                                class,
                            };
                            match run.one(&mut ops, &control, id, drop) {
                                Outcome::Acked => run.window.mended += 1,
                                other => panic!("invalidate {key}: {other:?}"),
                            }
                        }
                        _ => {}
                    }
                }
                Outcome::Error if run.failing => {
                    run.window.unread += 1;
                    if run.printed < 12 {
                        run.printed += 1;
                        println!("WFGET {name} request={drawn} key={key} class={class}");
                    }
                }
                other => panic!("get {key}: {other:?}"),
            }
        }
        'fills: for &key in &leave {
            let class = (key % classes.len() as u64) as usize;
            let group = class * 4 / groups;
            let request = Request {
                op: Op::Fill,
                key,
                version: versions.get(key as usize).copied().unwrap_or(1),
                class,
            };
            run.settle(&mut ops, settle);
            let mut tries = 0u32;
            loop {
                id += 1;
                match run.one(&mut ops, &control, id, request) {
                    Outcome::Acked => {
                        streak = 0;
                        break;
                    }
                    Outcome::Error if run.failing => {
                        run.window.unwritten[group] += 1;
                        run.first_unwritten[group].get_or_insert(drawn);
                        run.reasoned();
                        streak += 1;
                        tripped |= writes
                            .is_some_and(|writes| writes.breaker > 0 && streak >= writes.breaker);
                        if writes.is_some_and(|writes| writes.hold) {
                            unfilled.insert(key);
                        }
                        continue 'fills;
                    }
                    Outcome::Refused => {
                        run.window.refused += 1;
                        run.window.refused_by_class[group] += 1;
                        run.reasoned();
                        if run.printed < 12 && total > payload {
                            run.printed += 1;
                            println!("FULLREF {name} class={class} try={tries} {:?}", run.domain);
                        }
                        tries += 1;
                        if run.exhausted {
                            break 'requests;
                        }
                        assert!(
                            tries <= waits,
                            "fill {key}: refused {tries} times; {:?}; {:?}",
                            run.domain,
                            run.reasons
                        );
                        run.idle(&mut ops);
                    }
                    other => panic!("fill {key}: {other:?}"),
                }
            }
            run.window.fills += 1;
            run.fills += 1;
            run.window.refused_fills += u64::from(tries > 0);
            run.window.most_tries = run.window.most_tries.max(tries);
            run.window.stalled += u64::from(tries > 8);
        }
        run.window.published += run.written - total;
        total = run.written;
        let read = (window > 0 && drawn >= next) || (window == 0 && total >= due);
        if window > 0 && drawn >= next {
            next += window;
            readings.push(run.print(&name, payload, total));
        } else if window == 0 && total >= due {
            due += step;
            readings.push(run.print(&name, payload, total));
        }
        if read && scanning() > 1 {
            scanned(
                &name,
                "reading",
                storage,
                &control,
                (prefix, payload),
                &versions,
            );
        }
    }
    for (at, bad) in run.bad.iter().enumerate() {
        println!(
            "BAD {name} sector={at} unit={} struck={} failed={} first={:?} last={:?} key={:?} keys={} healed={:?}",
            (bad.start - prefix) / IO_UNIT as u64,
            bad.struck,
            bad.failed,
            bad.first,
            bad.last,
            bad.key,
            bad.keys,
            bad.healed,
        );
    }
    if !run.bad.is_empty() {
        let failed: u64 = run.bad.iter().map(|bad| bad.failed).sum();
        println!(
            "BADSUM {name} planted={} struck_sectors={} healed_sectors={} failed_gets={} failed_per_planted={:.3} most_failed={} requests_after_planting={}",
            run.bad.len(),
            run.bad.iter().filter(|bad| bad.failed > 0).count(),
            run.bad.iter().filter(|bad| bad.healed.is_some()).count(),
            failed,
            failed as f64 / run.bad.len() as f64,
            run.bad.iter().map(|bad| bad.failed).max().unwrap_or(0),
            drawn - sectors.map_or(0, |sectors| sectors.at) + 1,
        );
    }
    if run.closed.is_some() {
        readings.push(run.print(&name, payload, total));
    }
    if run.failing {
        UNWRITABLE.with(|unwritable| {
            let unwritable = unwritable.borrow();
            for (at, (start, count)) in unwritable.places.iter().enumerate() {
                println!(
                    "WFPLACE {name} place={at} unit={} span_share={:.4} refused_write_commands={count}",
                    (start.saturating_sub(prefix)) / IO_UNIT as u64,
                    start.saturating_sub(prefix) as f64 / payload as f64,
                );
            }
            println!(
                "WFSUM {name} places={} struck_places={} sticky={} refused_write_commands={} tripped={tripped} held_keys={} first_failed_fill={:?} requests_after={}",
                unwritable.places.len(),
                unwritable.places.iter().filter(|place| place.1 > 0).count(),
                unwritable.sticky,
                unwritable.refused,
                unfilled.len(),
                run.first_unwritten,
                drawn - writes.map_or(0, |writes| writes.at) + 1,
            );
        });
    }
    if run.exhausted {
        readings.push(run.print(&name, payload, total));
        println!(
            "TENURE {name} fills={} head={} durable={} bound={} turns={} published_payloads={:.3}",
            run.fills,
            run.log.0,
            run.log.1,
            run.log.2,
            run.turn,
            total as f64 / payload as f64,
        );
    }
    println!(
        "FULL {name} wall_s={:.1} refusals={:?}",
        began.elapsed().as_secs_f64(),
        run.reasons
    );
    if scanning() > 0 {
        scanned(
            &name,
            "end",
            storage,
            &control,
            (prefix, payload),
            &versions,
        );
    }
    drop(ops);
    UNWRITABLE.with(|unwritable| *unwritable.borrow_mut() = Default::default());
    HOLD_FAILED.with(|hold| hold.set(false));
    HEADROOM.with(|headroom| headroom.set(None));
    FREE_SLOTS.with(|free| free.set(None));
    DELTA.with(|delta| delta.set(None));
    JOURNALED.with(|journaled| journaled.set(false));
    readings
}

fn scanning() -> u64 {
    SCAN.get().max(setting("OUTSIDE_SCAN", 0))
}

/// Prints one `SCAN` line with the counts from scanning the device's payload area against `storage`'s residents,
/// the pool's free and retired bytes, its filling slots and the scan's duration in microseconds.
fn scanned(
    name: &str,
    at: &str,
    storage: &Storage<TestPlatform>,
    control: &SimControl,
    (prefix, payload): (u64, u64),
    versions: &[u64],
) {
    let last: HashMap<[u8; 32], u64> = (versions.iter().enumerate())
        .filter(|&(_, &version)| version > 0)
        .map(|(key, &version)| (super::ops::key_bytes(key as u64), version))
        .collect();
    let media = control.shared_media();
    let image = media.borrow();
    let began = Instant::now();
    let scan =
        crate::storage::outside_scan::scan(storage, &image, prefix, super::owner::CHUNK_LEN, &last);
    let scan_us = began.elapsed().as_micros();
    let raw = storage.pool_report().and_then(|report| report.ledger);
    println!(
        "SCAN {name} at={at} payload_units={} examined={} candidates={} valid={} header={} chunk={} truncated={} residents={} found={} valid_units={} surplus={} surplus_units={} older={} level={} newer={} absent={} by_slot={} by_key={} kept={} missed={} extra={} open={} stale={} free_bytes={} retired_bytes={} filling={} scan_us={scan_us}",
        payload / IO_UNIT as u64,
        scan.examined,
        scan.candidates,
        scan.valid,
        scan.header,
        scan.chunk,
        scan.truncated,
        scan.residents,
        scan.found,
        scan.valid_units,
        scan.surplus(),
        scan.surplus_units,
        scan.older,
        scan.level,
        scan.newer,
        scan.absent,
        scan.by_slot,
        scan.by_key,
        scan.kept,
        scan.missed,
        scan.extra,
        scan.open,
        scan.stale,
        raw.map_or(0, |ledger| ledger.raw.free),
        raw.map_or(0, |ledger| ledger.raw.retired),
        raw.map_or(0, |ledger| ledger.slots.filling),
    );
    SCANS.with_borrow_mut(|scans| scans.push(scan));
}

/// Runs a journaled pool of 256 MiB under the cell's composition with eight requests in flight and a flush interval of sixteen turns, on a plan of `units` payload units per slot whose watermark keeps `free` slots, and returns the fills per sealed delta block over the windows from two payloads of published bytes on.
fn packed(units: u64, free: usize) -> f64 {
    let mut settings = journaled(2.5, 4, 1 << 16);
    settings.wide = false;
    settings.flight = 8;
    if let Some(journal) = settings.journal.as_mut() {
        journal.flush = 16;
    }
    SLOTS.with(|slots| {
        slots.set(Some(Slots {
            units,
            free,
            exact: 0,
            keys: 0,
        }))
    });
    let readings = full_pool(settings);
    SLOTS.with(|slots| slots.set(None));
    assert!(readings.iter().all(|reading| !reading.exhausted));
    let (fills, _, sealed) = full(&readings);
    fills as f64 / sealed as f64
}

/// With the suffix log open and a flush interval of sixteen turns, a pool whose slots bind before its units seals one delta block for each fill while its watermark keeps one free slot: the evicted slot returns once its REMOVE block is persisted, and the watermark counts it as headroom until then. A pool whose units bind first carries five fills or more per block under the same watermark, and so does the slot-bound pool once its watermark keeps 64 free slots.
#[test]
fn outside_probe_a_slot_bound_journaled_pool_seals_a_block_for_each_fill_while_it_keeps_one_free_slot()
 {
    let unit_bound = packed(6, 1);
    let slot_bound = packed(34, 1);
    let kept = packed(34, 64);
    assert!(unit_bound >= 5.0, "{unit_bound}");
    assert!((0.95..=1.05).contains(&slot_bound), "{slot_bound}");
    assert!(kept >= 5.0, "{kept}");
}

/// Runs 200,000 requests of a power law of 0.9 over 7,600 keys with no log on a pool of `mib` MiB under the cell's composition, on a plan of `exact` slots, or of six payload units per slot when `exact` is zero. Returns the second half's hit share and refused fills, then the last window's residents and free share of the payload.
fn ranked(mib: u64, exact: u64) -> (f64, u64, u64, f64) {
    SLOTS.with(|slots| {
        slots.set(Some(Slots {
            units: 6,
            free: 1,
            exact,
            keys: 7_600,
        }))
    });
    let readings = full_pool(Settings {
        mib,
        payloads: 0.0,
        spread: 2.0,
        exponent: 0.9,
        wide: false,
        waits: 64,
        settle: 0,
        trace: String::new(),
        seed: SEED,
        set: "four".to_owned(),
        promises: 1,
        allowance: 4,
        flight: 1,
        journal: None,
        admission: Admission {
            requests: 200_000,
            window: 50_000,
            ..Admission::default()
        },
    });
    SLOTS.with(|slots| slots.set(None));
    let half = readings.get(2..).expect("four windows");
    let sum = |count: fn(&Reading) -> u64| half.iter().map(count).sum::<u64>();
    let last = half.last().expect("a last window");
    (
        sum(|reading| reading.hits) as f64 / sum(|reading| reading.requests) as f64,
        sum(|reading| reading.refused),
        last.residents,
        last.free_share,
    )
}

/// With no log, a pool of 256 MiB whose plan holds as many slots as a full pool of 128 MiB holds residents refuses no fill, leaves over four tenths of its payload free, and hits within 0.01 of the smaller pool's share of the same requests.
#[test]
fn outside_probe_a_slot_bound_pool_with_no_log_hits_as_a_unit_bound_pool_of_its_residents_does() {
    let (unit_hits, _, residents, unit_free) = ranked(128, 0);
    let (slot_hits, refused, held, slot_free) = ranked(256, residents + 1);
    assert!(held.abs_diff(residents) <= 1, "{held} of {residents}");
    assert_eq!(refused, 0);
    assert!(
        unit_free < 0.05 && slot_free > 0.4,
        "{unit_free} {slot_free}"
    );
    assert!(
        (slot_hits - unit_hits).abs() < 0.01,
        "{slot_hits} {unit_hits}"
    );
}

/// On a pool of 256 MiB whose plan holds one slot a unit, with eight classes of 8 to 3,900 body bytes under a power law of 0.9 over twice the objects the pool holds, the full pool holds one resident in each of its 55,900 payload units but the watermark's last ten at most, evicts one resident a fill and leaves under one thousandth of its payload free.
#[test]
fn outside_probe_a_full_pool_of_objects_under_the_unit_holds_one_object_a_unit() {
    SLOTS.with(|slots| {
        slots.set(Some(Slots {
            units: 1,
            free: 1,
            exact: 0,
            keys: 0,
        }))
    });
    let readings = full_pool(Settings {
        mib: 256,
        payloads: 3.0,
        spread: 2.0,
        exponent: 0.9,
        wide: true,
        waits: 64,
        settle: 0,
        trace: String::new(),
        seed: SEED,
        set: "under:8,41,87,300,640,809,2000,3900".to_owned(),
        promises: 1,
        allowance: 1,
        flight: 1,
        journal: None,
        admission: Admission::default(),
    });
    SLOTS.with(|slots| slots.set(None));
    let last = readings.last().expect("a last window");
    assert!(
        (55_890..=55_900).contains(&last.residents),
        "{}",
        last.residents
    );
    assert!(last.free_share < 0.001, "{}", last.free_share);
    assert!(
        (last.evicted_per_fill - 1.0).abs() < 0.01,
        "{}",
        last.evicted_per_fill
    );
}

/// Runs a pool of 256 MiB of the workload's four classes under a power law over twice the keys the pool holds,
/// with `flight` requests in flight under the cell's composition or, with `wide`, under 262,144-byte buffers, and
/// returns the counts of each scan. The run scans at its end and, with `each`, at each reading.
fn scans(flight: usize, wide: bool, each: bool) -> Vec<crate::storage::outside_scan::Scan> {
    SCANS.with_borrow_mut(Vec::clear);
    SCAN.set(if each { 2 } else { 1 });
    full_pool(Settings {
        mib: 256,
        payloads: 3.0,
        spread: 2.0,
        exponent: 0.9,
        wide,
        waits: if flight > 1 { 100_000_000 } else { 64 },
        settle: 0,
        trace: String::new(),
        seed: SEED,
        set: "four".to_owned(),
        promises: 1,
        allowance: 1,
        flight,
        journal: None,
        admission: Admission::default(),
    });
    SCAN.set(0);
    SCANS.with_borrow_mut(std::mem::take)
}

/// Behind three payloads of fills on a full pool, a scan of the device's payload area finds each resident's record
/// valid and no candidate that fails a check. Evicted objects leave valid records, under a tenth of the valid
/// records. The slot rule and the key rule drop none of the residents and leave no key with two records.
#[test]
fn a_scan_of_a_full_pool_finds_each_resident_and_two_rules_keep_each() {
    let scans = scans(1, true, false);
    let [scan] = scans[..] else {
        panic!("{scans:?}");
    };
    assert!(scan.residents > 3000, "{scan:?}");
    assert_eq!(scan.found, scan.residents, "{scan:?}");
    assert_eq!((scan.kept, scan.missed), (scan.residents, 0), "{scan:?}");
    assert_eq!(
        (scan.header, scan.chunk, scan.truncated),
        (0, 0, 0),
        "{scan:?}"
    );
    assert_eq!(scan.valid, scan.residents + scan.surplus(), "{scan:?}");
    assert!(
        scan.surplus() > 0 && scan.surplus() * 10 < scan.valid,
        "{scan:?}"
    );
    assert_eq!(
        scan.by_slot + scan.by_key + scan.extra,
        scan.surplus(),
        "{scan:?}"
    );
    assert_eq!((scan.open, scan.newer, scan.level), (0, 0, 0), "{scan:?}");
    assert!(scan.stale > 0 && scan.stale <= scan.extra, "{scan:?}");
}

#[test]
fn a_scan_between_the_turns_of_fills_in_flight_finds_each_resident() {
    let scans = scans(8, false, true);
    assert!(scans.len() > 4, "{}", scans.len());
    for scan in &scans {
        assert_eq!(scan.found, scan.residents, "{scan:?}");
        assert_eq!(
            (scan.kept, scan.missed, scan.open),
            (scan.residents, 0, 0),
            "{scan:?}"
        );
        assert!(scan.header + scan.chunk + scan.truncated <= 8, "{scan:?}");
    }
    let unverified: u64 = scans.iter().map(|scan| scan.chunk).sum();
    assert!(unverified > 0, "{scans:?}");
}
