//! The fill span over the simulated rig, and the lines and the member of `RECORD` that it leaves.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::super::cell::ops::{Op, Request};
use super::super::cell::owner::{CellRig, Cut, Shape};
use super::super::cell::sim::Sim;
use super::super::cell::tape::Header;
use super::super::cell::timed::Row;
use super::super::gated::owner::{BOUNDS, boot_ticks};
use super::super::io2::tenure::Counted;
use super::client::Objects;
use super::client_tests::{SEED, mixed, now_us, watched};
use super::fill::{FillLeft, FillSpan, Filled, Filling, working};
use super::front::Front;
use super::gaps::Idle;
use super::gaps_tests::Stepped;
use super::log::{Sample, Sampling, gate};
use super::log_tests::{SESSION, sample};
use super::passes::{Flight, Passes, Requests};
use super::rows::FILL;
use super::sizing::{Plan, RECORD, TIME_CEILING_NS};
use super::sizing_tests::small;
use super::span::Spanned;
use super::span_tests::spanned;
use super::tenure::{Turn, tenure};
use super::tenure_tests::doubled;
use crate::bind::OwnerLock;
use crate::bind::authority_tests::{owner_records, owner_setup};
use crate::failover::records::{ShardRecord, Suffix};
use crate::host::Exit;
use crate::net::ownership::Shard;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::recovery::suffix::SuffixLog;
use crate::storage::store::Key;
use crate::storage::{CaptureError, Crc32c};

/// The bound of a case's tenure, from its first turn on.
const PATIENCE: Duration = Duration::from_secs(60);

/// A sample that was read behind `held` tries under a held mutex, by its certified end, its durable end, its head and its
/// reserved end.
fn read(ends: (u64, u64, u64, u64), held: u32) -> Sampling {
    let mut sampling = Sampling::default();
    for _ in 0..held {
        assert!(!sampling.turn(Err(CaptureError::Unavailable)));
    }
    assert!(sampling.turn(Ok(sample(ends))));
    sampling
}

/// A fill span that every condition holds for: 8 s with 400 ms of gaps, two Publishes, 370 acknowledged fills among 7,000
/// requests, and a log whose closing certified end stands two blocks above the opening head. Each end of the log moved by
/// another count of blocks, and its two samples were held at other counts of turns.
pub(super) fn filled() -> Filled {
    Filled {
        span: Spanned {
            row: FILL,
            flight: Ok(Flight {
                length_us: 8_000_000,
                adopted: 2,
                late_us: 40,
                refused: 0,
                longest_us: 9_000,
                abandoned: 1,
                shown: None,
                idle: Some(Idle {
                    total_us: 400_000,
                    gaps: 3,
                    longest_us: 150_000,
                    adopted: 2,
                }),
            }),
            counts: Counted {
                completed: 7_370,
                hits: 6_630,
                ..Counted::default()
            },
            cut: None,
            reported: spanned().reported,
            load: spanned().load,
        },
        session: SESSION,
        opening: read((110, 118, 120, 184), 3),
        closing: read((122, 125, 128, 190), 5),
        loaded: 0,
        opened_us: Some(77),
    }
}

/// The judge's line of the sealed fill row over the span's file, which stands under the row's own id in the span's.
pub(super) const JUDGED: &str =
    r#"MEASURE {"target": "io2.fill-latency-p99", "value": 1.912, "low": 1.801, "high": 2.033}"#;

/// What `RECORD` states of the log of [`filled`], each figure written here by hand: the samples from the fixture, and the
/// movement as the difference of the two.
pub(super) fn logged() -> Value {
    json!({
        "gate": "passed",
        "moved": {"certified": 12, "reserved": 6, "head": 8, "durable": 7},
        "opening": {"session": 7, "start": 100, "certified": 110, "reserved": 184, "head": 120, "durable": 118, "open": true},
        "closing": {"session": 7, "start": 100, "certified": 122, "reserved": 190, "head": 128, "durable": 125, "open": true},
        "opening_held": 3,
        "closing_held": 5,
        "opened_us": 77,
    })
}

/// A span that every condition holds for prints three lines: the judge's figures under the row's own id, what the span was
/// measured under, and the log's four differences with both samples whole. The judge's line of a hit in the same file is no
/// line of the span. `RECORD` states the same log, the turns that its samples were held at, the opening's reading and the
/// time in gaps, and no ceiling of a gap. A closing certified end one block above the opening head prints none of the lines.
#[test]
fn a_fill_span_prints_its_row_with_the_log_s_differences_and_both_samples() {
    let judged = [
        JUDGED.replace("fill", "hit"),
        JUDGED.to_owned(),
        JUDGED.replace("fill-latency-p99", "first-recovered-hit"),
    ];
    let lines = filled().lines("io2", &judged).unwrap();
    let opening = r#"{"certified":110,"durable":118,"head":120,"open":true,"reserved":184,"session":7,"start":100}"#;
    let closing = r#"{"certified":122,"durable":125,"head":128,"open":true,"reserved":190,"session":7,"start":100}"#;
    let moved = r#"{"certified":12,"durable":7,"head":8,"reserved":6}"#;
    let expected = [
        r#"MEASURE {"target": "io2.fill-latency-p99-duties-capture", "value": 1.912, "low": 1.801, "high": 2.033}"#
            .to_owned(),
        concat!(
            r#"SPAN {"target": "io2.fill-latency-p99-duties-capture", "in_flight_percent": 95.00, "seen_percent": null, "#,
            r#""gaps_kept": null, "adopted": 2, "captures_refused": 0, "captures_abandoned": 1, "#,
            r#""requests_refused": 0, "requests_failed": 0}"#
        )
        .to_owned(),
        format!(
            r#"LOG {{"closing":{closing},"moved":{moved},"opening":{opening},"target":"io2.fill-latency-p99-duties-capture"}}"#
        ),
    ];
    assert_eq!(lines, expected);
    let stated = filled().json("io2", None, Some(&Ok(judged.to_vec())));
    assert_eq!(stated["log"], logged());
    let told = [
        "printed",
        "withheld",
        "why",
        "judge_measure",
        "relayed",
        "loaded_missed",
    ]
    .map(|name| &stated[name]);
    assert_eq!(json!(told), json!([true, null, null, FILL, lines[0], 0]));
    let flight = &stated["flight"];
    let gaps = [
        "gaps",
        "gap_us",
        "idle_us",
        "longest_gap_us",
        "in_flight_us",
        "in_flight_percent",
        "premise",
    ]
    .map(|name| &flight[name]);
    assert_eq!(
        json!(gaps),
        json!([3, null, 400_000, 150_000, 7_600_000, 95.0, null])
    );
    let one = Filled {
        closing: read((121, 125, 128, 190), 5),
        ..filled()
    };
    assert_eq!(one.lines("io2", &judged), Err("log"));
}

/// A fill row that the gate of the log holds back states no judge line in `RECORD`, though the judge's text holds one. It
/// states both samples as they were read, and it states the log's movement where both are readings of one log that do not
/// contradict themselves: an idle log and one whose end reads lower. Between two logs, over a closed one and where a
/// sample's own ends cross, no movement was seen, and none is stated.
#[test]
fn a_fill_row_that_the_gate_holds_back_states_no_judge_line_and_no_movement_between_two_logs() {
    type Change = fn(&mut Filled);
    fn closing(fill: &mut Filled) -> &mut Sample {
        fill.closing.ended.as_mut().unwrap().as_mut().unwrap()
    }
    let moved = |certified: i64, reserved: i64| json!({"certified": certified, "reserved": reserved, "head": 8, "durable": 7});
    let (none, judged) = (Value::Null, Ok(vec![JUDGED.to_owned()]));
    let changes: [(Change, &str, Value, (&str, Value)); 6] = [
        (
            |fill| closing(fill).recorded.session = 8,
            "another",
            none.clone(),
            ("session", 8.into()),
        ),
        (
            |fill| closing(fill).recorded.start = 101,
            "another",
            none.clone(),
            ("start", 101.into()),
        ),
        (
            |fill| closing(fill).open = false,
            "closed",
            none.clone(),
            ("open", false.into()),
        ),
        (
            |fill| closing(fill).recorded.certified = 126,
            "crossed",
            none,
            ("certified", 126.into()),
        ),
        (
            |fill| closing(fill).recorded.certified = 121,
            "idle",
            moved(11, 6),
            ("certified", 121.into()),
        ),
        (
            |fill| closing(fill).recorded.end = 183,
            "back",
            moved(12, -1),
            ("reserved", 183.into()),
        ),
    ];
    for (change, gate, moved, (end, reads)) in changes {
        let mut fill = filled();
        change(&mut fill);
        let stated = fill.json("io2", None, Some(&judged));
        let told = ["printed", "withheld", "why", "judge_measure", "relayed"];
        let told = told.map(|name| &stated[name]);
        assert_eq!(json!(told), json!([false, "log", gate, null, null]));
        let mut log = logged();
        (log["gate"], log["moved"]) = (gate.into(), moved);
        log["closing"][end] = reads;
        assert_eq!(stated["log"], log, "{gate}");
    }
}

/// The words that hold the fill row back are its own, each of them is reached, and there is no other. The gate of the log
/// answers in six words over each pair of samples of a small log: an unread one, and every session, start, open bit and
/// order of the four ends up to block 2. A span that never opened brings the seventh, `unopened`. `RECORD` states one of
/// the seven, or `passed`.
///
/// The row's own word is then one of nine, over each of those answers beside each kind of flight, load, count and cut.
/// `witness` is none of them: it is the hit row's.
#[test]
fn the_fill_row_is_held_back_in_its_own_words_and_in_no_other() {
    let small = |nth: u64| {
        let mut read = sample((nth % 3, nth / 3 % 3, nth / 9 % 3, nth / 27 % 3));
        (read.recorded.session, read.recorded.start) = (SESSION + nth / 81 % 2, nth / 162 % 2);
        read.open = nth / 324 == 0;
        Some(read)
    };
    let samples: Vec<Option<Sample>> = std::iter::once(None).chain((0..648).map(small)).collect();
    let mut answers = BTreeMap::new();
    for &opening in &samples {
        for &closing in &samples {
            let answer = gate(SESSION, (opening, closing)).map_or_else(|word| word, |_| "passed");
            answers.entry(answer).or_insert((opening, closing));
        }
    }
    let words = |said: &BTreeMap<&str, _>| said.keys().copied().collect::<Vec<_>>().join(" ");
    assert_eq!(
        words(&answers),
        "another back closed crossed idle passed unread"
    );
    type Change = fn(&mut Filled);
    let changes: [Change; 10] = [
        |_| (),
        |fill| fill.span.cut = Some(Cut::new("cut")),
        |fill| fill.span.load = None,
        |fill| fill.span.counts.failed = 1,
        |fill| fill.span.flight = Err("no bound".to_owned()),
        |fill| fill.span.flight = spanned().flight,
        |fill| fill.span.flight.as_mut().unwrap().idle = None,
        |fill| fill.span.flight.as_mut().unwrap().length_us = 1,
        |fill| fill.span.flight.as_mut().unwrap().adopted = 1,
        |fill| fill.loaded = 1,
    ];
    let (mut gates, mut rows) = (BTreeMap::new(), BTreeMap::new());
    for (opening, closing) in answers.values() {
        for (nth, change) in changes.iter().enumerate() {
            for opened_us in [None, Some(77)] {
                let mut fill = Filled {
                    opening: answered(*opening),
                    closing: answered(*closing),
                    opened_us,
                    ..filled()
                };
                change(&mut fill);
                let stated = fill.json("io2", None, Some(&Ok(vec![])));
                let word = |value: &Value| value.as_str().map(str::to_owned);
                gates.insert(word(&stated["log"]["gate"]).unwrap(), nth);
                rows.insert(word(&stated["withheld"]).unwrap(), nth);
            }
        }
    }
    let said = |said: &BTreeMap<String, usize>| said.keys().cloned().collect::<Vec<_>>().join(" ");
    assert_eq!(
        said(&gates),
        "another back closed crossed idle passed unopened unread"
    );
    assert_eq!(
        said(&rows),
        "adopted cut judge load loaded log passes requests share"
    );
}

/// A sample that read `sample` at its first try, or that no try read.
fn answered(sample: Option<Sample>) -> Sampling {
    Sampling {
        held: 0,
        ended: Some(sample.ok_or(CaptureError::Unavailable)),
    }
}

/// The working values that each run of the fill row states: the log's six bounds and the period of its steps, as the tenure
/// hands them to its duties, and the bound of a sample's later turns.
#[test]
fn the_record_states_the_log_s_bounds_and_the_period_of_its_steps() {
    let expected = json!({
        "flush_ns": 1,
        "queue_blocks": 8,
        "oldest_ns": 1_099_511_627_776_u64,
        "uncertified": 64,
        "step": 64,
        "margin": 32,
        "step_period_us": 50_000,
        "sample_turns": 1_024,
    });
    assert_eq!(working(), expected);
}

/// The tenure runs its log under what `RECORD` states, by what the log and its steps show. The log opens with 64 blocks
/// reserved and a queue of 8. The case holds the turn clock and appends one block at a time, which a step of the period
/// alone certifies:
///
/// - Where the clock moves on by 10 ms at a time, five certificates behind the first take 150 ms of it or more: the first
///   step was sent up to 100 ms ahead of its certificate.
/// - Where it moves on by 50 ms behind a certificate and no further, the next step certifies the next block. That step is
///   one try of the capture mutex, which the case's own reading can cost it. So the clock moves on again behind a fifth of
///   a second, and three blocks of six ask no second move.
///
/// So duties that were handed a shorter or a longer period than the stated one fail the case.
#[test]
fn the_tenure_s_log_opens_under_the_stated_bounds_and_steps_at_the_stated_period() {
    const PERIOD_US: u64 = 50_000;
    let clock = Stepped::held();
    let (mut certificates, mut moved_us, mut at_once) = (0, 0, 0);
    let (mut appended, mut cut, mut opened) = (false, None, false);
    let (mut moves, mut last_us) = (0, 0);
    watched(&mixed(24), &mut |turn| {
        if !turn.behind {
            return false;
        }
        let read = turn.storage.with_suffix(|log| {
            let limit = log.backlog(|| None).map(|backlog| backlog.limit);
            (limit, log.recorded(), log.durable())
        });
        let Ok((Some(limit), suffix, durable)) = read else {
            return false;
        };
        if !std::mem::replace(&mut opened, true) {
            clock.step(0);
            assert_eq!((limit, suffix.end - suffix.start), (8, 64));
        }
        if !appended {
            let taken = turn.storage.probe_append(boot_ticks().unwrap());
            (appended, cut, moves) = (taken.map(Result::unwrap).is_some(), None, 0);
            return false;
        }
        let Some(block) = cut else {
            cut = turn.storage.with_suffix(|log| log.seal_cut()).ok();
            return false;
        };
        if suffix.certified >= block {
            (appended, certificates) = (false, certificates + 1);
            match certificates {
                1 => moved_us = 0,
                2..=5 => {}
                6 => assert!(moved_us >= 3 * PERIOD_US, "{moved_us} us"),
                _ => at_once += u32::from(moves == 1),
            }
            return certificates == 12;
        }
        // The lane's thread needs time of the host for a step. What it gets moves no bound of the case.
        let (by_us, rests_us) = match certificates {
            1..=5 => (10_000, 5_000),
            _ if moves == 0 => (PERIOD_US, 0),
            _ => (PERIOD_US, 200_000),
        };
        if durable >= block && now_us() >= last_us + rests_us {
            clock.step(by_us);
            (moves, moved_us, last_us) = (moves + 1, moved_us + by_us, now_us());
        }
        false
    });
    assert!(at_once >= 3, "{at_once} of 6");
}

/// The reads of the passes as a hit span hands them over behind its own end: it closed behind the namings of two captures,
/// and a third one named the capture behind its close. They state the share of that span.
fn handed() -> Passes {
    let mut passes = Passes::default();
    let read = |passes: &mut Passes, capture: u32| {
        passes.read(u64::from(capture) * 1_000, Some(capture), Some((0, 0)));
    };
    (1..=2).for_each(|capture| read(&mut passes, capture));
    passes.open(Requests::Hits).unwrap();
    (3..=4).for_each(|capture| read(&mut passes, capture));
    passes.close();
    read(&mut passes, 5);
    assert_eq!(passes.flight().unwrap().adopted, 2);
    passes
}

/// What a case plays as a fill span.
struct Play<'p> {
    /// The keys that the tenure has room for, by their classes, and the count of each.
    sized: &'p (Shape, Vec<u64>),
    /// The first keys, which the tenure loads ahead of its passes, and the ones that count as loaded.
    loads: u64,
    population: u64,
    rows: &'p [Row],
    /// The checkpoint slots of the tenure, and the time between two unit writes of a pass, where it is not the plan's own.
    slots: u32,
    pace_ns: Option<u64>,
    /// The most bytes of the span's samples file.
    samples: u64,
}

/// The call of a case in each call of the watch behind the load: the turn with the one reading of the clock that the span
/// takes in it, the lock of the tenure's state directory, and the span's own call. It answers whether the tenure is to end.
type Step<'s> =
    &'s mut dyn FnMut((&Turn<'_, '_>, u64), &OwnerLock, &mut dyn FnMut() -> bool) -> bool;

/// Loads the first keys of a tenure, plays a fill span behind what a hit span of the same watch hands over, and ends the
/// tenure clean behind it.
fn played(play: &Play<'_>, step: Step<'_>) -> FillLeft {
    let (shape, residents) = play.sized;
    let mut plan = Plan::new(shape, residents, 2 * shape.keys, play.slots).unwrap();
    plan.timed = true;
    plan.paced_unit_ns = play.pace_ns.unwrap_or(plan.paced_unit_ns);
    let objects = Objects {
        seed: SEED,
        classes: &shape.classes,
    };
    let filling = Filling {
        rows: play.rows,
        population: play.population,
        objects,
        flights: 8,
    };
    let header = Header {
        kind: "io2".to_owned(),
        seed: SEED,
        workload_sha256: "0".repeat(64),
    };
    let mut span = FillSpan::new(filling, (&header, "a-run", play.samples)).unwrap();
    span.behind(handed(), spanned().load);
    let mut load = gets(0..play.loads, 0, shape.classes.len() as u64);
    load.iter_mut().for_each(|row| row.request.op = Op::Fill);
    let mut load = Some(Front::load(&load, objects, 8));
    let setup = owner_setup();
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, shape);
    let (stop, mut first) = (AtomicBool::new(false), None);
    let records = owner_records(&setup);
    let ended = tenure(&mut rig, &doubled(), (&plan, records), &stop, &mut |turn| {
        let since = first.get_or_insert_with(Instant::now);
        let late = since.elapsed() > PATIENCE;
        let loads = load.as_mut().is_some_and(|front| {
            let (client, clock) = (&mut turn.client.borrow_mut(), &mut || Some(now_us()));
            !front.step(client, clock, &mut |_| Ok(())).unwrap()
        });
        if loads {
            return stop.store(late, Ordering::Release);
        }
        load = None;
        turn.passes.set(true);
        let at_us = now_us();
        let call = &mut || span.turn(turn, &mut || Some(at_us));
        let over = step((turn, at_us), &setup.lock, call);
        stop.store(over || late, Ordering::Release);
    });
    assert_eq!(ended, Ok(Exit::Stopped));
    assert_eq!((rig.stops, rig.contained, rig.attached()), (1, 0, false));
    span.left()
}

/// A get for each of `keys` in turn, `every_us` apart, of the class that the count of `classes` gives its key.
fn gets(keys: std::ops::Range<u64>, every_us: u64, classes: u64) -> Vec<Row> {
    let row = |(nth, key)| Row {
        offset_us: Some(nth * every_us),
        request: Request {
            op: Op::Get,
            key,
            version: 1,
            class: (key % classes) as usize,
        },
    };
    (0_u64..).zip(keys).map(row).collect()
}

/// Which order of events the span opens in: while a pass flies, whose Publish it then holds, or between the end of a pass
/// and the view that names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Opens {
    InFlight,
    Unnamed,
}

/// A fill span opens only behind the second capture that the owner's report names and behind the log's opening, both as the
/// case reads them itself in the same turns. The case holds it back up to the order of events that the run asks: until
/// then the span reads each view under a held capture mutex and takes no other call behind the duties' turn.
///
/// - Opened while a pass flies, it counts each Publish that is named inside it.
/// - Opened between the end of a pass and the view that names it, it counts one fewer, since that Publish was adopted ahead
///   of the opening.
///
/// The case tells the two apart by the storage's own answers. In the first order it saw the pass of the first capture named
/// inside the span in flight at a turn behind the opening that adopted a view. In the second one the storage called that
/// pass ended at the very turn of the opening. Each later capture named inside counts, since the naming ahead of it is a
/// view inside the span. A run in which neither stands shows no order, and the case plays again.
///
/// Each of the 60 gets misses and is answered by one acknowledged fill of its key at its own intended time. The samples
/// file holds that pair for each key once, and the log took one record for each fill. The certified end passed the opening
/// head by two blocks or more. Three of the keys count as loaded and were not, so their gets count as misses on a loaded
/// key and the other 57 do not.
#[test]
fn a_fill_span_opens_behind_an_open_log_and_records_each_fill_of_it() {
    let sized = (
        small(200, &[(48, 8_192), (0, 8_076)], RECORD).unwrap(),
        vec![100, 100],
    );
    let rows = gets(130..190, 25_000, 2);
    let play = Play {
        sized: &sized,
        loads: 130,
        population: 133,
        rows: &rows,
        slots: 256,
        pace_ns: Some(60_000_000),
        samples: 1 << 20,
    };
    for opens in [Opens::InFlight, Opens::Unnamed] {
        // A try of the lane can take the mutex at the very turn that the order asks, and a loaded host can hold the watch
        // back over it. The case then plays the span again.
        let reached = (0..10).any(|_| opened(&play, opens));
        assert!(reached, "{opens:?}");
    }
}

/// One run of the case above. It answers whether the span opened in the order that `opens` asks, and holds the count of
/// the span's Publishes to that order where it did.
fn opened(play: &Play<'_>, opens: Opens) -> bool {
    let (mut namings, mut named, mut age) = (Vec::new(), None, None);
    let (mut flown, mut log_us) = (BTreeMap::new(), None);
    let (mut records, mut ended) = (Vec::new(), Vec::new());
    let (mut free, mut unread) = (false, false);
    let left = played(play, &mut |(turn, at_us), _, span| {
        if !turn.behind {
            return span();
        }
        let checkpoint = turn.checkpoint();
        let naming = checkpoint != std::mem::replace(&mut named, checkpoint);
        if naming {
            namings.push((at_us, checkpoint.unwrap().capture));
        }
        let next = checkpoint.map_or(1, |named| named.capture + 1);
        let answer = turn.storage.capture_side_len(next).map(drop);
        let last = std::mem::replace(&mut age, turn.view_age_us);
        let fell = (age.zip(last)).is_some_and(|(age_us, last_us)| age_us < last_us);
        if fell && answer == Ok(()) {
            flown.insert(next, at_us);
        }
        if answer == Err(CaptureError::Idle) {
            ended.push(at_us);
        }
        let log = turn
            .storage
            .with_suffix(|log| (log.is_open(), log.next_seq()));
        if let Ok((true, seq)) = log {
            log_us.get_or_insert(at_us);
            records.push(seq);
        }
        let asked = match opens {
            Opens::InFlight => Ok(()),
            Opens::Unnamed => Err(CaptureError::Idle),
        };
        unread |= naming || fell;
        // The span reads each view in the turn that adopts it, and a naming with it, and takes no call between two of them, so
        // its sample keeps its tries. A step of the log can hold the mutex at this instant, and the span then reads the view
        // in a later turn. It has to read each naming, since it owes the duties the next pass there, and it credits a view to
        // the turn that it reads it in. So it is let go at none of these.
        if unread && !free {
            let over = turn.storage.with_suffix(|_| span());
            unread = over.is_err();
            return over.unwrap_or(false);
        }
        free = free || (namings.len() >= 2 && answer == asked);
        free && span()
    });
    let span = &left.span;
    let Some(opened_us) = span.opened_us else {
        panic!("{opens:?}, free {free}: {namings:?}, the log {log_us:?}, {span:?}");
    };
    let flight = span.span.flight.as_ref().unwrap();
    let inside = |at_us: u64| at_us > opened_us && at_us <= opened_us + flight.length_us;
    let inside: Vec<u32> = (namings.iter().filter(|(at_us, _)| inside(*at_us)))
        .map(|(_, capture)| *capture)
        .collect();
    let behind = |capture: &u32| flown.get(capture).is_some_and(|at_us| *at_us > opened_us);
    let ahead = ended.contains(&opened_us);
    let reached = match opens {
        Opens::InFlight => inside.first().is_some_and(behind),
        Opens::Unnamed => ahead && !inside.is_empty(),
    };
    if reached {
        let held = (inside.len() - usize::from(ahead)) as u64;
        assert_eq!(flight.adopted, held, "{opens:?}: {inside:?} {span:?}");
    }
    assert!(opened_us >= namings[1].0 && opened_us >= log_us.unwrap());
    let counts = &span.span.counts;
    assert_eq!((counts.completed, counts.hits), (120, 0), "{span:?}");
    assert_eq!((counts.fills_refused, counts.fills_failed), (0, 0));
    assert_eq!(span.loaded, 3);
    let samples = span.opening.sample().zip(span.closing.sample());
    let (opening, closing) = samples.unwrap();
    let moved = closing.since(&opening);
    assert!((2..=60).contains(&moved.head), "{span:?}");
    assert!(closing.recorded.certified >= opening.head + 2, "{span:?}");
    assert_eq!(records.last().unwrap() - records[0], 60, "a record a fill");
    let lines = left.samples.text().lines();
    let mut sampled: Vec<String> = (lines.filter(|line| line.starts_with('[')))
        .map(|line| {
            let row: Value = serde_json::from_str(line).unwrap();
            json!([row[0], row[3], row[4], row[5], row[6]]).to_string()
        })
        .collect();
    let asked = play.rows.iter().flat_map(|row| {
        let (key, body) = (
            row.request.key,
            play.sized.0.classes[row.request.class].body,
        );
        let at_us = opened_us + row.offset_us.unwrap();
        [("get", "miss"), ("fill", "acked")]
            .map(|(op, end)| json!([at_us, op, key, body, end]).to_string())
    });
    let mut asked: Vec<String> = asked.collect();
    sampled.sort();
    asked.sort();
    assert_eq!(sampled, asked);
    // A pass of the case lasts a few view periods, so the gaps take more than a twentieth of the span.
    assert_eq!(span.withheld(), Some("share"));
    reached
}

/// A span whose samples file refuses a row at its bound counts no loaded key's miss that the file does not hold. Eight gets
/// of loaded keys are due at once and all miss, and the file has room for a few of their rows. The refusal cuts the span,
/// and `RECORD` states as many such misses as the file has rows of them.
#[test]
fn a_loaded_key_s_miss_that_the_samples_file_refuses_is_not_counted() {
    let (sized, rows) = (mixed(80), gets(0..8, 0, 4));
    let play = Play {
        sized: &sized,
        loads: 0,
        population: 8,
        rows: &rows,
        slots: 1_024,
        pace_ns: None,
        samples: 600,
    };
    let left = played(&play, &mut |_, _, span| span());
    let cut = left.span.span.cut.as_ref().unwrap();
    assert_eq!(cut.what, "samples: the file would pass 600 bytes");
    let text = left.samples.text();
    let held = text.lines().filter(|line| line.ends_with("\"miss\"]"));
    let held = held.count() as u64;
    assert!((1..8).contains(&held), "{text}");
    assert_eq!(left.span.loaded, held, "{text}");
    let stated = left.span.json("io2", None, None);
    assert_eq!(stated["loaded_missed"], held);
}

/// A sample that finds the capture mutex held at its turn and at 1,024 later ones is left unread, and the span is held back
/// by the gate: at the opening the span sends no request, and at the close its fills stand acknowledged. A span that never
/// opened states no share, no owner's report ahead of an opening and no movement of the log, though the hit span ahead of
/// it handed over the passes of its own share.
#[test]
fn a_sample_held_to_its_bound_holds_the_span_back_and_an_unopened_span_states_no_flight() {
    let (sized, rows) = (mixed(80), gets(0..20, 5_000, 4));
    let play = Play {
        sized: &sized,
        loads: 0,
        population: 0,
        rows: &rows,
        slots: 1_024,
        pace_ns: None,
        samples: 1 << 20,
    };
    let held = |ahead: bool| {
        let mut plays = ahead;
        played(&play, &mut |(turn, _), _, span| {
            plays |= turn.client.borrow().in_flight() > 0;
            match plays {
                // A step of the log can hold the mutex at this instant. The span then takes no call in it.
                true => turn.storage.with_suffix(|_| span()).unwrap_or(false),
                false => span(),
            }
        })
        .span
    };
    let unread = Some(Err(CaptureError::Unavailable));
    let (opening, closing) = (held(true), held(false));
    let sampled = (opening.opening.ended, opening.opening.held);
    assert_eq!(sampled, (unread, 1_025));
    let sent = (opening.span.counts.completed, opening.opened_us);
    assert_eq!(sent, (0, None));
    let sampled = (closing.closing.ended, closing.closing.held);
    assert_eq!(sampled, (unread, 1_025));
    assert_eq!(closing.span.counts.completed, 40);
    for span in [&opening, &closing] {
        assert_eq!(span.span.cut, None);
        let stated = span.json("io2", None, None);
        let told = [&stated["withheld"], &stated["why"], &stated["log"]["gate"]];
        assert_eq!(json!(told), json!(["log", "unread", "unread"]), "{span:?}");
    }
    assert!(closing.span.flight.is_ok(), "{closing:?}");
    unopened(&opening);
}

/// Holds `span`, which never opened, to a member of `RECORD` with no figure of a span.
fn unopened(span: &Filled) {
    let stated = span.json("io2", None, None);
    let told = [&stated["flight"], &stated["reported"]["opening"]];
    assert_eq!(json!(told), json!([null, null]), "{span:?}");
    let log = [&stated["log"]["moved"], &stated["log"]["opened_us"]];
    assert_eq!(json!(log), json!([null, null]), "{span:?}");
    assert_eq!(stated["completed"], 0);
}

/// A span opens over no log but the one of its own tenure that stands open at that instant, though two captures follow one
/// another. The case puts each other log in the storage's place from the second capture on:
///
/// - One that never opened. The duties can read their open as done over such a log, where the store refused its
///   reservation.
/// - The tenure's own behind its close, which keeps the tenure's session.
/// - An open one of another session.
///
/// The span then waits on, sends no request and ends as a cut that states no figure of a span. So does one that the hit
/// span hands over to and no further turn reaches.
#[test]
fn a_span_opens_over_no_log_but_the_open_one_of_its_tenure() {
    let (sized, rows) = (mixed(80), gets(0..20, 5_000, 4));
    let play = Play {
        sized: &sized,
        loads: 0,
        population: 0,
        rows: &rows,
        slots: 1_024,
        pace_ns: None,
        samples: 1 << 20,
    };
    let layout = Plan::new(&sized.0, &sized.1, 160, 1_024).unwrap().layout;
    let another = |log: &mut SuffixLog| {
        let suffix = Suffix {
            session: log.recorded().session + 1,
            ..sample((100, 100, 100, 164)).recorded
        };
        *log = SuffixLog::default();
        let shard = Shard::new(1).unwrap();
        let limits = (BOUNDS.limits, &layout);
        assert!(log.open((Crc32c::detect(), shard), limits, suffix, 0));
    };
    let places: [&dyn Fn(&mut SuffixLog); 3] = [
        &|log| *log = SuffixLog::default(),
        &SuffixLog::close,
        &another,
    ];
    for (nth, place) in places.into_iter().enumerate() {
        let mut turns = 0;
        let span = played(&play, &mut |(turn, _), _, span| {
            if turns > 0 || turn.checkpoint().is_some_and(|named| named.capture >= 2) {
                turns += 1;
                let placed = match turns {
                    1 => turn.storage.with_suffix(place).is_ok(),
                    _ => true,
                };
                turns = if placed { turns } else { 0 };
                return placed && span() || turns > 200;
            }
            span()
        })
        .span;
        let cut = span.span.cut.as_ref().map(|cut| cut.what.as_str());
        let waits = Some("the tenure ended while the fill span Waits");
        assert_eq!((cut, span.withheld()), (waits, Some("cut")), "log {nth}");
        unopened(&span);
    }
    let header = Header {
        kind: "io2".to_owned(),
        seed: SEED,
        workload_sha256: "0".repeat(64),
    };
    let filling = Filling {
        rows: &rows,
        population: 0,
        objects: Objects {
            seed: SEED,
            classes: &sized.0.classes,
        },
        flights: 8,
    };
    let mut stopped = FillSpan::new(filling, (&header, "a-run", 1 << 20)).unwrap();
    stopped.behind(handed(), spanned().load);
    unopened(&stopped.left().span);
}

/// Where the case that holds a start back stands: no capture is held yet, the store holds the Publish of one that no view
/// has named, a view has named it, a further view has shown no start at this instant, or the case closed its span there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Holds {
    Waits,
    Stored,
    Named,
    Viewed(u64),
    Closed,
}

/// A record view behind a naming is no sign that the next pass started, where the store refuses a step of the log. From
/// the Publish of a capture on a thread of the case writes the shard record over and over through a client of its own, so
/// a step that the duties sent over an older read is refused. The case also gives the log blocks to certify, so the duties
/// owe a step by need. A refused step drops the duties' read. The next view brings it back, and the next step goes out in
/// that view's own turn, ahead of the start.
///
/// The case reads the passes itself, beside the span, in the same turns. It opens a span of its own at the naming, and
/// closes it 10 ms behind the next view or later, at a turn in which the storage still shows no start. So no pass stood in
/// flight for any of that time, and the count gives the whole of it. A count that the view ends is 10 ms short or more.
///
/// The capture is one whose Publish reached the store two of the policy's ceilings or more behind the naming ahead of it.
/// So the view behind its own naming stands more than a ceiling behind the start of its pass, and a count that takes that
/// for the next start ends there as well.
#[test]
fn a_view_ahead_of_a_start_that_refused_steps_hold_back_ends_no_gap() {
    let sized = (small(400, &[(0, 8_076)], RECORD).unwrap(), vec![400]);
    let mut rows = gets(0..1_500, 2_000, 1);
    rows.iter_mut().for_each(|row| row.request.key %= 150);
    let play = Play {
        sized: &sized,
        loads: 0,
        population: 0,
        rows: &rows,
        slots: 64,
        pace_ns: Some(60_000_000),
        samples: 1 << 20,
    };
    // A step can reach the store ahead of the thread's write, and the pass then starts behind it.
    let held = (0..5).find_map(|_| held_back(&play));
    let flight = held.expect("no start was held back behind a view");
    let idle = flight.idle.unwrap();
    assert_eq!(idle.total_us, flight.length_us, "{flight:?}");
}

/// One run of the case above: the flight of its own span, where one was held open from a naming to a turn behind the next
/// view with no pass started.
fn held_back(play: &Play<'_>) -> Option<Flight> {
    let (mut clients, mut named, mut age, mut plays) = (None, None, None, 0);
    let (mut passes, mut stands) = (Passes::default(), Holds::Waits);
    let writes = Arc::new((AtomicBool::new(false), AtomicBool::new(false)));
    let (mut named_us, mut flight) = (None, None);
    played(play, &mut |(turn, at_us), lock, span| {
        plays += u32::from(turn.client.borrow().in_flight() > 0);
        let over = span();
        if !turn.behind {
            return over;
        }
        let (reader, key, _) = clients.get_or_insert_with(|| {
            let (reader, (shard, ..)) = crate::soak::gated_client(lock).unwrap();
            let (mut writer, _) = crate::soak::gated_client(lock).unwrap();
            let (key, writes) = (Key::Shard(shard), Arc::clone(&writes));
            let written = std::thread::spawn(move || {
                while !writes.1.load(Ordering::Acquire) {
                    match writes.0.load(Ordering::Acquire) {
                        true => drop(writer.read::<ShardRecord>(key).map(|read| {
                            let same = *read.value();
                            writer.replace(&read, same)
                        })),
                        false => std::thread::sleep(Duration::from_micros(50)),
                    }
                }
            });
            (reader, key, written)
        });
        passes.turn(at_us, turn);
        passes.awaited(turn.storage);
        let next = turn.checkpoint().map_or(1, |named| named.capture + 1);
        let answer = turn.storage.capture_side_len(next).map(drop);
        let last = std::mem::replace(&mut age, turn.view_age_us);
        let fell = (age.zip(last)).is_some_and(|(age_us, last_us)| age_us < last_us);
        let naming = named.replace(next) != Some(next);
        if naming {
            named_us = Some(at_us);
        }
        let long = named_us.is_some_and(|named_us| at_us >= named_us + 2 * TIME_CEILING_NS / 1_000);
        let stored = match stands {
            Holds::Waits if plays > 50 && long => {
                let read = reader.read::<ShardRecord>(*key).unwrap();
                read.value().checkpoint.map(|named| named.capture)
            }
            _ => None,
        };
        stands = match (stands, answer) {
            (Holds::Waits, _) if stored == Some(next) => Holds::Stored,
            (Holds::Stored, _) if naming => {
                passes.open(Requests::Fills).unwrap();
                Holds::Named
            }
            (Holds::Named, Err(CaptureError::Superseded)) if fell => Holds::Viewed(at_us),
            (Holds::Viewed(view_us), Err(CaptureError::Superseded))
                if at_us >= view_us + 10_000 =>
            {
                passes.close();
                Holds::Closed
            }
            (Holds::Named | Holds::Viewed(_), Ok(()) | Err(CaptureError::Idle)) => Holds::Waits,
            (stands, _) => stands,
        };
        let holds = !matches!(stands, Holds::Waits | Holds::Closed);
        writes.0.store(holds, Ordering::Release);
        if holds {
            // The log refuses a block past its queue or its bounds, and has enough of them then.
            let _ = turn.storage.probe_append(boot_ticks().unwrap());
            let _ = turn.storage.with_suffix(|log| log.seal_cut());
        }
        if stands == Holds::Closed && naming {
            flight = passes.flight().ok();
            return true;
        }
        over
    });
    writes.1.store(true, Ordering::Release);
    clients.unwrap().2.join().unwrap();
    flight
}
