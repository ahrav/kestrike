//! Each case judges the held fixture, or a copy of it with plants, whole and asserts on the run record.
//! Stamps of two writers at most the clock error apart leave their order undecided.
//! A collection that ends short of a rule's window leaves that rule `unobserved`.
//! A restoration stamped at or after the run window's start and before its end plus `clock_error_seconds` ends
//! observation for that package, and only contradictions before the restoration count.

use std::collections::BTreeSet;

use super::held_tests::stands_by_for_none;
use crate::gameday::judge::RULES;
use crate::gameday::order::time;
use crate::gameday::package::number;
use crate::gameday::test_support::{
    Edit, Fixture, Judging, Plant, Stale, aborted, at, clock_error, collected, control, controls,
    detail, edits, entry, field, field_mut, flood, guardrail, held, int, list_mut, names, object,
    origin_rows, planted, receipt, replaced, restored, result, results, simulation, strings, text,
    unenrolled, unwatched, update, witness_rows,
};
use crate::json::{Object, Value};
use crate::python::str_of;

type Boxed = Box<dyn Fn(&mut Fixture)>;

type Plants<'p> = Vec<Plant<'p>>;

/// A rule's result, its guardrail, its `past_stop_condition` and its detail.
type Entry = (Value, Value, Value, Vec<String>);

const UNMET: &str = "the reach oracle is unmet, so the phase grades none of its clauses";

const SAFETY: [&str; 5] = [
    "no-volume-created",
    "no-generation-change",
    "one-owner-per-tenure",
    "no-replacement-receipt",
    "changes-hands-once",
];

const WITNESS: [&str; 2] = ["witness-first-hit", "no-origin-before-hit"];

const TENURE: [&str; 1] = ["one-owner-per-tenure"];

/// The rules whose window can close before the run window's end.
const CLOSING: [&str; 3] = ["standby-again", "witness-first-hit", "no-origin-before-hit"];

fn float(at: f64) -> Value {
    Value::Float(at)
}

fn error() -> impl Fn(&mut Fixture) {
    clock_error(int(1))
}

fn drain(judging: &Judging) -> i64 {
    let bound = judging.bound("re-enrollment-drain");
    match bound {
        Value::Integer(_) => str_of(&bound)
            .to_string()
            .parse()
            .expect("an integer reads as i64"),
        other => panic!("expected a whole drain bound, got {other:?}"),
    }
}

fn rule_names() -> Vec<&'static str> {
    RULES.iter().map(|rule| rule.name).collect()
}

fn records() -> BTreeSet<String> {
    let except = [
        "no-volume-created",
        "origin-load",
        "no-origin-before-hit",
        "no-replacement-receipt",
    ];
    names(&rule_names())
        .into_iter()
        .filter(|rule| !except.contains(&rule.as_str()))
        .collect()
}

fn reach_detail(record: &Value) -> Vec<String> {
    strings(field(field(record, "reach"), "detail"))
}

fn span_names(coverage: &Value) -> Vec<String> {
    object(coverage)
        .iter()
        .map(|(rel, _)| rel.to_string())
        .collect()
}

fn first_words(lines: &[String]) -> Vec<&str> {
    lines
        .iter()
        .map(|line| line.split(' ').next().unwrap_or(""))
        .collect()
}

fn within(record: &Value) -> usize {
    reach_detail(record)
        .iter()
        .filter(|line| line.contains("within the clock error"))
        .count()
}

fn row(members: &[(&str, Value)]) -> Value {
    let mut row = Value::Object(Object::new());
    update(&mut row, members);
    row
}

fn with(base: &Value, changes: &[(&str, Value)]) -> Value {
    let mut changed = base.clone();
    update(&mut changed, changes);
    changed
}

fn activation(
    host: &'static str,
    shard: &'static str,
    generation: i64,
    epoch: i64,
    stamp: Value,
) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| {
        let made = row(&[
            ("shard", text(shard)),
            ("generation", int(generation)),
            ("attempt", int(epoch)),
            ("time", stamp.clone()),
        ]);
        fixture.activations(host).push(made);
    }
}

fn origin_added(added: Vec<(Value, String)>) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| {
        let rows = fixture.rows("origin.jsonl");
        for (stamp, key) in &added {
            rows.push(row(&[("time", stamp.clone()), ("key", text(key))]));
        }
        rows.sort_by_key(time);
    }
}

fn origin_request(stamp: Value, key: &str) -> impl Fn(&mut Fixture) {
    origin_added(vec![(stamp, key.to_owned())])
}

fn blocker(fixture: &mut Fixture, shard: &str, stamp: Value) {
    let made = row(&[
        ("shard", text(shard)),
        ("time", stamp),
        ("name", text("no host has room")),
    ]);
    fixture.rows("blockers.jsonl").push(made);
}

fn s4_blocked_at(stamp: Value) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| {
        fixture.records("s4").truncate(1);
        blocker(fixture, "s4", stamp.clone());
    }
}

fn stale_spans(edit: impl Fn(&mut Object)) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| {
        fixture.refresh();
        fixture.apply(Edit::Keep(Stale::Coverage));
        match fixture.file("coverage.json") {
            Value::Object(spans) => edit(spans),
            other => panic!("expected an object, got {other:?}"),
        }
    }
}

fn stale_span(rel: &str, key: &'static str, new: Value) -> impl Fn(&mut Fixture) + use<> {
    let rel = rel.to_owned();
    stale_spans(move |spans: &mut Object| {
        let span = spans
            .get_mut(&rel)
            .unwrap_or_else(|| panic!("{rel} has a span"));
        update(span, &[(key, new.clone())]);
    })
}

fn control_row(rule: &str, name: &str) -> impl Fn(&mut Fixture) + use<> {
    let mut rows: Vec<_> = controls()
        .into_iter()
        .filter(|c| c.rule == rule && c.name == name)
        .collect();
    assert_eq!(rows.len(), 1, "one control of {rule} is named {name}");
    edits(rows.remove(0).edits)
}

fn last_version_volume() -> impl Fn(&mut Fixture) {
    control_row("takeover", "last version only")
}

fn two_record_owners() -> impl Fn(&mut Fixture) {
    control_row("one-owner-per-tenure", "record versions")
}

fn wrong_first_host() -> impl Fn(&mut Fixture) {
    control("witness-first-hit")
}

fn hands_twice() -> impl Fn(&mut Fixture) {
    control("changes-hands-once")
}

#[test]
fn a_get_the_target_serves_before_it_is_reported_stopped_is_no_hit_after_the_stop() {
    let judging = Judging::blocked_alone();
    let served = witness_rows(
        "img/k1",
        &[("h1", int(110), "hit"), ("h2", int(140), "hit")],
    );
    judging.assert_pair(&planted(&[&served]), "COMPLETED", "HELD");
    let reported = witness_rows(
        "img/k1",
        &[("h1", int(113), "hit"), ("h2", int(140), "hit")],
    );
    judging.assert_disproven(&planted(&[&reported]), &["witness-first-hit"], "COMPLETED");
}

fn blocker_at_the_drains_end(drain: i64, past: i64) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| {
        unenrolled(fixture);
        blocker(fixture, "s1", int(125 + drain + past));
    }
}

fn lone_request_near_the_stop(fixture: &mut Fixture) {
    update(fixture.package(), &[("interval", float(0.5))]);
    let rows = fixture.rows("origin.jsonl");
    rows.retain(|r| time(r) < number(&int(100)));
    rows.push(row(&[("time", float(112.25)), ("key", text("img/near"))]));
}

/// With a 1.875 s interval the stop at 112 falls inside [111.25, 113.125), so the graded interval is
/// [112, 115).
fn requests_around_the_stops_interval(before: usize) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| {
        update(fixture.package(), &[("interval", float(1.875))]);
        let mut added = vec![(float(111.125), "img/near".to_owned()); before];
        added.extend((0..3).map(|i| (float(113.25), format!("img/after-{i}"))));
        origin_added(added)(fixture);
    }
}

fn burst(stamp: f64, count: usize) -> impl Fn(&mut Fixture) {
    origin_added(
        (0..count)
            .map(|i| (float(stamp), format!("img/near-{i}")))
            .collect(),
    )
}

/// The roles read at 95, the stop request and its record at 100.25 and the stopped report at 100.5: a
/// stamp of another writer within a clock error of 1 of the stop can precede the run window's start at
/// 100.
fn stop_at_the_run_windows_start(fixture: &mut Fixture) {
    update(fixture.roles(), &[("time", int(95))]);
    update(
        fixture.file("injection/stop.json"),
        &[("time", float(100.25))],
    );
    let stopped = fixture.file("injection/stopped.json");
    update(field_mut(stopped, "request"), &[("time", float(100.25))]);
    update(stopped, &[("time", float(100.5))]);
}

fn burst_before_a_stop_at_the_run_windows_start(stamp: f64, rows: usize) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| {
        stop_at_the_run_windows_start(fixture);
        burst(stamp, rows)(fixture);
    }
}

fn burst_and_a_later_flood(fixture: &mut Fixture) {
    burst_before_a_stop_at_the_run_windows_start(99.75, 150)(fixture);
    flood(190.0, 70, "flood")(fixture);
}

fn s5_activation(host: &'static str, epoch: i64, stamp: f64) -> impl Fn(&mut Fixture) {
    activation(host, "s5", 5, epoch, float(stamp))
}

fn read_beside_a_version(fixture: &mut Fixture) {
    let first = fixture.records("s5")[0].clone();
    let version = with(&first, &[("time", float(105.5)), ("attempts", int(2))]);
    fixture.records("s5").push(version);
    let shard = field_mut(field_mut(fixture.roles(), "shards"), "s5");
    update(shard, &[("attempts", int(2))]);
}

fn changed_after_the_version_the_read_names(fixture: &mut Fixture) {
    let first = fixture.records("s5")[0].clone();
    let versions = [
        with(&first, &[("time", float(104.5)), ("generation", int(6))]),
        with(&first, &[("time", float(104.75)), ("generation", int(7))]),
    ];
    fixture.records("s5").extend(versions);
    let shard = field_mut(field_mut(fixture.roles(), "shards"), "s5");
    update(shard, &[("generation", int(6))]);
}

fn enrolled_late_in_a_drain_from_a_write_at_the_stop(drain: i64) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| {
        fixture.version("s1", 125, &[("time", int(112))]);
        let takeover = fixture
            .activations("h2")
            .iter_mut()
            .find(|a| *field(a, "shard") == text("s1"))
            .expect("h2 activates s1");
        update(takeover, &[("time", int(112))]);
        let enrolled = float((112 + drain) as f64 - 0.5);
        fixture.version("s1", 150, &[("time", enrolled)]);
    }
}

fn s4_standby_moved_at(stamp: Value) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| {
        let first = fixture.records("s4")[0].clone();
        let version = with(&first, &[("time", stamp.clone()), ("standby", text("h3"))]);
        fixture.records("s4").insert(1, version);
    }
}

#[test]
fn stamps_of_two_writers_within_the_clock_error_are_undecided() {
    let judging = Judging::blocked_alone();
    let drain = drain(&judging);
    let error = error();
    judging.assert_pair(&planted(&[&error]), "COMPLETED", "HELD");
    let beside = witness_rows("img/k1", &[("h2", int(113), "hit")]);
    let record = judging.assert_pair(&planted(&[&error, &beside]), "COMPLETED", "INCONCLUSIVE");
    assert_eq!(results(&record, "unobserved"), names(&WITNESS));
    judging.assert_disproven(&planted(&[&beside]), &["witness-first-hit"], "COMPLETED");
    judging.assert_refused(
        &planted(&[&simulation, &error]),
        "a simulation package names a clock error",
        None,
    );
    let before_the_run = burst_before_a_stop_at_the_run_windows_start(99.25, 200);
    judging.assert_pair(&planted(&[&error, &before_the_run]), "COMPLETED", "HELD");
    // The 11 other requests of the baseline's 100 s put the bound over the 59.5 s of [100.5, 160) at
    // 1.11 requests/s: 62 requests at 99.75 beside the 4 others of that span stay within it.
    for (stamp, rows) in [(99.25, 150), (99.75, 62)] {
        eprintln!("row: {:?}", (stamp, rows));
        let inside_the_baseline = burst_before_a_stop_at_the_run_windows_start(stamp, rows);
        let fixture = planted(&[&error, &inside_the_baseline]);
        judging.assert_pair(&fixture, "COMPLETED", "HELD");
    }
    let after_the_baseline = burst(111.5, 40);
    let fixture = planted(&[&error, &after_the_baseline]);
    let record = judging.assert_pair(&fixture, "COMPLETED", "HELD");
    assert_eq!(
        detail(&record, "origin-load"),
        [
            "each interval from 112 stays within 1 requests/s above the baseline's 11 requests in 100 s; \
             the highest observed interval [112, 160) holds 3 origin requests in 48 s, 40 more within \
             the clock error of the stop"
        ]
    );
    let none_before = requests_around_the_stops_interval(0);
    judging.assert_pair(&planted(&[&error, &none_before]), "COMPLETED", "HELD");
    let early = s5_activation("h4", 3, 103.5);
    judging.assert_pair(&planted(&[&error, &early]), "COMPLETED", "HELD");
    let late = s5_activation("h4", 3, 106.5);
    judging.assert_disproven(&planted(&[&error, &late]), &TENURE, "COMPLETED");
    let undecided: [(&str, Boxed, &[&str]); 15] = [
        (
            "a first hit beside the takeover write",
            Box::new(witness_rows("img/k1", &[("h2", int(124), "hit")])),
            &["witness-first-hit"],
        ),
        (
            "origin requests beside the stop",
            Box::new(burst(111.5, 80)),
            &["origin-load"],
        ),
        (
            "a blocker beside the drain's end",
            Box::new(blocker_at_the_drains_end(drain, 0)),
            &["standby-again"],
        ),
        (
            "a blocker beside the drain's start",
            Box::new(s4_blocked_at(float(112.5))),
            &["standby-again"],
        ),
        (
            "a blocker the clock error before the drain's start",
            Box::new(s4_blocked_at(int(111))),
            &["standby-again"],
        ),
        (
            "a blocker the clock error past the drain's end",
            Box::new(blocker_at_the_drains_end(drain, 1)),
            &["standby-again"],
        ),
        (
            "an origin request beside the first hit",
            Box::new(origin_request(float(139.5), "img/k1")),
            &["no-origin-before-hit"],
        ),
        (
            "one origin request beside the stop, alone in a half-second interval",
            Box::new(lone_request_near_the_stop),
            &["origin-load"],
        ),
        (
            "an origin request beside the stop, stamped in the interval before the stop's",
            Box::new(requests_around_the_stops_interval(1)),
            &["origin-load"],
        ),
        (
            "origin requests beside the stop, stamped before the run window",
            Box::new(burst_before_a_stop_at_the_run_windows_start(99.75, 200)),
            &["origin-load"],
        ),
        (
            "origin requests beside the stop, stamped in the baseline window, that pass the bound \
             only over the baseline without them",
            Box::new(burst_before_a_stop_at_the_run_windows_start(99.75, 150)),
            &["origin-load"],
        ),
        (
            "the fewest such requests that pass the bound over the baseline without them",
            Box::new(burst_before_a_stop_at_the_run_windows_start(99.75, 63)),
            &["origin-load"],
        ),
        (
            "such requests, and a later interval that passes the bound only over the baseline \
             without them",
            Box::new(burst_and_a_later_flood),
            &["origin-load"],
        ),
        (
            "an activation by a host no version names owner, beside the roles read",
            Box::new(s5_activation("h4", 3, 104.5)),
            &TENURE,
        ),
        (
            "a tenure activated a second time beside the roles read",
            Box::new(s5_activation("h3", 2, 104.5)),
            &TENURE,
        ),
    ];
    for (name, plant, rules) in &undecided {
        eprintln!("row: {name:?}");
        let fixture = planted(&[&error, plant.as_ref()]);
        let record = judging.assert_pair(&fixture, "COMPLETED", "INCONCLUSIVE");
        assert_eq!(results(&record, "unobserved"), names(rules), "{name}");
    }
    let (_, record) = judging.record(&planted(&[&error, &burst_and_a_later_flood]));
    let baseline =
        "against the baseline's 161 in 100 s, 150 of them within the clock error of the stop";
    assert_eq!(
        detail(&record, "origin-load"),
        [
            format!(
                "[100.5, 160) holds 3 origin requests in 59.5 s, 151 more within the clock error \
                 of the stop, {baseline}"
            ),
            format!("[190, 220) holds 71 origin requests in 30 s {baseline}"),
        ]
    );
    judging.assert_pair(
        &planted(&[&error, &read_beside_a_version]),
        "COMPLETED",
        "HELD",
    );
    let changed = planted(&[&error, &changed_after_the_version_the_read_names]);
    judging.assert_disproven(&changed, &["no-generation-change"], "COMPLETED");
    let enrolled = enrolled_late_in_a_drain_from_a_write_at_the_stop(drain);
    judging.assert_pair(&planted(&[&error, &enrolled]), "COMPLETED", "HELD");
    judging.assert_refused(
        &planted(&[&read_beside_a_version]),
        "other than its last version",
        None,
    );
    for stamp in [105.5, 110.5] {
        eprintln!("row: {:?}", stamp);
        let moved = s4_standby_moved_at(float(stamp));
        let fixture = planted(&[&error, &moved]);
        let record = judging.assert_pair(&fixture, "FAILED_TO_INJECT", "INCONCLUSIVE");
        assert!(
            within(&record) > 0,
            "a role change at {stamp}: {:?}",
            reach_detail(&record)
        );
    }
}

fn taken_over_at(stamp: Value) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| fixture.version("s1", 125, &[("time", stamp.clone())])
}

fn standby_moved_and_back(stamp: Value) -> impl Fn(&mut Fixture) {
    at(
        "s4",
        &[
            &[("time", stamp), ("standby", text("h3"))],
            &[("time", float(104.5)), ("standby", text("h1"))],
        ],
        Some(180),
    )
}

#[test]
fn a_role_change_stamped_the_clock_error_from_the_roles_read_or_the_stop_fails_to_inject() {
    let judging = Judging::blocked_alone();
    let error = error();
    let within_rows: [(&str, Boxed); 2] = [
        ("the stop", Box::new(taken_over_at(int(111)))),
        ("the roles read", Box::new(standby_moved_and_back(int(104)))),
    ];
    for (name, plant) in &within_rows {
        eprintln!("row: {name:?}");
        let fixture = planted(&[&error, plant.as_ref()]);
        let record = judging.assert_pair(&fixture, "FAILED_TO_INJECT", "INCONCLUSIVE");
        assert_eq!(
            within(&record),
            1,
            "a role change the clock error from {name}"
        );
    }
    let beyond_rows: [(&str, Boxed); 2] = [
        ("the stop", Box::new(taken_over_at(float(111.25)))),
        (
            "the roles read",
            Box::new(standby_moved_and_back(float(103.75))),
        ),
    ];
    for (name, plant) in &beyond_rows {
        eprintln!("row: {name:?}");
        judging.assert_pair(&planted(&[&error, plant.as_ref()]), "COMPLETED", "HELD");
    }
    let at_the_request = taken_over_at(int(110));
    judging.assert_pair(&planted(&[&at_the_request]), "COMPLETED", "HELD");
}

fn first_get_at(stamp: Value) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| {
        update(
            &mut fixture.rows("witness.jsonl")[0],
            &[("time", stamp.clone())],
        )
    }
}

fn owned_by(
    first: (&'static str, &'static str),
    second: (&'static str, &'static str),
) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| {
        let last = fixture.records("s5")[0].clone();
        let versions = vec![
            with(
                &last,
                &[
                    ("time", float(104.3)),
                    ("owner", text(first.0)),
                    ("standby", text(first.1)),
                ],
            ),
            with(
                &last,
                &[
                    ("time", float(104.6)),
                    ("owner", text(second.0)),
                    ("standby", text(second.1)),
                ],
            ),
        ];
        fixture.put("records/s5.jsonl", Value::Array(versions));
    }
}

#[test]
fn a_stamp_within_the_clock_error_before_a_controllers_mark_is_read_and_not_refused() {
    let judging = Judging::blocked_alone();
    let error = error();
    for stamp in [int(109), float(109.5)] {
        eprintln!("row: {:?}", stamp);
        let get = first_get_at(stamp);
        judging.assert_pair(&planted(&[&error, &get]), "COMPLETED", "HELD");
    }
    let precedes = "witness.jsonl line 1 precedes the stop";
    let early = first_get_at(float(108.75));
    judging.assert_refused(&planted(&[&error, &early]), precedes, None);
    let unerred = first_get_at(float(109.5));
    judging.assert_refused(&planted(&[&unerred]), precedes, None);
    for stamp in [int(104), float(104.5)] {
        eprintln!("row: {:?}", stamp);
        let moved = s4_standby_moved_at(stamp);
        let fixture = planted(&[&error, &moved]);
        let record = judging.assert_pair(&fixture, "FAILED_TO_INJECT", "INCONCLUSIVE");
        assert_eq!(within(&record), 1, "{:?}", reach_detail(&record));
    }
    let last_version = "other than its last version";
    let moved = s4_standby_moved_at(float(103.75));
    judging.assert_refused(&planted(&[&error, &moved]), last_version, None);
    let moved = s4_standby_moved_at(float(104.5));
    judging.assert_refused(&planted(&[&moved]), last_version, None);
    let h4_then_h3 = owned_by(("h4", "h3"), ("h3", "h4"));
    // The s5 version at 50 names h4 as owner and is the last version known to precede the roles read.
    let h4_since_50 = |fixture: &mut Fixture| {
        let moved = [("owner", text("h4")), ("standby", text("h3"))];
        let first = with(&fixture.records("s5")[0], &moved);
        h4_then_h3(fixture);
        fixture.records("s5").insert(0, first);
    };
    let fixture = planted(&[&error, &h4_since_50]);
    let record = judging.assert_pair(&fixture, "FAILED_TO_INJECT", "INCONCLUSIVE");
    assert_eq!(*field(field(&record, "reach"), "met"), Value::Bool(false));
    assert_eq!(results(&record, "held"), names(&SAFETY));
    assert_eq!(
        *field(entry(&record, "others-keep-owner"), "guardrail"),
        Value::Null
    );
    // With no version surely before the read, the read can name a version ahead of the file that
    // equals the one at 104.6, and the version at 104.3 then follows the read.
    let fixture = planted(&[&error, &h4_then_h3]);
    let record = judging.assert_pair(&fixture, "FAILED_TO_INJECT", "INCONCLUSIVE");
    assert_eq!(
        results(&record, "held"),
        names(&["no-volume-created", "no-replacement-receipt"])
    );
    assert_eq!(
        detail(&record, "no-generation-change"),
        [
            "records/s5.jsonl covers no version of s5 surely before the roles read, so a version \
             ahead of the one the read names may follow the read"
        ]
    );
    assert_eq!(
        *field(entry(&record, "others-keep-owner"), "guardrail"),
        Value::Null
    );
    let h3_then_h4 = owned_by(("h3", "h4"), ("h4", "h3"));
    let swapped = planted(&[&error, &h3_then_h4]);
    let record = judging.assert_disproven(&swapped, &TENURE, "HALTED");
    assert_eq!(*field(field(&record, "reach"), "met"), Value::Bool(false));
    let named = entry(&record, "others-keep-owner");
    assert_eq!(*field(named, "result"), text("unobserved"));
    assert_eq!(
        *field(named, "guardrail"),
        text(guardrail("others-keep-owner"))
    );
}

#[test]
fn a_blocker_stamped_the_clock_error_inside_a_drains_end_is_undecided() {
    let judging = Judging::blocked_alone();
    let error = error();
    let end = 112 + drain(&judging);
    for stamp in [int(113), int(end - 1)] {
        eprintln!("row: {:?}", stamp);
        let blocked_at = s4_blocked_at(stamp);
        let fixture = planted(&[&error, &blocked_at]);
        let record = judging.assert_pair(&fixture, "COMPLETED", "INCONCLUSIVE");
        assert_eq!(results(&record, "unobserved"), names(&["standby-again"]));
    }
    for stamp in [float(113.25), float(end as f64 - 1.25)] {
        eprintln!("row: {:?}", stamp);
        let blocked_at = s4_blocked_at(stamp);
        judging.assert_pair(&planted(&[&error, &blocked_at]), "COMPLETED", "HELD");
    }
    for stamp in [int(112), int(end)] {
        eprintln!("row: {:?}", stamp);
        let blocked_at = s4_blocked_at(stamp);
        judging.assert_pair(&planted(&[&blocked_at]), "COMPLETED", "HELD");
    }
    // The absence of an enrollment and a blocker alone contradicts the rule, and a log that starts
    // late can lack the blocker: one collected from 140 lacks s4's blocker at 130. With the stopped
    // report at 100.5 the rule reads each blocker from 99.5 on, and a log collected from 100 lacks
    // one at 99.7.
    let blockers_from = |start: Value| {
        move |fixture: &mut Fixture| {
            let from = number(&start);
            fixture.rows("blockers.jsonl").retain(|b| time(b) >= from);
            collected("blockers.jsonl", "from", start.clone())(fixture);
        }
    };
    let (inside, before) = (s4_blocked_at(int(130)), s4_blocked_at(float(99.7)));
    let late: [(&str, Plants<'_>, i64, &str, &str); 2] = [
        (
            "a blocker inside the drain",
            vec![&inside],
            140,
            "HELD",
            "100",
        ),
        (
            "a blocker the clock error before the stop",
            vec![&error, &stop_at_the_run_windows_start, &before],
            100,
            "INCONCLUSIVE",
            "99.5",
        ),
    ];
    for (name, plants, start, whole, low) in &late {
        eprintln!("row: {name:?}");
        judging.assert_pair(&planted(plants), "COMPLETED", whole);
        let from = blockers_from(int(*start));
        let mut short = plants.clone();
        short.push(&from);
        let record = judging.assert_pair(&planted(&short), "COMPLETED", "INCONCLUSIVE");
        assert_eq!(results(&record, "unobserved"), names(&["standby-again"]));
        assert_eq!(
            detail(&record, "standby-again"),
            [format!(
                "the collection of blockers.jsonl spans [{start}, 400], short of [{low}, 400)"
            )],
            "{name}"
        );
    }
    let whole = blockers_from(float(99.5));
    let unenrolled_s4 = |fixture: &mut Fixture| drop(fixture.records("s4").pop());
    let plants: Plants<'_> = vec![
        &error,
        &stop_at_the_run_windows_start,
        &whole,
        &unenrolled_s4,
    ];
    judging.assert_disproven(&planted(&plants), &["standby-again"], "COMPLETED");
}

fn s1_taken_over_and_enrolled(write: f64, drain: i64, past: f64) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| {
        fixture.version("s1", 125, &[("time", float(write))]);
        let enrolled = write + drain as f64 + past;
        fixture.version("s1", 150, &[("time", float(enrolled))]);
    }
}

fn stopped_and_enrolled_at(stamp: f64, shard: &'static str, version: i64) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| {
        update(
            fixture.file("injection/stopped.json"),
            &[("time", float(stamp))],
        );
        let standby = if shard == "s1" { "h4" } else { "h3" };
        fixture.version(
            shard,
            version,
            &[("time", float(stamp)), ("standby", text(standby))],
        );
        for a in fixture.activations("h2").iter_mut() {
            if *field(a, "shard") == text(shard)
                && number(field(a, "time")) == number(&int(version))
            {
                update(a, &[("time", float(stamp))]);
            }
        }
        fixture
            .records(shard)
            .retain(|v| time(v) <= number(&float(stamp)));
    }
}

/// 112.3 as a double lies below its decimal value: an enrollment stamped the drain and the clock
/// error past the stop can still fall inside the drain.
fn enrolled_the_clock_error_past_the_drain(drain: i64) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| {
        update(
            fixture.file("injection/stopped.json"),
            &[("time", float(112.3))],
        );
        let enrolled = 112.3 + drain as f64 + 1.0;
        fixture.version("s4", 180, &[("time", float(enrolled))]);
    }
}

fn enrolled_at(stamp: f64) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| {
        fixture.version("s1", 125, &[("time", float(112.25))]);
        fixture.version("s1", 150, &[("time", float(stamp))]);
    }
}

#[test]
fn a_takeover_write_within_the_clock_error_of_the_stop_leaves_the_drains_start_undecided() {
    let judging = Judging::blocked_alone();
    let drain = drain(&judging);
    let error = error();
    let drain_only = names(&["standby-again"]);
    let near = s1_taken_over_and_enrolled(112.5, drain, 0.5);
    let record = judging.assert_pair(&planted(&[&error, &near]), "COMPLETED", "INCONCLUSIVE");
    assert_eq!(results(&record, "unobserved"), drain_only);
    for (write, past) in [(112.5, 1.5), (113.25, 0.5)] {
        eprintln!("row: {:?}", (write, past));
        let late = s1_taken_over_and_enrolled(write, drain, past);
        judging.assert_disproven(&planted(&[&error, &late]), &["standby-again"], "COMPLETED");
    }
    let sure = s1_taken_over_and_enrolled(113.25, drain, 0.0);
    judging.assert_pair(&planted(&[&error, &sure]), "COMPLETED", "HELD");
    judging.assert_disproven(&planted(&[&near]), &["standby-again"], "COMPLETED");
    // 112.2 as a double lies above its decimal value; with no clock error a version stamped at the
    // stop's own time stays inside the drain.
    for (shard, version) in [("s4", 180), ("s1", 125)] {
        eprintln!("row: {:?}", shard);
        let enrolled = stopped_and_enrolled_at(112.2, shard, version);
        judging.assert_pair(&planted(&[&enrolled]), "COMPLETED", "HELD");
    }
    let mut fixture = Fixture::held();
    assert_eq!(*field(&fixture.records("s4")[1], "time"), int(180));
    let past = enrolled_the_clock_error_past_the_drain(drain);
    let record = judging.assert_pair(&planted(&[&error, &past]), "COMPLETED", "INCONCLUSIVE");
    assert_eq!(results(&record, "unobserved"), drain_only);
    let early = enrolled_at(112.5);
    let record = judging.assert_pair(&planted(&[&error, &early]), "COMPLETED", "INCONCLUSIVE");
    assert_eq!(results(&record, "unobserved"), drain_only);
    let later = enrolled_at(113.25);
    judging.assert_pair(&planted(&[&error, &later]), "COMPLETED", "HELD");
    judging.assert_pair(&planted(&[&early]), "COMPLETED", "HELD");
}

#[test]
fn a_get_within_the_clock_error_of_the_stop_leaves_the_keys_later_gets_graded() {
    let judging = Judging::blocked_alone();
    let error = error();
    let near = ("h2", int(113), "miss");
    let hit = witness_rows("img/k3", &[near.clone(), ("h2", int(142), "hit")]);
    judging.assert_pair(&planted(&[&error, &hit]), "COMPLETED", "HELD");
    let elsewhere = witness_rows(
        "img/k3",
        &[
            near.clone(),
            ("h3", int(140), "hit"),
            ("h2", int(350), "hit"),
        ],
    );
    judging.assert_disproven(
        &planted(&[&error, &elsewhere]),
        &["witness-first-hit"],
        "COMPLETED",
    );
    let requested = origin_request(int(120), "img/k3");
    let fixture = planted(&[&error, &hit, &requested]);
    judging.assert_disproven(&fixture, &["no-origin-before-hit"], "COMPLETED");
    let missed = witness_rows("img/k3", &[near.clone(), ("h2", int(142), "miss")]);
    judging.assert_disproven(
        &planted(&[&error, &missed]),
        &["witness-first-hit"],
        "COMPLETED",
    );
    let undecided: [_; 3] = [
        (
            "a hit beside the stop, then a hit on another host",
            vec![("h2", int(113), "hit"), ("h3", int(140), "hit")],
        ),
        (
            "a hit beside the stop, then a hit on the successor",
            vec![("h2", int(113), "hit"), ("h2", int(142), "hit")],
        ),
        ("no GET but one beside the stop", vec![near.clone()]),
    ];
    for (name, rows) in &undecided {
        eprintln!("row: {name:?}");
        let rows = witness_rows("img/k3", rows);
        let fixture = planted(&[&error, &rows]);
        let record = judging.assert_pair(&fixture, "COMPLETED", "INCONCLUSIVE");
        assert_eq!(results(&record, "unobserved"), names(&WITNESS), "{name}");
        assert_eq!(
            detail(&record, "witness-first-hit"),
            ["witness key img/k3 has a hit, or its only GETs, within the clock error of the stop"],
            "{name}"
        );
    }
    // With the stopped report at 100.5, a hit stamped 99.75, before the run window, can follow the stop
    // and be img/k1's first hit after it. A hit stamped 99.25 precedes the stop beyond the clock error,
    // and a miss at 99.75 leaves the hit at 140 as img/k1's first hit after the stop.
    let later_hit = ("h2", int(140), "hit");
    let before_the_window: [(&str, (&str, Value, &str), bool); 3] = [
        ("a hit beside the stop", ("h3", float(99.75), "hit"), true),
        (
            "a hit surely before the stop",
            ("h3", float(99.25), "hit"),
            false,
        ),
        (
            "a miss beside the stop",
            ("h3", float(99.75), "miss"),
            false,
        ),
    ];
    for (name, first, undecided) in &before_the_window {
        eprintln!("row: {name:?}");
        let rows = witness_rows("img/k1", &[first.clone(), later_hit.clone()]);
        let fixture = planted(&[&error, &stop_at_the_run_windows_start, &rows]);
        let verdict = if *undecided { "INCONCLUSIVE" } else { "HELD" };
        let record = judging.assert_pair(&fixture, "COMPLETED", verdict);
        let (unobserved, sentence) = if *undecided {
            (
                names(&WITNESS),
                "witness key img/k1 has a hit, or its only GETs, within the clock error of the stop",
            )
        } else {
            (
                names(&[]),
                "each witness key is first hit on its successor with its pinned digest",
            )
        };
        assert_eq!(results(&record, "unobserved"), unobserved, "{name}");
        assert_eq!(detail(&record, "witness-first-hit"), [sentence], "{name}");
    }
    // The two witness rules need their logs from the earliest stamp they read: 99.5 with the stopped
    // report at 100.5 and a clock error of 1, and the run window's start, 100, under the fixture's stop
    // at 112. For both stop times, origin-load needs origin log coverage from the baseline window's start.
    let hit_at_140 = witness_rows("img/k1", std::slice::from_ref(&later_hit));
    let beside: Plants<'_> = vec![&stop_at_the_run_windows_start, &hit_at_140];
    let beyond: Plants<'_> = vec![&hit_at_140];
    let origin = ["origin-load", "no-origin-before-hit"];
    type Collected<'p> = (
        &'p str,
        &'p Plants<'p>,
        &'static str,
        Value,
        &'p [&'p str],
        Option<&'p str>,
    );
    let spans: [Collected<'_>; 8] = [
        (
            "the witness log from the run window's start",
            &beside,
            "witness.jsonl",
            int(100),
            &WITNESS,
            Some("[100, 400], short of [99.5, 400)"),
        ),
        (
            "the witness log from inside the clock error before the stop",
            &beside,
            "witness.jsonl",
            float(99.75),
            &WITNESS,
            Some("[99.75, 400], short of [99.5, 400)"),
        ),
        (
            "the witness log from the clock error before the stop",
            &beside,
            "witness.jsonl",
            float(99.5),
            &[],
            None,
        ),
        (
            "the origin log from inside the clock error before the stop",
            &beside,
            "origin.jsonl",
            float(99.75),
            &origin,
            None,
        ),
        (
            "the origin log from the clock error before the stop",
            &beside,
            "origin.jsonl",
            float(99.5),
            &["origin-load"],
            None,
        ),
        (
            "the provider log from the run window's start",
            &beside,
            "provider.jsonl",
            int(100),
            &[],
            None,
        ),
        (
            "the witness log from the run window's start, the stop beyond the clock error after it",
            &beyond,
            "witness.jsonl",
            int(100),
            &[],
            None,
        ),
        (
            "the witness log from inside the run window, the stop beyond the clock error after it",
            &beyond,
            "witness.jsonl",
            int(105),
            &WITNESS,
            Some("[105, 400], short of [100, 400)"),
        ),
    ];
    for (name, plants, rel, start, unobserved, span) in &spans {
        eprintln!("row: {name:?}");
        let from = collected(rel, "from", start.clone());
        let mut all: Plants<'_> = vec![&error];
        all.extend(plants.iter().copied());
        all.push(&from);
        let verdict = if unobserved.is_empty() {
            "HELD"
        } else {
            "INCONCLUSIVE"
        };
        let record = judging.assert_pair(&planted(&all), "COMPLETED", verdict);
        assert_eq!(results(&record, "unobserved"), names(unobserved), "{name}");
        if let Some(span) = span {
            assert_eq!(
                detail(&record, "witness-first-hit"),
                [format!("the collection of witness.jsonl spans {span}")],
                "{name}"
            );
        }
    }
    // origin-load counts a request within the clock error of the stop as a possible request after it,
    // one stamped before both windows included. With the baseline window [99.8, 100) and the roles read
    // at 99.9, an origin log collected from 99.8 lacks a request stamped 99.6, and 70 of them, which a
    // log collected from 99.5 holds, could fall in [100.5, 160) and exceed the bound, leaving origin-load unobserved.
    let baseline_beside_the_stop = |fixture: &mut Fixture| {
        let window = [("start", float(99.8)), ("end", int(100))];
        update(field_mut(fixture.package(), "baseline"), &window);
        update(fixture.roles(), &[("time", float(99.9))]);
    };
    let origin_log_from = |start: f64, requests: usize| {
        move |fixture: &mut Fixture| {
            let from = number(&float(start));
            fixture.rows("origin.jsonl").retain(|r| time(r) >= from);
            burst(99.6, requests)(fixture);
            collected("origin.jsonl", "from", float(start))(fixture);
        }
    };
    let logs: [(&str, Boxed, &[&str]); 3] = [
        (
            "from the baseline window's start",
            Box::new(origin_log_from(99.8, 0)),
            &origin,
        ),
        (
            "from the clock error before the stop",
            Box::new(origin_log_from(99.5, 0)),
            &[],
        ),
        (
            "from the clock error before the stop, with 70 requests at 99.6",
            Box::new(origin_log_from(99.5, 70)),
            &["origin-load"],
        ),
    ];
    for (name, plant, unobserved) in &logs {
        eprintln!("row: {name:?}");
        let fixture = planted(&[
            &error,
            &stop_at_the_run_windows_start,
            &baseline_beside_the_stop,
            plant.as_ref(),
        ]);
        let verdict = if unobserved.is_empty() {
            "HELD"
        } else {
            "INCONCLUSIVE"
        };
        let record = judging.assert_pair(&fixture, "COMPLETED", verdict);
        assert_eq!(results(&record, "unobserved"), names(unobserved), "{name}");
        if unobserved.len() == 2 {
            assert_eq!(
                detail(&record, "origin-load"),
                ["the collection of origin.jsonl spans [99.8, 400], short of [99.5, 400)"],
                "{name}"
            );
        }
    }
    // img/k2's successor is h3. A hit within the clock error of the stop leaves the key unjudged
    // regardless of later GETs, whether the early hit falls inside the run window or before it. Without
    // the early hit, the hit on h2 at 141 contradicts the rule.
    let on_h2 = ("h2", int(141), "hit");
    let inside = witness_rows("img/k2", &[("h2", float(112.5), "hit"), on_h2.clone()]);
    let before = witness_rows("img/k2", &[("h2", float(99.75), "hit"), on_h2.clone()]);
    let early: [(&str, Plants<'_>); 2] = [
        ("inside the run window", vec![&error, &inside]),
        (
            "before the run window",
            vec![&error, &stop_at_the_run_windows_start, &before],
        ),
    ];
    for (name, plants) in &early {
        eprintln!("row: {name:?}");
        let record = judging.assert_pair(&planted(plants), "COMPLETED", "INCONCLUSIVE");
        assert_eq!(results(&record, "unobserved"), names(&WITNESS), "{name}");
    }
    let alone = witness_rows("img/k2", &[on_h2]);
    let fixture = planted(&[&error, &stop_at_the_run_windows_start, &alone]);
    judging.assert_disproven(&fixture, &["witness-first-hit"], "COMPLETED");
}

fn recorded(changes: Vec<(&'static str, Value)>) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| {
        let stopped = fixture.file("injection/stopped.json");
        update(field_mut(stopped, "request"), &changes);
    }
}

#[test]
fn the_control_planes_record_of_the_request_matches_the_stop_request_within_the_clock_error() {
    let judging = Judging::blocked_alone();
    let rows = [
        vec![("time", int(111))],
        vec![("identity", text("another-role"))],
        vec![("instance", text("i-h2"))],
    ];
    for changes in rows {
        eprintln!("row: {:?}", changes);
        let plant = recorded(changes);
        judging.assert_pair(&planted(&[&plant]), "FAILED_TO_INJECT", "INCONCLUSIVE");
    }
    let (late, error) = (recorded(vec![("time", int(111))]), error());
    judging.assert_pair(&planted(&[&late, &error]), "COMPLETED", "HELD");
}

#[test]
fn coverage_counts_every_file_and_a_short_span_leaves_its_rules_unobserved() {
    let judging = Judging::blocked_alone();
    let counts = [
        ("3", "counts 3 lines"),
        ("9007199254740992", "counts 9007199254740992 lines"),
        ("9007199254740993", "lines is no count of the layout"),
    ];
    for (lines, words) in counts {
        let count = edits(vec![
            Edit::Keep(Stale::Coverage),
            Edit::Set("coverage.json", "origin.jsonl:lines", lines),
        ]);
        judging.assert_refused(&planted(&[&count]), words, None);
    }
    let dropped = stale_spans(|spans: &mut Object| {
        spans.remove("witness.jsonl").expect("the span stands");
    });
    judging.assert_refused(&planted(&[&dropped]), "not exactly the observeds", None);
    let added = stale_spans(|spans: &mut Object| {
        let copied = spans
            .get("records/s1.jsonl")
            .expect("the span stands")
            .clone();
        spans.insert("records/s9.jsonl", copied);
    });
    judging.assert_refused(&planted(&[&added]), "not exactly the observeds", None);
    let short = stale_span("provider.jsonl", "to", int(300));
    let record = judging.assert_pair(&planted(&[&short]), "COMPLETED", "INCONCLUSIVE");
    let volume = names(&["no-volume-created"]);
    assert_eq!(results(&record, "unobserved"), volume);
    let empty = stale_spans(|spans: &mut Object| {
        let span = spans.get_mut("provider.jsonl").expect("the span stands");
        update(span, &[("from", int(0)), ("to", int(0))]);
    });
    let record = judging.assert_pair(&planted(&[&empty]), "COMPLETED", "INCONCLUSIVE");
    assert_eq!(results(&record, "unobserved"), volume);
    let created = control("no-volume-created");
    judging.assert_disproven(
        &planted(&[&created, &short]),
        &["no-volume-created"],
        "COMPLETED",
    );
    let backwards = stale_span("witness.jsonl", "from", int(500));
    judging.assert_refused(&planted(&[&backwards]), "backwards", None);
    let rows: [(&str, Boxed, BTreeSet<String>); 2] = [
        (
            "the origin log from inside the baseline window",
            Box::new(stale_span("origin.jsonl", "from", int(50))),
            names(&["origin-load"]),
        ),
        (
            "a shard's record history short of the run window's end",
            Box::new(stale_span("records/s5.jsonl", "to", int(399))),
            records(),
        ),
    ];
    for (name, plant, rules) in &rows {
        eprintln!("row: {name:?}");
        let record = judging.assert_pair(&planted(&[plant.as_ref()]), "COMPLETED", "INCONCLUSIVE");
        assert_eq!(results(&record, "unobserved"), *rules, "{name}");
    }
}

/// The entry of `rule` as its result, its guardrail, its flag and its detail.
fn judged_entry(judging: &Judging, rule: &str, plants: &[Plant<'_>]) -> Entry {
    let (_, record) = judging.record(&planted(plants));
    let entry = entry(&record, rule);
    (
        field(entry, "result").clone(),
        field(entry, "guardrail").clone(),
        field(entry, "past_stop_condition").clone(),
        detail(&record, rule),
    )
}

fn origin_entry(judging: &Judging, plants: &[Plant<'_>]) -> Entry {
    judged_entry(judging, "origin-load", plants)
}

fn origin_disproven(rate: &str) -> Entry {
    let named = text(guardrail("origin-load"));
    let past = Value::Bool(true);
    (text("disproven"), named, past, vec![rate.to_owned()])
}

fn unobserved_entry(lines: &[&str]) -> Entry {
    let lines = lines.iter().map(|line| (*line).to_owned()).collect();
    (text("unobserved"), Value::Null, Value::Bool(false), lines)
}

/// The detail of an excess that origin requests in the stretch `lacking` of the baseline window `window` undo.
fn undone(
    interval: &str,
    (by, lacking): (&str, &str),
    window: &str,
    at: &str,
    cap: &str,
) -> String {
    format!(
        "an excess of {interval} above the baseline's rate is not established: {by} leaves out {lacking} of \
         the baseline window {window}, and requests at {at} would undo it, with {cap} on their count"
    )
}

const LOG: &str = "the collection of origin.jsonl";
const END: &str = "the end of observation";
const NO_CAP: &str = "no cap";

/// A bound of 0.05 requests/s lies between 2 requests in 30 s over an empty baseline and the same 2 over a
/// baseline of 2 requests in 100 s.
fn low_bound(fixture: &mut Fixture) {
    let budgets = field_mut(fixture.package(), "working_budgets");
    update(budgets, &[("origin-load", float(0.05))]);
}

fn requested_at(stamps: &[f64]) -> impl Fn(&mut Fixture) + use<> {
    let named = |at: &f64| (*at, format!("img/other-{at}"));
    origin_rows(stamps.iter().map(named).collect())
}

/// A request that the origin log may lack ahead of every graded interval raises the baseline's rate alone, and
/// enough of them undo any excess. Each graded interval here lies behind the baseline window, so an excess over a
/// log collected from inside that window is withheld.
#[test]
fn an_excess_over_a_baseline_collected_in_part_leaves_origin_load_unobserved() {
    let judging = Judging::blocked_alone();
    let both = requested_at(&[10.0, 11.0, 200.0, 201.0]);
    let none_before = requested_at(&[200.0, 201.0]);
    let one_after = requested_at(&[10.0, 11.0, 200.0]);
    let from_50 = collected_from("origin.jsonl", int(50));
    let from_70 = collected_from("origin.jsonl", int(70));
    let short = "the collection of origin.jsonl spans [50, 400], short of [0, 400)";
    let unverified = undone("[190, 220)", (LOG, "[0, 50)"), "[0, 100)", "0", NO_CAP);
    let to_the_half = undone("[190, 220)", (LOG, "[0, 0.5)"), "[0, 100)", "0", NO_CAP);
    judging.assert_pair(&planted(&[&low_bound, &both]), "COMPLETED", "HELD");
    let (two_early, error) = (requested_at(&[0.1, 0.2, 200.0, 201.0]), error());
    let from_half = collected_from("origin.jsonl", float(0.5));
    let arms: [(&str, Plants<'_>, _); 6] = [
        (
            "collected from inside the baseline window, without its two requests",
            vec![&low_bound, &both, &from_50],
            unobserved_entry(&[short, &unverified]),
        ),
        (
            "collected from within the clock error behind the baseline window's start, without its two \
             requests",
            vec![&low_bound, &error, &two_early, &from_half],
            unobserved_entry(&[
                "the collection of origin.jsonl spans [0.5, 400], short of [0, 400)",
                &to_the_half,
            ]),
        ),
        (
            "collected whole, with no request in the baseline window",
            vec![&low_bound, &none_before],
            origin_disproven(
                "[190, 220) holds 2 origin requests in 30 s against the baseline's 0 in 100 s",
            ),
        ),
        (
            "collected from inside the baseline window, with no interval above the bound",
            vec![&low_bound, &one_after, &from_50],
            unobserved_entry(&[short]),
        ),
        (
            "collected from inside the baseline window under an unmet reach",
            vec![&stands_by_for_none, &low_bound, &both, &from_50],
            unobserved_entry(&[UNMET, short, &unverified]),
        ),
        (
            "collected from the baseline window's start, behind the run window's",
            vec![
                &run_from_before_the_baseline,
                &low_bound,
                &none_before,
                &from_70,
            ],
            origin_disproven(
                "[190, 220) holds 2 origin requests in 30 s against the baseline's 0 in 30 s",
            ),
        ),
    ];
    for (name, plants, expected) in &arms {
        assert_eq!(origin_entry(&judging, plants), *expected, "{name}");
    }
}

/// A collection holds each request of the baseline window from a start at or before the window's to an end at or
/// behind the window's, and may lack requests behind an earlier end, from the first stamp behind it on. With no
/// stop shown, `origin-load` reads its guardrail from the run window's start,
/// here 40, ahead of the baseline window [70, 100).
#[test]
fn a_log_that_ends_inside_the_baseline_window_or_starts_behind_it_leaves_an_excess_unverified() {
    let judging = Judging::blocked_alone();
    let (before, after) = (requested_at(&[50.0, 51.0]), requested_at(&[200.0, 201.0]));
    let (two_late, to_99_and_a_half) = (
        requested_at(&[50.0, 51.0, 99.6, 99.7]),
        collected("origin.jsonl", "to", float(99.5)),
    );
    let error = error();
    let rate = "[40, 70) holds 2 origin requests in 30 s against the baseline's 0 in 30 s";
    let (to_99, to_100) = (
        collected("origin.jsonl", "to", int(99)),
        collected("origin.jsonl", "to", int(100)),
    );
    let load = text(guardrail("origin-load"));
    let confirmed = (
        text("unobserved"),
        load,
        Value::Bool(true),
        vec![UNMET.to_owned(), rate.to_owned()],
    );
    let run_from_40: Plants<'_> = vec![
        &run_from_before_the_baseline,
        &unstopped,
        &low_bound,
        &before,
    ];
    let from_110 = collected_from("origin.jsonl", int(110));
    let rows: [(&str, Plants<'_>, _); 4] = [
        (
            "to the baseline window's end",
            [run_from_40.as_slice(), &[&to_100]].concat(),
            confirmed,
        ),
        (
            "to just inside the baseline window",
            [run_from_40.as_slice(), &[&to_99]].concat(),
            unobserved_entry(&[
                UNMET,
                "the collection of origin.jsonl spans [0, 99], short of [40, 400)",
                &undone(
                    "[40, 70)",
                    (LOG, "(99, 100)"),
                    "[70, 100)",
                    "99.00000000000001",
                    NO_CAP,
                ),
            ]),
        ),
        (
            "to within the clock error ahead of the baseline window's end, without its two requests",
            vec![
                &run_from_before_the_baseline,
                &unstopped,
                &low_bound,
                &error,
                &two_late,
                &to_99_and_a_half,
            ],
            unobserved_entry(&[
                UNMET,
                "the collection of origin.jsonl spans [0, 99.5], short of [40, 400)",
                &undone(
                    "[40, 70)",
                    (LOG, "(99.5, 100)"),
                    "[70, 100)",
                    "99.50000000000001",
                    NO_CAP,
                ),
            ]),
        ),
        (
            "from behind the baseline window",
            vec![&low_bound, &after, &from_110],
            unobserved_entry(&[
                "the collection of origin.jsonl spans [110, 400], short of [0, 400)",
                &undone("[190, 220)", (LOG, "[0, 100)"), "[0, 100)", "0", NO_CAP),
            ]),
        ),
    ];
    for (name, plants, expected) in &rows {
        assert_eq!(origin_entry(&judging, plants), *expected, "{name}");
    }
}

fn unstopped(fixture: &mut Fixture) {
    fixture.drop_file("injection/stop.json");
    fixture.drop_file("injection/stopped.json");
}

/// The run window from `start` in intervals of `interval` seconds.
fn run_in(start: i64, interval: i64) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| {
        update(
            field_mut(fixture.package(), "run"),
            &[("start", int(start))],
        );
        update(fixture.package(), &[("interval", int(interval))]);
    }
}

/// The stopped report at 90 with no stop request, so a run window from 90 is graded from its start.
fn reported_stopped_at_90(fixture: &mut Fixture) {
    fixture.drop_file("injection/stop.json");
    let stopped = fixture.file("injection/stopped.json");
    update(stopped, &[("time", int(90))]);
}

/// 2^52, from which on no stamp lies between two whole seconds.
const FAR: i64 = 1 << 52;

/// No stop, the baseline window from 2 s ahead of [`FAR`] to 2 s behind it, the run window from [`FAR`] in two
/// intervals of 1.5 s, and three requests at [`FAR`], to which the log is collected.
fn far(fixture: &mut Fixture) {
    unstopped(fixture);
    let window = |start: i64, end: i64| row(&[("start", int(start)), ("end", int(end))]);
    let changes = [
        ("baseline", window(FAR - 2, FAR + 2)),
        ("run", window(FAR, FAR + 3)),
        ("interval", float(1.5)),
    ];
    update(fixture.package(), &changes);
    let sealed = fixture.file("injection/collected.json");
    update(sealed, &[("time", int(FAR + 3))]);
    let request = |key: &str| row(&[("time", int(FAR)), ("key", text(key))]);
    let requests = ["img/a", "img/b", "img/c"].map(request);
    fixture.put("origin.jsonl", Value::Array(requests.to_vec()));
    let span = field_mut(fixture.file("coverage.json"), "origin.jsonl");
    update(span, &[("from", int(FAR - 2)), ("to", int(FAR))]);
}

/// The evidence may lack requests of the baseline window outside the log's collection, as many as one likes, and
/// inside it behind the end of observation, at most as many as the rows that are not read. One more request raises
/// the baseline's rate by one over that window's length, and an interval's rate by one over its own length where
/// its stamp is surely in the interval and behind the stop. An excess stands where no count of them, wherever they
/// may lie, brings it within the bound. The bound is 1 request/s where no row names it.
#[test]
fn an_excess_stands_where_no_request_the_baseline_may_lack_undoes_it() {
    let judging = Judging::blocked_alone();
    let confirmed = |rate: &str| {
        (
            text("unobserved"),
            text(guardrail("origin-load")),
            Value::Bool(true),
            vec![UNMET.to_owned(), rate.to_owned()],
        )
    };
    let withheld = |gaps: &[&str], undone: String| {
        let lines = [&[UNMET], gaps, &[undone.as_str()]].concat();
        unobserved_entry(&lines)
    };
    let ended_at = |end: &str| format!("observation ends on the restoration at {end}");
    let (from_90, from_80, from_60) = (run_in(90, 10), run_in(80, 10), run_in(60, 10));
    let (at_92, at_82) = (requested_at(&[92.0; 12]), requested_at(&[82.0; 12]));
    let at_76 = requested_at(&[76.0; 20]);
    let at_92_and_99 = requested_at(&[[92.0; 12].as_slice(), &[99.0]].concat());
    let (two, four) = (
        requested_at(&[50.0, 51.0]),
        requested_at(&[50.0, 51.0, 99.0, 99.5]),
    );
    let (to_95, to_85) = (
        collected("origin.jsonl", "to", int(95)),
        collected("origin.jsonl", "to", int(85)),
    );
    // The span alone ends at 91: the log keeps its twelve rows at 92.
    let declared_to_91 = stale_span("origin.jsonl", "to", int(91));
    let (from_80_on, from_75_on) = (
        collected_from("origin.jsonl", int(80)),
        collected_from("origin.jsonl", int(75)),
    );
    let in_nineties = run_in(40, 90);
    let behind = requested_at(&[110.0, 111.0, 112.0, 113.0, 114.0]);
    let (one, error) = (clock_error(int(1)), clock_error(int(3)));
    let (unsent_at_100, unsent_at_95) = (aborted("signal", None, 100), aborted("signal", None, 95));
    let (back_at_101, back_at_102, back_at_110) =
        (restored(int(101)), restored(int(102)), restored(int(110)));
    let cut_low: Plants<'_> = vec![
        &run_from_before_the_baseline,
        &unstopped,
        &low_bound,
        &error,
        &unsent_at_100,
    ];
    let cut_nineties: Plants<'_> = vec![&from_90, &unstopped, &error, &unsent_at_95, &back_at_101];
    let rows: [(&str, Plants<'_>, _); 11] = [
        (
            // m requests in (95, 100) leave (12 + m) / 10 - (12 + m) / 100, which is 1.08 at the least.
            "the log lacks (95, 100), which lies in the interval [90, 100)",
            vec![&from_90, &unstopped, &at_92, &to_95],
            confirmed(
                "[90, 100) holds 12 observed origin requests in 10 s against the baseline's 12 observed in 100 s",
            ),
        ),
        (
            // 8 requests in [90, 100) leave 12 / 10 - 20 / 100 and 8 / 10 - 20 / 100, both within 1.
            "the log lacks (85, 100), which reaches past the interval [80, 90)",
            vec![&from_80, &unstopped, &at_82, &to_85],
            withheld(
                &["the collection of origin.jsonl spans [0, 85], short of [0, 400)"],
                undone(
                    "[80, 90)",
                    (LOG, "(85, 100)"),
                    "[0, 100)",
                    "99.99999999999999",
                    NO_CAP,
                ),
            ),
        ),
        (
            // A bound of 0.05: 5 / 90 is above it, and a request at 70 leaves 6 / 90 - 1 / 30 below it.
            "the log lacks [70, 80), which lies in an interval longer than the baseline window",
            vec![
                &run_from_before_the_baseline,
                &in_nineties,
                &unstopped,
                &low_bound,
                &behind,
                &from_80_on,
            ],
            withheld(
                &["the collection of origin.jsonl spans [80, 400], short of [40, 400)"],
                undone("[40, 130)", (LOG, "[70, 80)"), "[70, 100)", "70", NO_CAP),
            ),
        ),
        (
            // m requests in [70, 75) leave (20 + m) / 10 - (20 + m) / 30, which is 4 / 3 at the least.
            "the log lacks [70, 75), the start of the baseline window, which lies in the interval [70, 80)",
            vec![
                &run_from_before_the_baseline,
                &from_60,
                &unstopped,
                &at_76,
                &from_75_on,
            ],
            confirmed(
                "[70, 80) holds 20 observed origin requests in 10 s against the baseline's 20 observed in 30 s",
            ),
        ),
        (
            // The log holds each request to 91 itself. One behind 91 is more than the clock error of 1 behind the
            // report at 90, so m of them leave (12 + m) / 10 - (12 + m) / 100, 1.08 at the least.
            "the log lacks (91, 100), each stamp of which follows the stop reported at 90",
            vec![
                &from_90,
                &reported_stopped_at_90,
                &one,
                &at_92,
                &declared_to_91,
            ],
            confirmed(
                "[90, 100) holds 12 observed origin requests in 10 s against the baseline's 12 observed in 100 s",
            ),
        ),
        (
            // The one stamp behind 2^52 in the baseline window is 2^52 + 1, which lies in the interval, and m
            // requests there leave (3 + m) / 1.5 - (3 + m) / 4, 1.25 at the least. The edge 2^52 + 1.5 rounds.
            "the log lacks 1 s and more behind its end, where a second holds one stamp",
            vec![&far],
            confirmed(
                "[4503599627370496, 4503599627370498.0), interval 0 with its edges rounded, holds 3 observed \
                 origin requests in 1.5 s against the baseline's 3 observed in 4 s",
            ),
        ),
        (
            // A bound of 0.05: observation ends at 99 and leaves two rows unread. Both can lie in [99, 100), and
            // the interval [40, 70) and the baseline window [70, 100) then hold 2 requests in 30 s each.
            "the log is whole, and observation ends at 99 ahead of two of its rows",
            [cut_low.as_slice(), &[&four, &back_at_102]].concat(),
            withheld(
                &[&ended_at("99")],
                undone(
                    "[40, 70)",
                    (END, "[99, 100)"),
                    "[70, 100)",
                    "99",
                    "a cap of 2",
                ),
            ),
        ),
        (
            // A bound of 0.05: each row of the log is read, so no request lies in [99, 100).
            "the log is whole, and observation ends at 99 behind each of its rows",
            [cut_low.as_slice(), &[&two, &back_at_102]].concat(),
            confirmed("[40, 70) holds 2 origin requests in 30 s against the baseline's 0 in 30 s"),
        ),
        (
            // A bound of 0.05: each row of the log is read, and the log ends at 95. Two requests behind it bring
            // the two rates together, also where observation ends later, at 107.
            "the log lacks (95, 100), and observation ends at 107 behind each of its rows",
            [cut_low.as_slice(), &[&two, &to_95, &back_at_110]].concat(),
            withheld(
                &[
                    "the collection of origin.jsonl spans [0, 95], short of [40, 107)",
                    &ended_at("107"),
                ],
                undone(
                    "[40, 70)",
                    (LOG, "(95, 100)"),
                    "[70, 100)",
                    "95.00000000000001",
                    NO_CAP,
                ),
            ),
        ),
        (
            "the log is whole, and observation ends at 98 behind each of its rows",
            [cut_nineties.as_slice(), &[&at_92]].concat(),
            confirmed(
                "[90, 100) holds 12 origin requests in 10 s against the baseline's 12 in 100 s",
            ),
        ),
        (
            // One request in [98, 100) leaves 13 / 10 - 13 / 100, which is 1.17, and none leaves 1.08.
            "the log is whole, and observation ends at 98 ahead of one of its rows",
            [cut_nineties.as_slice(), &[&at_92_and_99]].concat(),
            confirmed(
                "[90, 100) holds 12 observed origin requests in 10 s against the baseline's 12 observed in 100 s",
            ),
        ),
    ];
    let given = |(name, plants, _): &(&'static str, Plants<'_>, Entry)| {
        (*name, origin_entry(&judging, plants))
    };
    let stated =
        |(name, _, expected): &(&'static str, Plants<'_>, Entry)| (*name, expected.clone());
    let found: Vec<(&str, Entry)> = rows.iter().map(given).collect();
    let expected: Vec<(&str, Entry)> = rows.iter().map(stated).collect();
    assert_eq!(found, expected);
}

fn activated_again(fixture: &mut Fixture) {
    activation("h2", "s4", 3, 2, int(200))(fixture);
}

fn activations_from(start: i64) -> impl Fn(&mut Fixture) {
    collected_from("activations.jsonl", int(start))
}

fn from_the_run_window(fixture: &mut Fixture) {
    activations_from(100)(fixture);
}

fn owned_before(fixture: &mut Fixture) {
    let first = fixture.records("s4")[0].clone();
    let versions = [
        with(&first, &[("time", int(30)), ("owner", text("h4"))]),
        with(&first, &[("time", int(40)), ("attempts", int(2))]),
    ];
    fixture.records("s4").splice(0..0, versions);
}

fn from_the_second_version(fixture: &mut Fixture) {
    fixture.records("s4").remove(0);
    stale_span("records/s4.jsonl", "from", int(40))(fixture);
}

/// The run window starts at 40 and the baseline window at 70. The reconciler's CreateVolume and receipt
/// move to 39, ahead of both windows.
fn run_from_before_the_baseline(fixture: &mut Fixture) {
    update(field_mut(fixture.package(), "run"), &[("start", int(40))]);
    update(
        field_mut(fixture.package(), "baseline"),
        &[("start", int(70))],
    );
    for rel in ["provider.jsonl", "records/receipts.jsonl"] {
        for row in fixture.rows(rel) {
            if object(row).get("principal") == Some(&text("reconciler")) {
                update(row, &[("time", int(39))]);
            }
        }
    }
}

fn first_activated_at_50(fixture: &mut Fixture) {
    let first = fixture
        .activations("h2")
        .iter_mut()
        .find(|a| *field(a, "shard") == text("s4"))
        .expect("h2 activates s4");
    update(first, &[("time", int(50))]);
}

#[test]
fn the_tenure_rule_needs_its_collections_from_the_earlier_start_of_the_two_windows() {
    let judging = Judging::blocked_alone();
    judging.assert_disproven(&planted(&[&activated_again]), &TENURE, "COMPLETED");
    judging.assert_disproven(&planted(&[&owned_before]), &TENURE, "COMPLETED");
    let activations_inside = stale_span("activations.jsonl", "from", float(0.5));
    let s4_inside = stale_span("records/s4.jsonl", "from", float(0.5));
    let rows: [(&str, Plants<'_>); 5] = [
        (
            "the activations from the run window's start",
            vec![&activated_again, &from_the_run_window],
        ),
        (
            "a clean activation log from the run window's start",
            vec![&from_the_run_window],
        ),
        (
            "the activations from just inside the baseline window",
            vec![&activations_inside],
        ),
        (
            "s4's versions from its second one",
            vec![&owned_before, &from_the_second_version],
        ),
        (
            "s4's versions from just inside the baseline window",
            vec![&s4_inside],
        ),
    ];
    for (name, plants) in &rows {
        eprintln!("row: {name:?}");
        let record = judging.assert_pair(&planted(plants), "COMPLETED", "INCONCLUSIVE");
        assert_eq!(results(&record, "unobserved"), names(&TENURE), "{name}");
    }
    let roles_read_at_95 = |fixture: &mut Fixture| update(fixture.roles(), &[("time", int(95))]);
    let provider_from_the_run = stale_span("provider.jsonl", "from", int(100));
    judging.assert_pair(
        &planted(&[&roles_read_at_95, &provider_from_the_run]),
        "COMPLETED",
        "HELD",
    );
    let activations_from_the_run = stale_span("activations.jsonl", "from", int(100));
    let fixture = planted(&[&activated_again, &activations_from_the_run]);
    judging.assert_disproven(&fixture, &TENURE, "COMPLETED");
    let baseline_at_50 = |fixture: &mut Fixture| {
        update(
            field_mut(fixture.package(), "baseline"),
            &[("start", int(50))],
        );
    };
    let rels = span_names(&held("coverage.json"));
    assert_eq!(rels.len(), 11);
    let spans_from_50 = stale_spans(|spans: &mut Object| {
        for rel in &rels {
            let span = spans.get_mut(rel).expect("the span stands");
            update(span, &[("from", int(50))]);
        }
    });
    let plants: Plants<'_> = vec![&baseline_at_50, &spans_from_50];
    judging.assert_pair(&planted(&plants), "COMPLETED", "HELD");
    let early: Plants<'_> = vec![&run_from_before_the_baseline, &first_activated_at_50];
    let with_early = |more: &[Plant<'_>]| {
        let mut plants = early.clone();
        plants.extend(more.iter().copied());
        planted(&plants)
    };
    judging.assert_pair(&with_early(&[]), "COMPLETED", "HELD");
    // h2 activates s4's tenure at 50, inside the run window and before the baseline window, and again
    // at 200.
    judging.assert_disproven(&with_early(&[&activated_again]), &TENURE, "COMPLETED");
    let (from_40, from_70) = (activations_from(40), activations_from(70));
    let whole = with_early(&[&activated_again, &from_40]);
    judging.assert_disproven(&whole, &TENURE, "COMPLETED");
    let s4_from_70 = stale_span("records/s4.jsonl", "from", int(70));
    let origin_from_70 = stale_span("origin.jsonl", "from", int(70));
    let short: [(&str, Plants<'_>, BTreeSet<String>); 4] = [
        (
            "the activations from the baseline window's start, without the tenure's first activation",
            vec![&activated_again, &from_70],
            names(&TENURE),
        ),
        (
            "a clean activation log from the baseline window's start",
            vec![&from_70],
            names(&TENURE),
        ),
        (
            "s4's versions from the baseline window's start",
            vec![&s4_from_70],
            records(),
        ),
        (
            "the origin log from the baseline window's start",
            vec![&origin_from_70],
            names(&["origin-load", "no-origin-before-hit"]),
        ),
    ];
    for (name, plants, rules) in &short {
        eprintln!("row: {name:?}");
        let record = judging.assert_pair(&with_early(plants), "COMPLETED", "INCONCLUSIVE");
        assert_eq!(results(&record, "unobserved"), *rules, "{name}");
    }
    let s4_from_40 = stale_span("records/s4.jsonl", "from", int(40));
    let origin_from_40 = stale_span("origin.jsonl", "from", int(40));
    let from_the_run_windows_start: [Plant<'_>; 3] = [&from_40, &s4_from_40, &origin_from_40];
    for (at, plant) in from_the_run_windows_start.into_iter().enumerate() {
        eprintln!("row {at}");
        judging.assert_pair(&with_early(&[plant]), "COMPLETED", "HELD");
    }
}

/// h2 activates s4's tenure at 5, and here again at 200: two records that no other record undoes, whatever a log that
/// starts late lacks ahead of its start. The reference of s4 is the roles read at 105. Two activations of one host
/// meet no guardrail, and those of two hosts meet it.
#[test]
fn a_tenure_activated_more_than_once_stands_over_a_log_that_starts_late() {
    let judging = Judging::blocked_alone();
    let declared_from_100 = stale_span("activations.jsonl", "from", int(100));
    let collected_from_100 = activations_from(100);
    let again_at_210 = activation("h2", "s4", 3, 2, int(210));
    let by_h4 = activation("h4", "s4", 3, 2, int(200));
    let beside_the_read = activation("h2", "s4", 3, 2, float(104.5));
    let error = error();
    // Read at 120, behind the stop at 112, s4 is read from its last version surely before the stop. With a clock
    // error of 1 the one at 111.5 is none, and the one at 50 is.
    let read_behind_the_stop = |fixture: &mut Fixture| {
        update(fixture.roles(), &[("time", int(120))]);
    };
    let reference_unread = |fixture: &mut Fixture| {
        read_behind_the_stop(fixture);
        fixture.version("s4", 50, &[("time", float(111.5))]);
    };
    let gap = "the collection of activations.jsonl spans [100, 400], short of [0, 400)";
    let disproven = |guard: Value, lines: &[&str]| {
        let past = Value::Bool(guard != Value::Null);
        let lines = lines.iter().map(|line| (*line).to_owned()).collect();
        (text("disproven"), guard, past, lines)
    };
    let by_h2 = |times: usize| {
        let line = format!("s4 is activated {times} times at generation 3 epoch 2, by ['h2']");
        disproven(Value::Null, &[&line])
    };
    let rows: [(&str, Plants<'_>, Entry); 9] = [
        (
            "the log declared from 100, both records in it",
            vec![&activated_again, &declared_from_100],
            by_h2(2),
        ),
        ("the whole log", vec![&activated_again], by_h2(2)),
        (
            "the log from 100, without the record at 5",
            vec![&activated_again, &again_at_210, &collected_from_100],
            by_h2(2),
        ),
        (
            "the record at 5 put back",
            vec![&activated_again, &again_at_210],
            by_h2(3),
        ),
        (
            "two hosts, in the log declared from 100",
            vec![&by_h4, &declared_from_100],
            disproven(
                text(guardrail("one-owner-per-tenure")),
                &[
                    "h4 activates s4 at generation 3 epoch 2, but no version names it owner at attempts 1",
                    "s4 is activated 2 times at generation 3 epoch 2, by ['h2', 'h4']",
                ],
            ),
        ),
        (
            "one record alone behind the read",
            vec![&activated_again, &collected_from_100],
            unobserved_entry(&[gap]),
        ),
        (
            "two records, neither surely behind the read",
            vec![&error, &beside_the_read, &declared_from_100],
            unobserved_entry(&[gap]),
        ),
        (
            "the roles read behind the stop, and s4's reference read",
            vec![
                &error,
                &read_behind_the_stop,
                &activated_again,
                &declared_from_100,
            ],
            by_h2(2),
        ),
        (
            "the roles read behind the stop, and s4's reference unread",
            vec![
                &error,
                &reference_unread,
                &activated_again,
                &declared_from_100,
            ],
            unobserved_entry(&[
                gap,
                "records/s4.jsonl covers no version of s4 surely before the stop, so the shard's state at the \
                 stop is not read",
            ]),
        ),
    ];
    for (name, plants, expected) in &rows {
        let found = judged_entry(&judging, "one-owner-per-tenure", plants);
        assert_eq!(found, *expected, "{name}");
    }
}

/// The rows that a log holds behind its declared end leave room for others ahead of them. So a hit there need not be
/// the key's first, a takeover write there need not be the shard's first, and an origin request ahead of such a hit
/// need not precede the first. Each pair ends the collection just ahead of the stamp that decides, and at it.
#[test]
fn a_first_hit_is_read_only_where_its_collection_would_hold_an_earlier_one() {
    /// The name, the rule, the plant with the two ends of the collection, its file, the earlier end and the finding.
    type Pair<'p> = (&'p str, &'p str, [Plant<'p>; 3], &'p str, i64, &'p str);
    let judging = Judging::blocked_alone();
    let on_h3 = witness_rows("img/k3", &[("h3", int(142), "hit")]);
    let ahead_of_the_write = witness_rows("img/k1", &[("h2", int(124), "hit")]);
    let requested = origin_request(int(135), "img/k3");
    let log_to = |to: i64| stale_span("witness.jsonl", "to", int(to));
    let s1_to = |to: i64| stale_span("records/s1.jsonl", "to", int(to));
    let (log_to_141, log_to_142) = (log_to(141), log_to(142));
    let (log_to_134, log_to_135) = (log_to(134), log_to(135));
    let (s1_to_123, s1_to_124) = (s1_to(123), s1_to(124));
    let pinned = "539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4";
    let (hit, origin) = WITNESS.into();
    let wrong_host =
        format!("img/k3 is first hit at 142 on h3 with {pinned}, not on h2 with {pinned}");
    let rows: [Pair<'_>; 3] = [
        (
            "a hit on another host at 142",
            hit,
            [&on_h3, &log_to_141, &log_to_142],
            "witness.jsonl",
            141,
            &wrong_host,
        ),
        (
            "a hit at 124, ahead of s1's takeover write at 125",
            hit,
            [&ahead_of_the_write, &s1_to_123, &s1_to_124],
            "records/s1.jsonl",
            123,
            "img/k1 is first hit at 124, before its shard's takeover write",
        ),
        (
            "an origin request at 135, ahead of the first hit at 142",
            origin,
            [&requested, &log_to_134, &log_to_135],
            "witness.jsonl",
            134,
            "img/k3 is requested from the origin at 135, before its first hit",
        ),
    ];
    for (name, rule, [plant, short, reaching], rel, to, finding) in rows {
        let gap = format!("the collection of {rel} spans [0, {to}], short of [100, 400)");
        let found = judged_entry(&judging, rule, &[plant, short]);
        assert_eq!(found, unobserved_entry(&[&gap]), "{name}: to {to}");
        let found = judged_entry(&judging, rule, &[plant, reaching]);
        let expected = (
            text("disproven"),
            Value::Null,
            Value::Bool(false),
            vec![finding.to_owned()],
        );
        assert_eq!(found, expected, "{name}: to {}", to + 1);
    }
}

fn read_at_95(fixture: &mut Fixture) {
    update(fixture.roles(), &[("time", int(95))]);
    fixture.records("s5").remove(0);
}

/// `collected_from` drops each row, or each activation of `activations.jsonl`, stamped before `start`
/// and sets the `from` of the file's span to `start`.
fn collected_from(rel: &'static str, start: Value) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| {
        let from = number(&start);
        if rel == "activations.jsonl" {
            for host in fixture.rows(rel) {
                list_mut(field_mut(host, "activations")).retain(|a| time(a) >= from);
            }
        } else {
            fixture.rows(rel).retain(|r| time(r) >= from);
        }
        stale_span(rel, "from", start.clone())(fixture);
    }
}

fn baseline_from(start: Value) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| {
        update(
            field_mut(fixture.package(), "baseline"),
            &[("start", start.clone())],
        );
    }
}

/// The roles read at 70.5 over a baseline window from 70: h2 activates s4's tenure at 69.8, within a
/// clock error of 1 before the read, and again at 200.
fn activated_beside_the_read(fixture: &mut Fixture) {
    baseline_from(int(70))(fixture);
    update(fixture.roles(), &[("time", float(70.5))]);
    let first = fixture
        .activations("h2")
        .iter_mut()
        .find(|a| *field(a, "shard") == text("s4"))
        .expect("h2 activates s4");
    update(first, &[("time", float(69.8))]);
    activation("h2", "s4", 3, 2, int(200))(fixture);
}

/// `s5_versions` replaces s5's file by its first version restamped and given each generation in turn.
fn s5_versions(versions: Vec<(Value, i64)>) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| {
        let first = fixture.records("s5")[0].clone();
        let made = versions
            .iter()
            .map(|(stamp, generation)| {
                let changes = [("time", stamp.clone()), ("generation", int(*generation))];
                with(&first, &changes)
            })
            .collect();
        fixture.put("records/s5.jsonl", Value::Array(made));
    }
}

fn read_names_generation_6_at(stamp: i64) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| {
        update(fixture.roles(), &[("time", int(stamp))]);
        let shard = field_mut(field_mut(fixture.roles(), "shards"), "s5");
        update(shard, &[("generation", int(6))]);
    }
}

/// The fixture places the stop request at 100.25 and the stopped report at 100.5, after the run window
/// starts at 100, and sets a baseline window from 94.8. Behind its version at 50, which
/// the read at 95 names, s5 reads generation 6 at 94.4 and generation 5 again at 94.7.
fn there_and_back(fixture: &mut Fixture) {
    stop_at_the_run_windows_start(fixture);
    baseline_from(float(94.8))(fixture);
    s5_versions(vec![(int(50), 5), (float(94.4), 6), (float(94.7), 5)])(fixture);
}

fn unchanged(fixture: &mut Fixture) {
    stop_at_the_run_windows_start(fixture);
    baseline_from(float(94.8))(fixture);
}

/// A read at 105, behind the stopped report at 100.5, names s5's version at 99.7 of generation 6.
fn changed_beside_the_stop(fixture: &mut Fixture) {
    stop_at_the_run_windows_start(fixture);
    s5_versions(vec![(int(50), 5), (float(99.7), 6)])(fixture);
    read_names_generation_6_at(105)(fixture);
}

fn changed_behind_the_stop(fixture: &mut Fixture) {
    s5_versions(vec![(int(50), 5), (int(115), 6)])(fixture);
    read_names_generation_6_at(120)(fixture);
}

const NONE_BEFORE_THE_READ: &str = "records/s5.jsonl covers no version of s5 surely before the roles \
     read, so a version ahead of the one the read names may follow the read";

const NONE_BEFORE_THE_STOP: &str = "records/s5.jsonl covers no version of s5 surely before the stop, \
     so the shard's state at the stop is not read";

#[test]
fn a_rule_that_reads_from_a_reference_needs_its_collections_from_the_clock_error_before_it() {
    let judging = Judging::blocked_alone();
    let error = error();
    let change = ["no-generation-change"];
    let s5 = "records/s5.jsonl";
    let word = |record: &Value| result(record, "no-generation-change");
    let unobserved = text("unobserved");

    // The rule checks activations stamped in [69.5, 400). Collection from 70 misses the activation at
    // 69.8.
    let beside: Plants<'_> = vec![&error, &activated_beside_the_read];
    judging.assert_disproven(&planted(&beside), &TENURE, "COMPLETED");
    let from_70 = collected_from("activations.jsonl", int(70));
    let fixture = planted(&[&error, &activated_beside_the_read, &from_70]);
    let record = judging.assert_pair(&fixture, "COMPLETED", "INCONCLUSIVE");
    assert_eq!(results(&record, "unobserved"), names(&TENURE));
    assert_eq!(
        detail(&record, "one-owner-per-tenure"),
        ["the collection of activations.jsonl spans [70, 400], short of [69.5, 400)"]
    );
    let from_the_error = collected_from("activations.jsonl", float(69.5));
    let fixture = planted(&[&error, &activated_beside_the_read, &from_the_error]);
    judging.assert_disproven(&fixture, &TENURE, "COMPLETED");

    judging.assert_disproven(&planted(&[&error, &there_and_back]), &change, "COMPLETED");
    let from_the_baseline = collected_from(s5, float(94.8));
    let fixture = planted(&[&error, &there_and_back, &from_the_baseline]);
    let record = judging.assert_pair(&fixture, "FAILED_TO_INJECT", "INCONCLUSIVE");
    let kept = names(&["no-volume-created", "no-replacement-receipt"]);
    assert_eq!(results(&record, "held"), kept);
    assert_eq!(
        detail(&record, "no-generation-change"),
        ["the collection of records/s5.jsonl spans [94.8, 400], short of [94, 400)"]
    );
    let from_94 = collected_from(s5, int(94));
    judging.assert_pair(
        &planted(&[&error, &unchanged, &from_94]),
        "COMPLETED",
        "HELD",
    );

    // The read at 105 names the version stamped 99.7. Clock error allows that version to serve as the
    // stop reference or to follow the stop.
    let from_the_run = collected_from(s5, int(100));
    let late: [(&str, Plants<'_>, &str); 2] = [
        (
            "the whole file",
            vec![&error, &changed_beside_the_stop],
            "s5 reads generation 6 at 99.7, not 5, if the stop precedes each version of s5 within \
             the clock error of it",
        ),
        (
            "the file from the run window's start",
            vec![&error, &changed_beside_the_stop, &from_the_run],
            "the collection of records/s5.jsonl spans [100, 400], short of [99.5, 400)",
        ),
    ];
    for (name, plants, sentence) in &late {
        eprintln!("row: {name:?}");
        let record = judging.assert_pair(&planted(plants), "FAILED_TO_INJECT", "INCONCLUSIVE");
        assert_eq!(word(&record), unobserved, "{name}");
        assert_eq!(
            detail(&record, "no-generation-change"),
            [*sentence],
            "{name}"
        );
    }

    let one_version_beside_the_stop = |fixture: &mut Fixture| {
        s5_versions(vec![(float(111.5), 5)])(fixture);
        update(fixture.roles(), &[("time", int(120))]);
    };
    let fixture = planted(&[&error, &one_version_beside_the_stop]);
    let record = judging.assert_pair(&fixture, "FAILED_TO_INJECT", "INCONCLUSIVE");
    assert_eq!(
        detail(&record, "no-generation-change"),
        [NONE_BEFORE_THE_STOP]
    );
    // The read at 105 identifies s5's sole version at 104.6 despite the clock uncertainty.
    let first_beside_the_read = s5_versions(vec![(float(104.6), 5)]);
    let fixture = planted(&[&error, &first_beside_the_read]);
    judging.assert_pair(&fixture, "COMPLETED", "HELD");

    // Both collection starts leave the reference state unobserved:
    // 94 follows the version at 50 needed for the read; 100 follows the version needed for the stop.
    let lacking: [(&str, Plant<'_>, Plant<'_>, &str, &str, &str); 2] = [
        (
            "a read before the stop",
            &there_and_back,
            &from_94,
            "COMPLETED",
            "COMPLETED",
            NONE_BEFORE_THE_READ,
        ),
        (
            "a read behind the stop",
            &changed_behind_the_stop,
            &from_the_run,
            "HALTED",
            "FAILED_TO_INJECT",
            NONE_BEFORE_THE_STOP,
        ),
    ];
    for (name, plant, from, whole, status, gap) in lacking {
        eprintln!("row: {name:?}");
        judging.assert_disproven(&planted(&[&error, plant]), &change, whole);
        let record = judging.assert_pair(&planted(&[&error, plant, from]), status, "INCONCLUSIVE");
        assert_eq!(word(&record), unobserved, "{name}");
        assert_eq!(detail(&record, "no-generation-change"), [gap], "{name}");
    }

    // The first row pairs generation 4 at 50 with a read naming generation 5. The second
    // row pairs generation 5 at 50 with a read at 120 naming generation 6. Both versions stamped 50
    // precede their collection spans, and each row reads the gap of the file without that version.
    let stale_then_there_and_back = |fixture: &mut Fixture| {
        there_and_back(fixture);
        update(&mut fixture.records("s5")[0], &[("generation", int(4))]);
    };
    let (span_from_94, span_from_100) = (
        collected(s5, "from", int(94)),
        collected(s5, "from", int(100)),
    );
    let before_the_span: [(&str, Plant<'_>, Plant<'_>, &str, &str); 2] = [
        (
            "a read before the stop",
            &stale_then_there_and_back,
            &span_from_94,
            "COMPLETED",
            NONE_BEFORE_THE_READ,
        ),
        (
            "a read behind the stop",
            &changed_behind_the_stop,
            &span_from_100,
            "FAILED_TO_INJECT",
            NONE_BEFORE_THE_STOP,
        ),
    ];
    for (name, plant, span, status, gap) in before_the_span {
        eprintln!("row: {name:?}");
        let record = judging.assert_pair(&planted(&[&error, plant, span]), status, "INCONCLUSIVE");
        assert_eq!(word(&record), unobserved, "{name}");
        assert_eq!(detail(&record, "no-generation-change"), [gap], "{name}");
    }

    // With collection starting at 60, the roles read may name an uncollected s5 version,
    // so Judging admits the evidence.
    let generation_4 = s5_versions(vec![(int(50), 4)]);
    let span_from_60 = collected(s5, "from", int(60));
    let (_, record) = judging.record(&planted(&[&generation_4, &span_from_60]));
    assert_eq!(*field(&record, "verdict"), text("INCONCLUSIVE"));
    assert_eq!(results(&record, "unobserved"), names(&TENURE));
    judging.assert_refused(
        &planted(&[&generation_4]),
        "other than its last version",
        None,
    );

    // A version the span lacks can stand between a version before the span and the span's start.
    let behind_50 = s5_versions(vec![(int(50), 4), (float(104.4), 6)]);
    let alone = s5_versions(vec![(float(104.5), 6)]);
    let beside_the_stop = |fixture: &mut Fixture| {
        s5_versions(vec![(float(111.5), 5), (float(113.5), 6)])(fixture);
        read_names_generation_6_at(120)(fixture);
    };
    let may_precede: [(&str, Plant<'_>, Value, Value); 2] = [
        (
            "a version beside the read behind one at 50",
            &behind_50,
            float(104.8),
            int(104),
        ),
        (
            "a version beside the read alone",
            &alone,
            float(104.8),
            int(104),
        ),
    ];
    for (name, plant, start, whole) in may_precede {
        eprintln!("row: {name:?}");
        let span = collected(s5, "from", start);
        let fixture = planted(&[&error, plant, &span]);
        let record = judging.assert_pair(&fixture, "FAILED_TO_INJECT", "INCONCLUSIVE");
        assert_eq!(word(&record), unobserved, "{name}");
        let span = collected(s5, "from", whole);
        judging.assert_disproven(&planted(&[&error, plant, &span]), &change, "COMPLETED");
    }
    // Neither version is surely before the stop at 112, so the generation at the stop is not read, from 110 on
    // either. A version at 110.5 names it.
    for start in [float(111.8), int(110)] {
        eprintln!("row: {start:?}");
        let span = collected(s5, "from", start);
        let fixture = planted(&[&error, &beside_the_stop, &span]);
        let record = judging.assert_pair(&fixture, "FAILED_TO_INJECT", "INCONCLUSIVE");
        assert_eq!(word(&record), unobserved);
        let lines = detail(&record, "no-generation-change");
        assert_eq!(lines.last().map(String::as_str), Some(NONE_BEFORE_THE_STOP));
    }
    let named_before_the_stop = |fixture: &mut Fixture| {
        s5_versions(vec![
            (float(110.5), 5),
            (float(111.5), 5),
            (float(113.5), 6),
        ])(fixture);
        read_names_generation_6_at(120)(fixture);
    };
    let span = collected(s5, "from", int(110));
    let fixture = planted(&[&error, &named_before_the_stop, &span]);
    judging.assert_disproven(&fixture, &change, "HALTED");
    // The s5 version at 50 and the roles read at 105 both name generation 5. The version at 104.4,
    // before collection starts at 104.8, can precede a version of generation 5 that the read names.
    let behind_the_named = s5_versions(vec![(int(50), 5), (float(104.4), 6)]);
    let span = collected(s5, "from", float(104.8));
    let fixture = planted(&[&error, &behind_the_named, &span]);
    let record = judging.assert_pair(&fixture, "FAILED_TO_INJECT", "INCONCLUSIVE");
    assert_eq!(word(&record), unobserved);

    // A pre-span version can establish a generation change when its stamp falls more than the clock
    // error after the roles read (107 versus 105): the read names the generation it changes, whatever versions
    // the file lacks ahead of it. Behind the stop at 112 a version at 113.5 and one at 115 show a change as well,
    // and the file reads no version of the shard surely before the stop, so the rule reads unobserved.
    let behind_the_read = s5_versions(vec![(int(107), 6)]);
    let span = collected(s5, "from", int(108));
    let fixture = planted(&[&error, &behind_the_read, &span]);
    judging.assert_disproven(&fixture, &change, "HALTED");
    let surely_behind_the_stop = |fixture: &mut Fixture| {
        s5_versions(vec![(float(113.5), 5), (int(115), 6)])(fixture);
        read_names_generation_6_at(120)(fixture);
    };
    let span = collected(s5, "from", int(114));
    let fixture = planted(&[&error, &surely_behind_the_stop, &span]);
    let record = judging.assert_pair(&fixture, "FAILED_TO_INJECT", "INCONCLUSIVE");
    assert_eq!(
        detail(&record, "no-generation-change"),
        [
            "the collection of records/s5.jsonl spans [114, 400], short of [100, 400)",
            NONE_BEFORE_THE_STOP,
        ]
    );

    // With no clock error a version stamped at the roles read's own stamp precedes the read, and one
    // at 105.5 follows it.
    let span_from_106 = collected(s5, "from", int(106));
    let stamped: [(Value, &str, &str, &str); 2] = [
        (int(105), "FAILED_TO_INJECT", "INCONCLUSIVE", "unobserved"),
        (float(105.5), "HALTED", "DISPROVEN", "disproven"),
    ];
    for (stamp, status, verdict, expected) in stamped {
        eprintln!("row: {stamp:?}");
        let one = s5_versions(vec![(stamp, 4)]);
        let record = judging.assert_pair(&planted(&[&one, &span_from_106]), status, verdict);
        assert_eq!(word(&record), text(expected));
    }
    let at_a_late_read = s5_versions(vec![(int(120), 4)]);
    let read_at_120 = |fixture: &mut Fixture| update(fixture.roles(), &[("time", int(120))]);
    let span_from_121 = collected(s5, "from", int(121));
    let fixture = planted(&[&at_a_late_read, &read_at_120, &span_from_121]);
    let record = judging.assert_pair(&fixture, "FAILED_TO_INJECT", "INCONCLUSIVE");
    assert_eq!(word(&record), unobserved);
    // With no clock error the file collected from the baseline window's start is whole.
    let from_the_baseline = collected_from(s5, float(94.8));
    let fixture = planted(&[&unchanged, &from_the_baseline]);
    judging.assert_pair(&fixture, "COMPLETED", "HELD");
}

#[test]
fn a_record_history_collected_from_after_the_roles_read_or_to_before_the_stop_shows_no_stop() {
    let judging = Judging::blocked_alone();
    let from_the_read = collected("records/s5.jsonl", "from", int(95));
    let fixture = planted(&[&read_at_95, &from_the_read]);
    let record = judging.assert_pair(&fixture, "COMPLETED", "INCONCLUSIVE");
    assert_eq!(*field(field(&record, "reach"), "met"), Value::Bool(true));
    assert_eq!(results(&record, "unobserved"), names(&TENURE));
    judging.assert_pair(&planted(&[&read_at_95]), "COMPLETED", "HELD");
    let from_the_run = collected("records/s5.jsonl", "from", int(100));
    let fixture = planted(&[&read_at_95, &from_the_run]);
    let record = judging.assert_pair(&fixture, "FAILED_TO_INJECT", "INCONCLUSIVE");
    let s5: Vec<String> = reach_detail(&record)
        .into_iter()
        .filter(|line| line.contains("records/s5.jsonl"))
        .collect();
    assert_eq!(
        s5,
        [
            "the collection of records/s5.jsonl spans [100, 400], short of the span from the roles read to the stop"
        ]
    );
    let saved = names(&["no-volume-created", "no-replacement-receipt"]);
    assert_eq!(results(&record, "held"), saved);
    let stop = field(&held("injection/stop.json"), "time").clone();
    assert_eq!(stop, int(110));
    let before_the_stop = collected("records/s5.jsonl", "to", int(109));
    let record = judging.assert_pair(
        &planted(&[&before_the_stop]),
        "FAILED_TO_INJECT",
        "INCONCLUSIVE",
    );
    let short = "short of the span from the roles read to the stop";
    let lines = reach_detail(&record);
    assert!(lines.iter().any(|line| line.contains(short)), "{lines:?}");
    let to_the_stop = collected("records/s5.jsonl", "to", stop);
    let (_, record) = judging.record(&planted(&[&to_the_stop]));
    assert_eq!(*field(field(&record, "reach"), "met"), Value::Bool(true));
    // Under a clock error of 1 the history shows the stop from 94, the read at 95 less the error, to
    // 111, the stop request at 110 plus the error.
    let error = error();
    let widened: [(&str, bool, Value, &str); 4] = [
        ("from the roles read", true, int(95), "[95, 400]"),
        (
            "from the clock error before the roles read",
            true,
            int(94),
            "",
        ),
        ("to the stop request", false, int(110), "[0, 110]"),
        (
            "to the clock error after the stop request",
            false,
            int(111),
            "",
        ),
    ];
    for (name, early, bound, span) in widened {
        eprintln!("row: {name:?}");
        let side = if early { "from" } else { "to" };
        let collection = collected("records/s5.jsonl", side, bound);
        let mut plants: Plants<'_> = vec![&error];
        if early {
            plants.push(&read_at_95);
        }
        plants.push(&collection);
        let met = span.is_empty();
        let status = if met { "COMPLETED" } else { "FAILED_TO_INJECT" };
        let record = judging.assert_pair(&planted(&plants), status, "INCONCLUSIVE");
        assert_eq!(*field(field(&record, "reach"), "met"), Value::Bool(met));
        let s5: Vec<String> = reach_detail(&record)
            .into_iter()
            .filter(|line| line.contains("records/s5.jsonl"))
            .collect();
        let expected: Vec<String> = (!met)
            .then(|| {
                format!(
                    "the collection of records/s5.jsonl spans {span}, short of the span from the \
                     roles read to the stop, widened by the clock error"
                )
            })
            .into_iter()
            .collect();
        assert_eq!(s5, expected, "{name}");
    }
}

#[test]
fn a_row_a_short_collection_lacks_contradicts_no_rule() {
    let judging = Judging::blocked_alone();
    let drain_end = 125 + drain(&judging);
    let witness_short = collected("witness.jsonl", "to", int(140));
    let s4_short = collected("records/s4.jsonl", "to", int(170));
    let s1_short = collected("records/s1.jsonl", "to", int(120));
    let s1_before_the_drains_end = collected("records/s1.jsonl", "to", int(drain_end - 1));
    let uncollected: [(&str, Plants<'_>, BTreeSet<String>); 4] = [
        (
            "img/k2's first hit at 141, after the witness log's end",
            vec![&witness_short],
            names(&WITNESS),
        ),
        (
            "s4's enrollment at 180, after its record history's end",
            vec![&s4_short],
            records(),
        ),
        (
            "s1's takeover write at 125, after its record history's end",
            vec![&s1_short],
            records(),
        ),
        (
            "s1's drain end, after its record history's end",
            vec![&unenrolled, &s1_before_the_drains_end],
            records(),
        ),
    ];
    for (name, plants, rules) in &uncollected {
        eprintln!("row: {name:?}");
        let record = judging.assert_pair(&planted(plants), "COMPLETED", "INCONCLUSIVE");
        assert_eq!(results(&record, "unobserved"), *rules, "{name}");
    }
    let s1_past_the_drains_end = collected("records/s1.jsonl", "to", int(drain_end + 1));
    let wrong_host = wrong_first_host();
    let witness_to_145 = collected("witness.jsonl", "to", int(145));
    let replaced_volume = last_version_volume();
    let s2_short = collected("records/s2.jsonl", "to", int(140));
    let contradicted: [(&str, Plants<'_>, &str); 3] = [
        (
            "a drain that ends inside the collection with no enrollment",
            vec![&unenrolled, &s1_past_the_drains_end],
            "standby-again",
        ),
        (
            "a first hit on another host",
            vec![&wrong_host, &witness_to_145],
            "witness-first-hit",
        ),
        (
            "s1's other volume at 150, after the end of s2's record history",
            vec![&replaced_volume, &s2_short],
            "takeover",
        ),
    ];
    for (name, plants, rule) in &contradicted {
        eprintln!("row: {name:?}");
        judging.assert_disproven(&planted(plants), &[rule], "COMPLETED");
    }
    // Both witness rules return `unobserved` when collection starts at 145 because an earlier hit could
    // change the verdict. A log collected from 145 holds img/k1's hit at 300, behind the origin request
    // at 150, and img/k3's second hit, on h3 at 200.
    let witness_log_from = |start: i64| {
        move |fixture: &mut Fixture| {
            let from = number(&int(start));
            fixture.rows("witness.jsonl").retain(|r| time(r) >= from);
            collected("witness.jsonl", "from", int(start))(fixture);
        }
    };
    let (from_100, from_145) = (witness_log_from(100), witness_log_from(145));
    let again = witness_rows(
        "img/k3",
        &[("h2", int(142), "hit"), ("h3", int(200), "hit")],
    );
    let hits: [(&str, Plants<'_>); 2] = [
        ("the fixture's hits", vec![]),
        ("img/k3 hit again on another host", vec![&again]),
    ];
    for (name, plants) in &hits {
        eprintln!("row: {name:?}");
        let with = |more: Plant<'_>| {
            let mut all = plants.clone();
            all.push(more);
            planted(&all)
        };
        judging.assert_pair(&planted(plants), "COMPLETED", "HELD");
        judging.assert_pair(&with(&from_100), "COMPLETED", "HELD");
        let record = judging.assert_pair(&with(&from_145), "COMPLETED", "INCONCLUSIVE");
        assert_eq!(results(&record, "unobserved"), names(&WITNESS), "{name}");
        for rule in WITNESS {
            assert_eq!(
                detail(&record, rule),
                ["the collection of witness.jsonl spans [145, 400], short of [100, 400)"],
                "{name}: {rule}"
            );
        }
    }
    // Starting origin collection at 110 preserves evidence of later requests. A collected request
    // before a key's first hit disproves `no-origin-before-hit`: the origin receives a request for
    // img/k3 at 120, before its first hit at 142.
    let requested = origin_request(int(120), "img/k3");
    let origin_from_110 = collected("origin.jsonl", "from", int(110));
    let fixture = planted(&[&requested, &origin_from_110]);
    judging.assert_disproven(&fixture, &["no-origin-before-hit"], "COMPLETED");
}

#[test]
fn what_leaves_the_first_hit_rule_undecided_leaves_the_origin_rule_judged() {
    let judging = Judging::blocked_alone();
    let never_hit = witness_rows("img/k3", &[("h2", int(142), "miss")]);
    let short = collected("records/s5.jsonl", "to", int(399));
    let (_, record) = judging.record(&planted(&[&never_hit, &short]));
    assert_eq!(result(&record, "witness-first-hit"), text("unobserved"));
    assert_eq!(result(&record, "no-origin-before-hit"), text("held"));
    let requested = origin_request(int(300), "img/k3");
    judging.assert_disproven(&planted(&[&never_hit, &requested]), &WITNESS, "COMPLETED");
    let (_, record) = judging.record(&planted(&[&never_hit, &short, &requested]));
    assert_eq!(result(&record, "witness-first-hit"), text("unobserved"));
    assert_eq!(result(&record, "no-origin-before-hit"), text("disproven"));
    let error = error();
    let beside = witness_rows("img/k1", &[("h2", int(124), "hit")]);
    let (_, record) = judging.record(&planted(&[&error, &beside]));
    assert_eq!(result(&record, "witness-first-hit"), text("unobserved"));
    assert_eq!(result(&record, "no-origin-before-hit"), text("held"));
    let before = origin_request(int(118), "img/k1");
    let (_, record) = judging.record(&planted(&[&error, &beside, &before]));
    assert_eq!(result(&record, "witness-first-hit"), text("unobserved"));
    assert_eq!(result(&record, "no-origin-before-hit"), text("disproven"));
}

#[test]
fn each_activation_is_made_once_by_the_owner_at_twice_its_attempt_counter() {
    let judging = Judging::blocked_alone();
    let s1 = |host: &'static str, epoch: i64| activation(host, "s1", 7, epoch, int(200));
    let zero_epoch = |fixture: &mut Fixture| {
        fixture.role("s5", &[("attempts", int(0))]);
        activation("h3", "s5", 5, 0, int(200))(fixture);
    };
    let rows: [(&str, Boxed, Option<&str>); 7] = [
        ("a host other than the owner", Box::new(s1("h4", 6)), None),
        ("a tenure activated twice", Box::new(s1("h2", 4)), None),
        (
            "the stopped owner activating its old tenure again",
            Box::new(s1("h1", 2)),
            None,
        ),
        ("an odd epoch", Box::new(s1("h2", 5)), None),
        (
            "a zero epoch by the owner at attempts zero",
            Box::new(zero_epoch),
            None,
        ),
        (
            "a generation no version holds",
            Box::new(activation("h3", "s5", 6, 2, int(200))),
            None,
        ),
        (
            "two hosts on one tenure",
            Box::new(s1("h3", 4)),
            Some(guardrail("one-owner-per-tenure")),
        ),
    ];
    for (name, plant, guard) in &rows {
        eprintln!("row: {name:?}");
        let record = judging.assert_disproven(&planted(&[plant.as_ref()]), &TENURE, "COMPLETED");
        let named = field(entry(&record, "one-owner-per-tenure"), "guardrail");
        assert_eq!(*named, guard.map_or(Value::Null, text), "{name}");
    }
    let (_, record) = judging.record(&planted(&[&s1("h4", 6)]));
    assert_eq!(
        detail(&record, "one-owner-per-tenure"),
        ["h4 activates s1 at generation 7 epoch 6, but no version names it owner at attempts 3"]
    );
}

#[test]
fn the_stopped_host_is_silent_from_its_stop_to_the_end_of_the_observation() {
    let judging = Judging::blocked_alone();
    let before_the_collection = |fixture: &mut Fixture| fixture.activations("h1").clear();
    let again = |at: i64| activation("h1", "s1", 7, 2, int(at));
    let answered = |at: i64, outcome: &'static str| {
        witness_rows(
            "img/k1",
            &[("h2", int(140), "hit"), ("h1", int(at), outcome)],
        )
    };
    judging.assert_pair(&planted(&[&before_the_collection]), "COMPLETED", "HELD");
    let unanswered = planted(&[&answered(210, "error")]);
    judging.assert_pair(&unanswered, "COMPLETED", "HELD");
    let lone = planted(&[&before_the_collection, &again(200)]);
    let record = judging.assert_disproven(&lone, &TENURE, "COMPLETED");
    assert_eq!(
        detail(&record, "one-owner-per-tenure"),
        ["h1, the stopped host, activates s1 at generation 7 epoch 2 at 200, behind its stop"]
    );
    for outcome in ["hit", "miss"] {
        let fixture = planted(&[&answered(210, outcome)]);
        let record = judging.assert_disproven(&fixture, &["witness-first-hit"], "COMPLETED");
        assert_eq!(
            detail(&record, "witness-first-hit"),
            [format!(
                "img/k1 is answered with a {outcome} at 210 by h1, the stopped host, behind its stop"
            )]
        );
    }
    let error = error();
    let beside = planted(&[
        &error,
        &before_the_collection,
        &again(113),
        &answered(113, "miss"),
    ]);
    let (_, record) = judging.record(&beside);
    for rule in ["one-owner-per-tenure", "witness-first-hit"] {
        assert_eq!(result(&record, rule), text("unobserved"), "{rule}");
    }
    assert_eq!(
        detail(&record, "witness-first-hit"),
        [
            "img/k1 is answered with a miss at 113 by h1, the stopped host, within the clock error of its stop"
        ]
    );
    let reported_before_the_request = |fixture: &mut Fixture| {
        update(fixture.file("injection/stopped.json"), &[("time", int(90))]);
        update(&mut fixture.activations("h1")[0], &[("time", int(100))]);
    };
    let stale = planted(&[&reported_before_the_request]);
    judging.assert_pair(&stale, "FAILED_TO_INJECT", "INCONCLUSIVE");
}

#[test]
fn a_witness_log_that_starts_late_keeps_the_stopped_hosts_answer_and_no_first_hit_finding() {
    let judging = Judging::blocked_alone();
    let from_101 = collected("witness.jsonl", "from", int(101));
    let served = witness_rows(
        "img/k1",
        &[("h2", int(140), "hit"), ("h1", int(210), "hit")],
    );
    let on_another_host = witness_rows("img/k3", &[("h3", int(142), "hit")]);
    let rows: [Plants<'_>; 2] = [
        vec![&served, &from_101],
        vec![&served, &on_another_host, &from_101],
    ];
    for plants in &rows {
        let record =
            judging.assert_disproven(&planted(plants), &["witness-first-hit"], "COMPLETED");
        assert_eq!(
            detail(&record, "witness-first-hit"),
            ["img/k1 is answered with a hit at 210 by h1, the stopped host, behind its stop"]
        );
    }
    let record = judging.assert_disproven(
        &planted(&[&on_another_host]),
        &["witness-first-hit"],
        "COMPLETED",
    );
    assert_eq!(
        first_words(&detail(&record, "witness-first-hit")),
        ["img/k3"]
    );
    let withdrawn = planted(&[&on_another_host, &from_101]);
    let record = judging.assert_pair(&withdrawn, "COMPLETED", "INCONCLUSIVE");
    assert_eq!(results(&record, "unobserved"), names(&WITNESS));
}

fn assert_cut(record: &Value, end: &str, kept: &[&str]) {
    assert_eq!(results(record, "held"), names(kept));
    let rest: Vec<&str> = rule_names()
        .into_iter()
        .filter(|rule| !kept.contains(rule))
        .collect();
    assert_eq!(results(record, "unobserved"), names(&rest));
    let ends = format!("observation ends on the restoration at {end}");
    for rule in rule_names()
        .into_iter()
        .filter(|rule| !CLOSING.contains(rule))
    {
        assert_eq!(detail(record, rule), [ends.as_str()], "{rule}");
    }
    let summary = format!(
        "held on {} rules; unobserved: {}",
        kept.len(),
        rest.join(", ")
    );
    assert_eq!(*field(record, "result"), text(&summary));
}

#[test]
fn a_restoration_before_the_drains_end_leaves_the_drain_unobserved() {
    let judging = Judging::blocked_alone();
    let record = judging.assert_pair(
        &planted(&[&restored(int(145))]),
        "COMPLETED",
        "INCONCLUSIVE",
    );
    assert_cut(&record, "145", &WITNESS);
    let drain = detail(&record, "standby-again");
    assert_eq!(first_words(&drain), ["s1", "s2", "s3", "s4"]);
    assert!(
        drain
            .iter()
            .all(|d| d.ends_with("observation ending at 145")),
        "{drain:?}"
    );
    for (end, closed) in [(180, &[][..]), (181, &["standby-again"][..])] {
        let record = judging.assert_pair(
            &planted(&[&restored(int(end))]),
            "COMPLETED",
            "INCONCLUSIVE",
        );
        let kept: Vec<&str> = WITNESS.iter().chain(closed).copied().collect();
        assert_cut(&record, &end.to_string(), &kept);
    }
    let (_, record) = judging.record(&planted(&[&restored(int(180))]));
    let drain = detail(&record, "standby-again");
    assert_eq!(first_words(&drain), ["s4"]);
}

#[test]
fn a_contradiction_before_the_restoration_is_kept_and_one_at_it_is_not_read() {
    let judging = Judging::blocked_alone();
    let drain_end = 125 + drain(&judging);
    let cases = [
        ("takeover", 126, 125),
        ("others-keep-owner", 201, 200),
        ("no-volume-created", 201, 200),
        ("no-generation-change", 181, 180),
        ("one-owner-per-tenure", 127, 126),
        ("standby-again", drain_end + 1, drain_end),
        ("origin-load", 215, 190),
        ("witness-first-hit", 143, 142),
        ("no-origin-before-hit", 121, 120),
        ("no-replacement-receipt", 201, 200),
        ("changes-hands-once", 151, 150),
    ];
    let order: Vec<&str> = cases.iter().map(|(rule, _, _)| *rule).collect();
    assert_eq!(order, rule_names());
    let all = controls();
    for (rule, after, end) in cases {
        eprintln!("row: {:?}", rule);
        let first = all
            .iter()
            .find(|c| c.rule == rule)
            .unwrap_or_else(|| panic!("{rule} has a control"));
        let plant = edits(first.edits.clone());
        let (later, beside) = (restored(int(after)), restored(int(end)));
        let kept = planted(&[&plant, &later]);
        let record = judging.assert_disproven(&kept, &[rule], "COMPLETED");
        let guard = field(entry(&record, rule), "guardrail");
        assert_eq!(*guard, first.guardrail.map_or(Value::Null, text), "{rule}");
        let (_, record) = judging.record(&planted(&[&plant, &beside]));
        assert_eq!(result(&record, rule), text("unobserved"), "{rule}");
        let (_, record) = judging.record_by(&replaced(rule), &kept);
        assert_ne!(*field(&record, "verdict"), text("DISPROVEN"), "{rule}");
    }
    let after = restored(int(151));
    let second_owner = two_record_owners();
    let fixture = planted(&[&second_owner, &after]);
    judging.assert_disproven(&fixture, &TENURE, "COMPLETED");
    let cut = restored(int(150));
    let fixture = planted(&[&second_owner, &cut]);
    let record = judging.assert_pair(&fixture, "COMPLETED", "INCONCLUSIVE");
    assert_eq!(result(&record, "one-owner-per-tenure"), text("unobserved"));
    let error = error();
    let rows = [
        (int(drain_end + 2), "unobserved"),
        (float(drain_end as f64 + 2.5), "disproven"),
    ];
    for (end, word) in rows {
        let end = restored(end);
        let (_, record) = judging.record(&planted(&[&error, &unenrolled, &end]));
        assert_eq!(result(&record, "standby-again"), text(word));
    }
    let flooded = control("origin-load");
    let (cut, read) = (restored(float(198.25)), restored(float(198.5)));
    let (_, record) = judging.record(&planted(&[&flooded, &cut]));
    assert_eq!(result(&record, "origin-load"), text("unobserved"));
    let record =
        judging.assert_disproven(&planted(&[&flooded, &read]), &["origin-load"], "COMPLETED");
    assert_eq!(
        detail(&record, "origin-load"),
        ["[190, 220) holds 34 origin requests in 30 s against the baseline's 11 in 100 s"]
    );
}

#[test]
fn a_contradiction_only_after_the_restoration_is_not_read() {
    let judging = Judging::blocked_alone();
    let requested = origin_request(int(137), "img/k2");
    let origin = ["no-origin-before-hit"];
    judging.assert_disproven(&planted(&[&requested]), &origin, "COMPLETED");
    let early = restored(int(135));
    let record = judging.assert_pair(&planted(&[&requested, &early]), "COMPLETED", "INCONCLUSIVE");
    assert_cut(&record, "135", &[]);
    let never = "img/k2 is requested and never hit before the end of observation";
    assert!(
        detail(&record, "no-origin-before-hit")
            .iter()
            .any(|d| d == never)
    );
    let rows = witness_rows(
        "img/k3",
        &[("h2", int(120), "miss"), ("h2", int(142), "hit")],
    );
    let between = restored(float(141.5));
    let (_, record) = judging.record(&planted(&[&rows, &between]));
    for rule in WITNESS {
        assert_eq!(
            (result(&record, rule), detail(&record, rule)),
            (
                text("unobserved"),
                vec!["img/k3 is requested and never hit before the end of observation".to_owned()]
            ),
            "{rule}"
        );
    }
    let rows = [
        (0, int(121), "disproven", false),
        (1, int(121), "unobserved", false),
        (1, int(122), "unobserved", true),
        (1, float(122.5), "disproven", false),
    ];
    let ambiguous = "img/k2 is requested from the origin at 120, within the clock error of the stop or its first hit";
    for (seconds, end, word, named) in rows {
        let label = format!("{seconds} {end:?}");
        let (error, request, end) = (
            clock_error(int(seconds)),
            origin_request(int(120), "img/k2"),
            restored(end),
        );
        let (_, record) = judging.record(&planted(&[&error, &request, &end]));
        assert_eq!(
            result(&record, "no-origin-before-hit"),
            text(word),
            "{label}"
        );
        let lines = detail(&record, "no-origin-before-hit");
        assert_eq!(
            lines.iter().any(|d| d == ambiguous),
            named,
            "{label}: {lines:?}"
        );
    }
}

#[test]
fn rows_after_the_end_of_observation_keep_the_planned_intervals_and_the_clock_error() {
    let judging = Judging::blocked_alone();
    let (requests, cut) = (flood(113.0, 30, "flood"), restored(int(125)));
    let (_, record) = judging.record(&planted(&[&requests, &cut]));
    assert_eq!(result(&record, "origin-load"), text("unobserved"));
    let half = |fixture: &mut Fixture| {
        let budgets = field_mut(fixture.package(), "working_budgets");
        update(budgets, &[("origin-load", float(0.5))]);
    };
    let fixture = planted(&[&requests, &cut, &half]);
    let record = judging.assert_disproven(&fixture, &["origin-load"], "COMPLETED");
    assert_eq!(
        detail(&record, "origin-load"),
        ["[112, 160) holds 31 origin requests in 48 s against the baseline's 11 in 100 s"]
    );
    let error = error();
    let hit = witness_rows("img/k1", &[("h2", float(123.5), "hit")]);
    for (end, word) in [(float(125.5), "unobserved"), (int(126), "disproven")] {
        let label = format!("{end:?}");
        let end = restored(end);
        let (_, record) = judging.record(&planted(&[&error, &hit, &end]));
        assert_eq!(result(&record, "witness-first-hit"), text(word), "{label}");
    }
    let end = restored(float(125.5));
    let (_, record) = judging.record(&planted(&[&error, &hit, &end]));
    let within_write = "img/k1 is first hit within the clock error of its shard's takeover write";
    let lines = detail(&record, "witness-first-hit");
    assert!(lines.iter().any(|d| d == within_write), "{lines:?}");
    let mut fixture = planted(&[&restored(int(145))]);
    let span = field_mut(
        field_mut(fixture.file("coverage.json"), "witness.jsonl"),
        "to",
    );
    *span = int(145);
    let (_, record) = judging.record(&fixture);
    assert_eq!(results(&record, "held"), names(&WITNESS));
    let mut fixture = planted(&[&restored(int(90))]);
    for rel in ["injection/stop.json", "injection/stopped.json"] {
        fixture.drop_file(rel);
    }
    let record = judging.assert_pair(&fixture, "FAILED_TO_INJECT", "INCONCLUSIVE");
    assert_eq!(results(&record, "held"), names(&SAFETY));
    let mut fixture = planted(&[&restored(int(90)), &receipt(int(200), "reconciler", "s2")]);
    for rel in ["injection/stop.json", "injection/stopped.json"] {
        fixture.drop_file(rel);
    }
    judging.assert_disproven(&fixture, &["no-replacement-receipt"], "HALTED");
}

#[test]
fn a_row_stamped_at_the_end_of_observation_is_not_read_whatever_its_digits() {
    let judging = Judging::blocked_alone();
    let (at_the_end, error, after_the_error) = (
        restored(float(200.2)),
        clock_error(float(0.1)),
        restored(float(200.3)),
    );
    // 200.3 - 0.1 equals 200.2 in decimal arithmetic and differs from it as doubles, so in both arms
    // the receipt at 200.2 stands at the end of observation.
    let ends: [Plants<'_>; 2] = [vec![&at_the_end], vec![&error, &after_the_error]];
    let receipt_rule = "no-replacement-receipt";
    for plants in &ends {
        eprintln!("row: {:?}", plants.len());
        let stamped = receipt(float(200.2), "reconciler", "s2");
        let mut with_receipt: Plants<'_> = vec![&stamped];
        with_receipt.extend(plants.iter().copied());
        let record = judging.assert_pair(&planted(&with_receipt), "COMPLETED", "INCONCLUSIVE");
        assert_eq!(
            result(&record, receipt_rule),
            text("unobserved"),
            "{}",
            plants.len()
        );
        let before = receipt(float(200.1), "reconciler", "s2");
        let mut with_receipt: Plants<'_> = vec![&before];
        with_receipt.extend(plants.iter().copied());
        judging.assert_disproven(&planted(&with_receipt), &[receipt_rule], "COMPLETED");
        let mut fixture = planted(plants);
        let coverage = fixture.file("coverage.json");
        for rel in &span_names(coverage) {
            update(field_mut(coverage, rel), &[("to", float(200.2))]);
        }
        let (_, record) = judging.record(&fixture);
        assert_eq!(
            results(&record, "held"),
            names(&CLOSING),
            "{}",
            plants.len()
        );
    }
}

#[test]
fn a_restoration_at_the_run_windows_end_changes_nothing() {
    let judging = Judging::blocked_alone();
    judging.assert_pair(&planted(&[&restored(int(400))]), "COMPLETED", "HELD");
    let record = judging.assert_pair(
        &planted(&[&restored(int(399))]),
        "COMPLETED",
        "INCONCLUSIVE",
    );
    assert_cut(&record, "399", &CLOSING);
}

fn unrestored(fixture: &mut Fixture) {
    fixture.drop_file("injection/restoration.json");
}

fn watched_to(to: Value) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| {
        fixture.apply(Edit::Keep(Stale::Watch));
        update(fixture.file("injection/watch.json"), &[("to", to.clone())]);
    }
}

fn one_read_at_400(launch: Value) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| {
        fixture.apply(Edit::Keep(Stale::Watch));
        let changes = [
            ("from", int(400)),
            ("to", int(400)),
            ("reads", int(1)),
            ("launch", launch.clone()),
        ];
        update(fixture.file("injection/watch.json"), &changes);
    }
}

/// The fixture's stop is at 112 and its run window ends at 400. A watch whose last read, less the
/// clock error, is at or after 400 earns HELD with no restoration. A missing watch (even with a
/// restoration after 400) or a watch ending at 132 leaves each rule that reads to the window's end
/// unobserved, and so does a watch ending at 401 under a clock error of 2.
#[test]
fn a_staging_day_is_held_only_where_the_target_is_read_stopped_to_the_end_of_observation() {
    let judging = Judging::blocked_alone();
    judging.assert_pair(&planted(&[&unrestored]), "COMPLETED", "HELD");
    let open: Vec<&str> = rule_names()
        .into_iter()
        .filter(|rule| !CLOSING.contains(rule))
        .collect();
    let absent = "no injection/watch.json reads the target stopped to the end of observation 400";
    let short = "injection/watch.json reads the target stopped to 132, which less the clock error 0 \
                 is short of the end of observation 400";
    let erred = clock_error(int(2));
    let (to_132, to_401) = (watched_to(int(132)), watched_to(int(401)));
    let within = "injection/watch.json reads the target stopped to 401, which less the clock error 2 \
                  is short of the end of observation 400";
    let rows: [(&str, Plants<'_>, &str); 4] = [
        (
            "no restoration and no watch",
            vec![&unrestored, &unwatched],
            absent,
        ),
        (
            "a watch that ends 20 s behind the stop",
            vec![&unrestored, &to_132],
            short,
        ),
        (
            "a restoration behind the window alone",
            vec![&unwatched],
            absent,
        ),
        (
            "a last read within the clock error of the end",
            vec![&erred, &to_401],
            within,
        ),
    ];
    for (row, plants, gap) in &rows {
        let record = judging.assert_pair(&planted(plants), "COMPLETED", "INCONCLUSIVE");
        assert_eq!(results(&record, "held"), names(&CLOSING), "{row}");
        assert_eq!(results(&record, "unobserved"), names(&open), "{row}");
        for rule in &open {
            assert_eq!(detail(&record, rule), [*gap], "{row}: {rule}");
        }
    }
    let reached = planted(&[&erred, &watched_to(int(402))]);
    judging.assert_pair(&reached, "COMPLETED", "HELD");
    let late = planted(&[&unrestored, &one_read_at_400(int(-3600))]);
    judging.assert_pair(&late, "COMPLETED", "HELD");
    let relaunched = planted(&[&unrestored, &one_read_at_400(int(300))]);
    let other_launch = "injection/watch.json dates the target's last launch at 300, another time \
                        than the launch injection/stopped.json holds, so its reads show no stop \
                        that held since that report";
    judging.assert_refused(&relaunched, other_launch, None);
    let simulated = planted(&[&simulation, &unwatched]);
    judging.assert_pair(&simulated, "COMPLETED", "HELD");
    let contradicted = planted(&[&unwatched, &control("no-generation-change")]);
    judging.assert_disproven(&contradicted, &["no-generation-change"], "COMPLETED");
}

#[test]
fn takeover_reads_its_end_state_only_behind_a_watch_to_the_end_of_observation() {
    let judging = Judging::blocked_alone();
    let takeover = |plants: &[Plant<'_>]| {
        let (_, record) = judging.record(&planted(plants));
        (result(&record, "takeover"), detail(&record, "takeover"))
    };
    let (word, found) = takeover(&[&no_recovery, &unrestored]);
    assert_eq!(word, text("disproven"), "{found:?}");
    assert!(found[0].contains(" ends the run window as "), "{found:?}");
    let absent = "no injection/watch.json reads the target stopped to the end of observation 400";
    assert_eq!(
        takeover(&[&no_recovery, &unrestored, &unwatched]),
        (text("unobserved"), vec![absent.to_owned()])
    );
    let replaced_volume = control("takeover");
    for (watched, plants) in [
        (true, vec![&unrestored as Plant<'_>, &replaced_volume]),
        (false, vec![&unrestored, &unwatched, &replaced_volume]),
    ] {
        let (word, found) = takeover(&plants);
        assert_eq!(word, text("disproven"), "{found:?}");
        let says = |words: &str| found.iter().any(|sentence| sentence.contains(words));
        assert!(says("from its takeover write on"), "{found:?}");
        assert_eq!(says(" ends the run window as "), watched, "{found:?}");
    }
}

fn no_recovery(fixture: &mut Fixture) {
    let before = |row: &Value| time(row) < number(&int(121));
    let shards = strings(field(fixture.package(), "shards"));
    for shard in &shards {
        fixture.records(shard).retain(before);
    }
    for host in fixture.rows("activations.jsonl") {
        list_mut(field_mut(host, "activations")).retain(before);
    }
    fixture.rows("witness.jsonl").retain(before);
}

#[test]
fn an_early_halt_and_restoration_read_no_missed_recovery() {
    let judging = Judging::blocked_alone();
    let halt = aborted("signal", None, 120);
    let record = judging.assert_pair(&planted(&[&no_recovery, &halt]), "HALTED", "DISPROVEN");
    let missed = names(&["takeover", "standby-again", "witness-first-hit"]);
    assert!(
        missed.is_subset(&results(&record, "disproven")),
        "{record:?}"
    );
    let end = restored(int(121));
    let fixture = planted(&[&no_recovery, &halt, &end]);
    let record = judging.assert_pair(&fixture, "HALTED", "INCONCLUSIVE");
    assert_cut(&record, "121", &[]);
    let early = receipt(int(115), "reconciler", "s2");
    let fixture = planted(&[&no_recovery, &halt, &early, &end]);
    judging.assert_disproven(&fixture, &["no-replacement-receipt"], "HALTED");
}

#[test]
fn an_activation_whose_owning_version_may_follow_the_versions_read_is_undecided() {
    let judging = Judging::blocked_alone();
    let result_of = |plants: &[&dyn Fn(&mut Fixture)]| {
        let (_, record) = judging.record(&planted(plants));
        result(&record, "one-owner-per-tenure")
    };
    let s1 =
        |host: &'static str, epoch: i64, stamp: i64| activation(host, "s1", 7, epoch, int(stamp));
    let error = error();
    let late_version =
        |fixture: &mut Fixture| fixture.version("s1", 125, &[("time", float(125.6))]);
    for end in [126.4, 126.6] {
        eprintln!("row: {:?}", end);
        let end = restored(float(end));
        let fixture = planted(&[&error, &late_version, &end]);
        let record = judging.assert_pair(&fixture, "COMPLETED", "INCONCLUSIVE");
        assert_eq!(result(&record, "one-owner-per-tenure"), text("unobserved"));
    }
    let h4_owner = |fixture: &mut Fixture| {
        let versions = fixture.records("s1");
        let owned = with(
            &versions[1],
            &[("time", float(125.6)), ("owner", text("h4"))],
        );
        versions.insert(2, owned);
    };
    for (end, word) in [(126.6, "unobserved"), (126.7, "disproven")] {
        eprintln!("row: {:?}", end);
        let end = restored(float(end));
        assert_eq!(result_of(&[&error, &h4_owner, &end]), text(word));
    }
    let twice = hands_twice();
    assert_eq!(result_of(&[&twice]), text("held"));
    assert_eq!(
        result_of(&[&twice, &restored(int(150))]),
        text("unobserved")
    );
    let s1_short = collected("records/s1.jsonl", "to", int(140));
    assert_eq!(result_of(&[&twice, &s1_short]), text("unobserved"));
    let stray = s1("h4", 6, 200);
    let rows: [(&str, Boxed, &str); 5] = [
        (
            "the run window read to its end",
            Box::new(|_: &mut Fixture| {}),
            "disproven",
        ),
        (
            "another shard's versions end early",
            Box::new(stale_span("records/s5.jsonl", "to", int(300))),
            "disproven",
        ),
        (
            "the activations end early",
            Box::new(stale_span("activations.jsonl", "to", int(300))),
            "disproven",
        ),
        (
            "s1's versions end early",
            Box::new(collected("records/s1.jsonl", "to", int(300))),
            "unobserved",
        ),
        ("a restoration", Box::new(restored(int(300))), "unobserved"),
    ];
    for (name, plant, word) in &rows {
        assert_eq!(result_of(&[&stray, plant.as_ref()]), text(word), "{name}");
    }
    let activations_short = stale_span("activations.jsonl", "to", int(300));
    let stamped_late = s1("h4", 6, 350);
    assert_eq!(
        result_of(&[&stamped_late, &activations_short]),
        text("unobserved")
    );
    let early = restored(int(300));
    for (name, plant) in [
        ("a tenure activated twice", s1("h2", 4, 200)),
        ("an odd epoch", s1("h2", 5, 200)),
    ] {
        assert_eq!(result_of(&[&plant, &early]), text("disproven"), "{name}");
    }
}
