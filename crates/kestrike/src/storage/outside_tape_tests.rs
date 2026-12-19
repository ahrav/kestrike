use super::outside_arm::{
    CELL_UNITS, Command, FLIGHTS, Flight, SPAN, Terms, cell_hits, quantile, run, scattered,
};
use super::outside_tape::{Played, Tape, Volume, play, play_ahead, poisson};

fn setting<T: std::str::FromStr>(name: &str, default: T) -> T {
    let read = std::env::var(name).ok().and_then(|text| text.parse().ok());
    read.unwrap_or(default)
}

const CELL_KEYS: u64 = 400_000;

pub(crate) struct Read {
    pub served_a_second: f64,
    pub mean_us: f64,
    pub p50_us: f64,
    pub p90_us: f64,
    pub p99_us: f64,
    pub p999_us: f64,
    pub first_tenth_us: f64,
    pub last_tenth_us: f64,
    pub positionings: f64,
    pub busy: f64,
}

pub(crate) fn read(played: &Played, hits_only: bool) -> Read {
    let mut ended: Vec<(usize, f64, u32)> = (played.ended.iter())
        .filter(|(_, ended)| !(hits_only && ended.wrote))
        .map(|(at, ended)| (*at, ended.wait_us, ended.positionings))
        .collect();
    ended.sort_unstable_by_key(|(at, _, _)| *at);
    let count = ended.len();
    let tenth = (count / 10).max(1);
    let mean = |part: &[(usize, f64, u32)]| {
        part.iter().map(|(_, wait, _)| wait).sum::<f64>() / part.len() as f64
    };
    let mut waits: Vec<f64> = ended.iter().map(|(_, wait, _)| *wait).collect();
    let positionings: u64 = ended.iter().map(|(_, _, moved)| u64::from(*moved)).sum();
    Read {
        served_a_second: count as f64 / played.seconds,
        mean_us: mean(&ended),
        first_tenth_us: mean(&ended[..tenth]),
        last_tenth_us: mean(&ended[count - tenth..]),
        p50_us: quantile(&mut waits, 0.5),
        p90_us: quantile(&mut waits, 0.9),
        p99_us: quantile(&mut waits, 0.99),
        p999_us: quantile(&mut waits, 0.999),
        positionings: positionings as f64 / count as f64,
        busy: played.busy_us.iter().sum::<f64>() / 1e6 / played.seconds,
    }
}

pub(crate) fn print(tag: &str, flight: Flight, pace: f64, played: &Played, hits_only: bool) {
    let read = read(played, hits_only);
    println!(
        "{tag} requests={} reads={} pace={pace:.1} ended={} seconds={:.1} served_a_second={:.2} mean_ms={:.2} p50_ms={:.2} p90_ms={:.2} p99_ms={:.2} p999_ms={:.2} first_tenth_ms={:.2} last_tenth_ms={:.2} positionings={:.3} busy={:.3} served={:?}",
        flight.requests,
        flight.reads,
        played.ended.len(),
        played.seconds,
        read.served_a_second,
        read.mean_us / 1e3,
        read.p50_us / 1e3,
        read.p90_us / 1e3,
        read.p99_us / 1e3,
        read.p999_us / 1e3,
        read.first_tenth_us / 1e3,
        read.last_tenth_us / 1e3,
        read.positionings,
        read.busy,
        played.served,
    );
}

fn paces() -> Vec<f64> {
    let asked: String = setting(
        "OUTSIDE_TAPE_PACES",
        "10,20,30,40,50,60,70,80,100,120,140,160,200,250,300,350,400,450,500".to_owned(),
    );
    (asked.split(',').filter(|field| !field.is_empty()))
        .map(|field| field.parse().expect("a pace"))
        .collect()
}

pub(crate) fn pace() {
    let terms = Terms::fitted();
    let count: usize = setting("OUTSIDE_ARM_COUNT", 100_000);
    let seed: u64 = setting("OUTSIDE_ARM_SEED", 1);
    let bytes = (CELL_KEYS / 4 * CELL_UNITS.iter().sum::<u64>() * 4096) as f64;
    for (form, piece) in [("pieces", 16_384), ("half", 131_072), ("whole", 262_144)] {
        let (commands, ends) = cell_hits(seed, CELL_KEYS, count, piece, CELL_UNITS);
        for (span, stretch) in [("span", 1.0), ("disk", terms.capacity / bytes)] {
            for flight in FLIGHTS {
                let at_once = vec![0.0; count];
                let tape = Tape {
                    commands: &commands,
                    ends: &ends,
                    arrive_us: &at_once,
                };
                let tag = format!("ARM pace span={span} form={form} seed={seed}");
                let volume = Volume::one(stretch);
                let played = play(terms, volume, flight, tape);
                print(&tag, flight, f64::INFINITY, &played, true);
                for pace in paces() {
                    let arrive_us = poisson(seed ^ 0x5eed, count, pace);
                    let tape = Tape {
                        arrive_us: &arrive_us,
                        ..tape
                    };
                    print(&tag, flight, pace, &play(terms, volume, flight, tape), true);
                }
            }
        }
    }
}

#[test]
fn outside_probe_prints_the_cells_wait_at_each_pace() {
    if std::env::var_os("OUTSIDE_PROBE").is_some() {
        pace();
    }
}

pub(crate) fn arms() {
    let terms = Terms::fitted();
    let count: usize = setting("OUTSIDE_ARM_COUNT", 200_000);
    let seed: u64 = setting("OUTSIDE_ARM_SEED", 1);
    let arms: u64 = setting("OUTSIDE_TAPE_ARMS", 12);
    let volume = Volume {
        arms: arms as usize,
        span: SPAN as u64,
        stretch: 1.0,
    };
    let (mut commands, ends) = cell_hits(seed, CELL_KEYS, count, 262_144, CELL_UNITS);
    for (at, command) in commands.iter_mut().enumerate() {
        command.start += at as u64 % arms * volume.span;
    }
    let shapes = [
        (8, 4),
        (12, 12),
        (24, 12),
        (24, 24),
        (48, 24),
        (48, 48),
        (96, 96),
    ];
    for (requests, reads) in shapes {
        let flight = Flight {
            requests,
            reads,
            writes: 4,
            fill: 4,
        };
        let tag = format!("ARM arms arms={arms} form=whole seed={seed}");
        let at_once = vec![0.0; count];
        let tape = Tape {
            commands: &commands,
            ends: &ends,
            arrive_us: &at_once,
        };
        print(
            &tag,
            flight,
            f64::INFINITY,
            &play(terms, volume, flight, tape),
            true,
        );
        for step in 1..=40 {
            let pace = step as f64 * 100.0;
            let arrive_us = poisson(seed ^ 0x5eed, count, pace);
            let tape = Tape {
                arrive_us: &arrive_us,
                ..tape
            };
            print(&tag, flight, pace, &play(terms, volume, flight, tape), true);
        }
    }
}

#[test]
fn outside_probe_prints_a_volume_of_arms_at_each_pace() {
    if std::env::var_os("OUTSIDE_PROBE").is_some() {
        arms();
    }
}

fn at_once(count: usize) -> Vec<f64> {
    vec![0.0; count]
}

#[test]
fn a_tape_that_arrives_at_once_ends_when_the_closed_loop_does() {
    let terms = Terms::fitted();
    for piece in [16_384, 262_144] {
        let (commands, ends) = cell_hits(3, CELL_KEYS, 3_000, piece, CELL_UNITS);
        for flight in FLIGHTS {
            let closed = run(terms, 1.0, flight, &commands, &ends, false);
            let arrive_us = at_once(ends.len());
            let tape = Tape {
                commands: &commands,
                ends: &ends,
                arrive_us: &arrive_us,
            };
            let open = play(terms, Volume::one(1.0), flight, tape);
            assert_eq!(
                (open.commands, open.positionings, open.ended.len()),
                (closed.commands, closed.positionings, closed.ended.len()),
                "{piece} {flight:?}"
            );
            assert!(
                (open.seconds / closed.seconds - 1.0).abs() < 1e-9,
                "{piece} {flight:?}: {} against {}",
                open.seconds,
                closed.seconds
            );
        }
    }
}

#[test]
fn a_get_that_arrives_alone_is_positioned_once() {
    let terms = Terms::fitted();
    let (commands, ends) = cell_hits(5, CELL_KEYS, 2_000, 16_384, CELL_UNITS);
    let arrive_us: Vec<f64> = (0..ends.len()).map(|at| at as f64 * 100_000.0).collect();
    let tape = Tape {
        commands: &commands,
        ends: &ends,
        arrive_us: &arrive_us,
    };
    let played = play(terms, Volume::one(1.0), FLIGHTS[1], tape);
    assert_eq!(played.ended.len(), 2_000);
    assert!(
        (played.ended.iter()).all(|(_, ended)| ended.positionings == 1),
        "a get alone reads its pieces in sequence"
    );
    let longest = (played.ended.iter()).fold(0.0f64, |most, (_, ended)| most.max(ended.wait_us));
    assert!(longest < 30_000.0, "{longest}");
}

#[test]
fn a_slow_tape_of_single_reads_waits_the_depth_one_sets_median() {
    let terms = Terms::fitted();
    let (commands, ends) = scattered(7, SPAN as u64, 4096, 20_000);
    let arrive_us: Vec<f64> = (0..ends.len()).map(|at| at as f64 * 97_000.0).collect();
    let tape = Tape {
        commands: &commands,
        ends: &ends,
        arrive_us: &arrive_us,
    };
    let waits = read(&play(terms, Volume::one(1.0), FLIGHTS[1], tape), true);
    assert!(
        (waits.p50_us / 5_800.0 - 1.0).abs() < 0.05,
        "{}",
        waits.p50_us
    );
}

#[test]
fn the_pieces_fall_behind_at_a_pace_one_get_at_a_time_would_carry() {
    let terms = Terms::fitted();
    let count = 20_000;
    let arrive_us = poisson(11, count, 120.0);
    let waits = |piece: u32| {
        let (commands, ends) = cell_hits(11, CELL_KEYS, count, piece, CELL_UNITS);
        let tape = Tape {
            commands: &commands,
            ends: &ends,
            arrive_us: &arrive_us,
        };
        read(&play(terms, Volume::one(1.0), FLIGHTS[1], tape), true)
    };
    let pieces = waits(16_384);
    assert!(
        pieces.last_tenth_us > 10.0 * pieces.first_tenth_us,
        "{} {}",
        pieces.first_tenth_us,
        pieces.last_tenth_us
    );
    assert!(pieces.served_a_second < 100.0, "{}", pieces.served_a_second);
    let whole = waits(262_144);
    assert!(whole.p99_us < 100_000.0, "{}", whole.p99_us);
    assert!(whole.last_tenth_us < 2.0 * whole.first_tenth_us);
}

fn on_arms(arms: u64, span: u64, count: usize, hashed: bool) -> (Vec<Command>, Vec<usize>) {
    let (mut commands, ends) = cell_hits(7, CELL_KEYS, count, 262_144, CELL_UNITS);
    if hashed {
        for (at, command) in commands.iter_mut().enumerate() {
            command.start += at as u64 % arms * span;
        }
    }
    (commands, ends)
}

#[test]
fn a_volume_laid_end_to_end_serves_from_the_arm_its_places_stand_on() {
    let terms = Terms::fitted();
    let volume = Volume {
        arms: 3,
        span: SPAN as u64,
        stretch: 1.0,
    };
    let (commands, ends) = on_arms(3, volume.span, 3_000, false);
    let arrive_us = at_once(ends.len());
    let tape = Tape {
        commands: &commands,
        ends: &ends,
        arrive_us: &arrive_us,
    };
    let laid = play(terms, volume, FLIGHTS[1], tape);
    assert_eq!(laid.served, vec![3_000, 0, 0]);
    let alone = play(terms, Volume::one(1.0), FLIGHTS[1], tape);
    assert!((laid.seconds / alone.seconds - 1.0).abs() < 1e-9);
}

#[test]
fn a_volume_of_three_arms_under_one_read_command_keeps_one_arm_at_work() {
    let terms = Terms::fitted();
    let volume = Volume {
        arms: 3,
        span: SPAN as u64,
        stretch: 1.0,
    };
    let (commands, ends) = on_arms(3, volume.span, 3_000, true);
    let arrive_us = at_once(ends.len());
    let tape = Tape {
        commands: &commands,
        ends: &ends,
        arrive_us: &arrive_us,
    };
    let one = Flight {
        requests: 8,
        reads: 1,
        writes: 1,
        fill: 1,
    };
    let narrow = play(terms, volume, one, tape);
    assert_eq!(narrow.served, vec![1_000, 1_000, 1_000]);
    assert!(narrow.busy_us.iter().sum::<f64>() / 1e6 <= narrow.seconds * 1.000_001);
    let wide = Flight {
        requests: 8,
        reads: 8,
        writes: 4,
        fill: 4,
    };
    let spread = play(terms, volume, wide, tape);
    assert!(
        spread.seconds * 2.0 < narrow.seconds,
        "{} {}",
        spread.seconds,
        narrow.seconds
    );
}

const EXTENT: u32 = 258_048;

fn runs_of(seed: u64, count: usize, extents: u32, piece: u32) -> (Vec<Command>, Vec<usize>) {
    let (firsts, _) = scattered(seed, SPAN as u64 / 2, 4096, count);
    let (mut commands, mut ends) = (Vec::new(), Vec::with_capacity(count));
    for first in firsts {
        let mut start = first.start;
        let mut left = extents * EXTENT;
        while left > 0 {
            let bytes = left.min(piece);
            commands.push(Command {
                start,
                bytes,
                write: false,
            });
            start += u64::from(bytes);
            left -= bytes;
        }
        ends.push(commands.len());
    }
    (commands, ends)
}

fn wide(requests: usize, ahead: u32) -> Flight {
    Flight {
        requests,
        reads: requests * (1 + ahead as usize),
        writes: 1,
        fill: 1,
    }
}

#[test]
fn a_run_of_extents_read_alone_keeps_its_wait_at_every_count_ahead() {
    let terms = Terms::fitted();
    let (commands, ends) = runs_of(9, 200, 17, EXTENT);
    let arrive_us: Vec<f64> = (0..ends.len()).map(|at| at as f64 * 1e6).collect();
    let tape = Tape {
        commands: &commands,
        ends: &ends,
        arrive_us: &arrive_us,
    };
    let rest = 16.0 * f64::from(EXTENT) / terms.track_bytes * terms.turn_us;
    let mut waits = Vec::new();
    for ahead in [0, 1, 3, 7] {
        let played = play_ahead(terms, Volume::one(1.0), wide(8, ahead), ahead, tape);
        assert_eq!(played.ended.len(), 200);
        assert_eq!(played.firsts.len(), 200);
        for ((_, ended), first) in played.ended.iter().zip(&played.firsts) {
            assert_eq!(ended.commands, 17);
            assert!(*first > 0.0 && *first <= ended.wait_us, "{ahead}");
            if ahead == 0 {
                assert_eq!(ended.positionings, 1);
                let behind = (ended.wait_us - first) / rest;
                assert!((behind - 1.0).abs() < 0.03, "{behind}");
            } else {
                assert!(ended.positionings <= 3, "{ahead}: {}", ended.positionings);
            }
        }
        waits.push(read(&played, true).mean_us);
    }
    for wait in &waits[1..] {
        assert!((wait / waits[0] - 1.0).abs() < 0.05, "{waits:?}");
    }
}

#[test]
fn two_runs_that_overlap_take_turns_with_no_command_ahead_and_keep_the_arm_with_one() {
    let terms = Terms::fitted();
    let (commands, ends) = runs_of(13, 400, 17, EXTENT);
    let arrive_us: Vec<f64> = (0..ends.len()).map(|at| (at / 2) as f64 * 2e6).collect();
    let tape = Tape {
        commands: &commands,
        ends: &ends,
        arrive_us: &arrive_us,
    };
    let turns = play(terms, Volume::one(1.0), wide(2, 0), tape);
    assert!(
        (turns.ended.iter()).all(|(_, ended)| ended.positionings >= 16),
        "each command of a get that shares the arm is positioned"
    );
    let kept = play_ahead(terms, Volume::one(1.0), wide(2, 1), 1, tape);
    assert!(
        (kept.ended.iter()).all(|(_, ended)| ended.positionings <= 5),
        "a get with its next command at the disk keeps the arm"
    );
    let (turns, kept) = (read(&turns, true), read(&kept, true));
    assert!(kept.positionings < 2.0, "{}", kept.positionings);
    assert!(
        turns.mean_us > 3.0 * kept.mean_us,
        "{} {}",
        turns.mean_us,
        kept.mean_us
    );
}

#[test]
fn a_command_ahead_keeps_the_arm_while_the_commands_out_fit_the_read_commands_and_the_disks_choice()
{
    let terms = Terms::fitted();
    let (commands, ends) = runs_of(17, 800, 17, EXTENT);
    let arrive_us = at_once(ends.len());
    let tape = Tape {
        commands: &commands,
        ends: &ends,
        arrive_us: &arrive_us,
    };
    let positionings = |flight: Flight, ahead: u32| {
        read(
            &play_ahead(terms, Volume::one(1.0), flight, ahead, tape),
            true,
        )
        .positionings
    };
    let narrow = positionings(FLIGHTS[1], 1);
    let held = positionings(wide(8, 1), 1);
    let deep = positionings(wide(8, 3), 3);
    assert!(wide(8, 1).reads <= terms.held && wide(8, 3).reads > terms.held);
    assert!(narrow > 8.0, "{narrow}");
    assert!(held < 3.0, "{held}");
    assert!(deep > 1.5 * held, "{deep} {held}");
}

#[test]
fn outside_probe_prints_runs_of_extents_at_each_count_ahead() {
    if std::env::var_os("OUTSIDE_PROBE").is_none() {
        return;
    }
    let terms = Terms::fitted();
    let (commands, ends) = runs_of(9, 2_000, 17, EXTENT);
    for (name, gap_us, in_flight) in [("alone", 1e6, 1), ("pairs", 2e6, 2), ("eights", 8e6, 8)] {
        let arrive_us: Vec<f64> = (0..ends.len())
            .map(|at| (at / in_flight) as f64 * gap_us)
            .collect();
        let tape = Tape {
            commands: &commands,
            ends: &ends,
            arrive_us: &arrive_us,
        };
        for ahead in [0, 1, 3, 7] {
            let played = play_ahead(terms, Volume::one(1.0), wide(8, ahead), ahead, tape);
            let most =
                (played.ended.iter()).fold(0, |most, (_, ended)| most.max(ended.positionings));
            let mut firsts = played.firsts.clone();
            let waits = read(&played, true);
            println!(
                "TAPE runs arrive={name} ahead={ahead} positionings={:.3} most={most} mean_ms={:.2} p99_ms={:.2} first_p50_ms={:.2}",
                waits.positionings,
                waits.mean_us / 1e3,
                waits.p99_us / 1e3,
                quantile(&mut firsts, 0.5) / 1e3
            );
        }
    }
}
