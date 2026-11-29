//! Each case judges the held fixture, or a copy of it with plants, whole and asserts on the run record.
//! Stamps of two writers at most the clock error apart leave their order undecided.
//! A collection that ends short of a rule's window leaves that rule `unobserved`.
//! A restoration stamped at or after the run window's start and before its end plus `clock_error_seconds` ends
//! observation for that package, and only contradictions before the restoration count.

use std::collections::BTreeSet;

use crate::gameday::judge::RULES;
use crate::gameday::order::time;
use crate::gameday::package::number;
use crate::gameday::test_support::{
    Edit, Fixture, Judging, Plant, Stale, aborted, at, clock_error, control, controls, detail,
    edits, entry, field, field_mut, flood, guardrail, held, int, list_mut, names, object, planted,
    receipt, replaced, restored, result, results, simulation, strings, text, unenrolled, update,
    witness_rows,
};
use crate::json::{Object, Value};
use crate::python::str_of;

type Boxed = Box<dyn Fn(&mut Fixture)>;

type Plants<'p> = Vec<Plant<'p>>;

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

fn collected(rel: &'static str, key: &'static str, new: Value) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| {
        let span = field_mut(fixture.file("coverage.json"), rel);
        update(span, &[(key, new.clone())]);
        let end = number(field(span, "to"));
        fixture.rows(rel).retain(|r| time(r) <= end);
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

fn burst_before_a_stop_at_the_run_windows_start(stamp: f64) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| {
        update(fixture.roles(), &[("time", int(95))]);
        update(
            fixture.file("injection/stop.json"),
            &[("time", float(100.25))],
        );
        let stopped = fixture.file("injection/stopped.json");
        update(field_mut(stopped, "request"), &[("time", float(100.25))]);
        update(stopped, &[("time", float(100.5))]);
        burst(stamp, 200)(fixture);
    }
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
    let before_the_run = burst_before_a_stop_at_the_run_windows_start(99.25);
    judging.assert_pair(&planted(&[&error, &before_the_run]), "COMPLETED", "HELD");
    let none_before = requests_around_the_stops_interval(0);
    judging.assert_pair(&planted(&[&error, &none_before]), "COMPLETED", "HELD");
    let early = s5_activation("h4", 3, 103.5);
    judging.assert_pair(&planted(&[&error, &early]), "COMPLETED", "HELD");
    let late = s5_activation("h4", 3, 106.5);
    judging.assert_disproven(&planted(&[&error, &late]), &TENURE, "COMPLETED");
    let undecided: [(&str, Boxed, &[&str]); 12] = [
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
            Box::new(burst_before_a_stop_at_the_run_windows_start(99.75)),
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
    let fixture = planted(&[&error, &h4_then_h3]);
    let record = judging.assert_pair(&fixture, "FAILED_TO_INJECT", "INCONCLUSIVE");
    assert_eq!(*field(field(&record, "reach"), "met"), Value::Bool(false));
    assert_eq!(results(&record, "held"), names(&SAFETY));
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

fn activated_again(fixture: &mut Fixture) {
    activation("h2", "s4", 3, 2, int(200))(fixture);
}

fn from_the_run_window(fixture: &mut Fixture) {
    for host in fixture.rows("activations.jsonl") {
        list_mut(field_mut(host, "activations")).retain(|a| time(a) >= number(&int(100)));
    }
    stale_span("activations.jsonl", "from", int(100))(fixture);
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

#[test]
fn the_tenure_rule_needs_its_collections_from_the_baseline_windows_start() {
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
}

fn read_at_95(fixture: &mut Fixture) {
    update(fixture.roles(), &[("time", int(95))]);
    fixture.records("s5").remove(0);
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
