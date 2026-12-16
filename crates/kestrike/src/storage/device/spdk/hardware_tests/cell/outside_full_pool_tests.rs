//! The probe exercises a full simulated pool with the soak's headroom watermark and a key space larger than the pool. It fills on misses and calls `Storage::maintain` once per turn. For each window of published bytes, it reports ledger shares of payload, free and placeable units, victims per fill, refused fills, write placement, and elapsed time in `Storage::maintain`.
//!
//! A run may open the tenure's suffix log over a delta region of a set length. Each turn then advances the storage's clock by one, so the log's flush interval counts turns, and a stand-in for the store step certifies the durable prefix and reserves blocks past the head. Such a run also reports the delta blocks the log sealed for each fill, and ends when the log's head reaches the tenure's bound. It may seal the log's open block once retired units reach a share of the retired allowance.
//!
//! Five cases run with the crate's cases on a 256 MiB pool and assert the full pool's readings, four of them with the suffix log open. The other case takes its settings from the environment and runs when `OUTSIDE_PROBE` is set.

use std::time::Instant;

use super::ops::{Class, JOURNALED, Local, Op, Ops, Outcome, REFUSAL, Request};
use super::outside_probe_tests::{Draws, SEED, asked, classes};
use super::owner::{DELTA, HEADROOM, Shape, Storages, open};
use super::owner_tests::Scratch;
use super::shape::Record;
use super::sim::Sim;
use crate::failover::records::Suffix;
use crate::storage::device::sim::{Captured, SimControl};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::recovery::suffix::SuffixLimits;
use crate::storage::seeded::SplitMix64;
use crate::storage::{
    DomainReport, IO_UNIT, Maintained, Operation, PoolLedger, Storage, WorkBudget,
};

/// The multiplier 7919 is coprime to `universe`, so the power-law rank mapping permutes the keys. Because `universe` is a multiple of 4, the resulting key satisfies `key % 4 == 3 * rank % 4`.
struct Keys {
    draws: Draws,
    universe: u64,
    cdf: Option<Vec<f64>>,
}

impl Keys {
    fn new(universe: u64, exponent: Option<f64>, seed: u64) -> Self {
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
        }
    }

    fn next(&mut self) -> u64 {
        match &self.cdf {
            None => self.draws.0.next_u64() % self.universe,
            Some(cdf) => {
                let draw = self.draws.unit();
                let rank = cdf.partition_point(|&sum| sum < draw) as u64;
                (rank.min(self.universe - 1) * 7919) % self.universe
            }
        }
    }
}

#[derive(Debug, Default)]
struct Window {
    requests: u64,
    hits: [u64; 4],
    misses: [u64; 4],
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
        if let Ok(mut capture) = pool.capture_membership_lock() {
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
        ended.extend(ops.start(id, request).map(|outcome| (id, outcome)));
        let mut rounds = 0u32;
        while ended.is_empty() {
            rounds += 1;
            assert!(rounds < 65536, "{request:?}");
            self.maintain();
            ops.poll();
            ops.settle(&mut ended);
        }
        self.captured(control, Some(request.class * 4 / self.groups));
        ended[0].1
    }

    fn captured(&mut self, control: &SimControl, group: Option<usize>) {
        let capture = control.capture();
        assert!(!capture.overflow);
        control.clear_capture();
        for event in capture.events {
            let Captured::Submitted {
                operation, device, ..
            } = event
            else {
                continue;
            };
            match operation {
                Operation::Read => {
                    if let Some(group) = group {
                        self.window.read_commands[group] += 1;
                    }
                }
                Operation::Write if device.start() < self.prefix.0 => {
                    if device.start() >= self.prefix.1 {
                        self.window.delta_writes += 1;
                    } else {
                        self.window.prefix_writes += 1;
                    }
                }
                Operation::Write => {
                    self.window.writes += 1;
                    self.written += device.end() - device.start();
                    if let Some(group) = group {
                        self.window.write_commands[group] += 1;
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
            "FULL {name} ledger resident={:.2} waste={:.2} free={:.2} retired={:.2} reserved={:.2} slots_resident={} index_drops={} domain free_units={} placeable_units={} longest_run={} members={} in_flight_units={} retired_units={} low_units={}",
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
            fills: window.fills,
            refused: window.refused,
            sealed,
            exhausted: self.exhausted,
            held_share: (share(ledger.raw.resident) + share(ledger.raw.waste)) / 100.0,
            evicted_per_fill: per(window.evicted, window.fills),
            adjacent_share: per(window.adjacent, window.writes),
            most_tries: window.most_tries,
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
    fills: u64,
    refused: u64,
    sealed: u64,
    exhausted: bool,
    held_share: f64,
    evicted_per_fill: f64,
    adjacent_share: f64,
    most_tries: u32,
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
}

/// The header bytes of a record of one extent, as the workload's fourth class shows: 8,076 body bytes fill two units.
const HEADER: usize = 116;

fn charged(class: &Class) -> u64 {
    ((class.metadata + class.body + HEADER).next_multiple_of(IO_UNIT)) as u64
}

/// The classes of a run: the workload's four, the workload's with its large class at sixteen sizes from 29 to 59 units, or one class for each size from 2 to 59 units.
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
        other => panic!("classes: {other}"),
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
    } = settings;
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
    let shape = Shape {
        bytes,
        keys: (mib << 20) / IO_UNIT as u64 / 6,
        classes: classes.clone(),
        concurrency: 8,
        record: record.map(|text| Record::parse(text.as_bytes()).expect("a shape record")),
        cpus: None,
    };
    HEADROOM.with(|headroom| headroom.set(Some((promises, allowance))));
    let payload = shape
        .payload(&shape.layout().expect("a layout"))
        .expect("a payload") as u64;
    let fit = payload / mean;
    let universe = ((fit as f64 * spread) as u64).next_multiple_of(classes.len() as u64);
    let law = (exponent > 0.0).then_some(exponent);
    let name = format!(
        "mib={mib} law={} universe={universe} shape={} classes={set} seed={seed} promises={promises} allowance={allowance} flight={flight} journal={}",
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
            let (shard, session) = attached.expect("an attached tenure");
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
    };
    let mut keys = Keys::new(universe, law, seed);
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
        }
    }
    'requests: while flight == 1 && total < goal && !run.exhausted {
        let key = keys.next();
        let class = (key % classes.len() as u64) as usize;
        let group = class * 4 / groups;
        let request = |op, version| Request {
            op,
            key,
            version,
            class,
        };
        id += 1;
        run.window.requests += 1;
        match run.one(&mut ops, &control, id, request(Op::Get, 1)) {
            Outcome::Hit => {
                run.window.hits[group] += 1;
                continue;
            }
            Outcome::Miss => run.window.misses[group] += 1,
            other => panic!("get {key}: {other:?}"),
        }
        versions[key as usize] += 1;
        run.settle(&mut ops, settle);
        let mut tries = 0u32;
        loop {
            id += 1;
            match run.one(
                &mut ops,
                &control,
                id,
                request(Op::Fill, versions[key as usize]),
            ) {
                Outcome::Acked => break,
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
                        "fill {key}: refused {tries} times; {:?}",
                        run.domain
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
        run.window.published += run.written - total;
        total = run.written;
        if total >= due {
            due += step;
            readings.push(run.print(&name, payload, total));
        }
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
    drop(ops);
    HEADROOM.with(|headroom| headroom.set(None));
    DELTA.with(|delta| delta.set(None));
    JOURNALED.with(|journaled| journaled.set(false));
    readings
}
