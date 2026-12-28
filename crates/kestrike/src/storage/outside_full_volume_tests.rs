//! With one occupied slot per key, the volume has exactly `min_free_slots` free slots (64).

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

const CAP: usize = 253_888;
const SIZES: [usize; 4] = [8_076, 8_192, 15_743, 241_059];
const CAUSES: usize = 4;

fn pool(
    keys: usize,
    units: usize,
    (fills, marked): (usize, u32),
    (retired, floor): (Option<u64>, Option<usize>),
) -> Storage<TestPlatform> {
    let slots = keys + 64;
    let mut volume = crate::storage::test_volume(units * IO_UNIT, slots);
    volume.alloc_search_words = crate::storage::work_bound(units as u64, slots, 63);
    let mut config = StorageConfig {
        engine_budget: if slots > 110_000 { 8 << 30 } else { 1 << 28 },
        body_cap: CAP,
        metadata_cap: Some(64),
        volume,
        ..storage_config(slots)
    };
    let largest = largest_charge(&config);
    let retired = retired.unwrap_or(2 * u64::from(marked) * largest + 1);
    config.volume.maintenance = Some(VolumeWatermarks {
        min_free_slots: floor.unwrap_or(slots - keys),
        ..floor_marks(&config, marked, retired)
    });
    let (limits, records) = ([slots], [fills]);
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

fn four(index: u64) -> (usize, usize) {
    let class = (index % 4) as usize;
    (SIZES[class], class)
}

fn hundredth(index: u64) -> (usize, usize) {
    if index.is_multiple_of(100) {
        (CAP, 3)
    } else {
        (1024, 0)
    }
}

fn tenth(index: u64) -> (usize, usize) {
    if index.is_multiple_of(10) {
        (CAP, 3)
    } else {
        (1024, 0)
    }
}

fn small(index: u64) -> (usize, usize) {
    if index.is_multiple_of(100) {
        (SIZES[3], 3)
    } else {
        let class = (index % 3) as usize;
        (SIZES[class], class)
    }
}

fn spread(index: u64) -> (usize, usize) {
    match 1 + (index % 63) as usize {
        1 => (1024, 0),
        63 => (CAP, 3),
        units => ((units - 1) * IO_UNIT - 64, 1 + usize::from(units > 32)),
    }
}

fn drawn(stream: &mut SplitMix64, law: &str, keys: u64, request: u64) -> u64 {
    match law {
        "new" => request,
        "flat" => stream.below(keys),
        "octave" => {
            let octave = stream.below(u64::from(keys.ilog2()));
            (1 << octave) - 1 + stream.below(1 << octave)
        }
        other => panic!("no law {other}"),
    }
}

#[derive(Default)]
struct Counts {
    requests: u64,
    hits: u64,
    busy: u64,
    sent: [u64; 4],
    refused: [[u64; 4]; CAUSES],
    spell: u64,
    longest_spell: u64,
    samples: u64,
    used: u64,
    used_least: u64,
    free: u64,
    placeable: u64,
    longest: u64,
    members: u64,
    short: u64,
    free_at_refusal: u64,
    longest_at_refusal: u64,
    waits: u64,
    wait_calls: u64,
    longest_wait: u64,
}

#[test]
fn outside_a_volume_at_its_marks_under_a_drawn_stream_with_fills_open() {
    let Ok(scene) = std::env::var("OUTSIDE_FULL_VOLUME") else {
        return;
    };
    let mut parts = scene.split(',');
    let (mix, law) = (parts.next().expect("a mix"), parts.next().expect("a law"));
    let mut number = || -> u64 {
        let part = parts.next().expect("a number");
        part.parse().expect("digits")
    };
    let (keys, units) = (number() as usize, number() as usize);
    let (fills, marked) = (number() as usize, number() as u32);
    let (stream_keys, seed, settle, asked) = (number(), number(), number(), number());
    let (miss_calls, hit_calls) = (number(), number());
    let wait = parts
        .next()
        .map_or(0, |part| part.parse::<u64>().expect("digits"));
    let retired = parts
        .next()
        .map(|part| part.parse::<u64>().expect("digits"));
    let floor = parts
        .next()
        .map(|part| part.parse::<usize>().expect("digits"));
    let every = mix.strip_prefix("in");
    let every = every.map(|count| count.parse::<u64>().expect("digits"));
    let body = |index: u64| match (mix, every) {
        (_, Some(every)) if index.is_multiple_of(every) => (CAP, 3),
        (_, Some(_)) => (1024, 0),
        ("four", _) => four(index),
        ("hundredth", _) => hundredth(index),
        ("tenth", _) => tenth(index),
        ("small", _) => small(index),
        ("spread", _) => spread(index),
        (other, _) => panic!("no mix {other}"),
    };
    let start = Instant::now();
    let storage = pool(keys, units, (fills, marked), (retired, floor));
    let marks = storage.domain_report().unwrap();
    let least = storage.maintain_minimum();
    let funded = storage.reserve_minimum().max(1 << 16);
    let work = || WorkBudget::new(funded);
    let mut reader = storage.register().unwrap();
    let mut stream = SplitMix64::new(seed);
    let mut open = Vec::with_capacity(fills);
    let (mut first, mut attempts, mut from) = (None::<u64>, 0_u64, None);
    let mut owed = 0_u64;
    let mut counts = Counts {
        used_least: u64::MAX,
        ..Counts::default()
    };
    let ceiling = 64 * (stream_keys + keys as u64) + 4 * asked;
    for request in 0.. {
        let ended = match asked {
            0 => first.is_some_and(|first| attempts == 2 * first),
            _ => counts.requests == asked,
        };
        if ended {
            break;
        }
        assert!(
            request < ceiling,
            "the stream ends: {attempts} fills, first victim {first:?}"
        );
        let index = drawn(&mut stream, law, stream_keys, request);
        if open.iter().any(|(at, _)| *at == index) {
            counts.busy += 1;
            continue;
        }
        let counting = asked == 0 || first.is_some_and(|first| attempts >= first + settle);
        if counting && from.is_none() {
            from = Some(storage.maintain_totals());
        }
        let hit = law != "new"
            && match reader.lookup(&key_of(index), RETRIES, &mut work()) {
                Ok(lease) => {
                    drop(lease);
                    true
                }
                Err(LookupError::Missing) => false,
                Err(other) => panic!("request {request} ended {other:?}"),
            };
        counts.requests += u64::from(counting);
        counts.hits += u64::from(counting && hit);
        if !hit {
            let (bytes, class) = body(index);
            let mut reserved = storage.reserve(Some(0), Some(bytes), &mut work());
            let mut waited = 0;
            while waited < wait && matches!(reserved, Err(ReserveError::PayloadFull)) {
                let maintained = storage.maintain(&mut WorkBudget::new(least));
                assert!(matches!(maintained, Ok(Maintained::Open(_))));
                waited += 1;
                reserved = storage.reserve(Some(0), Some(bytes), &mut work());
            }
            if counting && waited > 0 {
                counts.waits += 1;
                counts.wait_calls += waited;
                counts.longest_wait = counts.longest_wait.max(waited);
            }
            let refused = match reserved {
                Ok(mut claim) => {
                    claim.mark_written();
                    open.push((index, claim));
                    None
                }
                Err(ReserveError::PayloadFull) => Some(0),
                Err(ReserveError::CleanReserve) => Some(1),
                Err(ReserveError::RetiredPressure) => Some(2),
                Err(ReserveError::ObjectSlotsFull) => Some(3),
                Err(other) => panic!("fill {attempts} ended {other:?}"),
            };
            if class == 3 {
                counts.spell = match refused {
                    Some(_) => counts.spell + 1,
                    None => 0,
                };
                counts.longest_spell = counts.longest_spell.max(counts.spell);
            }
            if counting {
                counts.sent[class] += 1;
            }
            if let (true, Some(cause)) = (counting, refused) {
                let domain = storage.domain_report().unwrap();
                counts.refused[cause][class] += 1;
                counts.free_at_refusal += domain.free_units;
                counts.longest_at_refusal += domain.longest_run;
            }
            attempts += 1;
            if open.len() == fills {
                let ended = stream.below(fills as u64) as usize;
                let (index, claim) = open.swap_remove(ended);
                let completed = claim.complete(key_of(index), u64::MAX, &mut work());
                let completed = completed.ok().unwrap();
                completed.publish(TRIES, &mut work()).unwrap();
            }
        }
        owed += if hit { hit_calls } else { miss_calls };
        while owed >= 16 {
            owed -= 16;
            let maintained = storage.maintain(&mut WorkBudget::new(least));
            assert!(matches!(maintained, Ok(Maintained::Open(_))));
        }
        if first.is_none() && storage.maintain_totals().evicted > 0 {
            first = Some(attempts.saturating_sub(1));
        }
        if counting && request.is_multiple_of(16) {
            let domain = storage.domain_report().unwrap();
            let used = units as u64 - domain.free_units;
            counts.samples += 1;
            counts.used += used;
            counts.used_least = counts.used_least.min(used);
            counts.free += domain.free_units;
            counts.placeable += domain.placeable_units;
            counts.longest += domain.longest_run;
            counts.members += domain.members as u64;
            counts.short +=
                u64::from(domain.longest_run + domain.in_flight_units < domain.kept_run);
        }
    }
    let (full, totals) = (storage.domain_report().unwrap(), storage.maintain_totals());
    let from = from.unwrap_or(totals);
    let samples = counts.samples.max(1);
    let refusals = counts.refused.iter().flatten().sum::<u64>().max(1);
    println!(
        "OUTSIDE_FULL mix={mix} law={law} keys={keys} units={units} fills={fills} marked={marked} \
         stream_keys={stream_keys} seed={seed} settle={settle} asked={asked} miss_calls={miss_calls} \
         hit_calls={hit_calls} least={least} low_units={} kept_run={} retired_limit={} first={first:?} \
         attempts={attempts} requests={} hits={} busy={} sent={:?} payload_full={:?} clean_reserve={:?} \
         retired_pressure={:?} slots_full={:?} longest_spell={} evicted={} placed={} evicted_units={} \
         short_stages={} samples={} used_mean={} used_least={} free_mean={} placeable_mean={} \
         longest_mean={} members_mean={} short_samples={} free_at_refusal={} longest_at_refusal={} \
         free_end={} members_end={} wait={wait} waits={} wait_calls={} longest_wait={} \
         seconds={:.1}",
        marks.low_units,
        marks.kept_run,
        marks.retired_limit,
        counts.requests,
        counts.hits,
        counts.busy,
        counts.sent,
        counts.refused[0],
        counts.refused[1],
        counts.refused[2],
        counts.refused[3],
        counts.longest_spell,
        totals.evicted - from.evicted,
        totals.placed - from.placed,
        totals.evicted_units - from.evicted_units,
        totals.short_stages - from.short_stages,
        counts.samples,
        counts.used / samples,
        counts.used_least,
        counts.free / samples,
        counts.placeable / samples,
        counts.longest / samples,
        counts.members / samples,
        counts.short,
        counts.free_at_refusal / refusals,
        counts.longest_at_refusal / refusals,
        full.free_units,
        full.members,
        counts.waits,
        counts.wait_calls,
        counts.longest_wait,
        start.elapsed().as_secs_f64(),
    );
}
