//! The test times kept-run repair at the configured slot count after invalidating `kept` evenly spaced one-unit residents.

use std::time::Instant;

use super::*;
use crate::index::{IndexConfig, Key};
use crate::storage::StorageConfig;
use crate::storage::budget::WorkBudget;
use crate::storage::owner_fixture::largest_charge;
use crate::storage::publish_tests::{PAGE, index_config, storage_config, storage_from};
use crate::storage::window::PASS;

const SHARDS: usize = 16;

fn pool(slots: usize, units: usize, body_cap: usize) -> (Storage<TestPlatform>, usize) {
    let limits = [crate::index::shard_room(slots, SHARDS); SHARDS];
    let fills = [2usize; SHARDS];
    let index = IndexConfig {
        fills: &fills,
        ..index_config(&limits, (1, 1), 1)
    };
    let mut volume = crate::storage::test_volume(units * IO_UNIT, slots);
    volume.alloc_search_words = crate::storage::work_bound(units as u64, slots, 64);
    let mut config = StorageConfig {
        lease_limit: 64,
        body_cap,
        engine_budget: 8 << 30,
        volume,
        ..storage_config(slots)
    };
    let largest = largest_charge(&config);
    config.volume.maintenance = Some(watermarks(largest + 1, 1));
    let storage = storage_from(&config, &index, TestPlatform::heap(PAGE));
    storage.platform.ticks(&[Some(1)]);
    (storage, largest as usize)
}

fn key_of(n: usize) -> Key {
    let mut key = [0u8; 32];
    let n = n as u64;
    key[..8].copy_from_slice(&n.to_le_bytes());
    key[8..16].copy_from_slice(&n.wrapping_mul(0x9E37_79B9_7F4A_7C15).to_le_bytes());
    key
}

fn at(sorted: &[u64], part: usize) -> u64 {
    let place = (sorted.len() * part / 100).min(sorted.len().saturating_sub(1));
    sorted.get(place).copied().unwrap_or(0)
}

fn timed(storage: &Storage<TestPlatform>, work: usize) -> (u64, usize, bool) {
    let mut budget = WorkBudget::new(work);
    let start = Instant::now();
    let maintained = storage.maintain(&mut budget);
    let ns = start.elapsed().as_nanos() as u64;
    match maintained {
        Ok(crate::storage::maintain::Maintained::Open(report)) => {
            (ns, report.headroom.visited, report.more_work)
        }
        other => panic!("expected an open report, got {other:?}"),
    }
}

#[test]
fn outside_the_kept_run_s_repair_by_slot_count() {
    let Ok(scene) = std::env::var("OUTSIDE_WINDOW_STEP") else {
        return;
    };
    let mut parts = scene.split(',');
    let mut number = || -> usize {
        let part = parts.next().expect("a number");
        part.parse().expect("digits")
    };
    let (slots, body, generous_work, barred) = (number(), number(), number(), number());
    let twice = parts.next().is_some_and(|word| word == "1");
    let units = slots - 7;
    let residents = units - 1;
    let build = Instant::now();
    let (storage, kept) = pool(slots, units, body);
    for n in 0..residents {
        publish(&storage, key_of(n), u64::MAX, &[7; 100]);
    }
    let stride = residents / (kept + 1);
    for n in 1..=kept {
        invalidate(&storage, &key_of(n * stride)).unwrap();
    }
    let work = match generous_work {
        0 => storage.maintain_minimum(),
        _ => 1 << 16,
    };
    let mut settle = 0;
    while storage.domain_report().unwrap().free_units < kept as u64 + 1 {
        timed(&storage, 1 << 16);
        settle += 1;
        assert!(settle < 1 << 20, "the freed units return");
    }
    let built = build.elapsed().as_secs_f64();
    let mut idle: Vec<u64> = (0..2_000).map(|_| timed(&storage, work).0).collect();
    idle.sort_unstable();
    let before = storage.domain_report().unwrap();
    if barred == 1 {
        poison_shard(&storage);
    }
    let refused = storage
        .reserve(Some(0), Some(body), &mut generous())
        .map(drop);
    assert_eq!(refused, Err(ReserveError::PayloadFull));
    assert_eq!(storage.domain_report().unwrap().kept_run, kept as u64);
    let totals = storage.maintain_totals();
    let cap = match barred {
        1 => 3 * 16 * (slots / PASS + 1) * 6,
        _ => 400 * (slots / PASS + 1) + 100_000,
    };
    let (mut passing, mut other, mut scanned) = (Vec::new(), Vec::new(), 0usize);
    let (mut calls, mut stood) = (0usize, false);
    let (mut first_victim, mut whole) = (None, 0u64);
    while calls < cap {
        let (ns, visited, _) = timed(&storage, work);
        calls += 1;
        whole += ns;
        scanned += visited;
        if visited >= PASS {
            passing.push(ns);
        } else {
            other.push(ns);
        }
        if first_victim.is_none() && storage.maintain_totals().evicted > totals.evicted {
            first_victim = Some(calls);
        }
        if barred != 1 && calls % 8 == 0 {
            let domain = storage.domain_report().unwrap();
            if domain.longest_run >= kept as u64 && domain.in_flight_units == 0 {
                stood = true;
                break;
            }
        }
    }
    let after = storage.maintain_totals();
    let domain = storage.domain_report().unwrap();
    let claimed = if twice && stood {
        publish(&storage, key_of(residents + 1), u64::MAX, &vec![7; body]);
        true
    } else {
        storage
            .reserve(Some(0), Some(body), &mut generous())
            .is_ok()
    };
    let (mut again, mut again_pass, mut again_ns) = (0usize, 0usize, 0u64);
    let mut again_stood = false;
    while twice && stood && again < cap {
        let (ns, visited, _) = timed(&storage, work);
        (again, again_ns) = (again + 1, again_ns + ns);
        again_pass += usize::from(visited >= PASS);
        let domain = storage.domain_report().unwrap();
        if domain.longest_run >= kept as u64 && domain.in_flight_units == 0 {
            again_stood = true;
            break;
        }
    }
    let second = storage.maintain_totals();
    passing.sort_unstable();
    other.sort_unstable();
    println!(
        "OUTSIDE_STEP slots={slots} residents={residents} body={body} kept={kept} work={work} barred={barred} \
         built_s={built:.1} settle={settle} idle_p50={} idle_p90={} free_before={} longest_before={} \
         calls={calls} stood={stood} first_victim={first_victim:?} pass_calls={} scanned={scanned} \
         pass_p10={} pass_p50={} pass_p90={} pass_sum={} other_calls={} other_p50={} other_p90={} \
         whole_ns={whole} evicted={} placed={} free={} longest={} in_flight={} claimed={claimed} \
         again_calls={again} again_pass_calls={again_pass} again_ns={again_ns} again_stood={again_stood} \
         again_evicted={} again_placed={}",
        at(&idle, 50),
        at(&idle, 90),
        before.free_units,
        before.longest_run,
        passing.len(),
        at(&passing, 10),
        at(&passing, 50),
        at(&passing, 90),
        passing.iter().sum::<u64>(),
        other.len(),
        at(&other, 50),
        at(&other, 90),
        after.evicted - totals.evicted,
        after.placed - totals.placed,
        domain.free_units,
        domain.longest_run,
        domain.in_flight_units,
        second.evicted - after.evicted,
        second.placed - after.placed,
    );
}
