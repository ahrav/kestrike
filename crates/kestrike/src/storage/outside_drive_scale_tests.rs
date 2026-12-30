use std::time::Instant;

use super::*;
use crate::index::{IndexConfig, Key};
use crate::storage::budget::WorkBudget;
use crate::storage::config::StorageConfig;
use crate::storage::lookup::LookupError;
use crate::storage::os::{LinuxPlatform, Platform};
use crate::storage::owner_fixture::{floor_marks, largest_charge, storage_from_configs};
use crate::storage::publish_tests::{PAGE, TRIES, index_config, storage_config, storage_from};
use crate::storage::seeded::SplitMix64;
use crate::storage::{MaintainReport, Maintained, VolumeWatermarks};

const LARGE: usize = 253_888;
const BODY: usize = 1_000;
const FILLS: usize = 4;
const PARTS: usize = 8;

struct Clock {
    counts: Vec<u64>,
    sum: u64,
    calls: u64,
    most: u64,
}

impl Clock {
    fn new() -> Self {
        Self {
            counts: vec![0; 64 * PARTS],
            sum: 0,
            calls: 0,
            most: 0,
        }
    }

    fn add(&mut self, from: Instant) {
        self.note(from.elapsed().as_nanos() as u64);
    }

    fn note(&mut self, value: u64) {
        let ns = value.max(1);
        let octave = 63 - ns.leading_zeros() as usize;
        let part = if octave >= 3 {
            ((ns >> (octave - 3)) & 7) as usize
        } else {
            0
        };
        self.counts[octave * PARTS + part] += 1;
        self.sum += ns;
        self.calls += 1;
        self.most = self.most.max(ns);
    }

    fn at(&self, share: u64) -> u64 {
        let target = (self.calls * share).div_ceil(1_000_000).max(1);
        let mut seen = 0;
        for (place, count) in self.counts.iter().enumerate() {
            seen += count;
            if seen >= target {
                let (octave, part) = (place / PARTS, (place % PARTS) as u64);
                return if octave >= 3 {
                    (8 + part) << (octave - 3)
                } else {
                    1 << octave
                };
            }
        }
        self.most
    }

    fn line(&self, name: &str) -> String {
        format!(
            "OUTSIDE_SCALE_CALL {name} calls={} mean={} p50={} p90={} p99={} p999={} p9999={} most={}",
            self.calls,
            self.sum / self.calls.max(1),
            self.at(500_000),
            self.at(900_000),
            self.at(990_000),
            self.at(999_000),
            self.at(999_900),
            self.most
        )
    }
}

#[derive(Default)]
struct Stages {
    calls: u64,
    started: [u64; 5],
    reclaim_ran: u64,
    reclaim_done: u64,
    reclaim_seen: u64,
    visited: u64,
    headroom_ran: u64,
    headroom_done: u64,
    evicting: u64,
    evicted: u64,
    returning: u64,
    returned_bytes: u64,
    exhausted: u64,
    more_work: u64,
    domains: u64,
    retired_sum: u64,
    retired_most: u64,
    free_least: u64,
    streak: u64,
    gap: u64,
    since_done: u64,
    between_most: u64,
}

impl Stages {
    fn note(&mut self, report: &MaintainReport, clocks: &mut [Clock]) {
        self.calls += 1;
        self.started[report.started_in as usize] += 1;
        self.reclaim_ran += u64::from(report.reclaim.ran);
        self.reclaim_done += u64::from(report.reclaim.ran && report.reclaim.done);
        self.reclaim_seen += u64::from(report.reclaim.visited > 0);
        self.visited += report.reclaim.visited as u64;
        self.headroom_ran += u64::from(report.headroom.ran);
        self.headroom_done += u64::from(report.headroom.ran && report.headroom.done);
        self.evicting += u64::from(report.evicted > 0);
        self.evicted += report.evicted as u64;
        self.returning += u64::from(report.reclaimed_bytes > 0);
        self.returned_bytes += report.reclaimed_bytes as u64;
        self.exhausted += u64::from(report.budget_exhausted);
        self.more_work += u64::from(report.more_work);
        if let Some(domain) = report.domain {
            self.domains += 1;
            self.retired_sum += domain.retired_units;
            self.retired_most = self.retired_most.max(domain.retired_units);
            self.free_least = if self.domains == 1 {
                domain.free_units
            } else {
                self.free_least.min(domain.free_units)
            };
        }
        if report.reclaim.ran && !report.reclaim.done {
            self.streak += 1;
        } else if self.streak > 0 {
            clocks[0].note(self.streak);
            self.streak = 0;
        }
        self.gap += 1;
        if report.reclaimed_bytes > 0 {
            clocks[1].note(self.gap);
            self.gap = 0;
        }
        self.since_done += 1;
        if report.reclaim.ran && report.reclaim.done {
            clocks[2].note(self.since_done);
            self.between_most = self.between_most.max(self.since_done);
            self.since_done = 0;
        }
    }

    fn next(&self) -> Self {
        Self {
            streak: self.streak,
            gap: self.gap,
            since_done: self.since_done,
            ..Self::default()
        }
    }

    fn line(&self, phase: &str) -> String {
        format!(
            "OUTSIDE_SCALE_STAGES phase={phase} calls={} started={:?} reclaim_ran={} \
             reclaim_done={} reclaim_seen={} visited={} headroom_ran={} headroom_done={} \
             evicting={} evicted={} returning={} returned_bytes={} exhausted={} more_work={} \
             domains={} retired_mean={} retired_most={} free_least={} streak_open={} \
             between_most={} between_open={}",
            self.calls,
            self.started,
            self.reclaim_ran,
            self.reclaim_done,
            self.reclaim_seen,
            self.visited,
            self.headroom_ran,
            self.headroom_done,
            self.evicting,
            self.evicted,
            self.returning,
            self.returned_bytes,
            self.exhausted,
            self.more_work,
            self.domains,
            self.retired_sum / self.domains.max(1),
            self.retired_most,
            self.free_least,
            self.streak,
            self.between_most,
            self.since_done
        )
    }
}

fn configured(
    (keys, units, cap): (usize, usize, usize),
    budget: usize,
    marked: u32,
    allow: u64,
) -> StorageConfig {
    let slots = keys + 64;
    let record = if cap > 1_024 { 63 } else { 1 };
    let mut volume = crate::storage::test_volume(units * IO_UNIT, slots);
    volume.alloc_search_words = crate::storage::work_bound(units as u64, slots, record);
    let mut config = StorageConfig {
        engine_budget: budget as _,
        body_cap: cap,
        metadata_cap: Some(64),
        volume,
        ..storage_config(slots)
    };
    let largest = largest_charge(&config);
    let retired = if allow > 0 {
        allow
    } else {
        2 * u64::from(marked) * largest + 1
    };
    config.volume.maintenance = Some(VolumeWatermarks {
        min_free_slots: slots - keys,
        ..floor_marks(&config, marked, retired)
    });
    config
}

fn pool(
    sizes: (usize, usize, usize),
    budget: usize,
    marked: u32,
    allow: u64,
) -> Storage<TestPlatform> {
    let config = configured(sizes, budget, marked, allow);
    let (limits, records) = ([sizes.0 + 64], [FILLS]);
    let index = IndexConfig {
        fills: &records,
        ..index_config(&limits, (1, 1), 2)
    };
    storage_from_configs(&config, &index)
}

fn pool_on<P: Platform>(sizes: (usize, usize, usize), budget: usize, platform: P) -> Storage<P> {
    let config = configured(sizes, budget, 4, 0);
    let (limits, records) = ([sizes.0 + 64], [FILLS]);
    let index = IndexConfig {
        fills: &records,
        ..index_config(&limits, (1, 1), 2)
    };
    storage_from(&config, &index, platform)
}

fn started<P: Platform>(storage: Storage<P>, built: Instant, reports: u64) -> String {
    let init_ns = built.elapsed().as_nanos() as u64;
    let after = resident_bytes();
    let domain = storage.domain_report().unwrap();
    let mut clock = Clock::new();
    for _ in 0..reports {
        let at = Instant::now();
        let read = storage.domain_report();
        clock.add(at);
        assert!(read.is_some(), "a live storage reports its domain");
    }
    let minimum = storage.maintain_minimum();
    let at = Instant::now();
    drop(storage);
    let drop_ns = at.elapsed().as_nanos() as u64;
    format!(
        "init_ns={init_ns} drop_ns={drop_ns} minimum={minimum} members={} free_units={} \
         free_slots={} after=[{after}] {}",
        domain.members,
        domain.free_units,
        domain.free_slots,
        clock.line("domain_report")
    )
}

#[test]
fn outside_a_start_s_tables_are_timed_at_a_count_of_keys() {
    let Ok(scene) = std::env::var("OUTSIDE_START_TABLES") else {
        return;
    };
    let mut parts = scene.split(',');
    let mut number = || -> u64 {
        let part = parts.next().expect("a number");
        part.parse().expect("digits")
    };
    let (keys, budget_gib, native, reports) =
        (number() as usize, number() as usize, number(), number());
    let before = resident_bytes();
    let built = Instant::now();
    let line = if native == 1 {
        let storage = pool_on((keys, keys, 1_024), budget_gib << 30, LinuxPlatform);
        started(storage, built, reports)
    } else {
        let storage = pool_on(
            (keys, keys, 1_024),
            budget_gib << 30,
            TestPlatform::heap(PAGE),
        );
        started(storage, built, reports)
    };
    println!(
        "OUTSIDE_START keys={keys} budget_gib={budget_gib} native={native} before=[{before}] {line}"
    );
}

fn key_of(index: u64) -> Key {
    let mut key = [0xA5; 32];
    key[..8].copy_from_slice(&index.to_le_bytes());
    key
}

fn resident_bytes() -> String {
    let mut status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    status.push_str(&std::fs::read_to_string("/proc/self/smaps_rollup").unwrap_or_default());
    let field = |name: &str| {
        status
            .lines()
            .find(|line| line.starts_with(name))
            .map_or(String::new(), |line| {
                line.split_whitespace().nth(1).unwrap_or("").to_owned()
            })
    };
    format!(
        "rss_kb={} hwm_kb={} huge_kb={}",
        field("VmRSS:"),
        field("VmHWM:"),
        field("AnonHugePages:")
    )
}

#[test]
fn outside_each_call_of_a_full_volume_is_timed_at_a_count_of_residents() {
    let Ok(scene) = std::env::var("OUTSIDE_DRIVE_SCALE") else {
        return;
    };
    let mut parts = scene.split(',');
    let mut number = || -> u64 {
        let part = parts.next().expect("a number");
        part.parse().expect("digits")
    };
    let (keys, budget_gib, seed, asked) =
        (number() as usize, number() as usize, number(), number());
    let (miss_calls, hit_calls, marked) = (number(), number(), number() as u32);
    let times = number() as usize;
    let (span, every, units) = (number(), number(), number() as usize);
    let mut optional = || -> u64 { parts.next().map_or(0, |part| part.parse().expect("digits")) };
    let (over, allow) = (optional(), optional());
    let cap = if every > 0 { LARGE } else { 1_024 };
    let units = if units > 0 { units } else { keys };
    let built = Instant::now();
    let storage = pool((keys, units, cap), budget_gib << 30, marked, allow);
    let marks = storage.domain_report().unwrap();
    let minimum = storage.maintain_minimum();
    let least = times * minimum;
    let funded = storage.reserve_minimum().max(1 << 16);
    let work = || WorkBudget::new(funded);
    let mut reader = storage.register().unwrap();
    let mut stream = SplitMix64::new(seed);
    let mut open: Vec<(u64, _, bool)> = Vec::with_capacity(FILLS);
    let names = [
        "empty", "hit", "miss", "reserve", "complete", "publish", "maintain", "spent", "replace",
        "streak", "gap", "between",
    ];
    let mut load: Vec<Clock> = names.iter().map(|_| Clock::new()).collect();
    let mut run: Vec<Clock> = names.iter().map(|_| Clock::new()).collect();
    let (mut load_stages, mut run_stages) = (Stages::default(), Stages::default());
    let mut part = Stages::default();
    let mut part_clocks = [Clock::new(), Clock::new(), Clock::new()];
    let (mut overwritten, mut vacant, mut parked) = (0_u64, 0_u64, 0_u64);
    let (mut waited_puts, mut first_refusals) = (0_u64, [0_u64; 4]);
    let (mut first, mut loaded, mut requests, mut hits) = (None::<u64>, 0_u64, 0_u64, 0_u64);
    let (mut refused, mut waits, mut busy, mut owed) = (0_u64, 0_u64, 0_u64, 0_u64);
    let mut turns = 0_u64;
    let build_seconds = built.elapsed().as_secs_f64();
    let (mut load_seconds, mut started) = (0.0, Instant::now());
    let mut from = storage.maintain_totals();
    for request in 0.. {
        if requests == asked {
            break;
        }
        assert!(request < 4 * keys as u64 + 64 * asked, "the stream ends");
        let loading = first.is_none();
        let clocks = if loading { &mut load } else { &mut run };
        let stages = if loading {
            &mut load_stages
        } else {
            &mut run_stages
        };
        let index = if loading {
            request
        } else {
            stream.below(span * keys as u64 / 1_000)
        };
        if open.iter().any(|(at, ..)| *at == index) {
            busy += 1;
            continue;
        }
        let at = Instant::now();
        clocks[0].add(at);
        let at = Instant::now();
        let found = reader.lookup(&key_of(index), RETRIES, &mut work());
        let hit = match found {
            Ok(lease) => {
                clocks[1].add(at);
                drop(lease);
                true
            }
            Err(LookupError::Missing) => {
                clocks[2].add(at);
                false
            }
            Err(other) => panic!("request {request} ended {other:?}"),
        };
        requests += u64::from(!loading);
        hits += u64::from(!loading && hit);
        let overwrites = hit && !loading && over > 0 && stream.below(1_000) < over;
        if !hit || overwrites {
            let mut waited = 0;
            let claim = loop {
                let at = Instant::now();
                let body = if every > 0 && index.is_multiple_of(every) {
                    LARGE
                } else {
                    BODY
                };
                let reserved = storage.reserve(Some(0), Some(body), &mut work());
                clocks[3].add(at);
                match reserved {
                    Ok(claim) => break Some(claim),
                    Err(
                        refusal @ (ReserveError::PayloadFull
                        | ReserveError::CleanReserve
                        | ReserveError::RetiredPressure
                        | ReserveError::ObjectSlotsFull),
                    ) if waited < 64 => {
                        if waited == 0 {
                            waited_puts += 1;
                            first_refusals[match refusal {
                                ReserveError::PayloadFull => 0,
                                ReserveError::CleanReserve => 1,
                                ReserveError::RetiredPressure => 2,
                                _ => 3,
                            }] += 1;
                        }
                        waited += 1;
                        let at = Instant::now();
                        let maintained = storage.maintain(&mut WorkBudget::new(least));
                        clocks[6].add(at);
                        let Ok(Maintained::Open(report)) = &maintained else {
                            panic!("a waiting call ended {maintained:?}");
                        };
                        stages.note(report, &mut clocks[9..12]);
                        if !loading {
                            part.note(report, &mut part_clocks);
                        }
                    }
                    Err(_) => break None,
                }
            };
            waits += waited;
            match claim {
                Some(mut claim) => {
                    claim.mark_written();
                    open.push((index, claim, overwrites));
                }
                None => refused += 1,
            }
            if open.len() == FILLS {
                let ended = stream.below(FILLS as u64) as usize;
                let (index, claim, replaces) = open.swap_remove(ended);
                let at = Instant::now();
                let completed = claim.complete(key_of(index), u64::MAX, &mut work());
                clocks[4].add(at);
                let completed = completed.ok().unwrap();
                let at = Instant::now();
                if replaces {
                    let replaced = completed.replace(TRIES, &mut work());
                    clocks[8].add(at);
                    let Ok(replaced) = replaced else {
                        panic!("a replacement of key {index} is refused");
                    };
                    match replaced.replaced {
                        Some((_, crate::storage::RetireOutcome::Recorded)) => overwritten += 1,
                        Some(_) => parked += 1,
                        None => vacant += 1,
                    }
                } else {
                    let published = completed.publish(TRIES, &mut work());
                    clocks[5].add(at);
                    assert!(published.is_ok(), "a publish of key {index} is refused");
                }
            }
            loaded += u64::from(loading);
        }
        owed += if hit && !overwrites {
            hit_calls
        } else {
            miss_calls
        };
        while owed >= 16 {
            owed -= 16;
            let at = Instant::now();
            let mut allowance = WorkBudget::new(least);
            let maintained = storage.maintain(&mut allowance);
            clocks[6].add(at);
            let used = (least - allowance.remaining()) as u64;
            clocks[7].note(used);
            turns += 1;
            let Ok(Maintained::Open(report)) = &maintained else {
                panic!("a call ended {maintained:?}");
            };
            stages.note(report, &mut clocks[9..12]);
            if !loading {
                part.note(report, &mut part_clocks);
            }
            if !loading && turns % 300_000 == 1 {
                println!("OUTSIDE_SCALE_REPORT turn={turns} used={used} {report:?}");
            }
        }
        if !loading && requests > 0 && requests.is_multiple_of(250_000) && part.calls > 0 {
            println!(
                "{} requests={requests} refused={refused} waits={waits} waited_puts={waited_puts} \
                 overwritten={overwritten}",
                part.line("part")
            );
            part = part.next();
            part_clocks = [Clock::new(), Clock::new(), Clock::new()];
        }
        if loading && storage.maintain_totals().evicted > 0 {
            first = Some(loaded);
            load_seconds = started.elapsed().as_secs_f64();
            started = Instant::now();
            from = storage.maintain_totals();
        }
    }
    let run_seconds = started.elapsed().as_secs_f64();
    let mut reading = Clock::new();
    for _ in 0..100_000 {
        let at = Instant::now();
        let read = storage.domain_report();
        reading.add(at);
        assert!(read.is_some(), "a live storage reports its domain");
    }
    println!("{} phase=full", reading.line("domain_report"));
    let (full, totals) = (storage.domain_report().unwrap(), storage.maintain_totals());
    println!(
        "OUTSIDE_SCALE keys={keys} budget_gib={budget_gib} seed={seed} asked={asked} \
         miss_calls={miss_calls} hit_calls={hit_calls} marked={marked} times={times} span={span} \
         every={every} units={units} over={over} allow={allow} least={least} \
         funded={funded} overwritten={overwritten} vacant={vacant} parked={parked} \
         waited_puts={waited_puts} first_refusals={first_refusals:?} \
         low_units={} kept_run={} retired_limit={} first={first:?} requests={requests} hits={hits} \
         busy={busy} refused={refused} waits={waits} evicted={} placed={} members_end={} free_end={} \
         build_s={build_seconds:.1} load_s={load_seconds:.1} run_s={run_seconds:.1} {}",
        marks.low_units,
        marks.kept_run,
        marks.retired_limit,
        totals.evicted - from.evicted,
        totals.placed - from.placed,
        full.members,
        full.free_units,
        resident_bytes()
    );
    println!("{}", load_stages.line("load"));
    println!("{}", run_stages.line("run"));
    for (name, clock) in names.iter().zip(&load) {
        println!("{} phase=load", clock.line(name));
    }
    for (name, clock) in names.iter().zip(&run) {
        println!("{} phase=run", clock.line(name));
    }
}
