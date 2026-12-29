//! The hit span over the simulated rig: a span that prints its row over passes that follow one another, the spans that
//! print none, and the poll of the helpers' pools.

use std::cell::Cell;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::json;

use super::super::cell::merge::parts;
use super::super::cell::ops::{Op, Request};
use super::super::cell::owner::{CellRig, Shape};
use super::super::cell::samples::header_line;
use super::super::cell::sim::Sim;
use super::super::cell::tape::Header;
use super::super::cell::timed::Row;
use super::super::gated::owner::boot_ticks;
use super::client::Objects;
use super::client_tests::{SEED, mixed, request};
use super::hit::{HitSpan, Left, Played};
use super::host_form;
use super::passes::Passes;
use super::sizing::{Plan, RECORD};
use super::sizing_tests::small;
use super::span::hits;
use super::tenure::{TICKS, tenure};
use super::tenure_tests::doubled;
use crate::bind::authority_tests::{owner_records, owner_setup};
use crate::host::Exit;
use crate::net::owner_tests::OWNER;
use crate::storage::WAIT_RECOVERY;
use crate::storage::owner_fixture::TestPlatform;

/// The keys of the cases. Their checkpoint takes five units, so four paced intervals lie between its unit writes.
const KEYS: u64 = 130;
/// The digest and a seed of the kind's sealed workload, under which the judge of the kind reads a samples file.
const WORKLOAD: &str = "3e0ea657b22e06a1acef3dba3c7cffe842613e7cb79b4d1386f500da88e60e37";
/// The bound of a case's tenure on the host's clock, from its first turn on.
const PATIENCE: Duration = Duration::from_secs(90);

/// The most that one reading of a case's clock moves it on.
const STEP_NS: u64 = 1_000_000;

thread_local! {
    /// The boot clock at the last reading of [`unstalled`], and what that reading gave.
    static READ: Cell<Option<(u64, u64)>> = const { Cell::new(None) };
    /// Whether the first naming that a case's watch reads turns the thread's waiting poll off.
    static CLEARS: Cell<bool> = const { Cell::new(false) };
}

/// The boot clock without the stalls of the owner's thread: a reading moves on by the time since the last one, and by
/// [`STEP_NS`] at most. So a thread that a busy host takes off its processor adds no late turn to a span, and the clock
/// never runs ahead of the lane and the helpers, which run beside it.
fn unstalled() -> Option<u64> {
    let boot = boot_ticks()?;
    let (last, at) = READ.get().unwrap_or((boot, boot));
    let at = at + (boot - last).min(STEP_NS);
    READ.set(Some((boot, at)));
    Some(at)
}

fn now_us() -> u64 {
    unstalled().unwrap() / 1_000
}

/// Has the thread's tenures read [`unstalled`] for as long as it lives.
struct Unstalled;

impl Unstalled {
    fn held() -> Self {
        TICKS.set(unstalled);
        Self
    }
}

impl Drop for Unstalled {
    fn drop(&mut self) {
        TICKS.set(boot_ticks);
    }
}

/// A get for each of `keys` in turn, the first at the span's opening and each `every_us` behind the last.
fn gets(every_us: u64, keys: impl Iterator<Item = u64>) -> Vec<Row> {
    let row = |(nth, key)| Row {
        offset_us: Some(nth * every_us),
        request: request(Op::Get, key),
    };
    (0..).zip(keys).map(row).collect()
}

/// The header of a case's samples file.
fn header() -> Header {
    Header {
        kind: "io2".to_owned(),
        seed: SEED,
        workload_sha256: WORKLOAD.to_owned(),
    }
}

/// What a case sets of its run.
pub(super) struct Run {
    /// The milliseconds between two unit writes of a pass, and none for the plan's own pace.
    pub(super) pace_ms: Option<u64>,
    /// The plan's word that it times a span.
    pub(super) timed: bool,
    /// The most requests that stand at once.
    pub(super) flights: usize,
    /// The small puts that the owner admits at once, and none where it counts each put as a large one.
    pub(super) small_puts: u32,
    /// The time on the case's clock from the tenure's first turn at which it is stopped, whatever the span does.
    pub(super) patience: Duration,
    /// Whether the case's watch asks for the passes in its first call, ahead of the span.
    pub(super) early: bool,
}

pub(super) const RUN: Run = Run {
    pace_ms: None,
    timed: true,
    flights: 8,
    small_puts: 0,
    patience: PATIENCE,
    early: false,
};

/// What a run left, with what the case's own watch read beside the span.
pub(super) struct Ran {
    pub(super) left: Left,
    /// Each naming of a capture: its instant, the capture and the duties' counts there.
    namings: Vec<(u64, u32, Counts)>,
    /// The instants of the watch's second call in each serving turn, the call behind the duties' turn.
    turns: Vec<u64>,
    /// The readings that the span took in the calls ahead of the duties' turn.
    ahead: HashSet<u64>,
    /// The duties' counts at the last turn.
    counts: Counts,
}

/// The duties' counts of refused and abandoned captures.
type Counts = (Option<u64>, Option<u64>);

/// Loads the keys of `shape` and plays `rows` as a hit span over one tenure of the simulated rig. The tenure ends clean
/// behind the span.
pub(super) fn played(
    (shape, residents): &(Shape, Vec<u64>),
    rows: &[Row],
    Run {
        pace_ms,
        timed,
        flights,
        small_puts,
        patience,
        early,
    }: Run,
) -> Ran {
    let mut plan = Plan::new(shape, residents, 2 * shape.keys, 128).unwrap();
    plan.timed = timed;
    plan.small_puts = small_puts;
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
    let mut span = HitSpan::new(played, (&header(), "a-run", 1 << 20)).unwrap();
    let setup = owner_setup();
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, shape);
    let (mut namings, mut named) = (Vec::new(), None);
    let (mut turns, mut behind) = (Vec::new(), false);
    let (mut ahead, mut counts) = (HashSet::new(), (None, None));
    let mut reported = None;
    let (stop, mut first) = (AtomicBool::new(false), None);
    let records = owner_records(&setup);
    let _clocked = Unstalled::held();
    let ended = tenure(&mut rig, &doubled(), (&plan, records), &stop, &mut |turn| {
        if early {
            turn.passes.set(true);
        }
        let (since, from_us) = first.get_or_insert_with(|| (Instant::now(), now_us()));
        assert_eq!(turn.behind, std::mem::replace(&mut behind, !turn.behind));
        if turn.behind {
            turns.push(now_us());
            counts = (turn.captures.refused, turn.captures.abandoned);
        }
        let checkpoint = turn.checkpoint();
        if checkpoint != std::mem::replace(&mut named, checkpoint) {
            if CLEARS.take() {
                WAIT_RECOVERY.set(false);
            }
            namings.push((now_us(), checkpoint.unwrap().capture, counts));
        }
        let over = span.turn(turn, &mut || {
            let at_us = now_us();
            if !turn.behind {
                ahead.insert(at_us);
            }
            Some(at_us)
        });
        if over {
            reported.get_or_insert_with(|| (turn.reported)());
        }
        let late = u128::from(now_us() - *from_us) > patience.as_micros();
        stop.store(
            over || late || since.elapsed() > PATIENCE,
            Ordering::Release,
        );
    });
    assert_eq!(ended, Ok(Exit::Stopped));
    assert_eq!((rig.stops, rig.contained, rig.attached()), (1, 0, false));
    let left = span.left();
    assert_eq!(left.span.reported[1], reported.unwrap_or_default());
    Ran {
        left,
        namings,
        turns,
        ahead,
        counts,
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
///
/// At both ends of the span the owner's report holds the figures that the form names and no other. The start commit's are
/// null, all of them, and this tree's none. No fill was refused for its class, since none was small to this tree's owner,
/// and the report reads `lends` true.
#[test]
fn a_span_over_passes_back_to_back_prints_the_hit_row_with_its_bound_and_its_counts() {
    let tape = gets(20_000, (0..550).map(|nth| nth * 37 % (KEYS + 20)));
    let rows = hits(&tape, KEYS).unwrap();
    let run = Run {
        pace_ms: Some(1_250),
        ..RUN
    };
    let Ran {
        left,
        turns,
        ahead,
        counts,
        namings,
    } = played(&mixed(KEYS), &rows, run);
    let (span, text) = (&left.span, left.samples.text());
    let read = parts(text, &header_line(&header(), "a-run")).unwrap();
    assert!(read.windows(2).all(|two| two[0].end_us <= two[1].begin_us));
    assert_eq!(left.used, namings.last().unwrap().1);
    println!("{:?}, {} passes used", span.flight, left.used);
    assert_eq!(span.withheld(), None, "{span:?}");
    let [row, beside] = span.lines("io2", &[judged(text)]).unwrap();
    println!("{row}\n{beside}");
    let flight = span.flight.as_ref().unwrap();
    assert_eq!(row, judged(text).replace("p99", "p99-duties-capture"));
    assert!(flight.adopted >= 2, "{flight:?}");
    let ((percent, seen), shown) = (flight.percents(), flight.shown.unwrap());
    let (percent, seen, kept) = (percent.unwrap(), seen.unwrap(), flight.gaps_kept().unwrap());
    let (adopted, (refused, abandoned)) = (flight.adopted, (counts.0.unwrap(), counts.1.unwrap()));
    assert_eq!(
        beside,
        format!(
            "SPAN {{\"target\": \"io2.hit-latency-p99-duties-capture\", \"in_flight_percent\": {percent}, \"seen_percent\": {seen}, \"gaps_kept\": {kept}, \"adopted\": {adopted}, \"captures_refused\": {refused}, \"captures_abandoned\": {abandoned}, \"requests_refused\": 0, \"requests_failed\": 0}}"
        )
    );
    let percent: f64 = percent.parse().unwrap();
    assert!((95.0..97.0).contains(&percent), "{percent}");
    let seen_us = shown.flown_us;
    assert!(
        seen_us > flight.in_flight_us().unwrap() && seen_us < flight.length_us,
        "{flight:?}"
    );
    assert_eq!(left.waits, Some(false));
    let [small_puts, ..] = host_form::classes(&mut { OWNER.put }, 0);
    for figures in &span.reported {
        let names: Vec<&String> = figures.as_object().unwrap().keys().collect();
        assert_eq!(names, host_form::REPORTED);
        assert_eq!(figures["refused_class"], json!(small_puts.map(|_| 0)));
        assert_eq!(figures["lends"], json!(small_puts.map(|_| true)));
        let nulls = names.iter().filter(|name| figures[name.as_str()].is_null());
        assert_eq!(nulls.count(), small_puts.map_or(names.len(), |_| 0));
    }
    let sampled = phase(text, "steady");
    let count = rows.len() as u64;
    assert_eq!((span.counts.completed, span.counts.hits), (count, count));
    let mut intended: Vec<u64> = sampled.iter().map(|row| row[0].as_u64().unwrap()).collect();
    intended.sort_unstable();
    let (begin_us, end_us) = (
        edge(text, "steady", "begin_us"),
        edge(text, "steady", "end_us"),
    );
    assert_eq!(end_us - begin_us, flight.length_us);
    for row in &sampled {
        let at_us = row[2].as_u64().unwrap();
        assert!(ahead.contains(&at_us) && at_us <= end_us, "{row}");
    }
    let tape: Vec<u64> = rows
        .iter()
        .map(|row| begin_us + row.offset_us.unwrap())
        .collect();
    assert_eq!(intended, tape);
    let inside = turns.iter().filter(|&&at| at >= begin_us && at <= end_us);
    let inside = inside.count() as u64;
    assert!(
        (inside - 1..=inside).contains(&shown.asked),
        "{} of {inside}",
        shown.asked
    );
}

/// A span of a second prints no line, each time for another cause, and its end keeps the counts:
///
/// - Under the plan's own pace a pass lasts about a millisecond and the next one waits for the report of it, so no pass
///   stands in flight for most of the span.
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
    for (rows, (timed, flights), word, ends, cut) in [
        (tape(), (true, 8), "witness", (100, 100, 0), None),
        (other, (true, 8), "requests", (100, 99, 1), None),
        (absent, (true, 1), "cut", (61, 60, 0), Some(missed)),
        (tape(), (false, 8), "cut", (0, 0, 0), Some(waits)),
    ] {
        let run = Run {
            timed,
            flights,
            ..RUN
        };
        let left = played(&mixed(KEYS), &rows, run).left;
        let sampled = left.samples.text().lines();
        let sampled = sampled.filter(|line| line.starts_with('['));
        let failed = left.span.counts.hits + left.span.counts.failed;
        assert_eq!(sampled.count() as u64, failed, "{:?}", left.span);
        let (span, counts) = (&left.span, &left.span.counts);
        let line = judged_line();
        assert_eq!(span.lines("io2", &[line]).map(drop), Err(word), "{span:?}");
        let ended = (counts.completed, counts.hits, counts.failed);
        assert_eq!(ended, ends, "{span:?}");
        let fills = (counts.fills_refused, counts.fills_failed);
        assert_eq!(fills, (0, 0), "{span:?}");
        let why = span.cut.as_ref().map(|cut| cut.what.as_str());
        assert_eq!((why, left.waits), (cut, Some(!timed)), "{span:?}");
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

/// The span asks for the passes at the end of the load, so a load of 3,000 keys ends under duties with no policy: no
/// capture is named by then, no fill was refused, and each get of the last keys hits. The tenure ends at its stop, so no
/// publication that the journal owes fell due in the load, which would end it at a bound of the plan. The span opens at
/// the second of the tenure's first two captures.
///
/// A watch that asks in its first call has passes start inside the load, which lasts longer than two of them at the
/// plan's own pace. The span still opens behind the load, and it is void: its record counts those passes and it prints
/// no line.
#[test]
fn a_span_opens_behind_two_captures_that_follow_a_load_under_no_pass() {
    const LOADED: u64 = 3_000;
    let shape = Shape {
        bytes: 128 << 20,
        ..small(LOADED, &[(0, 8_076)], RECORD).unwrap()
    };
    let sized = (shape, vec![LOADED]);
    let mut rows = gets(1_000, (0..300).map(|nth| LOADED - 1 - nth));
    rows.iter_mut().for_each(|row| row.request.class = 0);
    for early in [false, true] {
        let run = Run {
            flights: 1,
            early,
            ..RUN
        };
        let Ran { left, namings, .. } = played(&sized, &rows, run);
        let (span, text) = (&left.span, left.samples.text());
        let loaded_us = edge(text, "load", "end_us");
        let begin_us = edge(text, "steady", "begin_us");
        let ahead = namings.iter().filter(|naming| naming.0 < loaded_us).count();
        let load = span.load.unwrap();
        println!("{load:?}, {ahead} namings ahead of the load's end");
        assert!(begin_us >= loaded_us);
        let counts = &span.counts;
        assert_eq!(
            (counts.completed, counts.hits, &span.cut),
            (300, 300, &None)
        );
        if early {
            assert!(
                ahead >= 2 && load.passes_ahead as usize >= ahead,
                "{load:?}"
            );
            assert_eq!(load.policy_turn, Some(2));
            assert_eq!(span.withheld(), Some("load"));
        } else {
            let captures: Vec<u32> = namings.iter().take(3).map(|naming| naming.1).collect();
            assert_eq!((ahead, load.passes_ahead, captures), (0, 0, vec![1, 2, 3]));
            assert!((namings[1].0..namings[2].0).contains(&begin_us));
            assert!(load.policy_turn > Some(2), "{load:?}");
            assert_eq!(load.fills_refused, 0);
        }
    }
}

/// A tenure that is stopped while the span plays leaves a cut that names the span's stage, no line, and a samples file
/// whose open phase holds a row for each request that the span counts. One that is stopped ahead of the watch's first call
/// leaves a cut too, and states no reading of the poll's switch.
#[test]
fn a_tenure_stopped_while_the_span_plays_leaves_its_cut_and_the_rows_it_took() {
    let run = Run {
        patience: Duration::from_secs(3),
        ..RUN
    };
    let rows = gets(20_000, (0..1_000).map(|nth| nth % KEYS));
    let left = played(&mixed(KEYS), &rows, run).left;
    let cut = left.span.cut.as_ref().map(|cut| cut.what.as_str());
    assert_eq!(cut, Some("the tenure ended while the span Plays"));
    assert_eq!(left.span.lines("io2", &[judged_line()]), Err("cut"));
    let text = left.samples.text();
    let rows = text.lines().filter(|line| line.starts_with('[')).count() as u64;
    assert!(
        rows > 0 && rows == left.span.counts.completed,
        "{:?}",
        left.span
    );
    assert!(!left.samples.whole());
    let played = Played {
        load: &[],
        hits: &[],
        objects: Objects {
            seed: SEED,
            classes: &mixed(KEYS).0.classes,
        },
        flights: 1,
    };
    let unread = HitSpan::new(played, (&header(), "a-run", 1 << 10));
    let unread = unread.unwrap().left();
    assert_eq!((unread.waits, unread.span.withheld()), (None, Some("cut")));
}

/// A tenure of a plan that times no span starts its helpers' pools under the waiting poll, and they keep it. So a thread
/// that turns the switch off behind the first naming, which an encode of a pool stands ahead of, opens no span either.
#[test]
fn a_span_opens_over_no_pool_that_started_under_the_waiting_poll() {
    let _restored = Restored(WAIT_RECOVERY.replace(true));
    let rows = gets(10_000, 0..50);
    CLEARS.set(true);
    let left = played(
        &mixed(KEYS),
        &rows,
        Run {
            timed: false,
            ..RUN
        },
    )
    .left;
    assert!(!CLEARS.get(), "no capture was named");
    let cut = left.span.cut.map(|cut| cut.what);
    let waits = "steady: a helpers' pool waits for its running job";
    assert_eq!((cut.as_deref(), left.waits), (Some(waits), Some(true)));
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

/// A call of the watch ahead of the duties' turn reads nothing of the passes. So a watch that hands both calls over has each
/// serving turn counted once and whole, and a late one is not cut in two.
#[test]
fn the_passes_are_read_in_the_call_behind_the_duties_turn_alone() {
    let (shape, residents) = mixed(24);
    let plan = Plan::new(&shape, &residents, 24, 8).unwrap();
    let arena = shape.arena(TestPlatform::heap(4096));
    let (setup, mut rig) = (owner_setup(), Sim::shaped(&arena, &shape));
    let (stop, mut passes, mut moved) = (AtomicBool::new(false), Passes::default(), Vec::new());
    let records = owner_records(&setup);
    let ended = tenure(&mut rig, &doubled(), (&plan, records), &stop, &mut |turn| {
        // With no span open, `close` returns the instant of the last reading.
        let last_us = passes.close();
        passes.turn(last_us + 7, turn);
        moved.push((turn.behind, passes.close() - last_us));
        stop.store(moved.len() == 6, Ordering::Release);
    });
    assert_eq!(ended, Ok(Exit::Stopped));
    assert_eq!(moved, [(false, 0), (true, 7)].repeat(3));
}

/// The tenure of a plan that times a span has its helpers' pools polled as a shipped build polls them, and one of another
/// plan leaves the switch as the thread has it, which is on in a test build. Each watched turn reads the switch so, and
/// the thread reads what it read before once the tenure ends. A timed tenure whose thread comes to wait at a poll again
/// ends as a fault at its next turn.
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
