use std::time::Instant;

use super::*;
use crate::index::{IndexConfig, Key};
use crate::storage::budget::WorkBudget;
use crate::storage::config::StorageConfig;
use crate::storage::lookup::LookupError;
use crate::storage::owner_fixture::{floor_marks, largest_charge, storage_from_configs};
use crate::storage::publish_tests::{TRIES, index_config, storage_config};
use crate::storage::seeded::SplitMix64;
use crate::storage::{Maintained, VolumeWatermarks};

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

fn pool(
    (keys, units, cap): (usize, usize, usize),
    budget: usize,
    marked: u32,
) -> Storage<TestPlatform> {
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
    let retired = 2 * u64::from(marked) * largest + 1;
    config.volume.maintenance = Some(VolumeWatermarks {
        min_free_slots: slots - keys,
        ..floor_marks(&config, marked, retired)
    });
    let (limits, records) = ([slots], [FILLS]);
    let index = IndexConfig {
        fills: &records,
        ..index_config(&limits, (1, 1), 2)
    };
    storage_from_configs(&config, &index)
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
    let cap = if every > 0 { LARGE } else { 1_024 };
    let units = if units > 0 { units } else { keys };
    let built = Instant::now();
    let storage = pool((keys, units, cap), budget_gib << 30, marked);
    let marks = storage.domain_report().unwrap();
    let minimum = storage.maintain_minimum();
    let least = times * minimum;
    let funded = storage.reserve_minimum().max(1 << 16);
    let work = || WorkBudget::new(funded);
    let mut reader = storage.register().unwrap();
    let mut stream = SplitMix64::new(seed);
    let mut open = Vec::with_capacity(FILLS);
    let names = [
        "empty", "hit", "miss", "reserve", "complete", "publish", "maintain", "spent",
    ];
    let mut load: Vec<Clock> = names.iter().map(|_| Clock::new()).collect();
    let mut run: Vec<Clock> = names.iter().map(|_| Clock::new()).collect();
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
        let index = if loading {
            request
        } else {
            stream.below(span * keys as u64 / 1_000)
        };
        if open.iter().any(|(at, _)| *at == index) {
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
        if !hit {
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
                        ReserveError::PayloadFull
                        | ReserveError::CleanReserve
                        | ReserveError::RetiredPressure
                        | ReserveError::ObjectSlotsFull,
                    ) if waited < 64 => {
                        waited += 1;
                        let at = Instant::now();
                        let maintained = storage.maintain(&mut WorkBudget::new(least));
                        clocks[6].add(at);
                        assert!(matches!(maintained, Ok(Maintained::Open(_))));
                    }
                    Err(_) => break None,
                }
            };
            waits += waited;
            match claim {
                Some(mut claim) => {
                    claim.mark_written();
                    open.push((index, claim));
                }
                None => refused += 1,
            }
            if open.len() == FILLS {
                let ended = stream.below(FILLS as u64) as usize;
                let (index, claim) = open.swap_remove(ended);
                let at = Instant::now();
                let completed = claim.complete(key_of(index), u64::MAX, &mut work());
                clocks[4].add(at);
                let completed = completed.ok().unwrap();
                let at = Instant::now();
                let published = completed.publish(TRIES, &mut work());
                clocks[5].add(at);
                assert!(published.is_ok(), "a publish of key {index} is refused");
            }
            loaded += u64::from(loading);
        }
        owed += if hit { hit_calls } else { miss_calls };
        while owed >= 16 {
            owed -= 16;
            let at = Instant::now();
            let mut allowance = WorkBudget::new(least);
            let maintained = storage.maintain(&mut allowance);
            clocks[6].add(at);
            let used = (least - allowance.remaining()) as u64;
            clocks[7].note(used);
            turns += 1;
            if let (false, 1, Ok(Maintained::Open(report))) =
                (loading, turns % 300_000, &maintained)
            {
                println!("OUTSIDE_SCALE_REPORT turn={turns} used={used} {report:?}");
            }
            assert!(matches!(maintained, Ok(Maintained::Open(_))));
        }
        if loading && storage.maintain_totals().evicted > 0 {
            first = Some(loaded);
            load_seconds = started.elapsed().as_secs_f64();
            started = Instant::now();
            from = storage.maintain_totals();
        }
    }
    let run_seconds = started.elapsed().as_secs_f64();
    let (full, totals) = (storage.domain_report().unwrap(), storage.maintain_totals());
    println!(
        "OUTSIDE_SCALE keys={keys} budget_gib={budget_gib} seed={seed} asked={asked} \
         miss_calls={miss_calls} hit_calls={hit_calls} marked={marked} times={times} span={span} \
         every={every} units={units} least={least} \
         funded={funded} \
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
    for (name, clock) in names.iter().zip(&load) {
        println!("{} phase=load", clock.line(name));
    }
    for (name, clock) in names.iter().zip(&run) {
        println!("{} phase=run", clock.line(name));
    }
}
