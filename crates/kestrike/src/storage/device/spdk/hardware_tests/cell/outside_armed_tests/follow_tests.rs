//! The probe replenishes completed fills before the arm model chooses its next disk command.

use super::*;
use crate::storage::IO_UNIT;
use crate::storage::outside_arm::{CELL_UNITS, SPAN, in_sequence, job, scattered};

/// The sealed workload's four classes as `(metadata bytes, body bytes)`.
const SEALED: [(usize, usize); 4] = [(48, 8_192), (48, 15_743), (48, 241_011), (0, 8_076)];
const AHEAD: u64 = 16;

#[derive(Debug, Clone, Default)]
struct Load {
    acked: u64,
    refused: u64,
    span_us: f64,
    payload: u64,
    device: u64,
    commands: u64,
    moves: u64,
    behind: u64,
    write_us: f64,
    prefix: u64,
    most_writes: usize,
    fill_mean_us: f64,
    fill_p99_us: f64,
    flushes: usize,
    flush_us: f64,
    durable_most_us: f64,
}

pub(super) fn classes_of(name: &str) -> Vec<Class> {
    let class = |(metadata, body): (usize, usize)| Class { metadata, body };
    match name {
        "sealed" => SEALED.iter().copied().map(class).collect(),
        "large" => vec![class(SEALED[2])],
        "extent" => vec![class((METADATA, EXTENT_PAYLOAD as usize - METADATA))],
        "span17" => vec![class((METADATA, 17 * EXTENT_PAYLOAD as usize - METADATA))],
        other => panic!("classes are sealed, large, extent or span17, not {other}"),
    }
}

pub(super) fn fill_of(at: u64, classes: usize) -> Request {
    Request {
        op: Op::Fill,
        key: at,
        version: 1,
        class: (at % classes as u64) as usize,
    }
}

/// `looped` allows up to `flight` outstanding fills. When fills complete and more remain to start, `looped` refills the available slots at the same model time before `armed.choose()`.
fn looped<O: Ops>(
    armed: &mut Armed<'_, O>,
    flight: usize,
    fills: u64,
    (first, classes): (u64, usize),
) -> Played {
    let from = armed.served.len();
    armed.most = [0; 2];
    let mut ends: Vec<Option<End>> = vec![None; fills as usize];
    let mut begun = vec![0.0f64; fills as usize];
    let (mut ended, mut ranges) = (Vec::new(), Vec::new());
    let (mut next, mut out) = (0u64, 0usize);
    loop {
        while out < flight && next < fills {
            begun[next as usize] = armed.now;
            match armed.ops.start(next, fill_of(first + next, classes)) {
                Some(outcome) => {
                    ends[next as usize] = Some(End {
                        start_us: armed.now,
                        end_us: armed.now,
                        outcome,
                    });
                }
                None => out += 1,
            }
            armed.absorb(&mut ranges);
            next += 1;
        }
        armed.quiesce(&mut ended, &mut ranges);
        let freed = ended.len();
        for (id, outcome) in ended.drain(..) {
            ends[id as usize] = Some(End {
                start_us: begun[id as usize],
                end_us: armed.now,
                outcome,
            });
        }
        out -= freed;
        ranges.clear();
        if freed > 0 && next < fills {
            continue;
        }
        armed.choose();
        match armed.next() {
            Some(time) => armed.reach(time),
            None => break,
        }
    }
    let ends = ends.into_iter().enumerate();
    Played {
        ends: ends
            .map(|(at, end)| end.unwrap_or_else(|| panic!("fill {at} has no end")))
            .collect(),
        served: armed.served.split_off(from),
        most: armed.most,
    }
}

fn load(flight: usize, fills: u64, classes: &[Class], record: Option<&str>, terms: Terms) -> Load {
    BUDGET.with(|budget| budget.set(Some(RAISED)));
    GUARD.with(|guard| guard.set(Some(RAISED)));
    let largest = classes.iter().map(Class::staged).max().unwrap_or(0) as u64;
    let mut shape = shape_of(largest.div_ceil(EXTENT_PAYLOAD), fills + AHEAD, record);
    shape.classes = classes.to_vec();
    shape.concurrency = (flight as u32).max(8);
    let scratch = Scratch::new();
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &shape);
    super::super::owner::zero(&mut rig, scratch.path(), &shape, &mut || Ok(())).unwrap();
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let control = rig.control().cloned().expect("an attached disk");
    let payload_first = shape.admitted().expect("an admitted layout").units * IO_UNIT as u64;
    let local = Local::new(&mut rig, &mut tenure, SEED, classes).expect("a reader");
    let mut armed = Armed::new(local, &control, terms, 1.0);
    for at in 0..AHEAD {
        armed.load(at, fill_of(at, classes.len()));
    }
    armed.reach(armed.now + 1e6);
    armed.on = false;
    armed.quiesce(&mut Vec::new(), &mut Vec::new());
    armed.on = true;
    let base = armed.now;
    let played = looped(&mut armed, flight, fills, (AHEAD, classes.len()));
    let mut line = Load {
        most_writes: played.most[1],
        ..Load::default()
    };
    let mut waits = Vec::new();
    for (at, end) in played.ends.iter().enumerate() {
        match end.outcome {
            Outcome::Acked => {
                waits.push(end.end_us - end.start_us);
                line.payload += classes[(AHEAD as usize + at) % classes.len()].staged() as u64;
            }
            Outcome::Refused => line.refused += 1,
            other => panic!("fill {at} ended {other:?}"),
        }
    }
    line.acked = waits.len() as u64;
    line.fill_mean_us = mean(waits.iter().copied());
    line.fill_p99_us = quantile(&mut waits, 0.99);
    let last = played
        .ends
        .iter()
        .map(|end| end.end_us)
        .fold(base, f64::max);
    line.span_us = last - base;
    let trace: usize = setting("OUTSIDE_FOLLOW_TRACE", 0);
    let mut head = 0u64;
    for (at, served) in played.served.iter().enumerate() {
        if at < trace {
            println!(
                "FOLLOW served at={at} start={} bytes={} write={} moved_us={:.1} done_us={:.1}",
                served.command.start,
                served.command.bytes,
                served.command.write,
                served.moved_us,
                served.done_us - base,
            );
        }
        if !served.command.write {
            continue;
        }
        if served.command.start < payload_first {
            line.prefix += 1;
            continue;
        }
        let transfer = f64::from(served.command.bytes) / terms.track_bytes * terms.turn_us;
        line.commands += 1;
        line.device += u64::from(served.command.bytes);
        line.moves += u64::from(served.moved_us > MOVED_US);
        line.behind += u64::from(served.command.start < head);
        head = served.command.start + u64::from(served.command.bytes);
        line.write_us += served.moved_us + transfer;
    }
    let flushed = (armed.flushed.iter().copied()).filter(|flush| flush.began_us >= base);
    let flushed: Vec<Flushed> = flushed.collect();
    if !flushed.is_empty() {
        let mut durable = Vec::new();
        for end in &played.ends {
            let at = flushed.partition_point(|flush| flush.began_us < end.end_us);
            match (end.outcome, flushed.get(at), armed.flushes) {
                (Outcome::Acked, Some(flush), Flushes::Every(_)) => {
                    durable.push(flush.ended_us - end.start_us);
                }
                (Outcome::Acked, _, Flushes::Held) => durable.push(end.end_us - end.start_us),
                _ => {}
            }
        }
        let count = flushed.len() as f64;
        line.flushes = flushed.len();
        line.flush_us = flushed
            .iter()
            .map(|flush| flush.ended_us - flush.began_us)
            .sum();
        line.durable_most_us = durable.iter().copied().fold(0.0, f64::max);
        println!(
            "FOLLOW flushed flushes={count} a_second={:.1} mean_mb={:.3} most_mb={:.3} flush_ms={:.2} fills_a_flush={:.2} durable={} durable_mean_ms={:.2} durable_p99_ms={:.2}",
            count / (line.span_us / 1e6),
            mean(flushed.iter().map(|flush| flush.bytes as f64)) / 1e6,
            flushed.iter().map(|flush| flush.bytes).max().unwrap_or(0) as f64 / 1e6,
            mean(flushed.iter().map(|flush| flush.ended_us - flush.began_us)) / 1e3,
            line.acked as f64 / count,
            durable.len(),
            mean(durable.iter().copied()) / 1e3,
            quantile(&mut durable, 0.99) / 1e3,
        );
    }
    drop(armed);
    BUDGET.with(|budget| budget.set(None));
    GUARD.with(|guard| guard.set(None));
    line
}

fn shown(name: &str, record: &str, (flight, strict): (usize, bool), line: &Load) {
    let fills = line.acked.max(1) as f64;
    let seconds = line.span_us / 1e6;
    println!(
        "FOLLOW load classes={name} record={record} flight={flight} strict={strict} acked={} refused={} seconds={seconds:.3} fills_a_second={:.1} payload_mb_a_second={:.2} device_mb_a_second={:.2} write_commands_a_fill={:.2} waits_a_fill={:.3} behind_a_fill={:.3} arm_ms_a_fill={:.3} fill_mean_ms={:.2} fill_p99_ms={:.2} most_writes={} prefix_commands={}",
        line.acked,
        line.refused,
        fills / seconds,
        line.payload as f64 / 1e6 / seconds,
        line.device as f64 / 1e6 / seconds,
        line.commands as f64 / fills,
        line.moves as f64 / fills,
        line.behind as f64 / fills,
        line.write_us / 1e3 / fills,
        line.fill_mean_us / 1e3,
        line.fill_p99_us / 1e3,
        line.most_writes,
        line.prefix,
    );
}

#[test]
fn outside_probe_prints_a_load_of_fills_in_flight_on_the_arm() {
    if !asked() {
        return;
    }
    let terms = asked_terms();
    let fills: u64 = setting("OUTSIDE_FOLLOW_FILLS", 2_000);
    let record = std::env::var("OUTSIDE_JARM_RECORD").unwrap_or_else(|_| record_of(262_144, 8, 0));
    let record = (record != "cell").then_some(record);
    let names = std::env::var("OUTSIDE_FOLLOW_CLASSES").unwrap_or_else(|_| "sealed".to_owned());
    let flights = std::env::var("OUTSIDE_FOLLOW_FLIGHTS").unwrap_or_else(|_| "1,2,4,8".to_owned());
    for name in names.split(',') {
        let classes = classes_of(name);
        for flight in flights.split(',') {
            let flight: usize = flight.parse().expect("a count of fills in flight");
            let line = load(flight, fills, &classes, record.as_deref(), terms);
            let record = record.as_deref().unwrap_or("cell");
            shown(name, record, (flight, terms.strict), &line);
        }
    }
}

/// `drawn` returns `count` writes in sequence whose sizes are drawn evenly from the four classes of `CELL_UNITS`.
fn drawn(seed: u64, count: usize) -> (Vec<Command>, Vec<usize>) {
    let mut draws = SplitMix64::new(seed);
    let mut start = 0u64;
    let commands = (0..count)
        .map(|_| {
            let bytes = CELL_UNITS[(draws.next_u64() % 4) as usize] * IO_UNIT as u64;
            let command = Command {
                start,
                bytes: bytes as u32,
                write: true,
            };
            start += bytes;
            command
        })
        .collect();
    (commands, (1..=count).collect())
}

#[test]
fn outside_probe_prints_the_arms_writes_in_sequence() {
    if !asked() {
        return;
    }
    for strict in [false, true] {
        let terms = Terms {
            strict,
            ..asked_terms()
        };
        let held = |held: usize| Flight {
            requests: held,
            reads: 1,
            writes: held,
            fill: 1,
        };
        let shown = |name: &str,
                     bytes: u64,
                     at_once: usize,
                     wrote: crate::storage::outside_arm::Job| {
            println!(
                "FOLLOW sequence strict={strict} name={name} bytes={bytes} held={at_once} writes_a_second={:.1} mb_a_second={:.2} mean_ms={:.3} p50_ms={:.3} p99_ms={:.3}",
                wrote.a_second,
                wrote.bytes_a_second / 1e6,
                wrote.mean_us / 1e3,
                wrote.p50_us / 1e3,
                wrote.p99_us / 1e3,
            );
        };
        for bytes in [4_096u32, 16_384, 258_048, 1_048_576] {
            for at_once in [1, 2, 8, 32] {
                let (commands, ends) = in_sequence(bytes, 4_000, true);
                let wrote = job(terms, held(at_once), &commands, &ends);
                shown("size", u64::from(bytes), at_once, wrote);
            }
        }
        let mean: u64 = CELL_UNITS.iter().sum::<u64>() * IO_UNIT as u64 / 4;
        for gathered in [1u64, 2, 4, 8, 16, 32, 64] {
            let (commands, ends) = in_sequence((mean * gathered) as u32, 4_000, true);
            let wrote = job(terms, held(1), &commands, &ends);
            shown("gathered", mean * gathered, 1, wrote);
        }
        for seed in 1..=5 {
            for at_once in [1, 8] {
                let (commands, ends) = drawn(seed, 20_000);
                let wrote = job(terms, held(at_once), &commands, &ends);
                shown(&format!("drawn-seed{seed}"), mean, at_once, wrote);
            }
            let (mut commands, ends) = scattered(seed, SPAN as u64, 4096, 20_000);
            for command in &mut commands {
                command.write = true;
            }
            let wrote = job(terms, held(1), &commands, &ends);
            shown(&format!("scattered-seed{seed}"), 4_096, 1, wrote);
        }
    }
}

fn strict() -> Terms {
    Terms {
        strict: true,
        ..Terms::fitted()
    }
}

fn flushed_load(flushes: Flushes, flight: usize, fills: u64, terms: Terms) -> Load {
    let record = record_of(262_144, 8, 0);
    FLUSHES.set(Some(flushes));
    let line = load(flight, fills, &classes_of("extent"), Some(&record), terms);
    FLUSHES.set(None);
    assert_eq!((line.acked, line.commands), (fills, fills), "{line:?}");
    line
}

#[test]
fn writes_held_for_a_flush_go_out_in_rounds_of_the_fills_in_flight_and_each_round_waits() {
    let early = Terms::write_cached();
    let turn = early.turn_us;
    let free = flushed_load(Flushes::None, 4, 48, early);
    assert!(free.moves <= 2 && free.flushes == 0, "{free:?}");
    let held = flushed_load(Flushes::Held, 4, 48, early);
    assert_eq!(held.flushes, 12, "{held:?}");
    assert!(
        held.span_us > free.span_us + 12.0 * 0.4 * turn,
        "{held:?} against {free:?}"
    );
    let sets = Terms {
        flush: FlushCost::Sets,
        ..early
    };
    let curve = flushed_load(Flushes::Held, 4, 48, sets);
    assert_eq!(curve.flushes, 12, "{curve:?}");
    let each = crate::storage::outside_arm::flush_set_us(4 * EXTENT);
    assert!(
        (curve.flush_us - 12.0 * each).abs() < 12.0 * 250.0,
        "{curve:?}"
    );
    let beyond = curve.span_us - free.span_us;
    assert!(
        (beyond - curve.flush_us).abs() < 0.05 * curve.flush_us,
        "{curve:?} against {free:?}"
    );
    let lone = flushed_load(Flushes::None, 1, 48, early);
    let alone = flushed_load(Flushes::Held, 1, 48, early);
    assert_eq!((alone.flushes, alone.moves), (48, 48), "{alone:?}");
    let waited = alone.span_us - lone.span_us;
    assert!(
        (waited - 48.0 * turn).abs() < 0.05 * 48.0 * turn,
        "{alone:?} against {lone:?}"
    );
}

#[test]
fn a_flush_at_an_interval_leaves_the_load_where_it_drains_and_holds_the_disk_under_the_sets_curve()
{
    let early = Terms::write_cached();
    let period = 25_000.0;
    let free = flushed_load(Flushes::None, 4, 240, early);
    let drained = flushed_load(Flushes::Every(period), 4, 240, early);
    assert!(drained.flushes >= 8, "{drained:?}");
    assert!(
        (drained.span_us - free.span_us).abs() < 1.0,
        "{drained:?} against {free:?}"
    );
    assert!(
        drained.flush_us < drained.flushes as f64 * 2_000.0,
        "{drained:?}"
    );
    assert!(drained.durable_most_us > period, "{drained:?}");
    let sets = Terms {
        flush: FlushCost::Sets,
        ..early
    };
    let curve = flushed_load(Flushes::Every(period), 4, 240, sets);
    let least = crate::storage::outside_arm::FLUSH_SET[0].1;
    assert!(curve.flushes >= 8, "{curve:?}");
    assert!(curve.flush_us >= curve.flushes as f64 * least, "{curve:?}");
    assert!(
        curve.span_us > free.span_us + (curve.flushes - 1) as f64 * least,
        "{curve:?} against {free:?}"
    );
    assert!(
        curve.span_us < free.span_us + curve.flush_us,
        "{curve:?} against {free:?}"
    );
}

#[test]
fn under_strict_a_write_in_sequence_behind_a_completion_waits_a_turn() {
    let alone = Flight {
        requests: 1,
        reads: 1,
        writes: 1,
        fill: 1,
    };
    let (commands, ends) = in_sequence(1_048_576, 400, true);
    let fitted = Terms::fitted();
    let transfer_us = 1_048_576.0 / fitted.track_bytes * fitted.turn_us;
    let lax = job(fitted, alone, &commands, &ends);
    assert!(
        (lax.p50_us - transfer_us - fitted.behind_us).abs() < 1.0,
        "{lax:?}"
    );
    let held = job(strict(), alone, &commands, &ends);
    assert!(
        (held.p50_us - transfer_us - fitted.turn_us).abs() < 1.0,
        "{held:?}"
    );
    let two = Flight {
        requests: 2,
        writes: 2,
        ..alone
    };
    let queued = job(strict(), two, &commands, &ends);
    assert!(
        (1e6 / queued.a_second - transfer_us).abs() < 50.0,
        "{queued:?}"
    );
}

#[test]
fn under_strict_one_fill_in_flight_waits_for_each_write_and_two_in_flight_do_not() {
    let record = record_of(262_144, 8, 0);
    let classes = classes_of("extent");
    let lax = load(1, 24, &classes, Some(&record), Terms::fitted());
    assert_eq!((lax.acked, lax.commands), (24, 24), "{lax:?}");
    assert!(lax.moves <= 1, "{lax:?}");
    let alone = load(1, 24, &classes, Some(&record), strict());
    assert_eq!((alone.acked, alone.commands), (24, 24), "{alone:?}");
    assert!(alone.moves >= 23, "{alone:?}");
    let pair = load(2, 24, &classes, Some(&record), strict());
    assert_eq!((pair.acked, pair.commands), (24, 24), "{pair:?}");
    assert!(pair.moves <= 2, "{pair:?}");
    assert!(
        pair.span_us * 4.0 < alone.span_us,
        "{pair:?} against {alone:?}"
    );
}

#[test]
fn a_fill_of_several_write_commands_sends_the_arm_back_for_its_first_segment() {
    let classes = classes_of("extent");
    let fitted = Terms::fitted();
    let pieces = record_of(16_384, 8, 0);
    let cut = load(1, 24, &classes, Some(&pieces), fitted);
    assert_eq!(
        (cut.acked, cut.commands, cut.behind),
        (24, 384, 24),
        "{cut:?}"
    );
    assert!(cut.span_us > 23.0 * fitted.turn_us, "{cut:?}");
    let whole = record_of(262_144, 8, 0);
    let one = load(1, 24, &classes, Some(&whole), fitted);
    assert_eq!(
        (one.acked, one.commands, one.behind),
        (24, 24, 0),
        "{one:?}"
    );
    assert!(one.span_us < 4.0 * fitted.turn_us, "{one:?}");
}

/// `paced` serves one record of `bytes` in segments of `buffer` bytes on an arm whose head stands at the record's start. A segment above the first reaches the disk `behind_us` after its last byte arrives at `rate` bytes a second, and the first segment `behind_us` after the record's last byte. Returns the microseconds from the first byte's arrival to the last completion and the count of segments whose wait exceeded `MOVED_US`.
fn paced(terms: Terms, bytes: u64, buffer: u64, rate: f64) -> (f64, u32) {
    let base = 1u64 << 30;
    let mut arm = Arm::new(terms, 1.0);
    let before = Command {
        start: base - IO_UNIT as u64,
        bytes: IO_UNIT as u32,
        write: true,
    };
    let (began, _) = arm.serve(0.0, before);
    let segments = bytes.div_ceil(buffer);
    let mut waiting: Vec<(f64, Command)> = (0..segments)
        .map(|at| {
            let end = ((at + 1) * buffer).min(bytes);
            let arrived = if at == 0 { bytes } else { end };
            let command = Command {
                start: base + at * buffer,
                bytes: (end - at * buffer) as u32,
                write: true,
            };
            (
                began + arrived as f64 / rate * 1e6 + terms.behind_us,
                command,
            )
        })
        .collect();
    let (mut now, mut moves) = (began, 0u32);
    while !waiting.is_empty() {
        let first = waiting
            .iter()
            .map(|sent| sent.0)
            .fold(f64::INFINITY, f64::min);
        let idle = first > now;
        now = now.max(first);
        let leave = if idle { now + terms.idle_us } else { now };
        let (mut pick, mut least) = (0, f64::INFINITY);
        for (at, sent) in waiting.iter().enumerate() {
            let positioning = arm.positioning(leave, sent.1.start);
            if sent.0 <= now && positioning < least {
                (pick, least) = (at, positioning);
            }
        }
        let (_, command) = waiting.remove(pick);
        let begin = if least > 0.0 { leave } else { now };
        let (done, _) = arm.serve(begin, command);
        let transfer = f64::from(command.bytes) / terms.track_bytes * terms.turn_us;
        moves += u32::from(done - now - transfer > MOVED_US);
        now = done;
    }
    (now - began, moves)
}

#[test]
fn outside_probe_prints_a_fill_whose_body_arrives_at_a_pace() {
    if !asked() {
        return;
    }
    let bytes = CELL_UNITS[2] * IO_UNIT as u64;
    for strict in [false, true] {
        let terms = Terms {
            strict,
            ..asked_terms()
        };
        for buffer in [16_384u64, 65_536, 131_072, 262_144] {
            for megabits in [100u32, 500, 1_000, 2_000, 2_500, 5_000, 10_000, 25_000] {
                let rate = f64::from(megabits) * 125_000.0;
                let (took_us, moves) = paced(terms, bytes, buffer, rate);
                println!(
                    "FOLLOW paced strict={strict} bytes={bytes} buffer={buffer} megabits={megabits} segments={} body_ms={:.3} fill_ms={:.3} waits={moves}",
                    bytes.div_ceil(buffer),
                    bytes as f64 / rate * 1e3,
                    took_us / 1e3,
                );
            }
        }
    }
}

#[test]
fn a_record_in_pieces_waits_a_turn_for_its_second_segment_and_a_turn_for_its_first() {
    let bytes = CELL_UNITS[2] * IO_UNIT as u64;
    let gigabit = 125_000_000.0;
    let turn_us = Terms::fitted().turn_us;
    for terms in [Terms::fitted(), strict()] {
        let (pieces_us, pieces) = paced(terms, bytes, 16_384, gigabit);
        assert_eq!(pieces, 2, "{pieces_us}");
        assert!(
            (2.0 * turn_us..2.1 * turn_us).contains(&pieces_us),
            "{pieces_us}"
        );
    }
    let (whole_us, whole) = paced(strict(), bytes, 262_144, gigabit);
    assert_eq!(whole, 1, "{whole_us}");
    assert!((turn_us..1.2 * turn_us).contains(&whole_us), "{whole_us}");
    let (lax_us, lax) = paced(Terms::fitted(), bytes, 262_144, gigabit);
    assert_eq!(lax, 0, "{lax_us}");
    assert!(lax_us < 0.4 * turn_us, "{lax_us}");
}
