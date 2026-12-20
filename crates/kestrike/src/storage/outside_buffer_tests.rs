use super::outside_arm::{
    Arm, CELL_UNITS, Command, FLIGHTS, Flight, REPEAT_US, Ran, SPAN, Terms, cell_hits, in_sequence,
    line, quantile, run, scattered,
};
use super::outside_tape::{Tape, Volume, play, play_ahead, poisson};

fn setting<T: std::str::FromStr>(name: &str, default: T) -> T {
    let read = std::env::var(name).ok().and_then(|text| text.parse().ok());
    read.unwrap_or(default)
}

pub(crate) fn asked_terms() -> Terms {
    let fitted = Terms::fitted();
    Terms {
        segments: setting("OUTSIDE_BUFFER_SEGMENTS", fitted.segments),
        buffer_bytes: setting("OUTSIDE_BUFFER_BYTES", fitted.buffer_bytes),
        buffer_us: setting("OUTSIDE_BUFFER_US", fitted.buffer_us),
        skip: setting("OUTSIDE_BUFFER_SKIP", fitted.skip),
        least_on: setting("OUTSIDE_BUFFER_LEAST", fitted.least_on),
        first_in: setting("OUTSIDE_BUFFER_FIRST_IN", 0u8) == 1,
        linger_us: setting("OUTSIDE_BUFFER_LINGER", fitted.linger_us),
        ..fitted
    }
}

fn form(terms: Terms) -> String {
    format!(
        "segments={} skip={} least={} first_in={} linger={}",
        terms.segments,
        terms.skip,
        terms.least_on,
        u8::from(terms.first_in),
        terms.linger_us
    )
}

fn depth(depth: usize) -> Flight {
    Flight {
        requests: depth,
        reads: depth,
        writes: depth,
        fill: 1,
    }
}

fn read(tag: &str, terms: Terms, flight: Flight, commands: &[Command], ends: &[usize]) -> Ran {
    let mut ran = run(terms, 1.0, flight, commands, ends, true);
    let bytes: f64 = (commands.iter())
        .map(|command| f64::from(command.bytes))
        .sum();
    let count = ran.waits.len() as f64;
    println!(
        "BUFFER {tag} {} depth={} a_second={:.1} mb_a_second={:.3} p50_ms={:.3} p90_ms={:.3} p99_ms={:.3} answered={:.4} positionings_a_command={:.4} most_mb={:.3}",
        form(terms),
        flight.requests,
        count / ran.seconds,
        bytes / ran.seconds / 1e6,
        quantile(&mut ran.waits, 0.5) / 1e3,
        quantile(&mut ran.waits, 0.9) / 1e3,
        quantile(&mut ran.waits, 0.99) / 1e3,
        ran.answered as f64 / count,
        ran.positionings as f64 / count,
        ran.most_bytes as f64 / 1e6,
    );
    ran
}

fn in_turn(seed: u64, places: u64, bytes: u32, count: usize) -> (Vec<Command>, Vec<usize>) {
    let (held, _) = scattered(seed, SPAN as u64, bytes, places as usize);
    let commands = (0..count).map(|at| held[at % held.len()]).collect();
    (commands, (1..=count).collect())
}

fn runs_of(seed: u64, pieces: u64, bytes: u32, count: usize) -> (Vec<Command>, Vec<usize>) {
    strided(seed, pieces, bytes, u64::from(bytes), count)
}

fn strided(
    seed: u64,
    pieces: u64,
    bytes: u32,
    stride: u64,
    count: usize,
) -> (Vec<Command>, Vec<usize>) {
    let (starts, _) = scattered(seed, SPAN as u64 - pieces * stride, bytes, count);
    let mut commands = Vec::with_capacity(count * pieces as usize);
    let mut ends = Vec::with_capacity(count);
    for first in starts {
        for at in 0..pieces {
            commands.push(Command {
                start: first.start + at * stride,
                ..first
            });
        }
        ends.push(commands.len());
    }
    (commands, ends)
}

pub(crate) fn sets() {
    let terms = asked_terms();
    let count: usize = setting("OUTSIDE_ARM_COUNT", 200_000);
    let seed: u64 = setting("OUTSIDE_ARM_SEED", 1);
    println!("BUFFER terms {terms:?} count={count} seed={seed}");
    for places in [1u64, 2, 4, 8, 16, 32, 64, 128, 256, 512, 1024, 4096, 16_384] {
        let turns = (places as usize * 8).max(20_000);
        let (commands, ends) = in_turn(seed, places, 16_384, turns);
        for at in [1, 4] {
            let tag = format!("turn places={places} bytes=16384");
            read(&tag, terms, depth(at), &commands, &ends);
        }
    }
    for (name, span) in [("span", SPAN as u64), ("whole", terms.capacity as u64)] {
        let jobs: [(u32, &[usize]); 3] =
            [(4096, &[1, 4, 16, 64]), (16_384, &[1, 4]), (131_072, &[32])];
        for (bytes, depths) in jobs {
            let (commands, ends) = scattered(seed, span, bytes, count);
            for &at in depths {
                let tag = format!("scattered span={name} bytes={bytes}");
                read(&tag, terms, depth(at), &commands, &ends);
            }
        }
    }
    let (commands, ends) = in_sequence(1 << 20, 20_000, false);
    read("sequence bytes=1048576", terms, depth(32), &commands, &ends);
}

#[test]
fn outside_probe_prints_the_buffers_reading_of_the_sets() {
    if std::env::var_os("OUTSIDE_PROBE").is_some() {
        sets();
    }
}

pub(crate) fn runs() {
    let terms = asked_terms();
    let count: usize = setting("OUTSIDE_ARM_COUNT", 20_000);
    let seed: u64 = setting("OUTSIDE_ARM_SEED", 1);
    for (pieces, bytes) in [(15u64, 16_384u32), (1, 245_760)] {
        let (commands, ends) = runs_of(seed, pieces, bytes, count);
        for readers in [1, 2, 4, 8] {
            let tag = format!("runs pieces={pieces} bytes={bytes} seed={seed}");
            read(&tag, terms, depth(readers), &commands, &ends);
        }
    }
}

#[test]
fn outside_probe_prints_the_readers_of_runs() {
    if std::env::var_os("OUTSIDE_PROBE").is_some() {
        runs();
    }
}

const CELL_KEYS: u64 = 400_000;

pub(crate) fn cell() {
    let terms = asked_terms();
    let count: usize = setting("OUTSIDE_ARM_COUNT", 200_000);
    let seed: u64 = setting("OUTSIDE_ARM_SEED", 1);
    let (commands, ends) = cell_hits(seed, CELL_KEYS, count, 16_384, CELL_UNITS);
    for flight in &FLIGHTS[..3] {
        let ran = run(terms, 1.0, *flight, &commands, &ends, false);
        let tag = format!(
            "BUFFER cell {} seed={seed} answered={:.4} most_mb={:.3}",
            form(terms),
            ran.answered as f64 / ran.commands as f64,
            ran.most_bytes as f64 / 1e6
        );
        line(&tag, *flight, &ran);
    }
    let paces: String = setting("OUTSIDE_TAPE_PACES", "10,20,30,40,50,60".to_owned());
    let paced = count.min(100_000);
    let tape = Tape {
        commands: &commands[..ends[paced - 1]],
        ends: &ends[..paced],
        arrive_us: &[],
    };
    for field in paces.split(',').filter(|field| !field.is_empty()) {
        let pace: f64 = field.parse().expect("a pace");
        let arrive_us = poisson(seed ^ 0x5eed, paced, pace);
        let tape = Tape {
            arrive_us: &arrive_us,
            ..tape
        };
        let played = play(terms, Volume::one(1.0), FLIGHTS[1], tape);
        let mut waits: Vec<f64> = (played.ended.iter())
            .map(|(_, ended)| ended.wait_us)
            .collect();
        let hits = waits.len() as f64;
        let moved: u64 = (played.ended.iter())
            .map(|(_, ended)| u64::from(ended.positionings))
            .sum();
        println!(
            "BUFFER pace {} seed={seed} pace={pace} served_a_second={:.2} p50_ms={:.2} p90_ms={:.2} p99_ms={:.2} positionings_a_hit={:.3} answered={:.4} busy={:.3} most_mb={:.3}",
            form(terms),
            hits / played.seconds,
            quantile(&mut waits, 0.5) / 1e3,
            quantile(&mut waits, 0.9) / 1e3,
            quantile(&mut waits, 0.99) / 1e3,
            moved as f64 / hits,
            played.answered as f64 / played.commands as f64,
            played.busy_us.iter().sum::<f64>() / 1e6 / played.seconds,
            played.most_bytes as f64 / 1e6,
        );
    }
}

#[test]
fn outside_probe_prints_the_cells_hits_with_a_buffer() {
    if std::env::var_os("OUTSIDE_PROBE").is_some() {
        cell();
    }
}

pub(crate) fn large() {
    let terms = asked_terms();
    let count: usize = setting("OUTSIDE_ARM_COUNT", 3_000);
    let seed: u64 = setting("OUTSIDE_ARM_SEED", 1);
    let at_once = vec![0.0; count];
    for (name, bytes) in [("contig", 258_048u32), ("hole", 254_464)] {
        let (commands, ends) = strided(seed, 17, bytes, 258_048, count);
        let tape = Tape {
            commands: &commands,
            ends: &ends,
            arrive_us: &at_once,
        };
        for (readers, ahead) in [(1usize, 0u32), (1, 1), (2, 0), (2, 1), (4, 0)] {
            let flight = Flight {
                requests: readers,
                reads: readers * (1 + ahead as usize),
                writes: 1,
                fill: 1,
            };
            let played = play_ahead(terms, Volume::one(1.0), flight, ahead, tape);
            let mut done: Vec<(usize, f64)> = (played.ended.iter())
                .map(|(at, ended)| (*at, ended.wait_us))
                .collect();
            let mut order: Vec<f64> = done.iter().map(|(_, at_us)| *at_us).collect();
            order.sort_unstable_by(f64::total_cmp);
            done.sort_unstable_by_key(|(at, _)| *at);
            let mut took: Vec<f64> = (done.iter())
                .map(|&(at, at_us)| match at.checked_sub(readers) {
                    Some(freed) => at_us - order[freed],
                    None => at_us,
                })
                .collect();
            println!(
                "BUFFER large {} seed={seed} runs={name} readers={readers} depth={} runs_a_second={:.2} commands_a_second={:.1} run_p50_ms={:.3} run_p90_ms={:.3} run_p99_ms={:.3} positionings_a_run={:.3} answered={:.4} most_mb={:.3}",
                form(terms),
                1 + ahead,
                count as f64 / played.seconds,
                played.commands as f64 / played.seconds,
                quantile(&mut took, 0.5) / 1e3,
                quantile(&mut took, 0.9) / 1e3,
                quantile(&mut took, 0.99) / 1e3,
                played.positionings as f64 / count as f64,
                played.answered as f64 / played.commands as f64,
                played.most_bytes as f64 / 1e6,
            );
        }
    }
}

#[test]
fn outside_probe_prints_the_readers_of_runs_of_extents() {
    if std::env::var_os("OUTSIDE_PROBE").is_some() {
        large();
    }
}

#[test]
fn a_repeat_is_answered_in_the_repeat_sets_time_and_takes_a_turn_with_no_buffer() {
    let (commands, ends) = in_turn(7, 1, 16_384, 10_000);
    let held = run(Terms::buffered(1), 1.0, depth(1), &commands, &ends, false);
    let rate = held.commands as f64 / held.seconds;
    assert!((rate / 2_987.1 - 1.0).abs() < 0.01, "{rate}");
    assert_eq!((held.answered, held.positionings), (9_999, 1));
    assert!(held.ended[1..].iter().all(|ended| ended.answered == 1));
    let bare = run(Terms::fitted(), 1.0, depth(1), &commands, &ends, false);
    let rate = bare.commands as f64 / bare.seconds;
    assert!((115.0..125.0).contains(&rate), "{rate}");
    assert_eq!((bare.answered, bare.positionings), (0, 10_000));
}

#[test]
fn a_buffer_leaves_the_scattered_sets_and_the_sequence_where_the_fitted_arm_reads_them() {
    let whole = Terms::fitted().capacity as u64;
    let sets = [
        (SPAN as u64, 4096u32, 1usize),
        (SPAN as u64, 4096, 4),
        (SPAN as u64, 4096, 16),
        (SPAN as u64, 4096, 64),
        (SPAN as u64, 131_072, 32),
        (whole, 4096, 1),
    ];
    for (span, bytes, at) in sets {
        let (commands, ends) = scattered(7, span, bytes, 60_000);
        let bare = run(Terms::fitted(), 1.0, depth(at), &commands, &ends, false);
        let held = run(Terms::buffered(64), 1.0, depth(at), &commands, &ends, false);
        assert!(held.answered <= 2, "{span}/{bytes}/{at}: {}", held.answered);
        let apart = (held.seconds / bare.seconds - 1.0).abs();
        assert!(apart < 0.01, "{span}/{bytes}/{at}: {apart}");
    }
    let (commands, ends) = in_sequence(1 << 20, 10_000, false);
    let bare = run(Terms::fitted(), 1.0, depth(32), &commands, &ends, false);
    let held = run(Terms::buffered(64), 1.0, depth(32), &commands, &ends, false);
    assert_eq!((held.answered, held.seconds), (0, bare.seconds));
}

#[test]
fn the_span_used_longest_ago_gives_way_and_under_first_in_the_span_read_first() {
    let place = |at: u64| Command {
        start: at << 30,
        bytes: 16_384,
        write: false,
    };
    let order = [0, 1, 0, 2, 0, 1];
    let forms = [
        (false, [false, false, true, false, true, false]),
        (true, [false, false, true, false, false, false]),
    ];
    for (first_in, answered) in forms {
        let terms = Terms {
            first_in,
            ..Terms::buffered(2)
        };
        let mut arm = Arm::new(terms, 1.0);
        let mut now = 0.0;
        let got: Vec<bool> = (order.iter())
            .map(|&at| {
                let held = arm.holds(place(at));
                (now, _) = arm.serve(now + 20.0, place(at));
                held
            })
            .collect();
        assert_eq!(got, answered, "{first_in}");
        let count = answered.iter().filter(|&&held| held).count() as u64;
        assert_eq!(arm.answered, count, "{first_in}");
    }
}

#[test]
fn pieces_read_in_turn_join_one_span_and_a_written_units_read_back_is_answered() {
    let pieces: Vec<Command> = (0..15u64)
        .map(|at| Command {
            start: (1 << 30) + at * 16_384,
            bytes: 16_384,
            write: false,
        })
        .collect();
    let whole = Command {
        bytes: 15 * 16_384,
        ..pieces[0]
    };
    let mut arm = Arm::new(Terms::buffered(1), 1.0);
    let mut now = 0.0;
    for &piece in &pieces {
        (now, _) = arm.serve(now + 20.0, piece);
    }
    assert_eq!((arm.answered, arm.most_bytes), (0, 15 * 16_384));
    assert!(arm.holds(whole) && pieces.iter().all(|&piece| arm.holds(piece)));
    let before = now;
    for &piece in &pieces {
        let (done, positioned) = arm.serve(now + 20.0, piece);
        assert!(!positioned);
        now = done;
        let past = whole.start + u64::from(whole.bytes);
        assert_eq!(arm.positioning(now + 20.0, past), 0.0);
    }
    assert_eq!(arm.answered, 15);
    assert!((now - before - 15.0 * (REPEAT_US + 20.0)).abs() < 1e-6);
    let unit = Command {
        start: 5 << 30,
        bytes: 4096,
        write: true,
    };
    (now, _) = arm.serve(now + 20.0, unit);
    let back = Command {
        write: false,
        ..unit
    };
    assert!(arm.holds(back) && !arm.holds(unit) && !arm.holds(whole));
    let (done, positioned) = arm.serve(now + 20.0, back);
    assert!(!positioned && (done - now - 20.0 - REPEAT_US).abs() < 1e-6);
}

#[test]
fn the_bytes_the_head_passes_before_the_arm_leaves_answer_the_next_piece() {
    let fitted = Terms::fitted();
    let first = Command {
        start: 1 << 30,
        bytes: 16_384,
        write: false,
    };
    let next = Command {
        start: first.start + 16_384,
        ..first
    };
    let far = Command {
        start: 9 << 30,
        ..first
    };
    let pass = 16_384.0 / fitted.track_bytes * fitted.turn_us;
    let forms = [
        (0.0, 0.0, 2.0 * pass, false),
        (65_536.0, 0.0, 0.0, false),
        (65_536.0, 0.0, 2.0 * pass, true),
        (0.0, 16_384.0, 0.0, true),
    ];
    for (skip, least_on, waits, held) in forms {
        let terms = Terms {
            skip,
            least_on,
            ..Terms::buffered(4)
        };
        let mut arm = Arm::new(terms, 1.0);
        let (ended, _) = arm.serve(0.0, first);
        let (_, positioned) = arm.serve(ended + waits, far);
        assert!(positioned);
        assert_eq!(arm.holds(next), held, "{skip} {least_on} {waits}");
    }
}

#[test]
fn under_a_linger_two_readers_keep_their_runs_together_and_without_one_every_command_is_positioned()
{
    let runs = |start: u64, stride: u64| {
        (0..15u64).map(move |at| Command {
            start: start + at * stride,
            bytes: 16_384,
            write: false,
        })
    };
    for (stride, skip) in [(16_384u64, 0.0), (19_968, 65_536.0)] {
        let commands: Vec<Command> = runs(1 << 30, stride).chain(runs(9 << 30, stride)).collect();
        let tape = Tape {
            commands: &commands,
            ends: &[15, 30],
            arrive_us: &[0.0, 0.0],
        };
        let fitted = Terms {
            skip,
            ..Terms::fitted()
        };
        let bare = play(fitted, Volume::one(1.0), depth(2), tape);
        assert!(bare.positionings >= 29, "{stride}: {}", bare.positionings);
        let linger = Terms {
            linger_us: fitted.behind_us,
            ..fitted
        };
        let kept = play(linger, Volume::one(1.0), depth(2), tape);
        assert_eq!((kept.commands, kept.positionings), (30, 2), "{stride}");
        assert!(kept.seconds * 4.0 < bare.seconds, "{stride}");
        let short = Terms {
            linger_us: fitted.behind_us - 1.0,
            ..fitted
        };
        let late = play(short, Volume::one(1.0), depth(2), tape);
        assert!(late.positionings >= 29, "{stride}: {}", late.positionings);
        if stride == 16_384 {
            let looped = run(linger, 1.0, depth(2), &commands, &[15, 30], false);
            assert_eq!((looped.commands, looped.positionings), (30, 2));
        }
    }
    let apart: Vec<Command> = [1u64, 9, 5]
        .map(|at| runs(at << 30, 0).next().expect("a command"))
        .to_vec();
    let tape = Tape {
        commands: &apart,
        ends: &[1, 2, 3],
        arrive_us: &[0.0, 0.0, 0.0],
    };
    let linger = Terms {
        linger_us: 100.0,
        ..Terms::fitted()
    };
    let played = play(linger, Volume::one(1.0), depth(2), tape);
    let order: Vec<usize> = played.ended.iter().map(|(at, _)| *at).collect();
    assert_eq!((order.last(), played.positionings), (Some(&2), 3));
}
