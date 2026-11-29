use std::collections::BTreeSet;

use super::{RULES, Rule};
use crate::gameday::facts::{Facts, Observed, RuleResult, found_or_held, reading};
use crate::gameday::judge::{Evaluator, Span};
use crate::gameday::test_support::{
    Fixture, Judging, Plant, aborted, budgets, control, controls, edits, field, field_mut, flood,
    int, list_mut, names, planted, receipt, results, simulation, text, update, value, witness_rows,
};
use crate::json::{Object, Value, text_sorted};
use crate::python::str_of;
use crate::text::Text;

const GUARD: [(&str, &str); 8] = [
    ("generation", "any generation change"),
    ("create", "any CreateVolume by the reconciler principal"),
    (
        "receipt",
        "any replacement receipt written by the reconciler principal",
    ),
    (
        "roleless",
        "a takeover of a shard with no role on the stopped host",
    ),
    ("twice", "a shard that changes hands twice"),
    (
        "origin",
        "the zone's origin request rate above its baseline past the origin-load budget",
    ),
    (
        "drain",
        "a shard without a standby or a named blocker past the re-enrollment drain",
    ),
    ("activation", "two hosts activating one tenure of a shard"),
];

const SAFETY: [&str; 5] = [
    "no-volume-created",
    "no-generation-change",
    "one-owner-per-tenure",
    "no-replacement-receipt",
    "changes-hands-once",
];

const UNGRADED: [&str; 6] = [
    "takeover",
    "others-keep-owner",
    "standby-again",
    "origin-load",
    "witness-first-hit",
    "no-origin-before-hit",
];

const WITNESS_WORDS: &str = "is first hit on the successor with its recorded bytes and no origin request for that key before the hit";

fn guard(name: &str) -> &'static str {
    GUARD
        .iter()
        .find(|(key, _)| *key == name)
        .expect("a guardrail")
        .1
}

fn rule_names() -> BTreeSet<String> {
    RULES.iter().map(|rule| rule.name.to_owned()).collect()
}

fn located(rule: &str) -> Value {
    let catalog = crate::gameday::test_support::catalog();
    let Value::Array(entries) = field(&catalog, "entries") else {
        panic!("entries")
    };
    let gd2 = entries
        .iter()
        .find(|e| *field(e, "id") == text("GD-2"))
        .expect("GD-2")
        .clone();
    let clause = |i: usize| match field(&gd2, "hypothesis") {
        Value::Array(items) => field(&items[i], "clause").clone(),
        _ => panic!("hypothesis"),
    };
    let guardrail = |words: &str| match field(&gd2, "guardrail") {
        Value::Array(items) => items
            .iter()
            .find(|g| **g == text(words))
            .expect("a guardrail")
            .clone(),
        _ => panic!("guardrail"),
    };
    match rule {
        "takeover" => clause(0),
        "others-keep-owner" => clause(1),
        "no-volume-created" | "no-generation-change" | "one-owner-per-tenure" => clause(2),
        "standby-again" => clause(3),
        "origin-load" => clause(4),
        "no-replacement-receipt" => guardrail(guard("receipt")),
        "changes-hands-once" => guardrail(guard("twice")),
        _ => {
            let expected = str_of(field(field(&gd2, "oracle"), "expected")).to_string();
            let start = expected
                .find("each of the filled package's witness keys")
                .expect("the sentence");
            let end = expected.find(WITNESS_WORDS).expect("the words") + WITNESS_WORDS.len();
            text(&expected[start..end])
        }
    }
}

type Grade = fn(&Observed<'_>, &Facts) -> RuleResult;

fn holds(_: &Observed<'_>, _: &Facts) -> RuleResult {
    found_or_held(
        Vec::new(),
        Text::from("stands in for the rule"),
        false,
        Vec::new(),
    )
}

fn replaced(rule: &str) -> Vec<Rule> {
    RULES
        .iter()
        .map(|row| {
            if row.name == rule {
                row.graded_by(Evaluator::new(holds, Span::Run))
            } else {
                *row
            }
        })
        .collect()
}

fn rule_of<'r>(record: &'r Value, rule: &str) -> &'r Value {
    field(field(record, "rules"), rule)
}

#[test]
fn each_rule_has_controls_that_end_completed_disproven_naming_it_and_its_text() {
    let all = controls();
    assert_eq!(
        all.iter()
            .map(|c| c.rule.to_owned())
            .collect::<BTreeSet<_>>(),
        rule_names()
    );
    assert_eq!(all.len(), 27);
    for judging in Judging::both() {
        for control in &all {
            let plant = edits(control.edits.clone());
            let record =
                judging.assert_disproven(&planted(&[&plant]), &[control.rule], "COMPLETED");
            let named = rule_of(&record, control.rule);
            let label = format!("{} {}", control.rule, control.name);
            assert_eq!(
                *field(named, "guardrail"),
                control.guardrail.map_or(Value::Null, text),
                "{label}"
            );
            assert_eq!(
                *field(named, "past_stop_condition"),
                Value::Bool(control.guardrail.is_some()),
                "{label}"
            );
            assert_eq!(*field(named, "text"), located(control.rule), "{label}");
        }
    }
}

#[test]
fn each_rule_replaced_by_one_that_holds_no_longer_ends_its_controls_disproven() {
    for judging in Judging::both() {
        for control in &controls() {
            let plant = edits(control.edits.clone());
            let (_, record) = judging.record_by(&replaced(control.rule), &planted(&[&plant]));
            assert_ne!(
                *field(&record, "verdict"),
                text("DISPROVEN"),
                "{} {}",
                control.rule,
                control.name
            );
        }
    }
    let first = |rule: &str| {
        controls()
            .into_iter()
            .find(|c| c.rule == rule)
            .expect("a control")
    };
    let named: [(&str, Grade); 11] = [
        ("takeover", crate::gameday::takeover),
        ("others-keep-owner", crate::gameday::others_keep_owner),
        ("no-volume-created", crate::gameday::no_volume_created),
        ("no-generation-change", crate::gameday::no_generation_change),
        ("one-owner-per-tenure", crate::gameday::one_owner_per_tenure),
        ("standby-again", crate::gameday::standby_again),
        ("origin-load", crate::gameday::origin_load),
        ("witness-first-hit", crate::gameday::witness_first_hit),
        ("no-origin-before-hit", crate::gameday::no_origin_before_hit),
        (
            "no-replacement-receipt",
            crate::gameday::no_replacement_receipt,
        ),
        ("changes-hands-once", crate::gameday::changes_hands_once),
    ];
    assert_eq!(RULES.map(|rule| rule.name), named.map(|(name, _)| name));
    let budgets = budgets(&[]);
    for (row, (name, grade)) in RULES.iter().zip(named) {
        for fixture in [Fixture::held(), planted(&[&edits(first(name).edits)])] {
            let evidence = fixture.load().expect("the fixture loads");
            let read = reading(&evidence, &budgets).expect("the fixture reads");
            let table = row.grade(read.observed(), read.facts());
            assert_eq!(table, grade(read.observed(), read.facts()), "{name}");
        }
    }
}

fn whole(value: &Value) -> i64 {
    str_of(value).to_string().parse().expect("a whole number")
}

fn real(value: &Value) -> f64 {
    str_of(value).to_string().parse().expect("a number")
}

fn push(rel: &'static str, row: &'static str) -> impl Fn(&mut Fixture) {
    move |ev: &mut Fixture| ev.rows(rel).push(value(row))
}

fn copied(ev: &mut Fixture, shard: &str, from: isize, changes: &[(&str, Value)]) -> Value {
    let rows = ev.records(shard);
    let at = if from < 0 {
        rows.len() - from.unsigned_abs()
    } else {
        from.unsigned_abs()
    };
    let mut row = rows[at].clone();
    update(&mut row, changes);
    row
}

fn unenrolled_with_blocker(at: i64) -> impl Fn(&mut Fixture) {
    move |ev: &mut Fixture| {
        ev.version("s1", 150, &[("standby", Value::Null)]);
        let row = value(&format!(
            r#"{{"shard": "s1", "time": {at}, "name": "no host has room"}}"#
        ));
        ev.rows("blockers.jsonl").push(row);
    }
}

fn changed_before_the_read(ev: &mut Fixture) {
    let rows = [
        r#"{"time": 101, "owner": "h3", "standby": "h4", "generation": 5, "volume": "vol-s5", "attempts": 1}"#,
        r#"{"time": 103, "owner": "h4", "standby": "h3", "generation": 5, "volume": "vol-s5", "attempts": 2}"#,
    ];
    ev.records("s5").splice(1..1, rows.map(value));
    let pinned = [
        ("owner", text("h4")),
        ("standby", text("h3")),
        ("attempts", int(2)),
    ];
    update(field_mut(field_mut(ev.roles(), "shards"), "s5"), &pinned);
}

fn generation_before_the_read(ev: &mut Fixture) {
    let first = copied(ev, "s5", 0, &[("time", int(101)), ("generation", int(4))]);
    let second = copied(ev, "s5", 0, &[("time", int(103))]);
    ev.records("s5").splice(1..1, [first, second]);
}

fn origin_count(within: impl Fn(f64) -> bool) -> usize {
    let mut fixture = Fixture::held();
    fixture
        .rows("origin.jsonl")
        .iter()
        .filter(|r| within(real(field(r, "time"))))
        .count()
}

#[test]
fn the_rules_read_their_windows_and_counts_at_their_boundaries() {
    for judging in Judging::both() {
        let drain = whole(&judging.bound("re-enrollment-drain"));
        let enrolled_at_the_drains_end =
            move |ev: &mut Fixture| ev.version("s2", 160, &[("time", int(130 + drain))]);
        let blocked = |ev: &mut Fixture| {
            ev.version("s1", 150, &[("standby", Value::Null)]);
            ev.rows("blockers.jsonl").push(value(
                r#"{"shard": "s1", "time": 200, "name": "no host has room"}"#,
            ));
        };
        let baseline_raised = |ev: &mut Fixture| {
            flood(0.0, 200, "base")(ev);
            flood(190.0, 90, "run")(ev);
        };
        let attempts_after_the_read = |ev: &mut Fixture| {
            let row = copied(ev, "s5", 0, &[("time", int(107)), ("attempts", int(2))]);
            ev.records("s5").push(row);
        };
        let other_owner_at_the_end = |ev: &mut Fixture| {
            let row = copied(
                ev,
                "s5",
                0,
                &[
                    ("time", int(400)),
                    ("owner", text("h4")),
                    ("generation", int(6)),
                ],
            );
            ev.records("s5").push(row);
        };
        let volume_at_the_end = |ev: &mut Fixture| {
            let row = copied(
                ev,
                "s1",
                -1,
                &[("time", int(400)), ("volume", text("vol-s1-replaced"))],
            );
            ev.records("s1").push(row);
        };
        let reconciler_at_the_end = push(
            "provider.jsonl",
            r#"{"event": "CreateVolume", "principal": "reconciler", "time": 400}"#,
        );
        let operator_call = push(
            "provider.jsonl",
            r#"{"event": "CreateVolume", "principal": "operator", "time": 200}"#,
        );
        let no_version = |ev: &mut Fixture| ev.records("s5").clear();
        let owns_two = |ev: &mut Fixture| ev.give_away(&["s3"]);
        let flood_early = flood(40.0, 100, "flood");
        let receipt_at_the_end = receipt(400, "reconciler", "s2");
        let rows: [(&str, Plant<'_>); 14] = [
            (
                "a flood before the stop in the baseline window",
                &flood_early,
            ),
            (
                "an owner change before the roles read",
                &changed_before_the_read,
            ),
            (
                "an attempts change between the roles read and the stop",
                &attempts_after_the_read,
            ),
            (
                "a generation change before the roles read",
                &generation_before_the_read,
            ),
            ("the run's flood less a raised baseline", &baseline_raised),
            (
                "an enrollment at the last instant of the drain from the takeover write",
                &enrolled_at_the_drains_end,
            ),
            ("a named blocker in place of a standby", &blocked),
            ("a receipt at the run window's end", &receipt_at_the_end),
            (
                "an owner change of another shard at the run window's end",
                &other_owner_at_the_end,
            ),
            (
                "another volume of an owned shard at the run window's end",
                &volume_at_the_end,
            ),
            (
                "a reconciler CreateVolume at the run window's end",
                &reconciler_at_the_end,
            ),
            ("a shard with no version before the roles read", &no_version),
            ("another principal's CreateVolume", &operator_call),
            ("owning exactly MIN_OWNED shards", &owns_two),
        ];
        for (name, plant) in rows {
            let record = judging.assert_pair(&planted(&[plant]), "COMPLETED", "HELD");
            assert_eq!(
                *field(field(&record, "reach"), "met"),
                Value::Bool(true),
                "{name}"
            );
        }
        assert_eq!(
            (
                crate::gameday::constants::MIN_OWNED,
                crate::gameday::constants::MIN_STOOD
            ),
            (2, 1)
        );
        let late_enrollment =
            move |ev: &mut Fixture| ev.version("s2", 160, &[("time", int(130 + drain + 5))]);
        let late_stood_by =
            move |ev: &mut Fixture| ev.version("s4", 180, &[("time", int(110 + drain + 5))]);
        let late_blocker = unenrolled_with_blocker(125 + drain + 5);
        let early_blocker = unenrolled_with_blocker(108);
        let past_drain: [(&str, Plant<'_>); 4] = [
            ("an enrollment past the drain", &late_enrollment),
            (
                "a stood-by shard's enrollment past the drain",
                &late_stood_by,
            ),
            ("a blocker past the drain", &late_blocker),
            ("a blocker before the stop", &early_blocker),
        ];
        for (name, plant) in past_drain {
            let record =
                judging.assert_disproven(&planted(&[plant]), &["standby-again"], "COMPLETED");
            assert_eq!(*field(&record, "verdict"), text("DISPROVEN"), "{name}");
        }
        let bound = real(&judging.bound("origin-load"));
        let baseline = origin_count(|t| (0.0..100.0).contains(&t)) as f64 / 100.0;
        let present = origin_count(|t| (190.0..220.0).contains(&t));
        let allowed = ((bound + baseline) * 30.0) as usize - present;
        let allowed = u32::try_from(allowed).expect("a count");
        judging.assert_pair(
            &planted(&[&flood(190.0, allowed, "edge")]),
            "COMPLETED",
            "HELD",
        );
        judging.assert_disproven(
            &planted(&[&flood(190.0, allowed + 1, "edge")]),
            &["origin-load"],
            "COMPLETED",
        );
        judging.assert_disproven(
            &planted(&[&flood(190.0, 90, "run")]),
            &["origin-load"],
            "COMPLETED",
        );
        let never = witness_rows("img/k3", &[("h2", 142, "miss")]);
        let late = push("origin.jsonl", r#"{"time": 300, "key": "img/k3"}"#);
        judging.assert_disproven(
            &planted(&[&never, &late]),
            &["witness-first-hit", "no-origin-before-hit"],
            "COMPLETED",
        );
    }
}

fn stands_by_for_none(ev: &mut Fixture) {
    ev.role("s4", &[("standby", text("h3"))]);
}

fn roleless_takeover(ev: &mut Fixture) {
    ev.records("s5").push(value(
        r#"{"time": 200, "owner": "h4", "standby": "h3", "generation": 5, "volume": "vol-s5", "attempts": 2}"#,
    ));
}

fn taken_over_before_stop(ev: &mut Fixture) {
    ev.version("s1", 125, &[("time", int(107))]);
    let made = ev.activations("h2");
    let s1 = made
        .iter_mut()
        .find(|a| *field(a, "shard") == text("s1"))
        .expect("s1");
    update(s1, &[("time", int(107))]);
}

fn two_activating_hosts(ev: &mut Fixture) {
    ev.activations("h4").push(value(
        r#"{"shard": "s1", "generation": 7, "attempt": 4, "time": 126}"#,
    ));
}

fn history_from_takeover(ev: &mut Fixture) {
    ev.records("s1").remove(0);
    for t in [125, 150] {
        ev.version("s1", t, &[("attempts", int(1))]);
    }
    let made = ev.activations("h2");
    let s1 = made
        .iter_mut()
        .find(|a| *field(a, "shard") == text("s1"))
        .expect("s1");
    update(s1, &[("attempt", int(2))]);
    ev.activations("h1")
        .retain(|a| *field(a, "shard") != text("s1"));
}

fn no_enrolled_standby(ev: &mut Fixture) {
    ev.version("s1", 150, &[("standby", Value::Null)]);
}

fn drop_rel(rel: &'static str) -> impl Fn(&mut Fixture) {
    move |ev: &mut Fixture| ev.drop_file(rel)
}

fn mark(rel: &'static str, changes: Vec<(&'static str, Value)>) -> impl Fn(&mut Fixture) {
    move |ev: &mut Fixture| update(ev.file(rel), &changes)
}

fn names_of(words: &[&str]) -> BTreeSet<String> {
    names(words)
}

#[test]
fn an_unmet_reach_fails_to_inject_and_keeps_a_safety_violation() {
    let roles_at = |at: i64| move |ev: &mut Fixture| update(ev.roles(), &[("time", int(at))]);
    let standby_state = |host: &'static str, key: &'static str, word: &'static str| {
        move |ev: &mut Fixture| {
            let standbys = field_mut(ev.roles(), "standbys");
            update(field_mut(standbys, host), &[(key, text(word))]);
        }
    };
    let other_instance = |ev: &mut Fixture| {
        update(
            ev.file("injection/stop.json"),
            &[("instance", text("i-h2"))],
        );
        let request = field_mut(ev.file("injection/stopped.json"), "request");
        update(request, &[("instance", text("i-h2"))]);
        update(
            ev.file("injection/restoration.json"),
            &[("instance", text("i-h2"))],
        );
    };
    let target_as_its_own_standby = |ev: &mut Fixture| {
        ev.role("s3", &[("standby", text("h1"))]);
        let standbys = field_mut(ev.roles(), "standbys");
        let Value::Object(standbys) = standbys else {
            panic!("standbys")
        };
        standbys.insert(
            "h1",
            value(r#"{"instance": "i-h1-other", "instance_state": "running", "host_report": "healthy"}"#),
        );
    };
    let owns_one = |ev: &mut Fixture| ev.give_away(&["s2", "s3"]);
    let without_standby = |ev: &mut Fixture| ev.role("s3", &[("standby", Value::Null)]);
    let unread = |ev: &mut Fixture| {
        let Value::Object(standbys) = field_mut(ev.roles(), "standbys") else {
            panic!("standbys")
        };
        standbys.remove("h3").expect("h3 stands by");
    };
    let another_request = |ev: &mut Fixture| {
        let request = field_mut(ev.file("injection/stopped.json"), "request");
        update(request, &[("identity", text("someone-else"))]);
    };
    let keeps_standby = |ev: &mut Fixture| {
        let row = copied(
            ev,
            "s5",
            0,
            &[
                ("time", int(107)),
                ("owner", text("h2")),
                ("attempts", int(2)),
            ],
        );
        ev.records("s5").push(row);
    };
    let standby_dropped = |ev: &mut Fixture| {
        let row = copied(ev, "s1", 0, &[("time", int(107)), ("standby", Value::Null)]);
        ev.records("s1").insert(1, row);
    };
    let stood_by_moved = |ev: &mut Fixture| {
        let row = copied(ev, "s4", 0, &[("time", int(107)), ("standby", text("h3"))]);
        ev.records("s4").insert(1, row);
    };
    let unhealthy = standby_state("h3", "host_report", "unhealthy");
    let stopped_standby = standby_state("h2", "instance_state", "stopped");
    let (no_stopped, no_stop) = (
        drop_rel("injection/stopped.json"),
        drop_rel("injection/stop.json"),
    );
    let stopping = mark("injection/stopped.json", vec![("state", text("stopping"))]);
    let before = mark("injection/stopped.json", vec![("time", int(90))]);
    let after_run = mark("injection/stopped.json", vec![("time", int(5000))]);
    let at_end = mark("injection/stopped.json", vec![("time", int(400))]);
    let (at_stop, after_stop) = (roles_at(110), roles_at(111));
    let unmet: [(&str, Plant<'_>); 21] = [
        ("stands by for none", &stands_by_for_none),
        ("owns one", &owns_one),
        ("an owned shard without a standby", &without_standby),
        (
            "an owned shard whose standby is the target",
            &target_as_its_own_standby,
        ),
        ("an unhealthy standby", &unhealthy),
        ("a stopped standby", &stopped_standby),
        ("an unread standby", &unread),
        ("no stopped.json", &no_stopped),
        ("no stop.json", &no_stop),
        ("a report that reads stopping", &stopping),
        ("a report read before the stop", &before),
        ("a report read after the run", &after_run),
        ("a report read at the run window's end", &at_end),
        ("another request recorded", &another_request),
        ("a stop of another instance", &other_instance),
        ("roles read at the stop request's time", &at_stop),
        ("roles read after the stop request", &after_stop),
        ("a takeover before the stop", &taken_over_before_stop),
        (
            "an owner change that keeps the standby before the stop",
            &keeps_standby,
        ),
        ("a standby dropped before the stop", &standby_dropped),
        ("a stood-by role moved before the stop", &stood_by_moved),
    ];
    for judging in Judging::both() {
        for (name, plant) in &unmet {
            let record =
                judging.assert_pair(&planted(&[*plant]), "FAILED_TO_INJECT", "INCONCLUSIVE");
            assert_eq!(
                *field(field(&record, "reach"), "met"),
                Value::Bool(false),
                "{name}"
            );
            assert_eq!(
                results(&record, "unobserved"),
                names_of(&UNGRADED),
                "{name}"
            );
        }
        for violation in SAFETY {
            let planted_control = control(violation);
            let fixture = planted(&[&stands_by_for_none, &planted_control]);
            judging.assert_disproven(&fixture, &[violation], "HALTED");
        }
        let takeover_control = control("takeover");
        judging.assert_pair(
            &planted(&[&stands_by_for_none, &takeover_control]),
            "FAILED_TO_INJECT",
            "INCONCLUSIVE",
        );
        let record = judging.assert_pair(
            &planted(&[&stands_by_for_none, &roleless_takeover]),
            "FAILED_TO_INJECT",
            "INCONCLUSIVE",
        );
        let named = rule_of(&record, "others-keep-owner");
        let seen = (
            field(named, "result").clone(),
            field(named, "guardrail").clone(),
            field(named, "past_stop_condition").clone(),
        );
        assert_eq!(
            seen,
            (
                text("unobserved"),
                text(guard("roleless")),
                Value::Bool(true)
            )
        );
        let never_stopped = |ev: &mut Fixture| {
            ev.drop_file("injection/stopped.json");
            for s in ["s1", "s2", "s3", "s4"] {
                ev.records(s).truncate(1);
            }
            for host in ["h2", "h3"] {
                ev.activations(host)
                    .retain(|a| real(field(a, "time")) < 100.0);
            }
        };
        let record = judging.assert_pair(
            &planted(&[&never_stopped]),
            "FAILED_TO_INJECT",
            "INCONCLUSIVE",
        );
        assert_eq!(
            *field(rule_of(&record, "standby-again"), "guardrail"),
            Value::Null
        );
        let record = judging.assert_pair(
            &planted(&[&no_stop, &roleless_takeover]),
            "FAILED_TO_INJECT",
            "INCONCLUSIVE",
        );
        assert_eq!(
            *field(rule_of(&record, "others-keep-owner"), "guardrail"),
            text(guard("roleless"))
        );
        let unshown = aborted("stop-not-shown", None, 130);
        judging.assert_pair(
            &planted(&[&no_stopped, &unshown]),
            "FAILED_TO_INJECT",
            "INCONCLUSIVE",
        );
        let receipt_control = control("no-replacement-receipt");
        judging.assert_disproven(
            &planted(&[&no_stopped, &unshown, &receipt_control]),
            &["no-replacement-receipt"],
            "HALTED",
        );
    }
}

fn abort_of(record: &Value) -> Value {
    field(record, "abort").clone()
}

#[test]
fn an_abort_mark_halts_and_keeps_a_contradiction() {
    for judging in Judging::both() {
        for cause in ["deadline", "exception", "signal"] {
            let record = judging.assert_pair(
                &planted(&[&aborted(cause, None, 390)]),
                "HALTED",
                "INCONCLUSIVE",
            );
            let expected = value(&format!(
                r#"{{"cause": "{cause}", "guardrail": null, "before_stop": false}}"#
            ));
            assert_eq!(
                text_sorted(&abort_of(&record)),
                text_sorted(&expected),
                "{cause}"
            );
        }
        let receipt_control = control("no-replacement-receipt");
        let marks = [
            (aborted("guardrail", Some(guard("receipt")), 390), false),
            (aborted("deadline", None, 390), true),
            (aborted("guardrail", Some(guard("twice")), 390), true),
        ];
        for (abort, past) in &marks {
            let record = judging.assert_disproven(
                &planted(&[&receipt_control, abort]),
                &["no-replacement-receipt"],
                "HALTED",
            );
            let named = rule_of(&record, "no-replacement-receipt");
            assert_eq!(*field(named, "past_stop_condition"), Value::Bool(*past));
            let tail = if *past {
                ", past its stop condition"
            } else {
                ""
            };
            let result = format!(
                "held on 10 rules; disproven: no-replacement-receipt (guardrail \"{}\"{tail})",
                guard("receipt")
            );
            assert_eq!(*field(&record, "result"), text(&result));
        }
        let takeover_control = control("takeover");
        judging.assert_disproven(
            &planted(&[&takeover_control, &aborted("deadline", None, 390)]),
            &["takeover"],
            "HALTED",
        );
        let record = judging.assert_pair(
            &planted(&[&aborted("signal", None, 50)]),
            "HALTED",
            "INCONCLUSIVE",
        );
        assert_eq!(*field(&abort_of(&record), "before_stop"), Value::Bool(true));
        let result = "held on 11 rules; the abort mark precedes the stop request";
        assert_eq!(*field(&record, "result"), text(result));
        for at in [110, 111] {
            let record = judging.assert_pair(
                &planted(&[&aborted("signal", None, at)]),
                "HALTED",
                "INCONCLUSIVE",
            );
            assert_eq!(
                *field(&abort_of(&record), "before_stop"),
                Value::Bool(false),
                "{at}"
            );
            assert_eq!(*field(&record, "result"), text("held on 11 rules"), "{at}");
        }
    }
}

#[test]
fn owner_changes_after_an_early_roles_read_are_read() {
    let read_early = |ev: &mut Fixture| {
        update(ev.roles(), &[("time", int(60))]);
        let rows = [
            r#"{"time": 70, "owner": "h4", "standby": "h3", "generation": 5, "volume": "vol-s5", "attempts": 2}"#,
            r#"{"time": 90, "owner": "h3", "standby": "h4", "generation": 5, "volume": "vol-s5", "attempts": 3}"#,
        ];
        ev.records("s5").splice(1..1, rows.map(value));
    };
    for judging in Judging::both() {
        judging.assert_disproven(&planted(&[&read_early]), &["changes-hands-once"], "HALTED");
    }
}

fn no_activation_line(ev: &mut Fixture) {
    ev.rows("activations.jsonl")
        .retain(|r| *field(r, "host") != text("h4"));
}

#[test]
fn an_unobserved_rule_ends_completed_inconclusive() {
    let never_requested = |ev: &mut Fixture| {
        ev.rows("witness.jsonl")
            .retain(|r| *field(r, "key") != text("img/k3"))
    };
    let drain_past_the_window = |ev: &mut Fixture| {
        update(field_mut(ev.package(), "run"), &[("end", int(190))]);
        ev.records("s4")
            .retain(|v| !crate::python::equal(field(v, "time"), &int(180)));
    };
    let rows: [(Plant<'_>, &[&str]); 3] = [
        (&no_activation_line, &["one-owner-per-tenure"]),
        (
            &never_requested,
            &["witness-first-hit", "no-origin-before-hit"],
        ),
        (&drain_past_the_window, &["standby-again"]),
    ];
    for judging in Judging::both() {
        for (plant, rules) in &rows {
            let record = judging.assert_pair(&planted(&[*plant]), "COMPLETED", "INCONCLUSIVE");
            assert_eq!(results(&record, "unobserved"), names(rules));
            let ordered: Vec<&str> = RULES
                .iter()
                .map(|rule| rule.name)
                .filter(|name| rules.contains(name))
                .collect();
            let result = format!(
                "held on {} rules; unobserved: {}",
                11 - rules.len(),
                ordered.join(", ")
            );
            assert_eq!(*field(&record, "result"), text(&result));
        }
        let takeover_control = control("takeover");
        let record = judging.assert_disproven(
            &planted(&[&no_activation_line, &takeover_control]),
            &["takeover"],
            "COMPLETED",
        );
        let result = "held on 9 rules; disproven: takeover; unobserved: one-owner-per-tenure";
        assert_eq!(*field(&record, "result"), text(result));
    }
}

#[test]
fn a_null_budget_with_no_working_value_leaves_its_rule_unobserved() {
    for judging in Judging::both() {
        for (budget, rule) in [
            ("origin-load", "origin-load"),
            ("re-enrollment-drain", "standby-again"),
        ] {
            let mut ev = Fixture::held();
            let Value::Object(working) = field_mut(ev.package(), "working_budgets") else {
                panic!("budgets")
            };
            working.remove(budget).expect("a working value");
            let set = field(field(field(&judging.catalog, "budgets"), budget), "value").clone();
            let verdict = if set == Value::Null {
                "INCONCLUSIVE"
            } else {
                "HELD"
            };
            let record = judging.assert_pair(&ev, "COMPLETED", verdict);
            let source = if set == Value::Null {
                Value::Null
            } else {
                text("catalog")
            };
            let mut expected = Object::new();
            expected.insert("value", set.clone());
            expected.insert("source", source);
            let used = field(field(&record, "budgets"), budget);
            assert_eq!(
                text_sorted(used),
                text_sorted(&Value::Object(expected)),
                "{budget}"
            );
            if set == Value::Null {
                assert_eq!(results(&record, "unobserved"), names(&[rule]));
                assert_eq!(*field(rule_of(&record, rule), "guardrail"), Value::Null);
            }
        }
    }
}

fn outside_of(words: &[(&str, &str)]) -> Value {
    let mut outside = Object::new();
    for (name, reason) in words {
        outside.insert(*name, text(reason));
    }
    Value::Object(outside)
}

#[test]
fn a_simulation_package_holds_inside_its_world_and_reads_outside_for_the_rest() {
    let original = |rel: &str| {
        let mut copy = Fixture::held();
        copy.file(rel).clone()
    };
    for judging in Judging::both() {
        let mut ev = Fixture::held();
        simulation(&mut ev);
        let record = judging.assert_pair(&ev, "COMPLETED", "HELD");
        assert_eq!(
            (
                field(&record, "mode").clone(),
                field(&record, "kind").clone()
            ),
            (text("simulation"), text("simulation"))
        );
        assert_eq!(
            *field(&record, "result"),
            text("held on 7 rules, 4 outside its world")
        );
        let outside = [
            "no-volume-created",
            "standby-again",
            "origin-load",
            "no-origin-before-hit",
        ];
        assert_eq!(results(&record, "outside"), names(&outside));
        update(
            ev.package(),
            &[(
                "outside",
                outside_of(&[("provider", "it runs no provider")]),
            )],
        );
        ev.put("origin.jsonl", original("origin.jsonl"));
        ev.put("blockers.jsonl", Value::Array(Vec::new()));
        let record = judging.assert_pair(&ev, "COMPLETED", "HELD");
        assert_eq!(
            *field(&record, "result"),
            text("held on 10 rules, 1 outside its world")
        );
        update(ev.package(), &[("outside", outside_of(&[]))]);
        ev.put("provider.jsonl", original("provider.jsonl"));
        let record = judging.assert_pair(&ev, "COMPLETED", "HELD");
        assert_eq!(
            (
                field(&record, "mode").clone(),
                field(&record, "result").clone()
            ),
            (
                text("simulation"),
                text("held on 11 rules, 0 outside its world")
            )
        );
        let takeover_control = control("takeover");
        judging.assert_disproven(
            &planted(&[&simulation, &takeover_control]),
            &["takeover"],
            "COMPLETED",
        );
        let mut named = Fixture::held();
        simulation(&mut named);
        let outside = field_mut(named.package(), "outside");
        update(
            outside,
            &[("origin", text("le monde simul\u{e9} n'a pas d'origine"))],
        );
        let (_, record) = judging.record(&named);
        let written = crate::gameday::encode(&record).expect("the record encodes");
        let word = "simul\u{e9}".as_bytes();
        assert!(written.windows(word.len()).any(|at| at == word));
    }
}

#[test]
fn the_judge_takes_the_zone_the_coverage_and_the_revision_as_their_writers_declare_them() {
    let without_s5 = |ev: &mut Fixture| {
        list_mut(field_mut(ev.package(), "shards")).retain(|s| *s != text("s5"));
        ev.drop_file("records/s5.jsonl");
        let Value::Object(shards) = field_mut(ev.roles(), "shards") else {
            panic!("shards")
        };
        shards.remove("s5").expect("s5 has a role");
        for rel in ["blockers.jsonl", "records/receipts.jsonl"] {
            ev.rows(rel).retain(|r| *field(r, "shard") != text("s5"));
        }
        for row in ev.rows("activations.jsonl") {
            list_mut(field_mut(row, "activations")).retain(|a| *field(a, "shard") != text("s5"));
        }
    };
    let no_provider_rows = |ev: &mut Fixture| ev.put("provider.jsonl", Value::Array(Vec::new()));
    let relabeled = |ev: &mut Fixture| {
        let revision = "f".repeat(40);
        update(
            ev.package(),
            &[("revision", text(&revision)), ("date", text("2026-12-31"))],
        );
    };
    for judging in Judging::both() {
        judging.assert_pair(&planted(&[&without_s5]), "COMPLETED", "HELD");
        let created = control("no-volume-created");
        judging.assert_disproven(&planted(&[&created]), &["no-volume-created"], "COMPLETED");
        judging.assert_pair(
            &planted(&[&created, &no_provider_rows]),
            "COMPLETED",
            "HELD",
        );
        let (_, held_record) = judging.record(&Fixture::held());
        let record = judging.assert_pair(&planted(&[&relabeled]), "COMPLETED", "HELD");
        let labels = (
            field(&record, "revision").clone(),
            field(&record, "date").clone(),
        );
        assert_eq!(labels, (text(&"f".repeat(40)), text("2026-12-31")));
        assert_ne!(
            field(&record, "package_sha256"),
            field(&held_record, "package_sha256")
        );
    }
}

fn short_run(ev: &mut Fixture) {
    update(field_mut(ev.package(), "run"), &[("end", int(190))]);
    ev.records("s4")
        .retain(|v| !crate::python::equal(field(v, "time"), &int(180)));
}

fn origin_rows(rows: Vec<(f64, String)>) -> impl Fn(&mut Fixture) {
    let mut rows = rows;
    rows.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let rows: Vec<Value> = rows
        .into_iter()
        .map(|(at, key)| {
            let mut row = Object::new();
            row.insert("time", Value::Float(at));
            row.insert("key", text(&key));
            Value::Object(row)
        })
        .collect();
    move |ev: &mut Fixture| ev.put("origin.jsonl", Value::Array(rows.clone()))
}

fn shown_float(at: f64) -> String {
    crate::python::repr_float(at)
}

#[test]
fn an_unmet_reach_reads_witness_keys_of_shards_the_target_lost_and_the_guardrails_it_can_show() {
    let lost = |ev: &mut Fixture| {
        for s in ["s2", "s3"] {
            ev.role(s, &[("owner", text("h2")), ("standby", text("h3"))]);
        }
        let theirs = |a: &Value| [text("s2"), text("s3")].contains(field(a, "shard"));
        let moved: Vec<Value> = ev
            .activations("h1")
            .iter()
            .filter(|a| theirs(a))
            .cloned()
            .collect();
        ev.activations("h1").retain(|a| !moved.contains(a));
        ev.activations("h2").extend(moved);
    };
    for judging in Judging::both() {
        judging.assert_pair(&planted(&[&lost]), "FAILED_TO_INJECT", "INCONCLUSIVE");
        judging.assert_disproven(
            &planted(&[&lost, &two_activating_hosts]),
            &["one-owner-per-tenure"],
            "HALTED",
        );
        judging.assert_disproven(
            &planted(&[&stands_by_for_none, &history_from_takeover]),
            &["one-owner-per-tenure"],
            "HALTED",
        );
        let flooded = flood(190.0, 100, "flood");
        let cases: [(&str, Plant<'_>, &str, &str); 2] = [
            (
                "standby-again",
                &no_enrolled_standby,
                "drain",
                "s1 names no enrolled standby",
            ),
            ("origin-load", &flooded, "origin", "holds"),
        ];
        for (rule, plant, guardrail, words) in cases {
            let record = judging.assert_pair(
                &planted(&[&stands_by_for_none, plant]),
                "FAILED_TO_INJECT",
                "INCONCLUSIVE",
            );
            let named = rule_of(&record, rule);
            let seen = (
                field(named, "result").clone(),
                field(named, "guardrail").clone(),
                field(named, "past_stop_condition").clone(),
            );
            assert_eq!(
                seen,
                (
                    text("unobserved"),
                    text(guard(guardrail)),
                    Value::Bool(true)
                ),
                "{rule}"
            );
            let Value::Array(detail) = field(named, "detail") else {
                panic!("detail")
            };
            assert!(
                detail[1..]
                    .iter()
                    .any(|d| str_of(d).to_string().contains(words)),
                "{rule}: {detail:?}"
            );
        }
    }
}

#[test]
fn the_drain_counts_nothing_at_or_after_the_run_windows_end() {
    let enrolled = |at: i64| {
        move |ev: &mut Fixture| {
            let row = copied(ev, "s4", 0, &[("time", int(at)), ("standby", text("h3"))]);
            ev.records("s4").push(row);
        }
    };
    let blocker = |at: i64| {
        move |ev: &mut Fixture| {
            let row = value(&format!(
                r#"{{"shard": "s4", "time": {at}, "name": "no host has room"}}"#
            ));
            ev.rows("blockers.jsonl").push(row);
        }
    };
    for judging in Judging::both() {
        for name in ["enrollment", "blocker"] {
            let at = |when: i64| -> Box<dyn Fn(&mut Fixture)> {
                if name == "enrollment" {
                    Box::new(enrolled(when))
                } else {
                    Box::new(blocker(when))
                }
            };
            let record = judging.assert_pair(
                &planted(&[&short_run, &*at(190)]),
                "COMPLETED",
                "INCONCLUSIVE",
            );
            assert_eq!(
                results(&record, "unobserved"),
                names(&["standby-again"]),
                "{name}"
            );
            assert_eq!(
                *field(rule_of(&record, "standby-again"), "guardrail"),
                Value::Null,
                "{name}"
            );
            judging.assert_pair(&planted(&[&short_run, &*at(189)]), "COMPLETED", "HELD");
        }
    }
}

#[test]
fn an_owned_shard_never_taken_over_starts_no_drain() {
    let kept = |ev: &mut Fixture| {
        ev.records("s1").truncate(1);
        ev.activations("h2")
            .retain(|a| *field(a, "shard") != text("s1"));
    };
    let taken_over_at_the_window_end = |ev: &mut Fixture| {
        let later = copied(ev, "s1", 1, &[("time", int(400))]);
        let rows = ev.records("s1");
        rows.truncate(1);
        rows.push(later);
        let made = ev.activations("h2");
        let s1 = made
            .iter_mut()
            .find(|a| *field(a, "shard") == text("s1"))
            .expect("s1");
        update(s1, &[("time", int(400))]);
    };
    let plants: [(&str, Plant<'_>); 2] = [
        ("kept", &kept),
        (
            "taken_over_at_the_window_end",
            &taken_over_at_the_window_end,
        ),
    ];
    for judging in Judging::both() {
        for (name, plant) in plants {
            let record = judging.assert_disproven(
                &planted(&[plant]),
                &["takeover", "witness-first-hit"],
                "COMPLETED",
            );
            let named = rule_of(&record, "standby-again");
            let seen = (
                field(named, "result").clone(),
                field(named, "guardrail").clone(),
                field(named, "past_stop_condition").clone(),
            );
            assert_eq!(
                seen,
                (text("unobserved"), Value::Null, Value::Bool(false)),
                "{name}"
            );
            let detail = value(
                r#"["owned shard s1 has no takeover write in the run window, so its drain does not start"]"#,
            );
            assert_eq!(*field(named, "detail"), detail, "{name}");
        }
    }
}

#[test]
fn origin_load_grades_the_requests_from_the_stop_on_exactly() {
    let early_burst = |ev: &mut Fixture| {
        let rows = ev.rows("origin.jsonl");
        for i in 0..160_u32 {
            let mut row = Object::new();
            row.insert("time", Value::Float(100.0 + f64::from(i) / 16.0));
            row.insert("key", text(&format!("img/early-{i}")));
            rows.push(Value::Object(row));
        }
        rows.sort_by_key(crate::gameday::order::time);
    };
    for judging in Judging::both() {
        let record = judging.assert_pair(&planted(&[&early_burst]), "COMPLETED", "HELD");
        assert_eq!(
            *field(rule_of(&record, "origin-load"), "guardrail"),
            Value::Null
        );
        let base: Vec<(f64, String)> = (0..120_u32)
            .map(|i| (f64::from(i) * 0.8, format!("img/base-{i}")))
            .collect();
        let bound = real(&judging.bound("origin-load"));
        let allowed = ((bound + 1.2) * 30.0 + 0.5) as u32;
        for (n, holds) in [(allowed - 1, true), (allowed, true), (allowed + 1, false)] {
            let mut rows = base.clone();
            rows.extend((0..n).map(|i| (190.0 + f64::from(i) * 0.25, format!("img/run-{i}"))));
            let plant = origin_rows(rows);
            if holds {
                judging.assert_pair(&planted(&[&plant]), "COMPLETED", "HELD");
            } else {
                judging.assert_disproven(&planted(&[&plant]), &["origin-load"], "COMPLETED");
            }
        }
        let tenths = |times: &[f64]| {
            let mut rows: Vec<(f64, String)> = (0..1200_u32)
                .map(|i| (f64::from(i) / 12.0, format!("img/base-{i}")))
                .collect();
            rows.extend(
                times
                    .iter()
                    .map(|t| (*t, format!("img/edge-{}", shown_float(*t)))),
            );
            let plant = origin_rows(rows);
            move |ev: &mut Fixture| {
                update(ev.package(), &[("interval", Value::Float(0.1))]);
                plant(ev);
            }
        };
        let record = judging.assert_disproven(
            &planted(&[&tenths(&[165.1, 165.15])]),
            &["origin-load"],
            "COMPLETED",
        );
        let detail = value(
            r#"["[165.1, 165.2) holds 2 origin requests in 0.1 s against the baseline's 1200 in 100 s"]"#,
        );
        assert_eq!(*field(rule_of(&record, "origin-load"), "detail"), detail);
        judging.assert_pair(&planted(&[&tenths(&[165.05, 165.1])]), "COMPLETED", "HELD");
    }
}

#[test]
fn a_contradiction_outranks_an_unobserved_cause_inside_one_rule() {
    let h3_activates = |ev: &mut Fixture| {
        ev.activations("h3").push(value(
            r#"{"shard": "s1", "generation": 7, "attempt": 4, "time": 126}"#,
        ));
    };
    let k2_on_h2 = |ev: &mut Fixture| {
        let rows = ev.rows("witness.jsonl");
        let hit = rows
            .iter_mut()
            .find(|r| *field(r, "key") == text("img/k2") && *field(r, "outcome") == text("hit"))
            .expect("the hit of img/k2");
        update(hit, &[("host", text("h2"))]);
    };
    let never = |ev: &mut Fixture| {
        ev.rows("witness.jsonl")
            .retain(|r| *field(r, "key") != text("img/k3"))
    };
    for judging in Judging::both() {
        let both: [(&str, Vec<Plant<'_>>); 2] = [
            ("COMPLETED", vec![&h3_activates, &no_activation_line]),
            (
                "HALTED",
                vec![&stands_by_for_none, &h3_activates, &no_activation_line],
            ),
        ];
        for (status, plants) in both {
            let record =
                judging.assert_disproven(&planted(&plants), &["one-owner-per-tenure"], status);
            let named = rule_of(&record, "one-owner-per-tenure");
            assert_eq!(
                *field(named, "guardrail"),
                text(guard("activation")),
                "{status}"
            );
        }
        let record = judging.assert_pair(&planted(&[&never, &k2_on_h2]), "COMPLETED", "DISPROVEN");
        assert_eq!(
            *field(rule_of(&record, "witness-first-hit"), "result"),
            text("disproven")
        );
    }
}
