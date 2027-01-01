//! The hit span's rows, the rule of a span's lines, and what `RECORD` states of a span and of the run's working values.

use serde_json::json;

use super::super::cell::ops::{Op, Request};
use super::super::cell::owner::Cut;
use super::super::cell::timed::Row;
use super::super::io2::tenure::Counted;
use super::host_form;
use super::passes::{Flight, Passes, Requests};
use super::record::{Built, TEST_BUILD, record};
use super::rows::HIT;
use super::sizing::Plan;
use super::span::{Load, Spanned, hits, steady};
use super::tenure_tests::shape;
use super::witness::Shown;
use crate::net::owner_tests::OWNER;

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

/// The owner's report as this tree's form gives it at an end of a span, by the three members that a row rests on: it
/// lends its fills, and four fills were refused for their class since the tenure's start.
fn reported() -> serde_json::Value {
    json!({"lends": true, "refused_class": 4, "reserve_refused_bootstrapping": 0})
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
            refused: Some(3),
            abandoned: Some(1),
            shown: Some(Shown {
                flown_us: 7_900_000,
                unseen_us: 100_000,
                shown_us: Some(1_500_000),
                asked: 4_000,
                held: 2,
            }),
        }),
        part: None,
        counts: Counted {
            completed: 9,
            hits: 9,
            ..Counted::default()
        },
        rows: 9,
        cut: None,
        reported: [reported(), reported()],
        load: Some(Load {
            policy_turn: Some(900),
            passes_ahead: 0,
            fills_refused: 0,
            phase_us: 171_000_000,
            fills_ended_us: 170_999_000,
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

/// A span whose reads bound no share states in `RECORD` what they show: its adoptions, the duties' counts and the witness's
/// figures. It states no share, no word on a premise and no count of gaps, is selected for no print, and prints no row.
/// The member's figures are written here, each by hand from the span's reads: a record that drops a read whenever it
/// holds the reads of a span with no bound, or that computes a share from them, fails here.
#[test]
fn a_span_with_no_bound_states_what_its_reads_show_and_no_share() {
    let judged = [JUDGED.to_owned()];
    let mut span = spanned();
    span.part = span.flight.clone().ok();
    let why = "captures of the span: 1 refused, 0 abandoned, 0 skipped by the report";
    span.flight = Err(why.to_owned());
    assert_eq!(span.lines("io2", &judged), Err("passes"));
    let stated = span.json("io2", None, None);
    let expected = json!({
        "length_us": 8_000_000,
        "in_flight_us": null,
        "in_flight_percent": null,
        "premise": null,
        "gaps": null,
        "gap_us": 100_000,
        "late_us": 0,
        "longest_turn_us": 5_000,
        "adopted": 2,
        "captures_refused": 3,
        "captures_abandoned": 1,
        "seen_us": 7_900_000,
        "seen_percent": 98.75,
        "longest_unseen_us": 100_000,
        "capture_shown_us": 1_500_000,
        "asked": 4_000,
        "asked_held": 2,
    });
    assert_eq!(stated["flight"], expected);
    let told = ["selected", "withheld", "why", "relayed"].map(|member| &stated[member]);
    assert_eq!(json!(told), json!([false, "passes", why, null]));
}

/// The two lines ahead of the judge's hold the load's two figures, the time between its phase's marks and the end of its
/// last fill, and the longest time between the first and the last answer
/// that showed one capture, under a name that promises no pass's length. Each stands under the row's id, and null where
/// the run read none. No line is tagged `PASS` and no member reads `pass_us` or `load_us`.
#[test]
fn the_lines_ahead_of_the_row_state_the_load_s_length_and_the_longest_time_one_capture_was_shown() {
    let lines = |phase: &str, fills: &str, shown: &str| {
        let id = "io2.hit-latency-p99-duties-capture";
        [
            format!(
                r#"LOAD {{"target": "{id}", "load_phase_us": {phase}, "fills_ended_us": {fills}}}"#
            ),
            format!(r#"SHOWN {{"target": "{id}", "capture_shown_us": {shown}}}"#),
        ]
    };
    let mut span = spanned();
    let whole = lines("171000000", "170999000", "1500000");
    assert_eq!(span.lengths("io2"), whole);
    (span.load, span.flight) = (None, Err("the span did not close".to_owned()));
    assert_eq!(span.lengths("io2"), lines("null", "null", "null"));
    // Each of the two lines stands by its own reading: a load with no bound span, and a bound span with no load.
    let mut loaded = spanned();
    loaded.flight = Err("the span did not close".to_owned());
    let loaded = loaded.lengths("io2");
    assert_eq!(loaded, lines("171000000", "170999000", "null"));
    let mut flown = spanned();
    flown.load = None;
    assert_eq!(flown.lengths("io2"), lines("null", "null", "1500000"));
    let mut unshown = spanned();
    unshown
        .flight
        .as_mut()
        .unwrap()
        .shown
        .as_mut()
        .unwrap()
        .shown_us = None;
    let unshown = unshown.lengths("io2");
    assert_eq!(unshown, lines("171000000", "170999000", "null"));
    let told = unshown.concat() + &spanned().json("io2", None, None).to_string();
    let old = ["PASS", "pass_us", "load_us"];
    assert!(!old.iter().any(|name| told.contains(name)), "{told}");
}

/// The readings of a watch over a span of fills of 12 s, which asks the storage nothing, a turn of 5 ms each but for one.
/// Its two gaps of 100 ms and that turn leave it 97 percent, and it prints no row at that share and states none, since
/// nothing shows the premise of the bound for fills. Where the one turn takes a millisecond over 100 the premise broke,
/// and the span is held back under a word of that.
#[test]
fn a_span_of_fills_states_no_bound_and_prints_no_row() {
    let judged = [JUDGED.to_owned()];
    for (turn_ms, word, premise) in [(100, "fills", None), (101, "premise", Some("broke"))] {
        let (mut passes, mut at_ms) = (Passes::default(), 0);
        let mut read = |passes: &mut Passes, turn_ms, named| {
            at_ms += turn_ms;
            passes.read(at_ms * 1_000, Some(named), Some((0, 0)));
        };
        read(&mut passes, 5, 1);
        read(&mut passes, 5, 2);
        assert_eq!(passes.opens(), Ok(true));
        passes.open(Requests::Fills).unwrap();
        for nth in 0..2_400 {
            read(&mut passes, if nth == 1_200 { turn_ms } else { 5 }, 2);
        }
        passes.close();
        read(&mut passes, 5, 3);
        let span = Spanned {
            flight: passes.flight(),
            ..spanned()
        };
        assert_eq!(span.lines("io2", &judged), Err(word), "{span:?}");
        let stated = span.json("io2", None, Some(&Ok(judged.to_vec())));
        assert_eq!(stated["withheld"], word);
        let bound = ["premise", "in_flight_us", "in_flight_percent"];
        let bound = bound.map(|member| &stated["flight"][member]);
        assert_eq!(json!(bound), json!([premise, null, null]));
    }
}

/// Each end that keeps the row back prints no line, though the judge printed one, and `RECORD` states its word and keeps
/// the span's counts. A refused or a failed request comes ahead of the share, so a percentile over the successes alone is
/// printed at no share. The ends:
///
/// - a cut, whose text `RECORD` states;
/// - a pass that started inside the load;
/// - a report that reads `lends` false at one of the span's ends;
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
            ended(|span| span.reported[0]["lends"] = json!(false)),
            &one,
            "lends",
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
            ended(|span| span.reported[1]["refused_class"] = json!(5)),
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
        let withheld = ["selected", "withheld", "why", "relayed"].map(|member| &stated[member]);
        assert_eq!(json!(withheld), json!([false, word, why, null]), "{span:?}");
        let counts = &span.counts;
        for (member, count) in [
            ("requests_ended", counts.completed),
            ("hits_ended", counts.hits),
            ("rows_written", span.rows),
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
/// policy of the plan that the tenure ran, its passes planned and the capture named last, the poll of the helpers' pools, and the test
/// build's three constants with the commit whose files ran. The pace is the plan's own, here one that a case set. Of the
/// judge's output it states the digest, worked here by another program over the two lines, and the one line that was
/// relayed. A judge that refused leaves its words, and no digest. The three limits of the owner's admission stand each
/// under its own name, by the values that the tree's form gives the plan's small puts, and the side list by the 41
/// entries of one unit of a checkpoint.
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
    // The three limits of the owner's admission are the form's own, which differ between the two trees: the record states
    // each under its name, for the small puts that the plan holds.
    plan.small_puts = 3;
    let mut put = OWNER.put;
    let [small_puts, peer_small_puts, rest_ns] = host_form::classes(&mut put, 3);
    assert!(small_puts != rest_ns || rest_ns.is_none());
    let limits =
        json!({"small_puts": small_puts, "peer_small_puts": peer_small_puts, "rest_ns": rest_ns});
    let limited = record(Vec::new(), (&plan, 5, Some(false)), built);
    assert_eq!(limited["working"]["admission"], limits);
    let working = stated["working"].as_object_mut().unwrap();
    working.remove("admission");
    let expected = json!({
        "spans": [{
            "target": "io2.hit-latency-p99-duties-capture",
            "selected": true,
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
                "seen_us": 7_900_000,
                "seen_percent": 98.75,
                "longest_unseen_us": 100_000,
                "capture_shown_us": 1_500_000,
                "asked": 4_000,
                "asked_held": 2,
            },
            "requests_ended": 9,
            "hits_ended": 9,
            "rows_written": 9,
            "refused": 0,
            "failed": 0,
            "fills_refused": 0,
            "fills_failed": 0,
            "load": {
                "policy_turn": 900,
                "passes_ahead": 0,
                "fills_refused": 0,
                "phase_us": 171_000_000,
                "fills_ended_us": 170_999_000,
            },
            "reported": {"opening": reported(), "end": reported()},
        }],
        "working": {
            "in_flight_share_percent": 95,
            "watched": ["poll", "watch", "duties", "watch"],
            "turn_us": 5_000,
            "view_us": 50_000,
            "store_deadline_us": 5_000,
            "capture_policy": {
                "time_ceiling_us": 100_000,
                "side_list": 41,
                "paced_unit_us": 2_000,
            },
            "passes_planned": 8,
            "last_named_capture": 5,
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
    // The side list holds the entries of one unit of a checkpoint, 41, and the policy that the tenure runs takes the same.
    assert_eq!((policy.side_cap().entries, plan.layout.entries), (41, 41));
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

/// The owner's two reports keep a row back where a reading that the gate rests on is missing or contradicts: a report
/// that is no object, a gate member that a report lacks, a member of another type than its reading has, and two ends
/// that differ in what they state. The start form's report states each member as null at both ends, which voids
/// nothing. A gate that takes two absent members for two equal counts, or a `lends` that is no boolean for a true one,
/// prints the row of each such pair.
#[test]
fn a_span_whose_reports_lack_or_contradict_a_reading_prints_no_line() {
    let judged = [JUDGED.to_owned()];
    let full = json!({"lends": true, "refused_class": 4, "reserve_refused_bootstrapping": 0});
    let unstated =
        json!({"lends": null, "refused_class": null, "reserve_refused_bootstrapping": null});
    let lacking = |member: &str| {
        let mut report = full.clone();
        report.as_object_mut().unwrap().remove(member);
        report
    };
    let with = |member: &str, value: serde_json::Value| {
        let mut report = full.clone();
        report[member] = value;
        report
    };
    let both = |report: serde_json::Value| [report.clone(), report];
    for (reported, word) in [
        (both(full.clone()), None),
        (both(unstated.clone()), None),
        (both(json!({})), Some("report")),
        ([json!(null), full.clone()], Some("report")),
        ([full.clone(), json!(null)], Some("report")),
        (both(lacking("lends")), Some("report")),
        (both(lacking("refused_class")), Some("report")),
        (
            both(lacking("reserve_refused_bootstrapping")),
            Some("report"),
        ),
        ([full.clone(), unstated.clone()], Some("report")),
        (both(with("lends", json!("true"))), Some("report")),
        (both(with("refused_class", json!("4"))), Some("report")),
        (both(with("refused_class", json!(-4))), Some("report")),
        (both(with("lends", json!(null))), Some("report")),
        ([full.clone(), with("lends", json!(false))], Some("lends")),
        (
            [full.clone(), with("refused_class", json!(5))],
            Some("requests"),
        ),
    ] {
        let span = Spanned {
            reported,
            ..spanned()
        };
        assert_eq!(span.withheld(), word, "{:?}", span.reported);
        assert_eq!(span.lines("io2", &judged).err(), word);
    }
}

/// A span that asked the storage nothing states no figure of its answers, and one with no chain of namings closed
/// behind it states no count of gaps: each is null in `RECORD`, and the count of questions reads 0. A record that
/// states the zeros of a witness that was never asked, a share of a span of no length, or two gaps of a span that no
/// naming closed, fails here.
#[test]
fn a_span_that_asked_the_storage_nothing_states_no_figure_of_its_answers() {
    let mut span = spanned();
    let unasked = Flight {
        length_us: 0,
        adopted: 0,
        shown: Some(Shown::default()),
        ..span.flight.clone().unwrap()
    };
    (span.flight, span.part) = (Err("the span did not close".to_owned()), Some(unasked));
    let stated = span.json("io2", None, None);
    let flight = &stated["flight"];
    let unstated = [
        "seen_us",
        "seen_percent",
        "longest_unseen_us",
        "capture_shown_us",
        "gaps",
    ];
    for member in unstated {
        assert_eq!(flight[member], json!(null), "{member}: {flight}");
    }
    assert_eq!(
        (&flight["asked"], &flight["asked_held"]),
        (&json!(0), &json!(0))
    );
}

/// A row of hits stands by the storage's own word alone: a flight that holds no answer of the storage prints no row,
/// whatever its reads bound. With turns inside a gap's length it is kept back as a span of fills is, and with a longer
/// turn under the word of a broken premise. A gate that chooses between the bound and the witness by the evidence at
/// hand prints the row of a flight that no answer shows, and fails here.
#[test]
fn a_flight_with_no_word_of_the_storage_prints_no_row_of_hits() {
    let judged = [JUDGED.to_owned()];
    for (longest_us, word) in [(5_000, "fills"), (100_001, "premise")] {
        let mut span = spanned();
        let flight = span.flight.as_mut().unwrap();
        (flight.shown, flight.longest_us) = (None, longest_us);
        assert_eq!(span.withheld(), Some(word));
        assert_eq!(span.lines("io2", &judged), Err(word));
    }
}
