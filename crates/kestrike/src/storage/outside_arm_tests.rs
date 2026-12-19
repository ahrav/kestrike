use super::outside_arm::{
    Arm, CELL_UNITS, Command, FLIGHTS, Flight, Job, SPAN, Terms, cell_hits, in_sequence, job, line,
    merged, reads_alone, run, scattered,
};

fn setting<T: std::str::FromStr>(name: &str, default: T) -> T {
    let read = std::env::var(name).ok().and_then(|text| text.parse().ok());
    read.unwrap_or(default)
}

fn asked_terms() -> Terms {
    let fitted = Terms::fitted();
    Terms {
        settle_us: setting("OUTSIDE_ARM_SETTLE", fitted.settle_us),
        reach_us: setting("OUTSIDE_ARM_REACH", fitted.reach_us),
        power: setting("OUTSIDE_ARM_POWER", fitted.power),
        held: setting("OUTSIDE_ARM_HELD", fitted.held),
        behind_us: setting("OUTSIDE_ARM_BEHIND", fitted.behind_us),
        idle_us: setting("OUTSIDE_ARM_IDLE", fitted.idle_us),
        ..fitted
    }
}

fn depth(depth: usize) -> Flight {
    Flight {
        requests: depth,
        reads: depth,
        writes: depth,
        fill: 1,
    }
}

fn print(name: &str, bytes: u32, at: usize, read: Job) {
    println!(
        "ARM job span={name} bytes={bytes} depth={at} a_second={:.1} mb_a_second={:.2} mean_ms={:.3} p50_ms={:.3} p90_ms={:.3} p99_ms={:.3} p999_ms={:.3} longest_ms={:.3}",
        read.a_second,
        read.bytes_a_second / 1e6,
        read.mean_us / 1e3,
        read.p50_us / 1e3,
        read.p90_us / 1e3,
        read.p99_us / 1e3,
        read.p999_us / 1e3,
        read.longest_us / 1e3,
    );
}

pub(crate) fn table() {
    let terms = asked_terms();
    let count: usize = setting("OUTSIDE_ARM_COUNT", 200_000);
    let seed: u64 = setting("OUTSIDE_ARM_SEED", 1);
    println!("ARM terms {terms:?} count={count} seed={seed}");
    for (name, span) in [("span", SPAN as u64), ("whole", terms.capacity as u64)] {
        for at in [1, 2, 4, 8, 16, 32, 64, 256] {
            let (commands, ends) = scattered(seed, span, 4096, count);
            print(name, 4096, at, job(terms, depth(at), &commands, &ends));
        }
        let (commands, ends) = scattered(seed, span, 131_072, count);
        print(name, 131_072, 32, job(terms, depth(32), &commands, &ends));
        let (commands, ends) = scattered(seed, span, 16_384, count);
        for at in [1, 4, 8] {
            print(name, 16_384, at, job(terms, depth(at), &commands, &ends));
        }
    }
    for write in [false, true] {
        let (commands, ends) = in_sequence(1 << 20, 20_000, write);
        print(
            if write { "write" } else { "read" },
            1 << 20,
            32,
            job(terms, depth(32), &commands, &ends),
        );
    }
}

#[test]
fn outside_probe_prints_the_arms_reading_of_the_sets() {
    if std::env::var_os("OUTSIDE_PROBE").is_some() {
        table();
    }
}

const CELL_KEYS: u64 = 400_000;

pub(crate) fn cell() {
    let terms = asked_terms();
    let count: usize = setting("OUTSIDE_ARM_COUNT", 200_000);
    let seed: u64 = setting("OUTSIDE_ARM_SEED", 1);
    let asked: String = setting("OUTSIDE_ARM_UNITS", String::new());
    let mut units = CELL_UNITS;
    for (at, field) in asked
        .split(',')
        .filter(|field| !field.is_empty())
        .enumerate()
    {
        units[at] = field.parse().expect("a count of units");
    }
    let bytes = (CELL_KEYS / 4 * units.iter().sum::<u64>() * 4096) as f64;
    for (form, piece) in [("pieces", 16_384), ("whole", 262_144)] {
        let (commands, ends) = cell_hits(seed, CELL_KEYS, count, piece, units);
        for (span, stretch) in [("span", 1.0), ("disk", terms.capacity / bytes)] {
            let asked: usize = setting("OUTSIDE_ARM_FLIGHT", 0);
            let alone = Flight {
                requests: asked,
                reads: asked,
                writes: asked,
                fill: 1,
            };
            let flights = match asked {
                0 => FLIGHTS.to_vec(),
                _ => vec![alone],
            };
            for flight in flights {
                let ran = run(terms, stretch, flight, &commands, &ends, false);
                line(
                    &format!("ARM cell span={span} form={form} seed={seed}"),
                    flight,
                    &ran,
                );
            }
        }
    }
}

#[test]
fn outside_probe_prints_the_cells_hits_on_the_arm() {
    if std::env::var_os("OUTSIDE_PROBE").is_some() {
        cell();
    }
}

fn pieces(start: u64, count: u64) -> Vec<Command> {
    (0..count)
        .map(|at| Command {
            start: start + at * 16_384,
            bytes: 16_384,
            write: false,
        })
        .collect()
}

#[test]
fn a_command_at_the_last_commands_end_takes_its_transfer_alone() {
    let terms = Terms::fitted();
    let mut arm = Arm::new(terms, 1.0);
    let [first, second] = pieces(1 << 30, 2)[..] else {
        unreachable!()
    };
    let (ended, positioned) = arm.serve(0.0, first);
    assert!(positioned && ended > terms.settle_us);
    assert_eq!(arm.positioning(ended + 50.0, second.start), 0.0);
    let (after, positioned) = arm.serve(ended + 50.0, second);
    let transfer = 16_384.0 / terms.track_bytes * terms.turn_us;
    assert!(!positioned && (after - (ended + 50.0) - transfer).abs() < 1e-6);
    let (_, positioned) = arm.serve(after, first);
    assert!(positioned);
}

#[test]
fn a_request_alone_is_positioned_once_and_two_in_flight_for_every_command() {
    let terms = Terms::fitted();
    let mut commands = pieces(1 << 30, 15);
    commands.extend(pieces(9 << 30, 15));
    let ends = [15, 30];
    let alone = run(terms, 1.0, FLIGHTS[0], &commands, &ends, false);
    assert_eq!((alone.commands, alone.positionings), (30, 2));
    assert!(
        alone
            .ended
            .iter()
            .all(|ended| ended.positionings == 1 && ended.commands == 15)
    );
    let both = Flight {
        requests: 2,
        reads: 2,
        writes: 2,
        fill: 1,
    };
    let paired = run(terms, 1.0, both, &commands, &ends, false);
    assert_eq!((paired.commands, paired.ended.len()), (30, 2));
    assert!(paired.positionings >= 29, "{}", paired.positionings);
    let (joined, closes) = merged(&commands, &ends, 262_144);
    assert_eq!((joined.len(), closes), (2, vec![1, 2]));
    let whole = run(terms, 1.0, both, &joined, &[1, 2], false);
    assert_eq!((whole.commands, whole.positionings), (2, 2));
    assert!(whole.seconds * 4.0 < paired.seconds);
}

#[test]
fn reads_alone_keeps_the_requests_that_hold_no_write() {
    let mut commands = pieces(0, 3);
    commands[1].write = true;
    let (kept, closes) = reads_alone(&commands, &[1, 2, 2, 3]);
    assert_eq!((kept, closes), (vec![commands[0], commands[2]], vec![1, 2]));
}

fn within(name: &str, read: f64, set: f64, share: f64) {
    assert!(
        (read / set - 1.0).abs() <= share,
        "{name}: {read} against {set}"
    );
}

#[test]
fn the_fitted_arm_reads_the_disks_ceiling_sets() {
    let terms = Terms::fitted();
    let sets: [(u64, u32, usize, [f64; 4]); 7] = [
        (SPAN as u64, 4096, 1, [172.9, 5.800, 9.241, 10.551]),
        (SPAN as u64, 4096, 4, [310.6, 10.158, 24.773, 49.545]),
        (SPAN as u64, 4096, 16, [525.4, 18.219, 72.876, 164.626]),
        (SPAN as u64, 4096, 64, [548.4, 103.285, 166.724, 270.533]),
        (SPAN as u64, 131_072, 32, [434.6, 55.312, 135.266, 270.533]),
        (
            terms.capacity as u64,
            4096,
            1,
            [85.15, 11.600, 16.319, 20.054],
        ),
        (0, 1 << 20, 32, [253.85, 0.0, 0.0, 0.0]),
    ];
    for (span, bytes, at, [rate, p50, p90, p99]) in sets {
        let name = format!("{span}/{bytes}/{at}");
        if span == 0 {
            let (commands, ends) = in_sequence(bytes, 10_000, false);
            within(
                &name,
                job(terms, depth(at), &commands, &ends).a_second,
                rate,
                0.01,
            );
            continue;
        }
        let (commands, ends) = scattered(7, span, bytes, 60_000);
        let read = job(terms, depth(at), &commands, &ends);
        within(&name, read.a_second, rate, 0.05);
        within(&name, read.p50_us / 1e3, p50, 0.06);
        within(&name, read.p90_us / 1e3, p90, 0.12);
        within(&name, read.p99_us / 1e3, p99, 0.17);
    }
}

#[test]
fn a_command_a_few_blocks_past_the_last_end_waits_a_turn_once_the_head_has_passed_it() {
    let fitted = Terms::fitted();
    let [first, _] = pieces(1 << 30, 2)[..] else {
        unreachable!()
    };
    let next = first.start + u64::from(first.bytes) + 3_584;
    let pass = 3_584.0 / fitted.track_bytes * fitted.turn_us;
    for skip in [0.0, 65_536.0] {
        let mut arm = Arm::new(Terms { skip, ..fitted }, 1.0);
        let (ended, _) = arm.serve(0.0, first);
        assert!((arm.positioning(ended, next) - pass).abs() < 1e-6, "{skip}");
        let late = arm.positioning(ended + 20.0, next);
        match skip > 0.0 {
            true => assert_eq!(late, 0.0),
            false => assert!(
                (late - (fitted.turn_us + pass - 20.0)).abs() < 1e-6,
                "{late}"
            ),
        }
        let far = arm.positioning(ended + 20.0, next + 131_072);
        assert!(
            far > 400.0,
            "a start past the bytes the disk reads on: {far}"
        );
    }
}

#[test]
fn under_strict_a_command_at_the_last_end_is_free_only_at_that_commands_end() {
    let fitted = Terms::fitted();
    let strict = Terms {
        strict: true,
        ..fitted
    };
    let [first, second] = pieces(1 << 30, 2)[..] else {
        unreachable!()
    };
    let mut arm = Arm::new(strict, 1.0);
    let (ended, _) = arm.serve(0.0, first);
    assert_eq!(arm.positioning(ended, second.start), 0.0);
    let late = arm.positioning(ended + 20.0, second.start);
    assert!((late - (fitted.turn_us - 20.0)).abs() < 1e-6, "{late}");
}
