use std::path::Path;

use super::super::cell::exercise::record_name;
use super::super::cell::inputs::Base;
use super::commands_tests::based;
use super::endings::filed;
use super::load::Tally;
use super::table::{AGE_US, Closing, KIND, PERIOD_US, Pending, Sample, Sampler, Seen, judged};
use crate::bind::authority_tests::owner_setup;

const COUNT: (u32, u32, u32) = (128, 32, 192);

fn pending(reads: u64, writes: u64) -> Pending {
    Pending {
        reads,
        writes,
        metadata: 1,
        commands: reads + writes + 1,
        free: 192 - (reads + writes + 1),
    }
}

fn turn(now_us: u64, (reads, writes): (u64, u64)) -> Seen {
    Seen {
        now_us,
        pending: pending(reads, writes),
        load: Tally::default(),
        ending: false,
        stop_requested: false,
    }
}

fn ending(now_us: u64, stop_requested: bool) -> Seen {
    Seen {
        ending: true,
        stop_requested,
        ..turn(now_us, (0, 0))
    }
}

fn sampler(dir: &Path, base: &Base) -> Sampler {
    Sampler::new(dir, (&base.run, base.cycle, 1, 7), COUNT)
}

fn lines(dir: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(dir.join(record_name(KIND, 1))).unwrap();
    text.lines().map(str::to_owned).collect()
}

/// The sampler's lines are worked by hand from four turns a period and two behind it. The first window opens
/// at the turn of 1,000 us and is written by the turn of 11,000 us, a period later: four turns, whose pending
/// reads and payload writes together read 150, 160, 158 and 159. The second window holds the turns of 12,000
/// and 13,000 us, 160 and 157. The turn of 13,400 us reads the tenure ending: it writes that window with its
/// own reading, and its own count, 0, enters no line. A turn behind it writes nothing.
#[test]
fn the_sampler_writes_a_window_a_period_and_closes_with_the_window_ahead_of_the_ending_turn() {
    let setup = owner_setup();
    let (dir, base) = (setup.state.as_path(), based(&setup.state));
    let mut sampler = sampler(dir, &base);
    let first = [
        (1_000, (120, 30)),
        (4_000, (128, 32)),
        (8_000, (127, 31)),
        (11_000, (128, 31)),
    ];
    for (now_us, held) in first {
        sampler.turn(&turn(now_us, held), &filed);
    }
    assert_eq!(lines(dir).len(), 2, "the head and the first window");
    sampler.turn(&turn(12_000, (128, 32)), &filed);
    sampler.turn(&turn(13_000, (126, 31)), &filed);
    sampler.turn(&ending(13_400, false), &filed);
    sampler.turn(&turn(14_000, (128, 32)), &filed);
    let lines = lines(dir);
    assert_eq!(lines.len(), 3);
    let head: serde_json::Value = serde_json::from_str(&lines[0]).unwrap();
    let stated = [
        "reads",
        "writes",
        "depth",
        "period_us",
        "session",
        "ordinal",
    ];
    let stated = stated.map(|member| head[member].as_u64().unwrap());
    assert_eq!(stated, [128, 32, 192, PERIOD_US, 7, 1]);
    let window: Sample = serde_json::from_str(&lines[1]).unwrap();
    let whole = Sample {
        from_us: 1_000,
        to_us: 11_000,
        turns: 4,
        low: 150,
        high: 160,
        last: pending(128, 31),
        load: Tally::default(),
        closing: None,
    };
    assert_eq!(window, whole);
    let closing: Sample = serde_json::from_str(&lines[2]).unwrap();
    let closed = Sample {
        from_us: 12_000,
        to_us: 13_000,
        turns: 2,
        low: 157,
        high: 160,
        last: pending(126, 31),
        load: Tally::default(),
        closing: Some(Closing {
            ended_us: 13_400,
            stop_requested: false,
        }),
    };
    assert_eq!(closing, closed);
}

/// One record for each row: the turns of its closing window, the ending turn, and whether the judge takes it.
/// A record is taken where its closing window reached 160 pending commands, its end stands at most 20,000 us
/// behind the window's last turn, and no stop was requested. A window that peaked at 159 is void, though the
/// table was nearly full; so is a record with no closing line, one whose tenure ended on a requested stop,
/// one whose end stands 20,001 us behind its last turn, no record, and a record of another count than the
/// judging command's.
#[test]
fn the_judge_takes_a_record_whose_closing_window_reached_the_count_and_voids_every_other() {
    type Row<'r> = (&'r str, &'r [(u64, (u64, u64))], Option<Seen>, bool);
    let full = (128, 32);
    let rows: [Row<'_>; 6] = [
        (
            "full",
            &[(1_000, (120, 30)), (2_000, full)],
            Some(ending(2_500, false)),
            true,
        ),
        (
            "one under",
            &[(1_000, (127, 32)), (2_000, (128, 31))],
            Some(ending(2_500, false)),
            false,
        ),
        (
            "no closing line",
            &[(1_000, full), (12_000, full)],
            None,
            false,
        ),
        (
            "a requested stop",
            &[(1_000, full)],
            Some(ending(1_500, true)),
            false,
        ),
        (
            "at the age",
            &[(1_000, full)],
            Some(ending(1_000 + AGE_US, false)),
            true,
        ),
        (
            "past the age",
            &[(1_000, full)],
            Some(ending(1_001 + AGE_US, false)),
            false,
        ),
    ];
    for (row, turns, end, taken) in rows {
        let setup = owner_setup();
        let (dir, base) = (setup.state.as_path(), based(&setup.state));
        let mut sampler = sampler(dir, &base);
        for (now_us, held) in turns {
            sampler.turn(&turn(*now_us, *held), &filed);
        }
        if let Some(end) = end {
            sampler.turn(&end, &filed);
        }
        let judged = judged(dir, (&base, 1), (128, 32));
        assert_eq!(judged.is_ok(), taken, "{row}: {judged:?}");
        if let Err(why) = &judged {
            assert!(why.starts_with("void: cell-table.1: "), "{row}: {why}");
        }
        if row == "full" {
            let shown = judged.unwrap();
            assert_eq!((shown.closing.high, shown.age_us()), (160, 500));
            let other = super::table::judged(dir, (&base, 1), (111, 32)).unwrap_err();
            assert!(
                other.contains("a count of 128 reads and 32 writes"),
                "{other}"
            );
            let later = super::table::judged(dir, (&base, 2), (128, 32)).unwrap_err();
            assert!(
                later.starts_with("void: cell-table.2: no record stands"),
                "{later}"
            );
        }
    }
}

/// A loaded tenure on the simulated disk states its table and still answers its channel. The client fills 40
/// keys one act at a time, which the owner acknowledges, and the load begins behind the last of them: the
/// record's head states the rule's count, 128 reads and 32 writes over 192 slots, under the tenure's session.
/// A get the client sends while the load runs is answered with the bytes of its key's fill, since the load
/// opens nothing while an act of the channel is in flight. The client then asks for the stop, so the closing
/// line states a requested stop, and the judge voids the record: a tenure that a stop ended shows no detach.
#[test]
fn a_loaded_tenure_states_its_table_answers_its_channel_and_closes_its_record_at_a_requested_stop()
{
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use super::super::cell::channel::{Call, Remote, Replied};
    use super::super::cell::measure::clock_us;
    use super::super::cell::owner::{Opened, Shape};
    use super::super::cell::sim::{CYCLE, RUN, Sim};
    use super::instants::{Given, Rate};
    use super::load::Plan;
    use super::ops_tests::{bytes, fill, get, hit};
    use super::owner_tests::{Doubled, Run, shape, tenured_by};
    use super::sizing::{self, Pattern, Wide};
    use crate::storage::owner_fixture::TestPlatform;

    let words = Given {
        rate: Some(Rate {
            operations: 16_000,
            bytes: 1_048_576_000,
        }),
        load: 64,
        ..Given::default()
    };
    let roomy = Shape {
        bytes: 1 << 28,
        keys: 96,
        ..shape()
    };
    let (ruled_shape, ruled) = sizing::ruled_as(roomy, &words).unwrap();
    let ruled = ruled.unwrap();
    let wide = Wide {
        shape: &ruled_shape,
        width: ruled.shaped.puts,
        ruled: Some(ruled),
    };
    let arena = sizing::arena(&wide, TestPlatform::heap(4096)).unwrap();
    let setup = owner_setup();
    let mut rig = Sim::shaped(&arena, &ruled_shape);
    let (dir, acts) = (setup.state.clone(), 40_u64);
    let requested = AtomicBool::new(false);
    let largest = ruled_shape.largest().unwrap();
    let table = dir.join(record_name(KIND, 1));
    let (tenured, answer) = std::thread::scope(|threads| {
        let client = threads.spawn(|| {
            let clock = clock_us as fn() -> Option<u64>;
            let span = Duration::from_secs(20);
            let mut remote = Remote::adopt(&dir, (RUN, CYCLE), largest, (clock, span)).unwrap();
            for key in 0..acts {
                let reply = remote.call(fill(key, 1, 0)).unwrap();
                assert_eq!(reply.replied, Replied::Acked, "key {key}");
            }
            let begun = Instant::now();
            let sampled =
                || std::fs::read_to_string(&table).is_ok_and(|text| text.lines().count() > 1);
            while !sampled() && begun.elapsed() < span {
                std::thread::sleep(Duration::from_millis(1));
            }
            let answer = remote.call(get(3, 0)).map(|reply| reply.replied);
            requested.store(true, Ordering::Release);
            answer
        });
        let run = Run {
            shape: ruled_shape.clone(),
            width: Some(wide.width),
            ruled: wide.ruled,
            load: Some(Plan {
                gets: ruled.shaped.gets,
                puts: ruled.shaped.puts,
                refills: ruled.load,
                acts,
            }),
            pattern: Pattern {
                fills: acts + ruled.load,
                invalidations: 0,
            },
            requested: Some(&requested),
            stops_at_open: false,
            ..Run::of(1)
        };
        let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
        (tenured, client.join().unwrap())
    });
    assert_eq!(tenured.open, Opened::Cold, "{tenured:?}");
    let answer = answer.unwrap();
    assert_eq!(hit(&answer), Some(&bytes(3, 1, 0)[..]), "{answer:?}");
    let lines = lines(&dir);
    let head: serde_json::Value = serde_json::from_str(&lines[0]).unwrap();
    let stated = ["reads", "writes", "depth"].map(|member| head[member].as_u64().unwrap());
    assert_eq!(stated, [128, 32, 192], "{head}");
    let closing: Sample = serde_json::from_str(lines.last().unwrap()).unwrap();
    let closed = closing.closing.expect("the record's last line closes it");
    assert!(closed.stop_requested, "{closing:?}");
    assert!(
        closing.load.hits > 0 && closing.load.hits == closing.load.reads,
        "{closing:?}"
    );
    let base = based(&dir);
    let void = judged(&dir, (&base, 1), (128, 32)).unwrap_err();
    assert!(void.contains("a requested stop"), "{void}");
}

/// The record takes 2,000 sample lines and no more: a load that runs on leaves the windows behind them out,
/// and the closing line still states the last window, so the record's text stays inside the 1 MiB its readers
/// take. `reached` returns the first line whose window reached the count, and refuses a record that closed
/// with no such line.
#[test]
fn the_record_stops_at_its_line_bound_keeps_its_closing_line_and_names_the_first_full_window() {
    use super::table::{LINES, reached};
    let setup = owner_setup();
    let (dir, base) = (setup.state.as_path(), based(&setup.state));
    let mut sampler = sampler(dir, &base);
    assert_eq!(reached(dir, 1, 160), Ok(None), "no record");
    // Each pair of turns one period apart is one window; the third window is the first that reaches 160.
    let windows = u64::from(LINES) + 50;
    for window in 0..windows {
        let held = if window < 2 { (128, 31) } else { (128, 32) };
        let at = window * 2 * PERIOD_US;
        sampler.turn(&turn(at, held), &filed);
        sampler.turn(&turn(at + PERIOD_US, held), &filed);
    }
    let first = reached(dir, 1, 160)
        .unwrap()
        .expect("a window at the count");
    let first: Sample = serde_json::from_str(&first).unwrap();
    assert_eq!((first.from_us, first.high), (4 * PERIOD_US, 160));
    assert_eq!(reached(dir, 1, 161), Ok(None));
    assert_eq!(
        lines(dir).len(),
        1 + LINES as usize,
        "the head and the bounded lines"
    );
    let end = windows * 2 * PERIOD_US;
    sampler.turn(&turn(end, (128, 32)), &filed);
    sampler.turn(&ending(end + 100, false), &filed);
    let stated = lines(dir);
    assert_eq!(stated.len(), 2 + LINES as usize);
    let text = std::fs::read(dir.join(record_name(KIND, 1))).unwrap();
    assert!(text.len() < 1 << 20, "{} bytes", text.len());
    let shown = judged(dir, (&base, 1), (128, 32)).unwrap();
    assert_eq!((shown.closing.from_us, shown.age_us()), (end, 100));
    assert!(reached(dir, 1, 160).unwrap().is_some());
    assert!(reached(dir, 1, 161).unwrap_err().contains("is closed"));
}
