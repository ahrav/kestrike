//! The hit span over the simulated rig: a span that prints its row over passes that follow one another, the spans that
//! print none, and the poll of the helpers' pools.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::super::cell::ops::{Op, Request};
use super::super::cell::owner::{CellRig, Shape};
use super::super::cell::sim::Sim;
use super::super::cell::tape::Header;
use super::super::cell::timed::Row;
use super::client::Objects;
use super::client_tests::{SEED, mixed, now_us, request};
use super::hit::{HitSpan, Left, Played};
use super::sizing::{Plan, RECORD};
use super::sizing_tests::small;
use super::span::hits;
use super::tenure::tenure;
use super::tenure_tests::doubled;
use crate::bind::authority_tests::{owner_records, owner_setup};
use crate::host::Exit;
use crate::storage::WAIT_RECOVERY;
use crate::storage::owner_fixture::TestPlatform;

/// The keys of the cases. Their checkpoint takes five units, so four paced intervals lie between its unit writes.
const KEYS: u64 = 130;
/// The digest and a seed of the kind's sealed workload, under which the judge of the kind reads a samples file.
const WORKLOAD: &str = "3e0ea657b22e06a1acef3dba3c7cffe842613e7cb79b4d1386f500da88e60e37";
/// The bound of a case's tenure, from its first turn on.
const PATIENCE: Duration = Duration::from_secs(90);

/// A get for each of `keys` in turn, the first at the span's opening and each `every_us` behind the last.
fn gets(every_us: u64, keys: impl Iterator<Item = u64>) -> Vec<Row> {
    let row = |(nth, key)| Row {
        offset_us: Some(nth * every_us),
        request: request(Op::Get, key),
    };
    (0..).zip(keys).map(row).collect()
}

/// What a case sets of its run.
struct Run {
    /// The milliseconds between two unit writes of a pass, and none for the plan's own pace.
    pace_ms: Option<u64>,
    /// The plan's word that it times a span.
    timed: bool,
    /// The most requests that stand at once.
    flights: usize,
}

const RUN: Run = Run {
    pace_ms: None,
    timed: true,
    flights: 8,
};

/// What a run left, with the instants at which the owner's report named another capture, and the ones of the watch's
/// second call in each serving turn, the call behind the duties' turn.
struct Ran {
    left: Left,
    namings: Vec<u64>,
    turns: Vec<u64>,
}

/// Loads the keys of `shape` and plays `rows` as a hit span over one tenure of the simulated rig. The tenure ends clean
/// behind the span.
fn played(
    (shape, residents): &(Shape, Vec<u64>),
    rows: &[Row],
    Run {
        pace_ms,
        timed,
        flights,
    }: Run,
) -> Ran {
    let mut plan = Plan::new(shape, residents, 2 * shape.keys, 128).unwrap();
    plan.timed = timed;
    if let Some(pace_ms) = pace_ms {
        plan.paced_unit_ns = pace_ms * 1_000_000;
    }
    let load: Vec<Row> = (0..shape.keys)
        .map(|key| Row {
            offset_us: None,
            request: Request {
                class: key as usize % shape.classes.len(),
                ..request(Op::Fill, key)
            },
        })
        .collect();
    let played = Played {
        load: &load,
        hits: rows,
        objects: Objects {
            seed: SEED,
            classes: &shape.classes,
        },
        flights,
    };
    let header = Header {
        kind: "io2".to_owned(),
        seed: SEED,
        workload_sha256: WORKLOAD.to_owned(),
    };
    let mut span = HitSpan::new(played, (&header, "a-run", 1 << 20)).unwrap();
    let setup = owner_setup();
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, shape);
    let (mut namings, mut named) = (Vec::new(), None);
    let (mut turns, mut behind) = (Vec::new(), false);
    let (stop, mut first) = (AtomicBool::new(false), None);
    let records = owner_records(&setup);
    let ended = tenure(&mut rig, &doubled(), (&plan, records), &stop, &mut |turn| {
        let since = first.get_or_insert_with(Instant::now);
        assert_eq!(turn.behind, std::mem::replace(&mut behind, !turn.behind));
        if turn.behind {
            turns.push(now_us());
        }
        let checkpoint = turn.checkpoint();
        if checkpoint != std::mem::replace(&mut named, checkpoint) {
            namings.push(now_us());
        }
        let over = span.turn(turn, &mut || Some(now_us()));
        stop.store(over || since.elapsed() > PATIENCE, Ordering::Release);
    });
    assert_eq!(ended, Ok(Exit::Stopped));
    assert_eq!((rig.stops, rig.contained, rig.attached()), (1, 0, false));
    Ran {
        left: span.left(),
        namings,
        turns,
    }
}

/// The rows of one phase of a samples file, each as its seven values. The file holds the five phases that the judge asks
/// for, in its order.
fn phase(text: &str, name: &str) -> Vec<serde_json::Value> {
    let mut phases: Vec<(String, Vec<serde_json::Value>)> = Vec::new();
    for line in text.lines().skip(1) {
        let line: serde_json::Value = serde_json::from_str(line).unwrap();
        match (line.as_array(), line.get("begin_us")) {
            (Some(_), _) => phases.last_mut().unwrap().1.push(line),
            (None, Some(_)) => phases.push((line["phase"].as_str().unwrap().to_owned(), vec![])),
            (None, None) => assert_eq!(line["phase"], phases.last().unwrap().0.as_str()),
        }
    }
    let names: Vec<&str> = phases.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["load", "steady", "saturation", "restart", "refill"]);
    let at = names.iter().position(|held| *held == name).unwrap();
    phases.swap_remove(at).1
}

/// A stand-in for the judge's run over a samples file: its line of the 99th percentile of a hit, the nearest rank of the
/// time from a hit's intended instant to its end, with that figure for its interval's ends too.
fn judged(text: &str) -> String {
    let at = |row: &serde_json::Value, nth: usize| row[nth].as_u64().unwrap();
    let hits = phase(text, "steady")
        .into_iter()
        .filter(|row| row[6] == "hit");
    let mut times: Vec<u64> = hits.map(|row| at(&row, 2) - at(&row, 0)).collect();
    times.sort_unstable();
    let nth = (times.len() * 99).div_ceil(100);
    let value = format!("{}.{:03}", times[nth - 1] / 1_000, times[nth - 1] % 1_000);
    format!(
        "MEASURE {{\"target\": \"io2.hit-latency-p99\", \"value\": {value}, \"low\": {value}, \"high\": {value}}}"
    )
}

/// Over passes that follow one another a span of 11 s prints the hit row. A pass of the case lasts 5 s, 50 times the gap
/// that the bound counts between two. While the span plays, the owner's report names two new checkpoints of the tenure
/// or more, each by a Publish that the tenure's lane ran. The printed line holds the judge's figure under the row's own
/// id, and the one beside it the bound, the adoptions and the counts.
///
/// Each row of the span hits. Its sample holds the tape's time, counted from the opening, and ends inside the phase. The
/// storage's answers show a pass in flight for more than the bound says, and not for the whole span, which holds two gaps
/// at least. The bound stands under 97 percent, since it counts four gaps of 100 ms or more.
///
/// The tenure calls the watch twice in each serving turn, first ahead of the duties' turn and then behind it, and the
/// span asks the storage for the pass in the second call alone: inside the span it asked no more often than there were
/// serving turns.
#[test]
fn a_span_over_passes_back_to_back_prints_the_hit_row_with_its_bound_and_its_counts() {
    let tape = gets(20_000, (0..550).map(|nth| nth * 37 % (KEYS + 20)));
    let rows = hits(&tape, KEYS).unwrap();
    let run = Run {
        pace_ms: Some(1_250),
        ..RUN
    };
    let Ran { left, turns, .. } = played(&mixed(KEYS), &rows, run);
    let (span, text) = (&left.span, left.samples.text());
    println!("{:?}, {} passes used", span.flight, left.used);
    assert_eq!(span.withheld(), None, "{span:?}");
    let [row, beside] = span.lines("io2", &[judged(text)]).unwrap();
    println!("{row}\n{beside}");
    let flight = span.flight.as_ref().unwrap();
    assert_eq!(row, judged(text).replace("p99", "p99-duties-capture"));
    assert!(flight.adopted >= 2, "{flight:?}");
    let ((percent, seen), shown) = (flight.percents(), flight.shown.unwrap());
    let (seen, kept) = (seen.unwrap(), flight.gaps_kept().unwrap());
    let (adopted, abandoned) = (flight.adopted, flight.abandoned);
    assert_eq!(
        beside,
        format!(
            "SPAN {{\"target\": \"io2.hit-latency-p99-duties-capture\", \"in_flight_percent\": {percent}, \"seen_percent\": {seen}, \"gaps_kept\": {kept}, \"adopted\": {adopted}, \"captures_refused\": 0, \"captures_abandoned\": {abandoned}, \"requests_refused\": 0, \"requests_failed\": 0}}"
        )
    );
    let percent: f64 = percent.parse().unwrap();
    assert!((95.0..97.0).contains(&percent), "{percent}");
    let seen_us = shown.flown_us;
    assert!(
        seen_us > flight.in_flight_us() && seen_us < flight.length_us,
        "{flight:?}"
    );
    assert!(!left.waits);
    let sampled = phase(text, "steady");
    let count = rows.len() as u64;
    assert_eq!((span.counts.completed, span.counts.hits), (count, count));
    let mut intended: Vec<u64> = sampled.iter().map(|row| row[0].as_u64().unwrap()).collect();
    intended.sort_unstable();
    let begin_us = intended[0] - rows[0].offset_us.unwrap();
    let tape: Vec<u64> = rows
        .iter()
        .map(|row| begin_us + row.offset_us.unwrap())
        .collect();
    assert_eq!(intended, tape);
    let end_us = begin_us + flight.length_us;
    let inside = turns.iter().filter(|&&at| at >= begin_us && at <= end_us);
    let inside = inside.count() as u64;
    assert!(shown.asked <= inside + 1, "{} of {inside}", shown.asked);
}

/// A span of a second prints no line, each time for another cause, and its end keeps the counts:
///
/// - Under the plan's own pace a pass ends in about a millisecond and the next one waits for the report, so the bound
///   reads under 95 percent.
/// - A get that names another version of its key ends as other bytes, which counts as failed.
/// - A get of a key that the load did not fill misses. It cuts the span there, with no fill sent.
/// - Over the tenure of a plan that times no span the helpers' pools wait for a running job at a poll, so none opens.
#[test]
fn a_span_under_the_share_or_with_a_request_that_did_not_hit_prints_no_line() {
    let tape = || gets(10_000, (0..100).map(|nth| nth % KEYS));
    let mut other = tape();
    other[40].request.version = 2;
    let mut absent = tape();
    absent[60].request.key = KEYS;
    let missed = "steady: the get of key 130 missed, and the hit span sends no fill";
    let waits = "steady: a helpers' pool waits for its running job";
    for (rows, timed, word, ends, cut) in [
        (tape(), true, "share", (100, 100, 0), None),
        (other, true, "requests", (100, 99, 1), None),
        (absent, true, "cut", (61, 60, 0), Some(missed)),
        (tape(), false, "cut", (0, 0, 0), Some(waits)),
    ] {
        let left = played(&mixed(KEYS), &rows, Run { timed, ..RUN }).left;
        let (span, counts) = (&left.span, &left.span.counts);
        let line = judged_line();
        assert_eq!(span.lines("io2", &[line]).map(drop), Err(word), "{span:?}");
        let ended = (counts.completed, counts.hits, counts.failed);
        assert_eq!(ended, ends, "{span:?}");
        let fills = (counts.fills_refused, counts.fills_failed);
        assert_eq!(fills, (0, 0), "{span:?}");
        let why = span.cut.as_ref().map(|cut| cut.what.as_str());
        assert_eq!((why, left.waits), (cut, !timed), "{span:?}");
    }
}

/// The instant that the line `edge` of the phase `name` states in a samples file.
fn edge(text: &str, name: &str, edge: &str) -> u64 {
    let lines = text.lines().map(serde_json::from_str::<serde_json::Value>);
    let edges = lines
        .map_while(Result::ok)
        .filter(|line| line["phase"] == name);
    edges.filter_map(|line| line[edge].as_u64()).next().unwrap()
}

/// A span opens behind the load's last fill, though the report named captures that would take a span while the load ran.
/// The load of 3,000 keys, one at a time, lasts longer than two passes at the plan's own pace. A span that opened at the
/// second naming would send none of the fills that are left, and its gets of the last keys would miss.
#[test]
fn a_span_opens_behind_the_load_s_last_fill_though_passes_were_named_ahead_of_it() {
    const LOADED: u64 = 3_000;
    let shape = Shape {
        bytes: 128 << 20,
        ..small(LOADED, &[(0, 8_076)], RECORD).unwrap()
    };
    let sized = (shape, vec![LOADED]);
    let mut rows = gets(1_000, (0..300).map(|nth| LOADED - 1 - nth));
    rows.iter_mut().for_each(|row| row.request.class = 0);
    let one = Run { flights: 1, ..RUN };
    let Ran { left, namings, .. } = played(&sized, &rows, one);
    let text = left.samples.text();
    let loaded_us = edge(text, "load", "end_us");
    let ahead = namings.iter().filter(|&&at_us| at_us < loaded_us).count();
    println!("{ahead} namings ahead of the load's end");
    assert!(ahead >= 2, "{ahead} namings ahead of the load's end");
    assert!(edge(text, "steady", "begin_us") >= loaded_us);
    // The owner refuses each fill between its first Publish and the opening of its log, and the load sends it again.
    assert!(left.load_refused > 0);
    let counts = left.span.counts;
    assert_eq!(
        (left.span.cut, counts.completed, counts.hits),
        (None, 300, 300)
    );
}

/// A line of the judge for a span that it did not read.
fn judged_line() -> String {
    r#"MEASURE {"target": "io2.hit-latency-p99", "value": 1.000, "low": 1.000, "high": 1.000}"#
        .to_owned()
}

/// Restores the poll of the thread's helpers' pools at its drop, also where its case fails.
struct Restored(bool);

impl Drop for Restored {
    fn drop(&mut self) {
        WAIT_RECOVERY.set(self.0);
    }
}

/// The tenure of a plan that times a span has its helpers' pools polled as a shipped build polls them, and one of another
/// plan as a test build does. Each watched turn reads the switch so, and the thread reads what it read before once the
/// tenure ends. A timed tenure whose thread comes to wait at a poll again ends as a fault at its next turn.
#[test]
fn a_timed_tenure_polls_its_helpers_as_a_shipped_build_does_and_refuses_a_thread_that_waits() {
    let _restored = Restored(WAIT_RECOVERY.get());
    let (shape, residents) = mixed(24);
    let mut plan = Plan::new(&shape, &residents, 24, 8).unwrap();
    let arena = shape.arena(TestPlatform::heap(4096));
    let run = |plan: &Plan, waits: Option<bool>| {
        let setup = owner_setup();
        let mut rig = Sim::shaped(&arena, &shape);
        let (stop, read) = (AtomicBool::new(false), Cell::new((0, None)));
        let records = owner_records(&setup);
        let ended = tenure(&mut rig, &doubled(), (plan, records), &stop, &mut |_| {
            let (turns, _) = read.get();
            read.set((turns + 1, Some(WAIT_RECOVERY.get())));
            waits.into_iter().for_each(|waits| WAIT_RECOVERY.set(waits));
            stop.store(turns == 9, Ordering::Release);
        });
        assert_eq!((rig.stops, rig.contained, rig.attached()), (1, 0, false));
        (ended, read.get(), WAIT_RECOVERY.get())
    };
    for before in [true, false] {
        WAIT_RECOVERY.set(before);
        plan.timed = false;
        assert_eq!(
            run(&plan, None),
            (Ok(Exit::Stopped), (10, Some(before)), before)
        );
        plan.timed = true;
        assert_eq!(
            run(&plan, None),
            (Ok(Exit::Stopped), (10, Some(false)), before)
        );
        let waits = "the thread's helpers' pools wait for a running job at a poll".to_owned();
        assert_eq!(
            run(&plan, Some(true)),
            (Ok(Exit::Fault(waits)), (1, Some(false)), before)
        );
    }
}
