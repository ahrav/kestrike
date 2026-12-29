//! The fill span over the simulated rig, and the lines and the member of `RECORD` that it leaves.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::json;

use super::super::cell::ops::Op;
use super::super::cell::owner::CellRig;
use super::super::cell::sim::Sim;
use super::super::cell::tape::Header;
use super::super::cell::timed::Row;
use super::super::io2::tenure::Counted;
use super::client::Objects;
use super::client_tests::{SEED, mixed, now_us, request};
use super::fill::{FillLeft, FillSpan, Filled, Filling, working};
use super::gaps::Idle;
use super::log::Sampling;
use super::log_tests::{SESSION, sample};
use super::passes::{Flight, Passes};
use super::rows::FILL;
use super::sizing::Plan;
use super::span::Spanned;
use super::span_tests::spanned;
use super::tenure::{Turn, tenure};
use super::tenure_tests::doubled;
use crate::bind::authority_tests::{owner_records, owner_setup};
use crate::host::Exit;
use crate::storage::CaptureError;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::recovery::suffix::SuffixLog;

/// The bound of a case's tenure, from its first turn on.
const PATIENCE: Duration = Duration::from_secs(60);

/// A sample that was read at the first try, by its certified end, its durable end, its head and its reserved end.
fn read(ends: (u64, u64, u64, u64)) -> Sampling {
    let mut sampling = Sampling::default();
    assert!(sampling.turn(Ok(sample(ends))));
    sampling
}

/// A fill span that every condition holds for: 8 s with 400 ms of gaps, two Publishes, 370 acknowledged fills among 7,000
/// requests, and a log whose closing certified end stands two blocks above the opening head.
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
        opening: read((110, 118, 120, 184)),
        closing: read((122, 125, 126, 190)),
        loaded: 0,
        opened_us: Some(77),
    }
}

/// The judge's line of the sealed fill row over the span's file, which stands under the row's own id in the span's.
pub(super) const JUDGED: &str =
    r#"MEASURE {"target": "io2.fill-latency-p99", "value": 1.912, "low": 1.801, "high": 2.033}"#;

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
    let opening =
        r#"{"certified":110,"durable":118,"head":120,"reserved":184,"session":7,"start":100}"#;
    let closing =
        r#"{"certified":122,"durable":125,"head":126,"reserved":190,"session":7,"start":100}"#;
    let moved = r#"{"certified":12,"durable":7,"head":6,"reserved":6}"#;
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
    assert_eq!(
        stated["log"],
        json!({
            "gate": "passed",
            "moved": {"certified": 12, "reserved": 6, "head": 6, "durable": 7},
            "opening": {"session": 7, "start": 100, "certified": 110, "reserved": 184, "head": 120, "durable": 118},
            "closing": {"session": 7, "start": 100, "certified": 122, "reserved": 190, "head": 126, "durable": 125},
            "opening_held": 0,
            "closing_held": 0,
            "opened_us": 77,
        })
    );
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
        closing: read((121, 125, 126, 190)),
        ..filled()
    };
    assert_eq!(one.lines("io2", &judged), Err("log"));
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

/// Plays `rows` as a fill span over a tenure that loaded nothing, of which the first `population` keys count as loaded, with
/// `step` as the call of the span in each call of the watch. The tenure ends clean behind the span.
fn played(
    rows: &[Row],
    population: u64,
    step: &mut dyn FnMut(&Turn<'_, '_>, &mut dyn FnMut() -> bool) -> bool,
) -> FillLeft {
    let (shape, residents) = mixed(80);
    let mut plan = Plan::new(&shape, &residents, 160, 1_024).unwrap();
    plan.timed = true;
    let filling = Filling {
        rows,
        population,
        objects: Objects {
            seed: SEED,
            classes: &shape.classes,
        },
        flights: 8,
    };
    let header = Header {
        kind: "io2".to_owned(),
        seed: SEED,
        workload_sha256: "0".repeat(64),
    };
    let mut span = FillSpan::new(filling, (&header, "a-run", 1 << 20)).unwrap();
    span.behind(Passes::default(), spanned().load);
    let setup = owner_setup();
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &shape);
    let (stop, mut first) = (AtomicBool::new(false), None);
    let records = owner_records(&setup);
    let ended = tenure(&mut rig, &doubled(), (&plan, records), &stop, &mut |turn| {
        let since = first.get_or_insert_with(Instant::now);
        turn.passes.set(true);
        let over = step(turn, &mut || span.turn(turn, &mut || Some(now_us())));
        stop.store(over || since.elapsed() > PATIENCE, Ordering::Release);
    });
    assert_eq!(ended, Ok(Exit::Stopped));
    assert_eq!((rig.stops, rig.contained, rig.attached()), (1, 0, false));
    span.left()
}

/// A get for each of `keys` in turn, 5 ms apart.
fn gets(keys: std::ops::Range<u64>) -> Vec<Row> {
    let row = |(nth, key)| Row {
        offset_us: Some(nth * 5_000),
        request: request(Op::Get, key),
    };
    (0_u64..).zip(keys).map(row).collect()
}

/// A fill span opens only behind the second capture that the owner's report names and behind the log's opening, both as the
/// case reads them itself in the same turns. Each of its 60 gets misses and is answered by an acknowledged fill, which the
/// log recorded: the closing sample's head stands as many blocks past the opening one as the fills wrote, one to a block at
/// the most, and the certified end passed the opening head by two or more. The samples file holds each get beside its fill.
/// The Publishes that the span counts as adopted inside it are the namings that the case saw inside it, or one fewer, where
/// the first of them named a Publish from ahead of the opening.
///
/// Three of the keys count as loaded here, so their gets count as misses on a loaded key and the other 57 do not.
#[test]
fn a_fill_span_opens_behind_an_open_log_and_records_each_fill_of_it() {
    let (mut namings, mut named, mut log_us) = (Vec::new(), None, None);
    let rows = gets(0..60);
    let left = played(&rows, 3, &mut |turn, span| {
        if turn.behind {
            let checkpoint = turn.checkpoint();
            if checkpoint != std::mem::replace(&mut named, checkpoint) {
                namings.push(now_us());
            }
            if log_us.is_none() && turn.storage.with_suffix(|log| log.is_open()) == Ok(true) {
                log_us = Some(now_us());
            }
        }
        span()
    });
    let span = &left.span;
    let opened_us = span.opened_us.unwrap();
    let flight = span.span.flight.as_ref().unwrap();
    let inside = opened_us..=opened_us + flight.length_us;
    let named = namings
        .iter()
        .filter(|at_us| inside.contains(at_us))
        .count() as u64;
    assert!(
        (named - 1..=named).contains(&flight.adopted),
        "{named}: {flight:?}"
    );
    assert!(opened_us >= namings[1] && opened_us >= log_us.unwrap());
    let counts = &span.span.counts;
    assert_eq!((counts.completed, counts.hits), (120, 0), "{span:?}");
    assert_eq!((counts.fills_refused, counts.fills_failed), (0, 0));
    assert_eq!(span.loaded, 3);
    let (opening, closing) = (
        span.opening.sample().unwrap(),
        span.closing.sample().unwrap(),
    );
    let moved = closing.since(&opening);
    assert!((2..=60).contains(&moved.head), "{span:?}");
    assert!(closing.recorded.certified >= opening.head + 2, "{span:?}");
    let text = left.samples.text();
    let ends = ["\"miss\"]", "\"acked\"]"].map(|end| text.matches(end).count());
    assert_eq!(ends, [60, 60]);
    // The passes of the plan's own pace last about a millisecond, so the span is nearly all gaps.
    assert_eq!(span.withheld(), Some("share"));
}

/// A sample that finds the capture mutex held at its turn and at 1,024 later ones is left unread, and the span is held back
/// by the gate: at the opening the span sends no request, and at the close its fills stand acknowledged. A log that is
/// closed while the span plays has the owner refuse the fills behind it, which holds the span back as a refused request.
///
/// A span opens over no log that has the session 0, though two captures follow one another. The duties can read their open
/// as done over such a log, where the store refused its reservation. Here the case puts an unopened log in its place.
#[test]
fn a_sample_held_to_its_bound_and_a_refused_fill_each_hold_the_span_back() {
    let rows = gets(0..20);
    let held = |ahead: bool| {
        let mut plays = ahead;
        played(&rows, 0, &mut |turn, span| {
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
    assert_eq!(
        (opening.opening.ended, opening.opening.held),
        (unread, 1_025)
    );
    assert_eq!(
        (opening.span.counts.completed, opening.opened_us),
        (0, None)
    );
    assert_eq!(
        (closing.closing.ended, closing.closing.held),
        (unread, 1_025)
    );
    assert_eq!(closing.span.counts.completed, 40);
    for span in [opening, closing] {
        assert_eq!(span.span.cut, None);
        let stated = span.json("io2", None, None);
        let told = [&stated["withheld"], &stated["why"], &stated["log"]["gate"]];
        assert_eq!(json!(told), json!(["log", "unread", "unread"]), "{span:?}");
    }
    let mut closed = false;
    let refused = played(&rows, 0, &mut |turn, span| {
        if !closed && turn.behind && turn.client.borrow().in_flight() > 0 {
            closed = turn.storage.with_suffix(|log| log.close()).is_ok();
        }
        span()
    })
    .span;
    assert!(refused.span.counts.fills_refused > 0, "{refused:?}");
    assert_eq!(refused.withheld(), Some("requests"));
    let mut turns = 0;
    let unopened = played(&rows, 0, &mut |turn, span| {
        if turns > 0 || turn.checkpoint().is_some_and(|named| named.capture >= 2) {
            turns += 1;
            let placed = turn.storage.with_suffix(|log| *log = SuffixLog::default());
            return placed.is_ok() && span() || turns > 200;
        }
        span()
    })
    .span;
    assert_eq!(
        (unopened.opened_us, unopened.withheld()),
        (None, Some("cut"))
    );
    let waits = "the tenure ended while the fill span Waits";
    assert_eq!(unopened.span.cut.unwrap().what, waits);
}
