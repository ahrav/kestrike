//! The probe runs paced or closed-loop workloads on the armed disk, mixing gets of loaded keys with fills of new keys. It reports hit and fill latencies.

use super::follow_tests::{classes_of, fill_of};
use super::*;
use crate::storage::outside_tape::poisson;

thread_local! {
    static FLIGHT: std::cell::Cell<usize> = const { std::cell::Cell::new(8) };
    static EVEN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
const SLOW_US: f64 = 500_000.0;

#[derive(Debug, Clone, Copy, Default)]
struct Mixed {
    hits: usize,
    other: usize,
    fills: usize,
    refused: usize,
    span_us: f64,
    late_us: f64,
    /// `slow` counts the hits that waited more than [`SLOW_US`], and `first_slow_us` is the first one's time on the tape.
    slow: usize,
    first_slow_us: Option<f64>,
    /// `hit` holds the hit waits' mean, p50, p90, p99 and p99.9.
    hit: [f64; 5],
    /// `tail_us` is the mean wait of the last quarter of the hits in tape order.
    tail_us: f64,
    commands: f64,
    positioned: f64,
    /// `ack` and `covered` each hold a mean and a p99.
    ack: [f64; 2],
    covered: [f64; 2],
    uncovered: usize,
    flushes: usize,
    flush_us: f64,
    writes: f64,
    write_moves: f64,
    most: [usize; 2],
    answered: u64,
}

fn mixed(
    seed: u64,
    (count, a_second, miss): (usize, f64, f64),
    loaded: (u64, usize),
    fresh: &mut u64,
) -> Vec<Start> {
    let times = match a_second > 0.0 {
        true => poisson(seed, count, a_second),
        false => vec![0.0; count],
    };
    let mut draws = SplitMix64::new(seed ^ 0x9e37_79b9_7f4a_7c15);
    let starts = times.into_iter().map(|at_us| {
        let share = (draws.next_u64() >> 11) as f64 / (1u64 << 53) as f64;
        let key = draws.next_u64() % loaded.0;
        let request = match share < miss {
            true => {
                *fresh += 1;
                fill_of(*fresh - 1, loaded.1)
            }
            false => Request {
                class: (key % loaded.1 as u64) as usize,
                ..request(Op::Get, key)
            },
        };
        Start { at_us, request }
    });
    starts.collect()
}

fn spaced(tape: &mut [Start], a_second: f64) {
    for (at, start) in tape.iter_mut().enumerate() {
        start.at_us = at as f64 * 1e6 / a_second;
    }
}

fn bunched(tape: &mut [Start], burst: usize) {
    let middle = tape.len() / 2;
    let at_us = tape[middle].at_us;
    for start in tape.iter_mut().skip(middle).take(burst) {
        start.at_us = at_us;
    }
}

fn spread(values: &mut [f64]) -> [f64; 2] {
    [mean(values.iter().copied()), quantile(values, 0.99)]
}

fn measured(drive: &mut dyn Drive, tape: &[Start], flight: usize) -> Mixed {
    let (first, answered) = (drive.flushed().len(), drive.answered());
    let played = drive.paced(tape, flight);
    let flushed = drive.flushed()[first..].to_vec();
    let base = played.ends[0].start_us - tape[0].at_us;
    let last = played
        .ends
        .iter()
        .map(|end| end.end_us)
        .fold(base, f64::max);
    let mut line = Mixed {
        span_us: last - base,
        late_us: last - (base + tape[tape.len() - 1].at_us),
        most: played.most,
        answered: drive.answered() - answered,
        flushes: flushed.len(),
        flush_us: mean(flushed.iter().map(|flush| flush.ended_us - flush.began_us)),
        ..Mixed::default()
    };
    let (mut hits, mut acks, mut covered) = (Vec::new(), Vec::new(), Vec::new());
    for (start, end) in tape.iter().zip(&played.ends) {
        let wait = end.end_us - end.start_us;
        match (start.request.op, end.outcome) {
            (Op::Get, Outcome::Hit) => {
                hits.push(wait);
                if wait > SLOW_US {
                    line.slow += 1;
                    line.first_slow_us.get_or_insert(start.at_us);
                }
            }
            (Op::Fill, Outcome::Acked) => {
                acks.push(wait);
                let at = flushed.partition_point(|flush| flush.until_us < end.end_us);
                match (drive.held(), flushed.get(at)) {
                    (true, _) => covered.push(wait),
                    (false, Some(flush)) => covered.push(flush.ended_us - end.start_us),
                    (false, None) => line.uncovered += 1,
                }
            }
            (Op::Fill, Outcome::Refused) => line.refused += 1,
            _ => line.other += 1,
        }
    }
    (line.hits, line.fills) = (hits.len(), acks.len());
    line.tail_us = mean(hits[hits.len() - hits.len() / 4..].iter().copied());
    let each = hits.len().max(1) as f64;
    let reads = || played.served.iter().filter(|served| !served.command.write);
    line.commands = reads().count() as f64 / each;
    line.positioned = reads().filter(|served| served.positioned).count() as f64 / each;
    let filled = acks.len().max(1) as f64;
    let writes = || played.served.iter().filter(|served| served.command.write);
    line.writes = writes().count() as f64 / filled;
    line.write_moves = writes().filter(|served| served.moved_us > MOVED_US).count() as f64 / filled;
    line.hit = [
        mean(hits.iter().copied()),
        quantile(&mut hits, 0.5),
        quantile(&mut hits, 0.9),
        quantile(&mut hits, 0.99),
        quantile(&mut hits, 0.999),
    ];
    (line.ack, line.covered) = (spread(&mut acks), spread(&mut covered));
    line
}

fn listed(name: &str, default: &str) -> Vec<f64> {
    let text = std::env::var(name).unwrap_or_else(|_| default.to_owned());
    let parsed = text.split(',').map(|part| part.parse::<f64>());
    parsed.map(|value| value.expect("a number")).collect()
}

fn shown(name: &str, (pace, miss, seed): (f64, f64, u64), line: &Mixed) {
    let seconds = line.span_us / 1e6;
    let ms = |us: f64| us / 1e3;
    println!(
        "BESIDE mixed record={name} pace={pace} miss={miss} seed={seed} hits={} other={} fills={} refused={} seconds={seconds:.2} late_s={:.2} slow={} first_slow_s={:.2} hits_a_second={:.1} hit_mean_ms={:.2} hit_p50_ms={:.2} hit_p90_ms={:.2} hit_p99_ms={:.2} hit_p999_ms={:.2} hit_tail_mean_ms={:.2} commands_a_hit={:.2} positionings_a_hit={:.3} ack_mean_ms={:.2} ack_p99_ms={:.2} covered_mean_ms={:.2} covered_p99_ms={:.2} uncovered={} flushes_a_second={:.2} flush_ms={:.2} writes_a_fill={:.2} write_moves_a_fill={:.3} most_reads={} most_writes={} answered={}",
        line.hits,
        line.other,
        line.fills,
        line.refused,
        line.late_us / 1e6,
        line.slow,
        line.first_slow_us.unwrap_or(f64::NAN) / 1e6,
        line.hits as f64 / seconds,
        ms(line.hit[0]),
        ms(line.hit[1]),
        ms(line.hit[2]),
        ms(line.hit[3]),
        ms(line.hit[4]),
        ms(line.tail_us),
        line.commands,
        line.positioned,
        ms(line.ack[0]),
        ms(line.ack[1]),
        ms(line.covered[0]),
        ms(line.covered[1]),
        line.uncovered,
        line.flushes as f64 / seconds,
        ms(line.flush_us),
        line.writes,
        line.write_moves,
        line.most[0],
        line.most[1],
        line.answered,
    );
}

fn sealed_shape(objects: u64, spare: u64, record: Option<&str>) -> Shape {
    let mut shape = shape_of(1, objects + spare, record);
    shape.classes = classes_of("sealed");
    shape
}

#[test]
fn outside_probe_prints_gets_beside_fills_on_the_arm() {
    if !asked() {
        return;
    }
    let terms = asked_terms();
    let objects: u64 = setting("OUTSIDE_BESIDE_OBJECTS", 20_000);
    let population: f64 = setting("OUTSIDE_BESIDE_POPULATION", 600_000.0);
    let requests: usize = setting("OUTSIDE_BESIDE_REQUESTS", 3_000);
    let seed: u64 = setting("OUTSIDE_BESIDE_SEED", 56);
    let flight: usize = setting("OUTSIDE_BESIDE_FLIGHT", 8);
    let even = setting("OUTSIDE_BESIDE_EVEN", 0u8) > 0;
    let paces = listed("OUTSIDE_BESIDE_PACES", "0,10,30,50,60,70,80");
    let misses = listed("OUTSIDE_BESIDE_MISSES", "0,0.05");
    let record = std::env::var("OUTSIDE_JARM_RECORD").unwrap_or_else(|_| record_of(262_144, 8, 0));
    let record = (record != "cell").then_some(record);
    let name = record.as_deref().unwrap_or("cell");
    let filled: f64 = misses.iter().sum::<f64>() * (paces.len() * requests) as f64;
    let shape = sealed_shape(objects, filled as u64 + 4_096, record.as_deref());
    let stretch = population / objects as f64;
    pooled(&shape, objects, (terms, stretch), &mut |drive, _| {
        drive.rest();
        let mut fresh = objects;
        for &pace in &paces {
            for &miss in &misses {
                let loaded = (objects, shape.classes.len());
                let mut tape = mixed(seed, (requests, pace, miss), loaded, &mut fresh);
                bunched(&mut tape, setting("OUTSIDE_BESIDE_BURST", 0));
                if even && pace > 0.0 {
                    spaced(&mut tape, pace);
                }
                let line = measured(drive, &tape, flight);
                shown(name, (pace, miss, seed), &line);
                drive.rest();
            }
        }
    });
}

const SMALL_POOL: u64 = 2_000;

fn waiting() -> Terms {
    Terms {
        linger_us: 25.0,
        skip: 65_536.0,
        segments: 1,
        ..Terms::fitted()
    }
}

fn ran(record: Option<&str>, terms: Terms, flushes: Flushes, tape: (usize, f64, f64)) -> Mixed {
    burst(record, terms, flushes, tape, 0)
}

fn burst(
    record: Option<&str>,
    terms: Terms,
    flushes: Flushes,
    tape: (usize, f64, f64),
    bunch: usize,
) -> Mixed {
    FLUSHES.set(Some(flushes));
    let shape = sealed_shape(SMALL_POOL, tape.0 as u64, record);
    let (stretch, rate) = (600_000.0 / SMALL_POOL as f64, tape.1);
    let mut line = None;
    pooled(&shape, SMALL_POOL, (terms, stretch), &mut |drive, _| {
        drive.rest();
        let loaded = (SMALL_POOL, shape.classes.len());
        let mut tape = mixed(7, tape, loaded, &mut { SMALL_POOL });
        bunched(&mut tape, bunch);
        if EVEN.get() {
            spaced(&mut tape, rate);
        }
        line = Some(measured(drive, &tape, FLIGHT.get()));
    });
    FLUSHES.set(None);
    let line = line.expect("a reading");
    assert_eq!((line.other, line.refused), (0, 0), "{line:?}");
    line
}

#[test]
fn the_storage_keeps_a_gets_pieces_together_under_the_wait_where_a_read_command_is_free_for_it() {
    let wide = record_of(16_384, 8, 0);
    let closed = (400, 0.0, 0.0);
    let turns = ran(None, waiting(), Flushes::None, closed);
    assert_eq!(turns.most[0], 4, "{turns:?}");
    assert!(turns.positioned > 0.95 * turns.commands, "{turns:?}");
    let kept = ran(Some(&wide), waiting(), Flushes::None, closed);
    assert!(kept.most[0] > 4 && kept.positioned < 1.05, "{kept:?}");
    assert!(kept.span_us * 4.0 < turns.span_us, "{kept:?} {turns:?}");
    let left = ran(Some(&wide), Terms::fitted(), Flushes::None, closed);
    assert!(left.positioned > 0.9 * left.commands, "{left:?}");
    let paced = ran(None, waiting(), Flushes::None, (400, 30.0, 0.0));
    assert!(
        (0.99..=1.0).contains(&paced.positioned) && paced.hit[3] < 25_000.0,
        "{paced:?}"
    );
    assert!(paced.hit[1] > 6_200.0, "{paced:?}");
}

#[test]
fn a_flush_delays_the_hits_behind_it_and_an_interval_delays_fewer_than_a_held_completion() {
    let full = Terms {
        flush: FlushCost::Sets,
        ..Terms {
            strict: true,
            early_us: 200.0,
            ..waiting()
        }
    };
    let tape = (1_200, 30.0, 0.5);
    let none = ran(None, full, Flushes::None, tape);
    let held = ran(None, full, Flushes::Held, tape);
    let second = ran(None, full, Flushes::Every(1e6), tape);
    assert_eq!((none.flushes, none.uncovered), (0, none.fills), "{none:?}");
    assert!(
        held.flushes >= held.fills && held.uncovered == 0,
        "{held:?}"
    );
    assert!(held.ack[0] > none.ack[0] + 8_000.0, "{held:?} {none:?}");
    assert!(held.hit[0] > none.hit[0] + 1_000.0, "{held:?} {none:?}");
    assert!(second.ack[0] < none.ack[0] + 1_000.0, "{second:?} {none:?}");
    assert!(second.hit[0] < none.hit[0] + 500.0, "{second:?} {none:?}");
    let span = second.span_us / 1e6;
    assert!(second.flushes as f64 <= span + 1.0, "{second:?}");
    assert!(
        (300_000.0..700_000.0).contains(&second.covered[0]) && second.uncovered <= 1,
        "{second:?}"
    );
}

#[test]
fn a_paced_tape_waits_for_a_free_place_in_its_flight_and_counts_a_wait_from_its_time_on_the_tape() {
    let closed = ran(None, waiting(), Flushes::None, (64, 0.0, 0.0));
    assert!(closed.hit[1] > closed.span_us / 10.0, "{closed:?}");
    assert!(closed.hit[4] == closed.span_us, "{closed:?}");
    assert!(closed.late_us == closed.span_us, "{closed:?}");
    let spaced = ran(None, waiting(), Flushes::None, (64, 1.0, 0.0));
    assert!(
        spaced.hit[3] < 40_000.0 && spaced.late_us < 40_000.0,
        "{spaced:?}"
    );
}

#[test]
fn four_gets_at_a_time_keep_their_pieces_under_the_composition_where_eight_take_turns() {
    let closed = (400, 0.0, 0.0);
    let eight = ran(None, waiting(), Flushes::None, closed);
    FLIGHT.set(4);
    let four = ran(None, waiting(), Flushes::None, closed);
    FLIGHT.set(8);
    assert!(four.most[0] == 4 && four.positioned < 1.05, "{four:?}");
    assert!(four.span_us * 3.0 < eight.span_us, "{four:?} {eight:?}");
}

#[test]
fn the_composition_falls_behind_at_a_pace_that_eight_read_commands_or_four_gets_at_a_time_carry() {
    let wide = record_of(16_384, 8, 0);
    let above = (1_600, 150.0, 0.0);
    let behind = ran(None, waiting(), Flushes::None, above);
    assert!(behind.slow > 800 && behind.tail_us > SLOW_US, "{behind:?}");
    assert!(behind.positioned > 3.0, "{behind:?}");
    let carried = ran(Some(&wide), waiting(), Flushes::None, above);
    assert!(
        carried.slow == 0 && carried.positioned < 1.05,
        "{carried:?}"
    );
    FLIGHT.set(4);
    let fewer = ran(None, waiting(), Flushes::None, above);
    FLIGHT.set(8);
    assert!(fewer.slow == 0 && fewer.positioned < 1.05, "{fewer:?}");
    let bunch = burst(None, waiting(), Flushes::None, (1_600, 40.0, 0.0), 64);
    assert!(bunch.slow > 0 && bunch.tail_us < 30_000.0, "{bunch:?}");
}

#[test]
fn an_evenly_spaced_tape_keeps_the_composition_where_a_streams_arrivals_at_its_pace_leave_it_behind()
 {
    let pace = (2_400, 120.0, 0.0);
    let stream = ran(None, waiting(), Flushes::None, pace);
    assert!(stream.slow > 1_000 && stream.positioned > 2.0, "{stream:?}");
    EVEN.set(true);
    let even = ran(None, waiting(), Flushes::None, pace);
    EVEN.set(false);
    assert!(even.slow == 0 && even.positioned < 1.05, "{even:?}");
    assert!(even.hit[3] < 15_000.0, "{even:?}");
}
