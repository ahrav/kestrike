//! The hit span's rows, the rule of a span's lines, and what `RECORD` states of a span and of the run's working values.

use serde_json::json;

use super::super::cell::ops::{Op, Request};
use super::super::cell::owner::Cut;
use super::super::cell::timed::Row;
use super::super::io2::tenure::Counted;
use super::fill_tests::{JUDGED as FILL_JUDGED, filled};
use super::passes::{Flight, Passes, Requests};
use super::record::{Built, TEST_BUILD, record};
use super::rows::HIT;
use super::sizing::Plan;
use super::span::{Load, Spanned, hits, steady};
use super::tenure_tests::shape;
use super::witness::Shown;

/// The hit span plays the first rows of the open section that the rate and the steady seconds take, without those that
/// name a key past the population, each at the tape's own time. A section shorter than that gives no rows.
#[test]
fn the_hit_span_plays_the_steady_rows_of_loaded_keys_at_their_intended_times() {
    let row = |(nth, key): (u64, u64)| Row {
        offset_us: Some(nth * 250_000),
        request: Request {
            op: Op::Get,
            key,
            version: 1,
            class: 0,
        },
    };
    let open: Vec<Row> = (0..).zip([3, 10, 9, 11, 0, 9, 12, 1, 2]).map(row).collect();
    let rows = steady(&open, (4, 2)).unwrap();
    assert_eq!(rows.len(), 8);
    let hits = hits(rows, 10).unwrap();
    let played: Vec<_> = hits
        .iter()
        .map(|row| (row.offset_us.unwrap(), row.request.key))
        .collect();
    let expected = [
        (0, 3),
        (500_000, 9),
        (1_000_000, 0),
        (1_250_000, 9),
        (1_750_000, 1),
    ];
    assert_eq!(played, expected);
    assert!(steady(&open, (5, 2)).is_none());
    assert!(steady(&open, (u64::MAX, 2)).is_none());
}

/// A span of 8 s with two adoptions, whose bound is 95 percent, and with 9 hits.
pub(super) fn spanned() -> Spanned {
    Spanned {
        row: HIT,
        flight: Ok(Flight {
            length_us: 8_000_000,
            adopted: 2,
            late_us: 0,
            longest_us: 5_000,
            refused: 3,
            abandoned: 1,
            shown: Some(Shown {
                flown_us: 7_900_000,
                unseen_us: 100_000,
                asked: 4_000,
                held: 2,
            }),
            idle: None,
        }),
        counts: Counted {
            completed: 9,
            hits: 9,
            ..Counted::default()
        },
        cut: None,
        reported: [json!({"refused_class": 4}), json!({"refused_class": 4})],
        load: Some(Load {
            policy_turn: Some(900),
            passes_ahead: 0,
            fills_refused: 0,
        }),
    }
}

const JUDGED: &str =
    r#"MEASURE {"target": "io2.hit-latency-p99", "value": 0.412, "low": 0.401, "high": 0.433}"#;

/// A span at the share prints the judge's line under the row's own id, with the judge's figures, and beside it the bound
/// and the time seen in flight, the adoptions, the duties' counts and the span's counts. The judge's lines of other
/// measures are no line of the span.
#[test]
fn a_span_at_the_share_prints_its_row_and_what_it_was_measured_under() {
    let judged = [JUDGED.replace("p99", "p50"), JUDGED.to_owned()];
    let lines = spanned().lines("io2", &judged).unwrap();
    assert_eq!(
        lines,
        [
            r#"MEASURE {"target": "io2.hit-latency-p99-duties-capture", "value": 0.412, "low": 0.401, "high": 0.433}"#,
            concat!(
                r#"SPAN {"target": "io2.hit-latency-p99-duties-capture", "in_flight_percent": 95.00, "seen_percent": 98.75, "#,
                r#""gaps_kept": true, "adopted": 2, "captures_refused": 3, "captures_abandoned": 1, "#,
                r#""requests_refused": 0, "requests_failed": 0}"#
            ),
        ]
    );
}

/// A hit span stands by the time that the storage showed in flight, whatever its bound reads: at 95 percent it prints, and
/// a microsecond under it prints none. Eleven gaps of 100 ms leave 8 s a bound of 86.25 percent, which its line and
/// `RECORD` state. A stretch with no pass seen, or a turn, that is a microsecond longer than the bound takes for a gap
/// breaks the bound's premise, and both then state no bound.
#[test]
fn a_hit_span_stands_by_its_witness_and_states_its_bound_where_the_premise_held() {
    let judged = [JUDGED.to_owned()];
    let kept: fn(&mut Flight) = |flight| flight.adopted = 9;
    let unseen: fn(&mut Flight) = |flight| flight.shown.as_mut().unwrap().unseen_us = 100_001;
    let turn: fn(&mut Flight) = |flight| flight.longest_us = 100_001;
    for (change, percent, bound) in [
        (kept, "86.25", json!(["kept", 6_900_000, 86.25])),
        (unseen, "null", json!(["broke", null, null])),
        (turn, "null", json!(["broke", null, null])),
    ] {
        let mut span = spanned();
        let flight = span.flight.as_mut().unwrap();
        change(flight);
        flight.shown.as_mut().unwrap().flown_us = 7_600_000;
        let [_, beside] = span.lines("io2", &judged).unwrap();
        let told = format!("\"in_flight_percent\": {percent}, \"seen_percent\": 95.00, ");
        assert!(beside.contains(&told), "{beside}");
        let stated = &span.json("io2", None, Some(&Ok(judged.to_vec())))["flight"];
        let read = ["premise", "in_flight_us", "in_flight_percent"].map(|member| &stated[member]);
        assert_eq!(json!(read), bound);
        let flight = span.flight.as_mut().unwrap();
        flight.shown.as_mut().unwrap().flown_us -= 1;
        assert_eq!(span.lines("io2", &judged), Err("witness"), "{span:?}");
    }
}

/// The fill row stands by the gaps that its span counted and by nothing else, under its own id and over the judge's line of
/// a fill. Its line and `RECORD` state that bound. A turn of 101 ms breaks no premise of it, since the count takes in what a
/// long turn adds. A microsecond more of gaps than 5 percent of the span prints no row.
///
/// A flight that holds no count of gaps prints none either, whatever else it holds: the one of a watch that saw no record
/// view, and the one of a hit span, whose witness showed 98.75 percent over three Publishes. A count of gaps beside such a
/// witness is no reading of a fill span, which asks no witness.
#[test]
fn the_fill_row_stands_by_the_gaps_that_its_span_counted_and_by_no_witness() {
    let judged = [FILL_JUDGED.to_owned()];
    let counted = |total_us| {
        let mut fill = filled();
        let flight = fill.span.flight.as_mut().unwrap();
        (flight.longest_us, flight.late_us) = (101_000, 96_000);
        flight.idle.as_mut().unwrap().total_us = total_us;
        fill
    };
    let members = [
        "premise",
        "in_flight_us",
        "in_flight_percent",
        "gaps",
        "gap_us",
        "idle_us",
        "longest_gap_us",
    ];
    for (idle_us, word, stated) in [
        (
            400_000,
            None,
            json!([null, 7_600_000, 95.0, 3, null, 400_000, 150_000]),
        ),
        (
            400_001,
            Some("share"),
            json!([null, 7_599_999, 94.99, 3, null, 400_001, 150_000]),
        ),
    ] {
        let fill = counted(idle_us);
        let lines = fill.lines("io2", &judged);
        assert_eq!(lines.as_ref().err(), word.as_ref(), "{fill:?}");
        if let Ok([row, beside, _]) = lines {
            let own = r#"{"target": "io2.fill-latency-p99-duties-capture", "#;
            assert!(row.contains(own) && beside.contains(own), "{row} {beside}");
            let told = r#""in_flight_percent": 95.00, "seen_percent": null, "gaps_kept": null, "#;
            assert!(beside.contains(told), "{beside}");
        }
        let flight = &fill.json("io2", None, None)["flight"];
        assert_eq!(json!(members.map(|member| &flight[member])), stated);
    }
    let mut passes = Passes::default();
    let read = |passes: &mut Passes, at_us, named| {
        passes.read(at_us, Some(named), Some((0, 0)));
    };
    (1..=2).for_each(|named| read(&mut passes, u64::from(named) * 5_000, named));
    passes.open(Requests::Fills).unwrap();
    (3..=5).for_each(|named| read(&mut passes, u64::from(named) * 5_000, named));
    passes.close();
    read(&mut passes, 30_000, 6);
    let (unseen, hits) = (passes.flight().unwrap(), spanned().flight.unwrap());
    assert_eq!((unseen.adopted, unseen.idle), (3, None));
    let hits = Flight { adopted: 3, ..hits };
    let both = Flight {
        idle: filled().span.flight.unwrap().idle,
        ..hits
    };
    for flight in [unseen, hits, both] {
        let mut fill = filled();
        fill.span.flight = Ok(flight);
        assert_eq!(fill.lines("io2", &judged), Err("passes"), "{fill:?}");
        let stated = fill.json("io2", None, Some(&Ok(judged.to_vec())));
        let told = ["printed", "withheld", "why", "relayed"].map(|member| &stated[member]);
        let why = "the flight is no measure of the span's own gaps";
        assert_eq!(json!(told), json!([false, "passes", why, null]));
    }
}

/// Each end that keeps the row back prints no line, though the judge printed one, and `RECORD` states its word and keeps
/// the span's counts. A refused or a failed request comes ahead of the share, so a percentile over the successes alone is
/// printed at no share. The ends:
///
/// - a cut, whose text `RECORD` states;
/// - a pass that started inside the load;
/// - a request that was refused or that failed, a get and a fill alike;
/// - a report that counts one more fill refused for its class at the end of the span than at its opening, or one more that
///   came ahead of the owner's start;
/// - reads that bound no share, whose reason `RECORD` states;
/// - a storage that showed a pass in flight for a microsecond less than 95 percent of the span;
/// - a judge that printed no line of the row, or two.
#[test]
fn a_span_that_a_condition_fails_prints_no_line_and_its_record_keeps_the_counts() {
    let ended = |change: fn(&mut Spanned)| {
        let mut span = spanned();
        change(&mut span);
        span
    };
    let one = [JUDGED.to_owned()];
    let two = [one[0].clone(), one[0].clone()];
    let unseen: fn(&mut Spanned) = |span| {
        let shown = &mut span.flight.as_mut().unwrap().shown;
        shown.as_mut().unwrap().flown_us = 7_599_999;
    };
    for (span, judged, word, why) in [
        (
            ended(|span| {
                span.cut = Some(Cut::new("client: no session"));
                span.counts.failed = 1;
            }),
            &one[..],
            "cut",
            Some("client: no session"),
        ),
        (
            ended(|span| span.load.as_mut().unwrap().passes_ahead = 1),
            &one,
            "load",
            None,
        ),
        (
            ended(|span| span.counts.refused = 1),
            &one,
            "requests",
            None,
        ),
        (ended(|span| span.counts.failed = 1), &one, "requests", None),
        (
            ended(|span| span.counts.fills_refused = 1),
            &one,
            "requests",
            None,
        ),
        (
            ended(|span| span.counts.fills_failed = 1),
            &one,
            "requests",
            None,
        ),
        (
            ended(|span| span.reported[1] = json!({"refused_class": 5})),
            &one,
            "requests",
            None,
        ),
        (
            ended(|span| span.reported[1]["reserve_refused_bootstrapping"] = json!(1)),
            &one,
            "requests",
            None,
        ),
        (
            ended(|span| span.flight = Err("the span did not close".to_owned())),
            &one,
            "passes",
            Some("the span did not close"),
        ),
        (ended(unseen), &one, "witness", None),
        (spanned(), &[], "judge", None),
        (spanned(), &two, "judge", None),
    ] {
        let printed = span.lines("io2", judged).map(drop);
        assert_eq!(printed, Err(word), "{span:?}");
        let stated = span.json("io2", None, Some(&Ok(judged.to_vec())));
        let withheld = ["printed", "withheld", "why", "relayed"].map(|member| &stated[member]);
        assert_eq!(json!(withheld), json!([false, word, why, null]), "{span:?}");
        let counts = &span.counts;
        for (member, count) in [
            ("completed", counts.completed),
            ("hits", counts.hits),
            ("refused", counts.refused),
            ("failed", counts.failed),
            ("fills_refused", counts.fills_refused),
            ("fills_failed", counts.fills_failed),
        ] {
            assert_eq!(stated[member], count, "{member} of {span:?}");
        }
    }
}

/// `RECORD` states a printed span with its share and the parts it is computed from, and the working values of the run: the
/// policy of the plan that the tenure ran, its passes planned and used, the poll of the helpers' pools, and the test
/// build's three constants with the commit whose files ran. The pace is the plan's own, here one that a case set. Of the
/// judge's output it states the digest, worked here by another program over the two lines, and the one line that was
/// relayed. A judge that refused leaves its words, and no digest.
#[test]
fn the_record_states_a_span_s_bound_and_the_values_that_it_ran_under() {
    let shape = shape();
    let mut plan = Plan::new(&shape, &[24], 24, 8).unwrap();
    assert_eq!(plan.paced_unit_ns, 100_000, "the pace that a plan commits");
    plan.paced_unit_ns = 2_000_000;
    let built = Built {
        commit: "0123456789abcdef0123456789abcdef01234567",
        install_run: 1 << 20,
    };
    let judged = Ok(vec![JUDGED.replace("p99", "p50"), JUDGED.to_owned()]);
    let span = spanned().json("io2", Some("ab12"), Some(&judged));
    let mut stated = record(vec![span], (&plan, 5, Some(false)), built);
    let working = stated["working"].as_object_mut().unwrap();
    let limits = working.remove("admission");
    assert!(limits.is_some_and(|limits| limits.is_object()));
    let expected = json!({
        "spans": [{
            "target": "io2.hit-latency-p99-duties-capture",
            "printed": true,
            "withheld": null,
            "why": null,
            "samples_sha256": "ab12",
            "phase": "steady",
            "judge_output_sha256": "833dc850f6af973daed1d248f0baeda2cfa3037304eb9d05e0aadba7a4f2f7d3",
            "judge_measure": "hit-latency-p99",
            "relayed": JUDGED.replace("p99", "p99-duties-capture"),
            "flight": {
                "length_us": 8_000_000,
                "in_flight_us": 7_600_000,
                "in_flight_percent": 95.0,
                "premise": "kept",
                "gaps": 4,
                "gap_us": 100_000,
                "late_us": 0,
                "longest_turn_us": 5_000,
                "adopted": 2,
                "captures_refused": 3,
                "captures_abandoned": 1,
                "idle_us": null,
                "longest_gap_us": null,
                "seen_us": 7_900_000,
                "seen_percent": 98.75,
                "longest_unseen_us": 100_000,
                "asked": 4_000,
                "asked_held": 2,
            },
            "completed": 9,
            "hits": 9,
            "refused": 0,
            "failed": 0,
            "fills_refused": 0,
            "fills_failed": 0,
            "load": {"policy_turn": 900, "passes_ahead": 0, "fills_refused": 0},
            "reported": {"opening": {"refused_class": 4}, "end": {"refused_class": 4}},
        }],
        "working": {
            "in_flight_share_percent": 95,
            "watched": ["poll", "watch", "duties", "watch"],
            "turn_us": 5_000,
            "view_us": 50_000,
            "store_deadline_us": 5_000,
            "capture_policy": {
                "time_ceiling_us": 100_000,
                "side_list": plan.layout.entries,
                "paced_unit_us": 2_000,
            },
            "passes_planned": 8,
            "passes_used": 5,
            "helpers_wait": false,
            "test_build": {
                "commit": "0123456789abcdef0123456789abcdef01234567",
                "install_run": 1_048_576,
                "publish_run": 4,
                "run_bits": 2,
            },
        },
    });
    assert_eq!(stated, expected);
    let refused = Err("measure-judge exited 1".to_owned());
    let refused = spanned().json("io2", None, Some(&refused));
    let members = ["withheld", "why", "judge_output_sha256", "judge_measure"];
    let told = json!(["judge", "measure-judge exited 1", null, null]);
    assert_eq!(json!(members.map(|member| &refused[member])), told);
    let mut policy = plan.policy(0).unwrap();
    policy.started(0).unwrap();
    policy.submitted(0).unwrap();
    let due = [1_999_999, 2_000_000].map(|now_ns| policy.unit_due(now_ns, 0));
    assert_eq!(due, [false, true], "the pace of the plan's passes");
    assert_eq!(policy.side_cap().entries, plan.layout.entries as usize);
}

/// The two constants that the record states as literals stand in the warm load's source under the test configuration.
#[test]
fn the_record_s_constants_of_the_test_build_are_the_warm_load_s_own() {
    let source = include_str!("../../../../volume/warm.rs");
    for (name, value) in TEST_BUILD {
        let stands = ["usize", "u32"].iter().any(|kind| {
            source.contains(&format!("#[cfg(test)]\nconst {name}: {kind} = {value};\n"))
        });
        assert!(stands, "{name} is not {value} in the test build");
    }
}
