//! Under `BlockWrite::Atomic` and `BlockWrite::Sealed`, a checkpoint stage holds one unit plus one more per 41 one-extent members. In the arm model, capture unit commands lengthen the wait for gets.

use std::time::Instant;

use super::checkpoint::tests::{SESSION, entries};
use super::checkpoint::{Cut, PER_UNIT, PossiblyNamed, StagedCheckpoint};
use super::device::BlockWrite;
use super::outside_arm::{CELL_UNITS, Command, Flight, Terms, cell_hits, quantile, run};
use super::outside_tape::{Tape, Volume, play, poisson};
use super::outside_tape_tests::{Read, read};
use super::recovery::checkpoint::Checkpoint;
use super::store_tests::shard;
use super::{CaptureEntry, Crc32c, EngineBudget};
use crate::failover::records::{FIRST_SLOT_UNIT, Layout, UNIT_ENTRIES};

fn setting<T: std::str::FromStr>(name: &str, default: T) -> T {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}

fn layout(members: usize) -> Layout {
    let slot_units = 2 + (members as u64).div_ceil(UNIT_ENTRIES) as u32;
    Layout {
        units: FIRST_SLOT_UNIT + 3 * u64::from(slot_units),
        slots: 3,
        slot_units,
        entries: (slot_units - 1) * UNIT_ENTRIES as u32,
    }
}

struct Staged {
    units: usize,
    cut_bytes: usize,
    encode_ns: u128,
}

fn staged(members: usize, write: BlockWrite) -> Staged {
    let cut = entries(members);
    let mut copy = Cut::new();
    for entry in &cut {
        copy.push(entry, &EngineBudget::unlimited())
            .expect("an unlimited budget holds the copy");
    }
    let mut set = PossiblyNamed::new((shard(), SESSION), layout(members), None);
    let checkpoint = Checkpoint {
        shard: shard(),
        session: SESSION,
        capture: 1,
    };
    let began = Instant::now();
    let stage = StagedCheckpoint::new(
        (Crc32c::detect(), write),
        &mut set,
        (checkpoint, &cut),
        &EngineBudget::unlimited(),
    )
    .expect("the layout's slot holds the members");
    let took = began.elapsed().as_nanos();
    assert_eq!(stage.block_write(), write);
    Staged {
        units: stage.units().len(),
        cut_bytes: copy.bytes(),
        encode_ns: took,
    }
}

#[test]
fn a_stage_holds_one_unit_and_one_more_for_each_41_one_extent_members_under_both_block_writes() {
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        for members in [1usize, 40, 41, 42, 82, 83, 4_100, 4_101, 100_000] {
            let Staged {
                units, cut_bytes, ..
            } = staged(members, write);
            assert_eq!(
                units as u64,
                1 + (members as u64).div_ceil(UNIT_ENTRIES),
                "{write:?} {members}"
            );
            let chunks = (11 * members).div_ceil(8192);
            assert!(
                (65_536 * chunks..=65_536 * chunks + 48 * chunks.max(4)).contains(&cut_bytes),
                "{members}: the copy holds 11 words a member in chunks of 8,192 words: {cut_bytes}"
            );
        }
    }
}

#[test]
fn outside_probe_prints_a_stage_at_each_membership() {
    if std::env::var_os("OUTSIDE_PROBE").is_none() {
        return;
    }
    let asked: String = setting("OUTSIDE_CAPTURE_MEMBERS", "1000,100000,1000000".to_owned());
    println!(
        "CAPTURE sizes entry_bytes={} extent_word_bytes=8 per_unit_bytes={PER_UNIT} unit_entries={UNIT_ENTRIES}",
        size_of::<CaptureEntry>()
    );
    for members in asked.split(',').filter(|field| !field.is_empty()) {
        let members: usize = members.parse().expect("a membership");
        for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
            for run in 0..setting("OUTSIDE_CAPTURE_RUNS", 3) {
                let Staged {
                    units,
                    cut_bytes,
                    encode_ns,
                } = staged(members, write);
                println!(
                    "CAPTURE stage write={write:?} members={members} run={run} units={units} unit_bytes={} \
                     cut_bytes={cut_bytes} encode_ns={encode_ns} encode_ns_a_member={:.1}",
                    units * PER_UNIT,
                    encode_ns as f64 / members as f64
                );
            }
        }
    }
}

const CELL_KEYS: u64 = 400_000;

struct Beside {
    gets: Read,
    asked: usize,
    served: usize,
    unit_p50_us: f64,
    unit_p99_us: f64,
    seconds: f64,
}

fn unit_commands(stretch: f64, gather: u32, count: usize) -> Vec<Command> {
    let bytes = gather * 4096;
    let spacing = (f64::from(bytes) / stretch).ceil() as u64 + 1;
    (0..count)
        .map(|at| Command {
            start: (at as u64 / 2) * spacing,
            bytes,
            write: true,
        })
        .collect()
}

#[derive(Clone, Copy)]
struct Paced {
    stretch: f64,
    seed: u64,
    gets: usize,
    a_second: f64,
    interval_us: f64,
    gather: u32,
    requests: usize,
}

fn beside(paced: Paced) -> Beside {
    let terms = Terms::fitted();
    let (hit_commands, hit_ends) = cell_hits(paced.seed, CELL_KEYS, paced.gets, 16_384, CELL_UNITS);
    let hit_at = poisson(paced.seed ^ 0x5eed, paced.gets, paced.a_second);
    let asked = match paced.interval_us > 0.0 {
        true => (hit_at[paced.gets - 1] / paced.interval_us) as usize,
        false => 0,
    };
    let units = unit_commands(paced.stretch, paced.gather, asked);
    let (mut commands, mut ends, mut arrive_us) = (Vec::new(), Vec::new(), Vec::new());
    let (mut hit, mut unit, mut first) = (0, 0, 0);
    while hit < paced.gets || unit < asked {
        let unit_at = unit as f64 * paced.interval_us;
        if unit < asked && (hit == paced.gets || unit_at <= hit_at[hit]) {
            commands.push(units[unit]);
            arrive_us.push(unit_at);
            unit += 1;
        } else {
            commands.extend_from_slice(&hit_commands[first..hit_ends[hit]]);
            first = hit_ends[hit];
            arrive_us.push(hit_at[hit]);
            hit += 1;
        }
        ends.push(commands.len());
    }
    let flight = Flight {
        requests: paced.requests,
        reads: 4,
        writes: 1,
        fill: 1,
    };
    let tape = Tape {
        commands: &commands,
        ends: &ends,
        arrive_us: &arrive_us,
    };
    let played = play(terms, Volume::one(paced.stretch), flight, tape);
    let mut waits: Vec<f64> = (played.ended.iter())
        .filter(|(_, ended)| ended.wrote)
        .map(|(_, ended)| ended.wait_us)
        .collect();
    Beside {
        gets: read(&played, true),
        asked,
        served: waits.len(),
        unit_p50_us: quantile(&mut waits, 0.5),
        unit_p99_us: quantile(&mut waits, 0.99),
        seconds: played.seconds,
    }
}

fn whole_disk() -> f64 {
    let bytes = (CELL_KEYS / 4 * CELL_UNITS.iter().sum::<u64>() * 4096) as f64;
    Terms::fitted().capacity / bytes
}

fn alone_us_a_command(stretch: f64, gather: u32, count: usize) -> f64 {
    let commands = unit_commands(stretch, gather, count);
    let ends: Vec<usize> = (1..=count).collect();
    let flight = Flight {
        requests: 1,
        reads: 1,
        writes: 1,
        fill: 1,
    };
    let ran = run(Terms::fitted(), stretch, flight, &commands, &ends, false);
    ran.seconds * 1e6 / count as f64
}

#[test]
fn with_no_unit_command_the_gets_wait_as_they_do_on_the_open_tape() {
    let paced = Paced {
        stretch: 1.0,
        seed: 3,
        gets: 3_000,
        a_second: 20.0,
        interval_us: 0.0,
        gather: 1,
        requests: 8,
    };
    let ran = beside(paced);
    let (commands, ends) = cell_hits(3, CELL_KEYS, 3_000, 16_384, CELL_UNITS);
    let arrive_us = poisson(3 ^ 0x5eed, 3_000, 20.0);
    let tape = Tape {
        commands: &commands,
        ends: &ends,
        arrive_us: &arrive_us,
    };
    let flight = Flight {
        requests: 8,
        reads: 4,
        writes: 4,
        fill: 4,
    };
    let open = read(&play(Terms::fitted(), Volume::one(1.0), flight, tape), true);
    assert_eq!((ran.asked, ran.served), (0, 0));
    assert_eq!(
        (ran.gets.p50_us, ran.gets.p99_us, ran.gets.mean_us),
        (open.p50_us, open.p99_us, open.mean_us)
    );
}

#[test]
fn unit_commands_alone_take_two_turns_for_a_unit_and_its_read_back() {
    let turn = Terms::fitted().turn_us;
    for stretch in [1.0, whole_disk()] {
        let a_unit = 2.0 * alone_us_a_command(stretch, 1, 2_000);
        assert!(
            (1.95 * turn..2.1 * turn).contains(&a_unit),
            "{stretch}: {a_unit} us a unit against a turn of {turn}"
        );
    }
}

#[test]
fn unit_commands_beside_gets_are_all_served_and_lengthen_the_gets_wait() {
    let quiet = Paced {
        stretch: 1.0,
        seed: 5,
        gets: 6_000,
        a_second: 20.0,
        interval_us: 0.0,
        gather: 1,
        requests: 9,
    };
    let busy = Paced {
        interval_us: 15_625.0,
        ..quiet
    };
    let (without, with) = (beside(quiet), beside(busy));
    assert_eq!(with.served, with.asked);
    assert!(with.asked > 15_000, "{}", with.asked);
    assert!(
        with.gets.mean_us > 1.5 * without.gets.mean_us,
        "{} against {}",
        with.gets.mean_us,
        without.gets.mean_us
    );
    assert!(with.gets.p99_us > 1.5 * without.gets.p99_us);
}

#[test]
fn outside_probe_prints_the_gets_wait_beside_a_captures_unit_commands() {
    if std::env::var_os("OUTSIDE_PROBE").is_none() {
        return;
    }
    let gets: usize = setting("OUTSIDE_ARM_COUNT", 50_000);
    let seed: u64 = setting("OUTSIDE_ARM_SEED", 1);
    let gather: u32 = setting("OUTSIDE_CAPTURE_GATHER", 1);
    let requests: usize = setting("OUTSIDE_CAPTURE_REQUESTS", 9);
    let spans: String = setting("OUTSIDE_CAPTURE_SPANS", "span,disk".to_owned());
    let paces: String = setting("OUTSIDE_CAPTURE_PACES", "10,20,30".to_owned());
    let intervals: String = setting(
        "OUTSIDE_CAPTURE_INTERVALS_MS",
        "0,1000,500,250,125,62.5,31.25,15.625".to_owned(),
    );
    for span in spans.split(',').filter(|field| !field.is_empty()) {
        let stretch = match span {
            "span" => 1.0,
            "disk" => whole_disk(),
            other => panic!("a span: {other}"),
        };
        println!(
            "CAPTURE alone span={span} gather={gather} ms_a_command={:.3}",
            alone_us_a_command(stretch, gather, 20_000) / 1e3
        );
        for pace in paces.split(',').filter(|field| !field.is_empty()) {
            let a_second: f64 = pace.parse().expect("a pace");
            for interval in intervals.split(',').filter(|field| !field.is_empty()) {
                let interval_ms: f64 = interval.parse().expect("an interval");
                let ran = beside(Paced {
                    stretch,
                    seed,
                    gets,
                    a_second,
                    interval_us: interval_ms * 1e3,
                    gather,
                    requests,
                });
                println!(
                    "CAPTURE arm span={span} seed={seed} gets={gets} requests={requests} gather={gather} \
                     pace={a_second:.1} interval_ms={interval_ms} seconds={:.1} get_mean_ms={:.2} get_p50_ms={:.2} \
                     get_p90_ms={:.2} get_p99_ms={:.2} get_last_tenth_ms={:.2} busy={:.3} unit_asked={} \
                     unit_served={} unit_p50_ms={:.2} unit_p99_ms={:.2}",
                    ran.seconds,
                    ran.gets.mean_us / 1e3,
                    ran.gets.p50_us / 1e3,
                    ran.gets.p90_us / 1e3,
                    ran.gets.p99_us / 1e3,
                    ran.gets.last_tenth_us / 1e3,
                    ran.gets.busy,
                    ran.asked,
                    ran.served,
                    ran.unit_p50_us / 1e3,
                    ran.unit_p99_us / 1e3,
                );
            }
        }
    }
}
