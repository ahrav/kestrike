use std::cell::Cell;

use super::held_tests::{
    UNGRADED, drop_rel, kept, read_at, requested_by, stands_by_for_none, whole,
};
use super::{RULES, Rule, Span, Unmet, judged_by, package_digest, parse_input};
use crate::gameday::facts::{Facts, Observed, RuleResult, found_or_held};
use crate::gameday::judge::Evaluator;
use crate::gameday::test_support::{
    Edit, Fixture, Judging, Plant, aborted, at, catalog, clock_error, collected, control, controls,
    detail, edits, entry, field, field_mut, flood, gd2, guardrail, int, names, object, origin_rows,
    planted, profiles, receipt, replaced, restored, results, simulation, text, unenrolled, update,
    value, witness_rows,
};
use crate::gameday::{FILE_LIMIT, FleetBounds, read_evidence};
use crate::json::{Object, Value, text_sorted};
use crate::paths::tests::Scratch;
use crate::python::{hexdigest, str_of};
use crate::text::Text;

fn named(record: &Value, rule: &str) -> (Value, Value, Value) {
    let entry = entry(record, rule);
    (
        field(entry, "result").clone(),
        field(entry, "guardrail").clone(),
        field(entry, "past_stop_condition").clone(),
    )
}

fn parsed(data: &[u8]) -> Result<Value, String> {
    parse_input(data, "the catalog").map_err(|refusal| refusal.message().to_string())
}

#[test]
fn the_reader_takes_unique_json_and_names_what_it_refuses() {
    let read =
        parsed(br#"{"a": [1, 2.5, null, NaN], "b": {"c": "\u00e9"}}"#).expect("the text reads");
    assert_eq!(
        text_sorted(&read),
        r#"{"a":[1,2.5,null,NaN],"b":{"c":"\u00e9"}}"#
    );
    assert_eq!(
        parsed(br#"{"a": 1, "a": 2}"#),
        Err("the catalog repeats an object key".to_owned())
    );
    assert_eq!(
        parsed(br#"[{"a": 1, "a": 2}, "#),
        Err("the catalog repeats an object key".to_owned())
    );
    let refused = [
        &br#"{"a": "#[..],
        b"\xff",
        b"\xef\xbb\xbf{}",
        b"\xff\xfe{\x00}\x00",
        b"\"\xed\xa0\x80\"",
    ];
    for data in refused {
        let refusal = parsed(data).expect_err("the bytes are refused");
        assert!(
            refusal.starts_with("the catalog is not JSON: "),
            "{data:?}: {refusal}"
        );
        assert!(
            refusal.len() > "the catalog is not JSON: ".len(),
            "{refusal}"
        );
    }
}

fn made_entry(changes: &[(&str, Value)]) -> Object {
    let mut entry = value(
        r#"{"id": "GD-X", "hypothesis": [{"clause": "a", "bound": "x"}, {"clause": "b", "bound": null}, {"clause": "c", "bound": "x"}], "injection": {"profile": "p"}, "judge": "someone", "z\u00e9": [1.5, 2]}"#,
    );
    update(&mut entry, changes);
    object(&entry).clone()
}

fn made_budgets() -> Object {
    object(&value(
        r#"{"x": {"value": 3, "note": "n"}, "y": {"value": null}}"#,
    ))
    .clone()
}

fn made_profiles(changes: &[(&str, Value)]) -> Value {
    let mut fis = value(
        r#"{"profiles": {"p": {"action": "a", "n": 1}}, "eligible_types": {"a": ["gp3"]}, "production_timeout_io_us": 30, "bounds": {"k": 1}}"#,
    );
    update(&mut fis, changes);
    fis
}

fn digest_of(entry: &Object, budgets: &Object, fis: &Value) -> Result<String, String> {
    package_digest(entry, &text("rule"), budgets, fis).map_err(|gap| gap.to_string())
}

#[test]
fn the_digest_of_a_made_catalog_is_the_scripts() {
    let (entry, budgets, fis) = (made_entry(&[]), made_budgets(), made_profiles(&[]));
    let made = "b78e2f76f820b76c0edd5ac104d7e2ae7bc1b1385d91f66a725a55e324cdf1af";
    assert_eq!(digest_of(&entry, &budgets, &fis).as_deref(), Ok(made));
    let falsy = [
        (
            "null",
            "9bf4ad686ab202dbb698d0db09a138aa8f2062486d6547ff80b7366b53040df6",
        ),
        (
            "{}",
            "71660a0c1f8ceaf3c539e966ce35fc6d50ff2f41230afaf5369d01390b17adcf",
        ),
        (
            "[]",
            "03f4e6ea6977fafa26b12e34ce71732b17724b9c9904ac050a3c2bd753ef84ac",
        ),
        (
            "0",
            "bdf2569cd1fcabd2c6b256279ef5b8776cc2fdc5a117cda839963932708ec42d",
        ),
        (
            r#""""#,
            "3393b8bd1091c056229dcaa03e33a38bf4e42d5f380217e06e34413b007add39",
        ),
        (
            "false",
            "92e75b483ae7d7608234688cf8c9378a7761f6e6a88269b4850f8e4800e733c9",
        ),
        (
            "0.0",
            "a8b8016af59efc0dbe3614dcdd84e80214c9144521ed0ad7156c68a7ca058591",
        ),
    ];
    for (row, digest) in falsy {
        let fis = made_profiles(&[("profiles", value(&format!(r#"{{"p": {row}}}"#)))]);
        assert_eq!(
            digest_of(&entry, &budgets, &fis).as_deref(),
            Ok(digest),
            "{row}"
        );
    }
    let rows = [
        (
            "absent",
            made_profiles(&[("profiles", value("{}"))]),
            "9bf4ad686ab202dbb698d0db09a138aa8f2062486d6547ff80b7366b53040df6",
        ),
        (
            "no eligible type",
            made_profiles(&[("eligible_types", value("{}"))]),
            "c634e5c00b1d8a418d6487782c5f3a4f852316473b7b0e29abab78058a58baf2",
        ),
    ];
    for (name, fis, digest) in rows {
        assert_eq!(
            digest_of(&entry, &budgets, &fis).as_deref(),
            Ok(digest),
            "{name}"
        );
    }
    let mut bare = made_profiles(&[]);
    let Value::Object(members) = &mut bare else {
        panic!("an object")
    };
    members.remove("production_timeout_io_us");
    members.remove("bounds");
    let fields = "ee9dbdff70b384bbebe7d476d75aef4738f4d7de562c979f7ad8dc56f72bf555";
    assert_eq!(digest_of(&entry, &budgets, &bare).as_deref(), Ok(fields));
    let numbered = made_entry(&[("injection", value(r#"{"profile": 5}"#))]);
    let number = "8945e4a358a69e5ad7ac17e9c4feea2d74df58048335a4f11155999cf40cd5ae";
    assert_eq!(digest_of(&numbered, &budgets, &fis).as_deref(), Ok(number));
    let judged_by_another = made_entry(&[("judge", text("another"))]);
    assert_eq!(
        digest_of(&judged_by_another, &budgets, &fis).as_deref(),
        Ok(made)
    );
    let other_id = made_entry(&[("id", text("GD-Y"))]);
    assert_ne!(digest_of(&other_id, &budgets, &fis).as_deref(), Ok(made));
}

#[test]
fn the_digest_of_the_committed_catalog_reads_its_entry_rule_budgets_and_null_profile() {
    let (mut catalog, fis) = (catalog(), profiles());
    let budgets = object(field(&catalog, "budgets")).clone();
    let run_rule = field(&catalog, "run_rule").clone();
    let entry = object(gd2(&mut catalog)).clone();
    assert_eq!(
        *field(field(&Value::Object(entry.clone()), "injection"), "profile"),
        Value::Null
    );
    let mut kept = Object::new();
    for (key, member) in entry.iter().filter(|(key, _)| *key != "judge") {
        kept.insert(key.clone(), member.clone());
    }
    let mut used = Object::new();
    for bound in ["origin-load", "re-enrollment-drain"] {
        used.insert(bound, budgets.get(bound).expect("a budget").clone());
    }
    let mut document = Object::new();
    document.insert("entry", Value::Object(kept));
    document.insert("run_rule", run_rule.clone());
    document.insert("budgets", Value::Object(used));
    document.insert("profile", Value::Null);
    let expected = hexdigest(text_sorted(&Value::Object(document)).as_bytes());
    let digest = package_digest(&entry, &run_rule, &budgets, &fis).expect("the digest reads");
    assert_eq!(digest, expected);
    let mut judged = entry.clone();
    judged.insert("judge", text("another judge"));
    assert_eq!(
        package_digest(&judged, &run_rule, &budgets, &fis).as_deref(),
        Ok(digest.as_str())
    );
    let mut moved = entry.clone();
    moved.insert("runbooks", value(r#"["host-loss"]"#));
    assert_ne!(
        package_digest(&moved, &run_rule, &budgets, &fis).as_deref(),
        Ok(digest.as_str())
    );
}

#[test]
fn each_lookup_the_digest_reads_refuses_a_missing_member_or_another_type() {
    let (budgets, fis) = (made_budgets(), made_profiles(&[]));
    let entry = made_entry(&[]);
    let without = |key: &str| {
        let mut entry = entry.clone();
        entry.remove(key).expect("the member stands");
        entry
    };
    let entries = [
        ("no hypothesis", without("hypothesis")),
        ("a number of clauses", made_entry(&[("hypothesis", int(3))])),
        (
            "a text of clauses",
            made_entry(&[("hypothesis", text("ab"))]),
        ),
        (
            "a list as a clause",
            made_entry(&[("hypothesis", value("[[1]]"))]),
        ),
        (
            "a clause with no bound",
            made_entry(&[("hypothesis", value(r#"[{"clause": "a"}]"#))]),
        ),
        (
            "a number as a bound",
            made_entry(&[("hypothesis", value(r#"[{"bound": 1}]"#))]),
        ),
        (
            "a list as a bound",
            made_entry(&[("hypothesis", value(r#"[{"bound": [1]}]"#))]),
        ),
        ("no injection", without("injection")),
        (
            "a text as the injection",
            made_entry(&[("injection", text("p"))]),
        ),
        ("no profile", made_entry(&[("injection", value("{}"))])),
        (
            "a list as the profile",
            made_entry(&[("injection", value(r#"{"profile": []}"#))]),
        ),
    ];
    for (name, entry) in &entries {
        assert!(digest_of(entry, &budgets, &fis).is_err(), "{name}");
    }
    let mut no_eligible = fis.clone();
    let Value::Object(members) = &mut no_eligible else {
        panic!("an object")
    };
    members.remove("eligible_types");
    let profile_sets = [
        ("a list of profiles", value("[]")),
        ("no profiles", value("{}")),
        (
            "a list as the table",
            made_profiles(&[("profiles", value("[]"))]),
        ),
        (
            "a list as the row",
            made_profiles(&[("profiles", value(r#"{"p": [1]}"#))]),
        ),
        (
            "a row with no action",
            made_profiles(&[("profiles", value(r#"{"p": {"n": 1}}"#))]),
        ),
        ("no eligible types", no_eligible),
        (
            "a list of eligible types",
            made_profiles(&[("eligible_types", value("[]"))]),
        ),
        (
            "a list as the action",
            made_profiles(&[("profiles", value(r#"{"p": {"action": []}}"#))]),
        ),
    ];
    for (name, fis) in &profile_sets {
        assert!(digest_of(&entry, &budgets, fis).is_err(), "{name}");
    }
    let short = object(&value(r#"{"y": 1}"#)).clone();
    assert!(
        digest_of(&entry, &short, &fis).is_err(),
        "a bound with no budget"
    );
    for empty in [value("{}"), text("")] {
        let entry = made_entry(&[("hypothesis", empty)]);
        assert!(
            digest_of(&entry, &Object::new(), &fis).is_ok(),
            "an empty hypothesis names no bound"
        );
    }
}

thread_local! {
    static CALLS: Cell<usize> = const { Cell::new(0) };
}

fn counted(_: &Observed<'_>, _: &Facts) -> RuleResult {
    CALLS.with(|calls| calls.set(calls.get() + 1));
    found_or_held(
        vec![Text::from("a finding of the stand-in")],
        Text::from("held"),
        true,
        Vec::new(),
    )
}

fn calls_of(judging: &Judging, rules: &[Rule], fixture: &Fixture) -> (usize, Value) {
    CALLS.with(|calls| calls.set(0));
    let (_, record) = judging.record_by(rules, fixture);
    (CALLS.with(Cell::get), record)
}

fn with_takeover(unmet: Unmet) -> Vec<Rule> {
    let mut rules = RULES.to_vec();
    let takeover = rules
        .iter_mut()
        .find(|rule| rule.name == "takeover")
        .expect("the table holds takeover");
    *takeover = Rule {
        unmet,
        guardrail: Some(3),
        ..takeover.graded_by(Evaluator::new(counted, Span::Run))
    };
    rules
}

const UNMET: &str = "the reach oracle is unmet, so the phase grades none of its clauses";

#[test]
fn under_an_unmet_reach_an_evaluator_runs_only_as_its_row_says() {
    let judging = &Judging::blocked_alone();
    let unmet = planted(&[&stands_by_for_none]);
    let (calls, record) = calls_of(judging, &with_takeover(Unmet::Never), &unmet);
    assert_eq!(calls, 0);
    assert_eq!(detail(&record, "takeover"), [UNMET]);
    assert_eq!(
        named(&record, "takeover"),
        (text("unobserved"), Value::Null, Value::Bool(false))
    );
    let (calls, record) = calls_of(judging, &with_takeover(Unmet::Any), &unmet);
    assert_eq!(calls, 1);
    assert_eq!(
        detail(&record, "takeover"),
        [UNMET, "a finding of the stand-in"]
    );
    let roleless = "a takeover of a shard with no role on the stopped host";
    assert_eq!(
        named(&record, "takeover"),
        (text("unobserved"), text(roleless), Value::Bool(true))
    );
    let (calls, _) = calls_of(judging, &with_takeover(Unmet::Shown), &unmet);
    assert_eq!(
        calls, 1,
        "the stop is shown under a reach unmet before the stop"
    );
    let unshown = |ev: &mut Fixture| ev.drop_file("injection/stopped.json");
    let fixture = planted(&[&stands_by_for_none, &unshown]);
    let (calls, record) = calls_of(judging, &with_takeover(Unmet::Shown), &fixture);
    assert_eq!(calls, 0);
    assert_eq!(detail(&record, "takeover"), [UNMET]);
    let mismatched = planted(&[&stands_by_for_none, &requested_by("another-role")]);
    let (calls, record) = calls_of(judging, &with_takeover(Unmet::Shown), &mismatched);
    assert_eq!(
        calls, 0,
        "a stopped report whose request names another identity shows no stop"
    );
    assert_eq!(detail(&record, "takeover"), [UNMET]);
    let (calls, _) = calls_of(judging, &with_takeover(Unmet::Any), &planted(&[&unshown]));
    assert_eq!(calls, 1);
    let (calls, record) = calls_of(judging, &with_takeover(Unmet::Never), &Fixture::held());
    assert_eq!(calls, 1, "a met reach runs every evaluator");
    assert_eq!(detail(&record, "takeover"), ["a finding of the stand-in"]);
    let origin = planted(&[&stands_by_for_none]);
    let (_, record) = judging.record(&origin);
    assert_eq!(detail(&record, "origin-load"), [UNMET]);
    assert_eq!(
        named(&record, "origin-load"),
        (text("unobserved"), Value::Null, Value::Bool(false))
    );
}

fn counted_held(_: &Observed<'_>, _: &Facts) -> RuleResult {
    CALLS.with(|calls| calls.set(calls.get() + 1));
    found_or_held(Vec::new(), Text::from("held"), false, Vec::new())
}

#[test]
fn under_an_unmet_reach_the_table_runs_no_evaluator_of_takeover_or_the_witness_rules() {
    let judging = &Judging::blocked_alone();
    let unmet = planted(&[&stands_by_for_none]);
    let skipped = ["takeover", "witness-first-hit", "no-origin-before-hit"];
    for at in 0..RULES.len() {
        let mut rules = RULES.to_vec();
        let span = rules[at].evaluator.span;
        rules[at] = rules[at].graded_by(Evaluator::new(counted_held, span));
        let name = rules[at].name;
        let (calls, record) = calls_of(judging, &rules, &unmet);
        let expected = usize::from(!skipped.contains(&name));
        assert_eq!(
            calls, expected,
            "{name} under an unmet reach with a shown stop"
        );
        assert_eq!(field(&record, "verdict"), &text("INCONCLUSIVE"), "{name}");
        let (calls, _) = calls_of(judging, &rules, &Fixture::held());
        assert_eq!(calls, 1, "{name} under a met reach");
    }
}

fn second_stopped(instance: &'static str) -> impl Fn(&mut Fixture) {
    move |ev: &mut Fixture| {
        update(
            ev.file("injection/stopped.json"),
            &[("instance", text(instance))],
        )
    }
}

#[test]
fn evidence_with_no_stopped_report_of_the_target_judges_to_a_record() {
    let no_report = |ev: &mut Fixture| ev.drop_file("injection/stopped.json");
    let another = second_stopped("i-h2");
    let flooded = flood(190.0, 100, "flood");
    let rows: [(&str, Plant<'_>); 2] = [
        ("no stopped report", &no_report),
        ("a report of another instance", &another),
    ];
    for judging in Judging::both() {
        for (name, plant) in rows {
            for extra in [&unenrolled as Plant<'_>, &flooded] {
                let record = judging.assert_pair(
                    &planted(&[plant, extra]),
                    "FAILED_TO_INJECT",
                    "INCONCLUSIVE",
                );
                let report = "injection/stopped.json shows no report of instance i-h1 stopped";
                let Value::Array(unmet) = field(field(&record, "reach"), "detail") else {
                    panic!("detail")
                };
                assert!(unmet.contains(&text(report)), "{name}");
                for rule in ["standby-again", "no-origin-before-hit", "witness-first-hit"] {
                    assert_eq!(detail(&record, rule), [UNMET], "{name} {rule}");
                    assert_eq!(
                        named(&record, rule),
                        (text("unobserved"), Value::Null, Value::Bool(false))
                    );
                }
            }
            let record = judging.assert_pair(
                &planted(&[plant, &flooded]),
                "FAILED_TO_INJECT",
                "INCONCLUSIVE",
            );
            let origin =
                "the zone's origin request rate above its baseline past the origin-load budget";
            assert_eq!(
                named(&record, "origin-load"),
                (text("unobserved"), text(origin), Value::Bool(true)),
                "{name}"
            );
            assert!(
                detail(&record, "origin-load")[1].starts_with("[190, 220) holds"),
                "{name}"
            );
        }
        let shown = planted(&[&stands_by_for_none, &unenrolled]);
        let record = judging.assert_pair(&shown, "FAILED_TO_INJECT", "INCONCLUSIVE");
        let drain = "a shard without a standby or a named blocker past the re-enrollment drain";
        assert_eq!(
            named(&record, "standby-again"),
            (text("unobserved"), text(drain), Value::Bool(true))
        );
        let unshown = planted(&[&stands_by_for_none, &unenrolled, &no_report]);
        let record = judging.assert_pair(&unshown, "FAILED_TO_INJECT", "INCONCLUSIVE");
        assert_eq!(detail(&record, "standby-again"), [UNMET]);
        assert_eq!(
            named(&record, "standby-again"),
            (text("unobserved"), Value::Null, Value::Bool(false))
        );
    }
}

fn span(rel: &'static str, key: &'static str, at: i64) -> impl Fn(&mut Fixture) {
    move |ev: &mut Fixture| update(field_mut(ev.file("coverage.json"), rel), &[(key, int(at))])
}

const RECORDS_READERS: [&str; 7] = [
    "takeover",
    "others-keep-owner",
    "no-generation-change",
    "one-owner-per-tenure",
    "standby-again",
    "witness-first-hit",
    "changes-hands-once",
];

#[test]
fn a_collection_that_starts_late_leaves_each_rule_that_reads_it_unobserved() {
    for judging in Judging::both() {
        let record = judging.assert_pair(
            &planted(&[&span("records/s1.jsonl", "from", 104)]),
            "COMPLETED",
            "INCONCLUSIVE",
        );
        assert_eq!(results(&record, "unobserved"), names(&RECORDS_READERS));
        let late = "the collection of records/s1.jsonl spans [104, 400], short of [100, 400)";
        assert_eq!(detail(&record, "takeover"), [late]);
        let throughout = "the collection of records/s1.jsonl spans [104, 400], short of [0, 400)";
        assert_eq!(detail(&record, "one-owner-per-tenure"), [throughout]);
        let from_run = planted(&[&span("records/s1.jsonl", "from", 100)]);
        let record = judging.assert_pair(&from_run, "COMPLETED", "INCONCLUSIVE");
        assert_eq!(
            results(&record, "unobserved"),
            names(&["one-owner-per-tenure"])
        );
        let record = judging.assert_pair(
            &planted(&[&span("records/s1.jsonl", "from", 0)]),
            "COMPLETED",
            "HELD",
        );
        assert_eq!(results(&record, "held").len(), 11);
    }
}

#[test]
fn the_span_a_collection_must_cover_travels_with_the_evaluator() {
    let rows = [
        (
            "one-owner-per-tenure",
            "activations.jsonl",
            "[50, 400], short of [0, 400)",
        ),
        (
            "origin-load",
            "origin.jsonl",
            "[50, 400], short of [0, 400)",
        ),
    ];
    for judging in Judging::both() {
        for (rule, rel, words) in rows {
            let late = planted(&[&span(rel, "from", 50)]);
            let record = judging.assert_pair(&late, "COMPLETED", "INCONCLUSIVE");
            assert_eq!(results(&record, "unobserved"), names(&[rule]), "{rule}");
            assert_eq!(
                detail(&record, rule),
                [format!("the collection of {rel} spans {words}")]
            );
            let (_, stood_in) = judging.record_by(&replaced(rule), &late);
            assert_eq!(
                *field(&stood_in, "verdict"),
                text("HELD"),
                "{rule} under a stand-in graded from the run"
            );
            assert_eq!(detail(&stood_in, rule), ["stands in for the rule"]);
        }
    }
}

#[test]
fn a_restoration_that_ends_observation_is_a_gap_of_each_rule_whose_window_cannot_close() {
    for judging in Judging::both() {
        let record = judging.assert_pair(
            &planted(&[&restored(int(300))]),
            "COMPLETED",
            "INCONCLUSIVE",
        );
        let closes = ["standby-again", "witness-first-hit", "no-origin-before-hit"];
        for rule in RULES.iter().map(|rule| rule.name) {
            if closes.contains(&rule) {
                assert_eq!(
                    field(field(field(&record, "rules"), rule), "result"),
                    &text("held"),
                    "{rule}"
                );
            } else {
                assert_eq!(
                    detail(&record, rule),
                    ["observation ends on the restoration at 300"],
                    "{rule}"
                );
            }
        }
        judging.assert_pair(&planted(&[&restored(int(400))]), "COMPLETED", "HELD");
        let volume = control("takeover");
        let record = judging.assert_disproven(
            &planted(&[&restored(int(300)), &volume]),
            &["takeover"],
            "COMPLETED",
        );
        assert!(
            detail(&record, "takeover")[0]
                .starts_with("s1 names generation 7 and volume vol-s1-replaced")
        );
    }
}

fn origin_row(at: i64, key: &'static str) -> impl Fn(&mut Fixture) {
    move |ev: &mut Fixture| {
        let mut row = Object::new();
        row.insert("time", int(at));
        row.insert("key", text(key));
        let rows = ev.rows("origin.jsonl");
        rows.push(Value::Object(row));
        rows.sort_by_key(crate::gameday::order::time);
    }
}

fn unowned_activation(at: i64) -> impl Fn(&mut Fixture) {
    move |ev: &mut Fixture| {
        let made = value(&format!(
            r#"{{"shard": "s1", "generation": 7, "attempt": 6, "time": {at}}}"#
        ));
        ev.activations("h4").push(made);
    }
}

fn gap(rel: &str, to: i64) -> String {
    format!("the collection of {rel} spans [0, {to}], short of [100, 400)")
}

fn early() -> Vec<Judgment> {
    let never_k3 = witness_rows("img/k3", &[("h2", int(142), "miss")]);
    let late_k1 = witness_rows("img/k1", &[("h2", int(300), "hit")]);
    vec![
        judgment(
            "a drain that ends before a short blocker collection",
            &[&unenrolled, &span("blockers.jsonl", "to", 300)],
            COMPLETED_DISPROVEN,
            &["standby-again"],
            &[],
        ),
        judgment(
            "a drain that reaches the end of a short blocker collection",
            &[&unenrolled, &span("blockers.jsonl", "to", 200)],
            COMPLETED_INCONCLUSIVE,
            &[],
            &["standby-again"],
        ),
        judgment(
            "a first hit before the end of a short witness collection, with no takeover write",
            &[&kept, &span("witness.jsonl", "to", 300)],
            COMPLETED_DISPROVEN,
            &["takeover", "witness-first-hit"],
            &["standby-again", "no-origin-before-hit"],
        ),
        judgment(
            "a first hit at the end of a short witness collection, with no takeover write",
            &[&kept, &late_k1, &span("witness.jsonl", "to", 300)],
            COMPLETED_DISPROVEN,
            &["takeover", "no-origin-before-hit"],
            &["standby-again", "witness-first-hit"],
        ),
        judgment(
            "a first hit with no takeover write and a full witness collection",
            &[&kept, &late_k1],
            COMPLETED_DISPROVEN,
            &["takeover", "witness-first-hit", "no-origin-before-hit"],
            &["standby-again"],
        ),
        judgment(
            "a key never hit within a short witness collection",
            &[&never_k3, &span("witness.jsonl", "to", 300)],
            COMPLETED_INCONCLUSIVE,
            &[],
            &["witness-first-hit", "no-origin-before-hit"],
        ),
        judgment(
            "a key never hit within a full witness collection",
            &[&never_k3],
            COMPLETED_DISPROVEN,
            &["witness-first-hit"],
            &[],
        ),
        judgment(
            "an origin request of a key never hit, before the end of a short origin collection",
            &[
                &never_k3,
                &origin_row(200, "img/k3"),
                &span("origin.jsonl", "to", 300),
            ],
            COMPLETED_DISPROVEN,
            &["witness-first-hit", "no-origin-before-hit"],
            &["origin-load"],
        ),
        judgment(
            "an origin request of a key never hit, past the end of a short origin collection",
            &[
                &never_k3,
                &origin_row(350, "img/k3"),
                &span("origin.jsonl", "to", 300),
            ],
            COMPLETED_DISPROVEN,
            &["witness-first-hit"],
            &["origin-load", "no-origin-before-hit"],
        ),
        judgment(
            "an unowned activation before the end of a short activation collection",
            &[
                &unowned_activation(200),
                &span("activations.jsonl", "to", 300),
            ],
            COMPLETED_DISPROVEN,
            &["one-owner-per-tenure"],
            &[],
        ),
        judgment(
            "an unowned activation past the end of a short activation collection",
            &[
                &unowned_activation(350),
                &span("activations.jsonl", "to", 300),
            ],
            COMPLETED_INCONCLUSIVE,
            &[],
            &["one-owner-per-tenure"],
        ),
        judgment(
            "an unowned activation and a full activation collection",
            &[&unowned_activation(350)],
            COMPLETED_DISPROVEN,
            &["one-owner-per-tenure"],
            &[],
        ),
        judgment(
            "an owned shard never taken over beside a short records collection",
            &[&kept, &span("records/s2.jsonl", "to", 300)],
            COMPLETED_DISPROVEN,
            &["witness-first-hit"],
            &[
                "takeover",
                "others-keep-owner",
                "no-generation-change",
                "one-owner-per-tenure",
                "standby-again",
                "changes-hands-once",
            ],
        ),
    ]
}

#[test]
fn a_rule_that_reads_a_collection_ending_early_is_judged_to_that_end() {
    for judging in Judging::both() {
        let records = assert_judgments(&judging, &early());
        let reaching = "a drain that reaches the end of a short blocker collection";
        assert_eq!(
            detail(record_of(&records, reaching), "standby-again"),
            [gap("blockers.jsonl", 200)]
        );
        let past = "an unowned activation past the end of a short activation collection";
        assert_eq!(
            detail(record_of(&records, past), "one-owner-per-tenure"),
            [gap("activations.jsonl", 300).replace("[100,", "[0,")]
        );
        let drain = whole(&judging.bound("re-enrollment-drain"));
        let before = "a drain that ends before a short blocker collection";
        assert_eq!(
            detail(record_of(&records, before), "standby-again"),
            [format!(
                "s1 names no enrolled standby and no blocker in [125, {}]",
                125 + drain
            )]
        );
    }
}

fn refusal(fixture: &Fixture, catalog: &Value, fis: &Value) -> String {
    let evidence = fixture.load().expect("the fixture loads");
    crate::gameday::judge(&evidence, catalog, fis)
        .expect_err("the judge refuses")
        .to_string()
}

#[test]
fn the_judge_refuses_the_entry_first_then_the_reading_then_the_digest() {
    let (catalog, fis) = (crate::gameday::test_support::blocked_catalog(), profiles());
    let stale = |ev: &mut Fixture| {
        ev.apply(Edit::Keep(crate::gameday::test_support::Stale::Digest));
        update(ev.package(), &[("note", text("another synthetic fixture"))]);
    };
    let mut not_causal = catalog.clone();
    update(gd2(&mut not_causal), &[("mode", text("simulation"))]);
    let lacking = value("[]");
    let digest =
        "the catalog or the fault-injection profiles lack a field the package digest reads: ";
    let roles = "package.json differs from the digest in injection/roles.json";
    assert_eq!(
        refusal(&planted(&[&stale]), &not_causal, &lacking),
        "GD-2 is not a causal package"
    );
    assert_eq!(refusal(&planted(&[&stale]), &catalog, &lacking), roles);
    let refused = refusal(&Fixture::held(), &catalog, &lacking);
    assert!(
        refused.starts_with(digest) && refused.len() > digest.len(),
        "{refused}"
    );
    let disproven = planted(&[&control("takeover")]);
    assert!(refusal(&disproven, &catalog, &lacking).starts_with(digest));
    let evidence = Fixture::held().load().expect("the fixture loads");
    let mut rules = RULES.to_vec();
    let last = rules.len() - 1;
    rules[last] = rules[last].graded_by(Evaluator::new(counted, Span::Run));
    CALLS.with(|calls| calls.set(0));
    let refused = judged_by(&rules, &evidence, &catalog, &lacking)
        .expect_err("the digest refuses")
        .to_string();
    assert!(refused.starts_with(digest), "{refused}");
    assert_eq!(
        CALLS.with(Cell::get),
        1,
        "the last rule is graded before the digest refuses"
    );
    assert!(crate::gameday::judge(&evidence, &catalog, &fis).is_ok());
}

#[test]
fn the_support_helpers_change_what_their_names_say() {
    let judging = &Judging::blocked_alone();
    let mut ev = Fixture::held();
    simulation(&mut ev);
    assert_eq!(*field(ev.package(), "kind"), text("simulation"));
    assert_eq!(object(field(ev.package(), "outside")).len(), 3);
    for rel in ["origin.jsonl", "provider.jsonl", "blockers.jsonl"] {
        assert!(!ev.bytes().contains_key(&Text::from(rel)), "{rel}");
    }
    let mut ev = Fixture::held();
    let before = ev.rows("origin.jsonl").len();
    flood(190.0, 8, "edge")(&mut ev);
    let rows = ev.rows("origin.jsonl").clone();
    assert_eq!(rows.len(), before + 8);
    assert!(crate::gameday::ordered(&rows));
    assert!(rows.contains(&value(r#"{"time": 191.75, "key": "img/edge-7"}"#)));
    let mut ev = Fixture::held();
    witness_rows(
        "img/k3",
        &[("h3", int(150), "hit"), ("h2", int(145), "miss")],
    )(&mut ev);
    let k3: Vec<Value> = ev
        .rows("witness.jsonl")
        .iter()
        .filter(|r| *field(r, "key") == text("img/k3"))
        .cloned()
        .collect();
    let digest = "539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4";
    let expected = [
        r#"{"key": "img/k3", "host": "h2", "time": 145, "outcome": "miss", "sha256": null}"#
            .to_owned(),
        format!(
            r#"{{"key": "img/k3", "host": "h3", "time": 150, "outcome": "hit", "sha256": "{digest}"}}"#
        ),
    ];
    assert_eq!(k3, expected.map(|row| value(&row)));
    let mut ev = Fixture::held();
    receipt(int(300), "operator", "s4")(&mut ev);
    let last = ev.rows("records/receipts.jsonl").last().cloned();
    assert_eq!(
        last,
        Some(value(
            r#"{"time": 300, "shard": "s4", "principal": "operator"}"#
        ))
    );
    let mut ev = Fixture::held();
    aborted("guardrail", Some("any generation change"), 200)(&mut ev);
    let mark = value(
        r#"{"cause": "guardrail", "guardrail": "any generation change", "time": 200, "detail": null}"#,
    );
    assert_eq!(*ev.file("injection/abort.json"), mark);
    let reviewed = hexdigest(b"the operator's record of the abort steps");
    assert_eq!(
        *field(ev.file("injection/restoration.json"), "reviewed_sha256"),
        text(&reviewed)
    );
    let first = controls()
        .into_iter()
        .find(|c| c.rule == "origin-load")
        .expect("a control");
    assert_eq!(
        planted(&[&control("origin-load")]).bytes(),
        planted(&[&edits(first.edits)]).bytes()
    );
    let mut ev = Fixture::held();
    at(
        "s4",
        &[
            &[("time", int(120))],
            &[("time", int(130)), ("standby", text("h3"))],
        ],
        Some(180),
    )(&mut ev);
    let times: Vec<String> = ev
        .records("s4")
        .iter()
        .map(|v| str_of(field(v, "time")).to_string())
        .collect();
    assert_eq!(times, ["50", "120", "130", "180"]);
    assert_eq!(*field(&ev.records("s4")[2], "standby"), text("h3"));
    assert_eq!(*field(&ev.records("s4")[1], "standby"), text("h1"));
    let mut ev = Fixture::held();
    unenrolled(&mut ev);
    assert_eq!(*field(&ev.records("s1")[2], "standby"), Value::Null);
    let mut ev = Fixture::held();
    restored(int(390))(&mut ev);
    assert_eq!(
        *field(ev.file("injection/restoration.json"), "time"),
        int(390)
    );
    clock_error(int(15))(&mut ev);
    assert_eq!(*field(ev.package(), "clock_error_seconds"), int(15));
    let mut not_causal = judging.catalog.clone();
    update(gd2(&mut not_causal), &[("mode", text("simulation"))]);
    judging.assert_refused(
        &Fixture::held(),
        "is not a causal package",
        Some(&not_causal),
    );
    let held_record = std::panic::catch_unwind(|| {
        Judging::both()[0].assert_refused(&Fixture::held(), "is not a causal package", None);
    });
    assert!(
        held_record.is_err(),
        "a judged record fails the refusal's assertion"
    );
}

#[test]
fn a_fixture_written_as_a_directory_reads_back_to_the_same_record() {
    let judging = &Judging::both()[1];
    let bounds = FleetBounds::new(&crate::gameday::test_support::tree(), FILE_LIMIT)
        .expect("the bounds read");
    let volume = control("takeover");
    for fixture in [Fixture::held(), planted(&[&volume])] {
        let scratch = Scratch::new("gameday-judge");
        fixture.write(&scratch.0);
        let evidence = read_evidence(&scratch.0, FILE_LIMIT, &bounds).expect("the directory reads");
        let record = crate::gameday::judge(&evidence, &judging.catalog, &profiles())
            .expect("the judge writes a record");
        let (_, in_memory) = judging.record(&fixture);
        assert_eq!(text_sorted(&record), text_sorted(&in_memory));
    }
}

#[test]
fn the_held_record_names_its_package_catalog_and_seal_in_the_scripts_bytes() {
    let judging = &Judging::blocked_alone();
    let (mut catalog, fis) = (judging.catalog.clone(), profiles());
    let budgets = object(field(&catalog, "budgets")).clone();
    let run_rule = field(&catalog, "run_rule").clone();
    let entry = object(gd2(&mut catalog)).clone();
    let catalog = package_digest(&entry, &run_rule, &budgets, &fis).expect("the digest reads");
    let evidence = Fixture::held().load().expect("the fixture loads");
    let record = crate::gameday::judge(&evidence, &judging.catalog, &fis).expect("a record");
    let written = crate::gameday::encode(&record).expect("the record encodes");
    let expected = format!(
        r#"{{
 "abort": null,
 "budgets": {{
  "origin-load": {{
   "source": "package",
   "value": 1
  }},
  "re-enrollment-drain": {{
   "source": "package",
   "value": 120
  }}
 }},
 "catalog_sha256": "{catalog}",
 "date": "2026-11-24",
 "id": "GD-2",
 "kind": "staging",
 "mode": "causal",
 "package_sha256": "30759c81708af91aa8ad1e953f902fb6001cb6465e84e2231726463af9292056",
 "reach": {{
  "detail": [],
  "met": true
 }},
 "result": "held on 11 rules",
 "revision": "0000000000000000000000000000000000000001",
 "rules": {{
  "changes-hands-once": {{
   "detail": [
    "no shard changes hands more than once in the versions the rules read"
   ],
   "guardrail": null,
   "past_stop_condition": false,
   "result": "held",
   "text": "a shard that changes hands twice"
  }},
  "no-generation-change": {{
   "detail": [
    "no shard's generation changes after its reference version"
   ],
   "guardrail": null,
   "past_stop_condition": false,
   "result": "held",
   "text": "no volume is created, no generation changes and each shard has one owner per tenure"
  }},
  "no-origin-before-hit": {{
   "detail": [
    "by send order, no origin request for a witness key is stamped between the stop and the client send time of its first hit, or the end of observation if no hit was seen; delivery order is unobserved"
   ],
   "guardrail": null,
   "past_stop_condition": false,
   "result": "held",
   "text": "each of the filled package's witness keys from the certified pre-fault cut, at least one per shard, is first hit on the successor with its recorded bytes and no origin request for that key before the hit"
  }},
  "no-replacement-receipt": {{
   "detail": [
    "no replacement receipt by the reconciler principal in the run window"
   ],
   "guardrail": null,
   "past_stop_condition": false,
   "result": "held",
   "text": "any replacement receipt written by the reconciler principal"
  }},
  "no-volume-created": {{
   "detail": [
    "the provider lists no volume created and no CreateVolume by the reconciler principal in the run window"
   ],
   "guardrail": null,
   "past_stop_condition": false,
   "result": "held",
   "text": "no volume is created, no generation changes and each shard has one owner per tenure"
  }},
  "one-owner-per-tenure": {{
   "detail": [
    "each tenure has one owner, and each activation is made once by its owner at twice its attempt counter"
   ],
   "guardrail": null,
   "past_stop_condition": false,
   "result": "held",
   "text": "no volume is created, no generation changes and each shard has one owner per tenure"
  }},
  "origin-load": {{
   "detail": [
    "each interval from 112 stays within 1 requests/s above the baseline's 11 requests in 100 s; the highest observed interval [160, 190) holds 2 origin requests in 30 s"
   ],
   "guardrail": null,
   "past_stop_condition": false,
   "result": "held",
   "text": "the zone's origin request rate above its baseline before the injection stays within the origin-load budget"
  }},
  "others-keep-owner": {{
   "detail": [
    "every shard the target did not own keeps its owner"
   ],
   "guardrail": null,
   "past_stop_condition": false,
   "result": "held",
   "text": "every shard the stopped host did not own keeps its owner"
  }},
  "standby-again": {{
   "detail": [
    "each shard the target owned or stood by for has an enrolled standby or a blocker within 120 s"
   ],
   "guardrail": null,
   "past_stop_condition": false,
   "result": "held",
   "text": "each shard the stopped host owned or stood by for has an enrolled standby again within the re-enrollment drain or reports a named blocker"
  }},
  "takeover": {{
   "detail": [
    "each owned shard ['s1', 's2', 's3'] is taken over and ends owned by its standby at its generation and volume"
   ],
   "guardrail": null,
   "past_stop_condition": false,
   "result": "held",
   "text": "each owned shard is taken over by its named standby at the same generation and volume"
  }},
  "witness-first-hit": {{
   "detail": [
    "each witness key is first hit on its successor with its pinned digest"
   ],
   "guardrail": null,
   "past_stop_condition": false,
   "result": "held",
   "text": "each of the filled package's witness keys from the certified pre-fault cut, at least one per shard, is first hit on the successor with its recorded bytes and no origin request for that key before the hit"
  }}
 }},
 "run_status": "COMPLETED",
 "seal": {{
  "sha256": "c18cfd4e78f79adf6ae6938ca282b94211cf6e3fa052329dec5c86a239eafbe8",
  "time": 430
 }},
 "verdict": "HELD"
}}
"#
    );
    assert_eq!(String::from_utf8(written).expect("UTF-8"), expected);
    let held = crate::gameday::test_support::tree().join("scripts/gameday-fixtures/held");
    let read = |rel: &str| std::fs::read(held.join(rel)).expect("the fixture reads");
    assert_eq!(
        *field(&record, "package_sha256"),
        text(&hexdigest(&read("package.json")))
    );
    assert_eq!(*field(&record, "catalog_sha256"), text(&catalog));
    let seal = field(&record, "seal");
    assert_eq!(
        *field(seal, "sha256"),
        text(&hexdigest(&read("injection/collected.json")))
    );
    assert_eq!(*field(seal, "time"), int(430));
}

fn edges(judging: &Judging) -> Vec<Judgment> {
    let drain = whole(&judging.bound("re-enrollment-drain"));
    let never_k3 = witness_rows("img/k3", &[("h2", int(142), "miss")]);
    let error = clock_error(int(5));
    vec![
        judgment(
            "blockers collected to the drain's end",
            &[&unenrolled, &span("blockers.jsonl", "to", 125 + drain)],
            COMPLETED_DISPROVEN,
            &["standby-again"],
            &[],
        ),
        judgment(
            "blockers collected to one second ahead of the drain's end",
            &[&unenrolled, &span("blockers.jsonl", "to", 124 + drain)],
            COMPLETED_INCONCLUSIVE,
            &[],
            &["standby-again"],
        ),
        judgment(
            "blockers collected to the drain's end and the clock error",
            &[
                &error,
                &unenrolled,
                &span("blockers.jsonl", "to", 130 + drain),
            ],
            COMPLETED_DISPROVEN,
            &["standby-again"],
            &[],
        ),
        judgment(
            "blockers collected to one second ahead of the drain's end and the clock error",
            &[
                &error,
                &unenrolled,
                &span("blockers.jsonl", "to", 129 + drain),
            ],
            COMPLETED_INCONCLUSIVE,
            &[],
            &["standby-again"],
        ),
        judgment(
            "an unowned activation a second before a short collection's end",
            &[
                &unowned_activation(299),
                &span("activations.jsonl", "to", 300),
            ],
            COMPLETED_DISPROVEN,
            &["one-owner-per-tenure"],
            &[],
        ),
        judgment(
            "an unowned activation at a short collection's end",
            &[
                &unowned_activation(300),
                &span("activations.jsonl", "to", 300),
            ],
            COMPLETED_INCONCLUSIVE,
            &[],
            &["one-owner-per-tenure"],
        ),
        judgment(
            "an origin request a second before a short collection's end",
            &[
                &never_k3,
                &origin_row(299, "img/k3"),
                &span("origin.jsonl", "to", 300),
            ],
            COMPLETED_DISPROVEN,
            &["witness-first-hit", "no-origin-before-hit"],
            &["origin-load"],
        ),
        judgment(
            "an origin request at a short collection's end",
            &[
                &never_k3,
                &origin_row(300, "img/k3"),
                &span("origin.jsonl", "to", 300),
            ],
            COMPLETED_DISPROVEN,
            &["witness-first-hit"],
            &["origin-load", "no-origin-before-hit"],
        ),
        judgment(
            "an origin request between the ends of two short collections",
            &[
                &never_k3,
                &origin_row(260, "img/k3"),
                &span("witness.jsonl", "to", 300),
                &span("origin.jsonl", "to", 250),
            ],
            COMPLETED_INCONCLUSIVE,
            &[],
            &["witness-first-hit", "no-origin-before-hit", "origin-load"],
        ),
        judgment(
            "provider rows collected from after the run window's start",
            &[&span("provider.jsonl", "from", 104)],
            COMPLETED_INCONCLUSIVE,
            &[],
            &["no-volume-created"],
        ),
        judgment(
            "receipts collected from after the run window's start",
            &[&span("records/receipts.jsonl", "from", 104)],
            COMPLETED_INCONCLUSIVE,
            &[],
            &["no-replacement-receipt"],
        ),
    ]
}

fn read_before_the_baseline(ev: &mut Fixture) {
    update(field_mut(ev.package(), "baseline"), &[("start", int(50))]);
    update(ev.roles(), &[("time", int(40))]);
}

#[test]
fn the_cases_at_the_edges_of_an_early_end_and_a_late_start_grade_as_the_script_does() {
    for judging in Judging::both() {
        let records = assert_judgments(&judging, &edges(&judging));
        let two = "an origin request between the ends of two short collections";
        assert_eq!(
            detail(record_of(&records, two), "no-origin-before-hit"),
            [
                "the collection of witness.jsonl spans [0, 300], short of [100, 400)",
                "the collection of origin.jsonl spans [0, 250], short of [100, 400)",
            ]
        );
    }
}

#[test]
fn a_collection_starts_by_the_earlier_of_its_span_start_and_the_roles_read() {
    for judging in Judging::both() {
        let fixture = planted(&[
            &read_before_the_baseline,
            &span("activations.jsonl", "from", 45),
        ]);
        let record = judging.assert_pair(&fixture, "FAILED_TO_INJECT", "INCONCLUSIVE");
        let gap = "the collection of activations.jsonl spans [45, 400], short of [40, 400)";
        assert_eq!(detail(&record, "one-owner-per-tenure"), [gap]);
        let fixture = planted(&[
            &read_before_the_baseline,
            &span("activations.jsonl", "from", 40),
        ]);
        let record = judging.assert_pair(&fixture, "FAILED_TO_INJECT", "INCONCLUSIVE");
        assert_eq!(
            field(
                field(field(&record, "rules"), "one-owner-per-tenure"),
                "result"
            ),
            &text("held")
        );
        let fixture = planted(&[&read_at(60), &span("records/s1.jsonl", "from", 80)]);
        let record = judging.assert_pair(&fixture, "FAILED_TO_INJECT", "INCONCLUSIVE");
        let gap = "the collection of records/s1.jsonl spans [80, 400], short of [60, 400)";
        assert_eq!(detail(&record, "no-generation-change"), [gap]);
        let fixture = planted(&[&read_at(60), &span("records/s1.jsonl", "from", 50)]);
        let record = judging.assert_pair(&fixture, "COMPLETED", "INCONCLUSIVE");
        assert_eq!(
            results(&record, "unobserved"),
            names(&["one-owner-per-tenure"])
        );
    }
}

#[test]
fn the_digest_refuses_in_the_order_the_script_evaluates_its_lookups() {
    let (budgets, fis) = (made_budgets(), made_profiles(&[]));
    let mut no_injection = made_entry(&[]);
    no_injection.remove("injection");
    let no_profiles = value(r#"{"eligible_types": {}}"#);
    let numbered = made_entry(&[("hypothesis", value(r#"[{"bound": 1}]"#))]);
    let mixed = made_entry(&[("hypothesis", value(r#"[{"bound": 1}, {"bound": "x"}]"#))]);
    let rows = [
        (
            made_entry(&[]),
            no_profiles.clone(),
            "no member profiles in the fault-injection profiles",
        ),
        (
            no_injection.clone(),
            no_profiles.clone(),
            "no member profiles in the fault-injection profiles",
        ),
        (
            no_injection,
            fis.clone(),
            "no member injection in the entry",
        ),
        (
            numbered.clone(),
            no_profiles,
            "no member profiles in the fault-injection profiles",
        ),
        (
            numbered,
            fis.clone(),
            "the catalog's budgets hold no bound 1",
        ),
        (
            mixed,
            value("{}"),
            "the bounds of the entry's hypothesis mix texts and numbers",
        ),
    ];
    for (entry, fis, words) in rows {
        assert_eq!(digest_of(&entry, &budgets, &fis), Err(words.to_owned()));
    }
    let least = [
        (r#"[{"bound": 2}, {"bound": 1}]"#, "1"),
        (r#"[{"bound": 1}, {"bound": 1.0}]"#, "1"),
        (r#"[{"bound": 1.0}, {"bound": 1}]"#, "1.0"),
        (r#"[{"bound": 2}, {"bound": true}]"#, "True"),
        (r#"[{"bound": 3}, {"bound": 2.5}]"#, "2.5"),
    ];
    for (hypothesis, bound) in least {
        let entry = made_entry(&[("hypothesis", value(hypothesis))]);
        let words = format!("the catalog's budgets hold no bound {bound}");
        assert_eq!(
            digest_of(&entry, &budgets, &fis),
            Err(words),
            "{hypothesis}"
        );
    }
    let under_nan = [
        (r#"[{"bound": 1}, {"bound": NaN}]"#, "1"),
        (r#"[{"bound": 2}, {"bound": NaN}, {"bound": 1}]"#, "1"),
        (r#"[{"bound": NaN}, {"bound": 1}]"#, "nan"),
    ];
    for (hypothesis, bound) in under_nan {
        let parsed = crate::json::parse(hypothesis).expect("the permissive reader takes NaN");
        let entry = made_entry(&[("hypothesis", parsed)]);
        let words = format!("the catalog's budgets hold no bound {bound}");
        assert_eq!(
            digest_of(&entry, &budgets, &fis),
            Err(words),
            "{hypothesis}"
        );
    }
}

#[test]
fn the_copy_with_an_earlier_end_keeps_the_rows_the_cut_mark_and_the_short_spans() {
    let fixture = planted(&[&span("witness.jsonl", "to", 300)]);
    let evidence = fixture.load().expect("the fixture loads");
    let budgets = crate::gameday::test_support::budgets(&[]);
    let read = crate::gameday::reading(&evidence, &budgets).expect("the fixture reads");
    let seen = read.observed();
    let end = crate::gameday::exact(&int(300)).expect("a number");
    let copy = seen.ending_at(end.clone());
    assert_eq!(*copy.end(), end);
    assert!(copy.restored() && !seen.restored());
    assert_eq!(copy.cut(), seen.cut());
    let short = text_sorted(&Value::Object(copy.short().clone()));
    assert_eq!(short, r#"{"witness.jsonl":300}"#);
    let rows = |observed: &Observed<'_>| observed.file("witness.jsonl").cloned();
    assert_eq!(rows(&copy), rows(seen));
    let Some(Value::Array(witness)) = rows(&copy) else {
        panic!("the witness rows")
    };
    assert!(
        witness.iter().any(|r| whole(field(r, "time")) >= 300),
        "a row past the copy's end stays"
    );
}

#[test]
fn a_refreshed_fixture_keeps_its_refresh_when_a_later_edit_keeps_a_value_stale() {
    let mut ev = Fixture::held();
    let held_digest = field(ev.roles(), "package_sha256").clone();
    let held_seal = field(ev.file("injection/collected.json"), "files").clone();
    update(
        ev.package(),
        &[("note", text("a refreshed synthetic fixture"))],
    );
    ev.records("s1").pop();
    ev.refresh();
    let refreshed = ev.bytes();
    let count = |bytes: &std::collections::BTreeMap<Text, Vec<u8>>| {
        let coverage = crate::json::parse(
            std::str::from_utf8(&bytes[&Text::from("coverage.json")]).expect("UTF-8"),
        )
        .expect("the coverage parses");
        field(field(&coverage, "records/s1.jsonl"), "lines").clone()
    };
    assert_eq!(count(&refreshed), int(2));
    assert_eq!(
        *field(field(ev.file("coverage.json"), "records/s1.jsonl"), "lines"),
        int(2)
    );
    let digest_of_bytes = |rel: &str| text(&hexdigest(&refreshed[&Text::from(rel)]));
    let roles = field(ev.roles(), "package_sha256").clone();
    assert_eq!(roles, digest_of_bytes("package.json"));
    assert_ne!(roles, held_digest);
    let sealed = field(ev.file("injection/collected.json"), "files").clone();
    for rel in ["records/s1.jsonl", "injection/roles.json", "coverage.json"] {
        assert_eq!(*field(&sealed, rel), digest_of_bytes(rel), "{rel}");
        assert_ne!(field(&sealed, rel), field(&held_seal, rel), "{rel}");
    }
    ev.apply(Edit::Keep(crate::gameday::test_support::Stale::Coverage));
    ev.apply(Edit::Keep(crate::gameday::test_support::Stale::Digest));
    ev.apply(Edit::Keep(crate::gameday::test_support::Stale::Seal));
    let row = ev.records("s1")[1].clone();
    ev.records("s1").push(row);
    update(ev.package(), &[("note", text("a second note"))]);
    let kept = ev.bytes();
    assert_eq!(count(&kept), int(2), "the count of the first refresh stays");
    let read = |rel: &str| {
        crate::json::parse(std::str::from_utf8(&kept[&Text::from(rel)]).expect("UTF-8"))
            .expect("the file parses")
    };
    assert_eq!(
        *field(&read("injection/roles.json"), "package_sha256"),
        roles
    );
    assert_eq!(*field(&read("injection/collected.json"), "files"), sealed);
    let mut fresh = Fixture::held();
    fresh.records("s1").pop();
    assert_eq!(
        *field(
            field(fresh.file("coverage.json"), "records/s1.jsonl"),
            "lines"
        ),
        int(3),
        "bytes alone writes nothing back"
    );
    let _ = fresh.bytes();
    assert_eq!(
        *field(
            field(fresh.file("coverage.json"), "records/s1.jsonl"),
            "lines"
        ),
        int(3)
    );
}

#[test]
fn the_support_names_each_rules_guardrail_and_replaces_one_rule_by_one_that_holds() {
    assert_eq!(
        guardrail("others-keep-owner"),
        "a takeover of a shard with no role on the stopped host"
    );
    assert_eq!(
        guardrail("one-owner-per-tenure"),
        "two hosts activating one tenure of a shard"
    );
    let table = replaced("takeover");
    assert_eq!(
        table.iter().map(|rule| rule.name).collect::<Vec<_>>(),
        RULES.map(|rule| rule.name)
    );
    let judging = &Judging::blocked_alone();
    let volume = control("takeover");
    let (_, record) = judging.record_by(&table, &planted(&[&volume]));
    assert_eq!(detail(&record, "takeover"), ["stands in for the rule"]);
    let (_, record) = judging.record(&planted(&[&volume]));
    assert_eq!(*field(&record, "verdict"), text("DISPROVEN"));
    let rows = vec![(1.5, "img/b".to_owned()), (0.5, "img/a".to_owned())];
    let mut ev = Fixture::held();
    origin_rows(rows)(&mut ev);
    assert_eq!(
        *ev.file("origin.jsonl"),
        value(r#"[{"time": 0.5, "key": "img/a"}, {"time": 1.5, "key": "img/b"}]"#)
    );
    let zeros = vec![(-0.0, "img/z".to_owned()), (0.0, "img/a".to_owned())];
    let mut ev = Fixture::held();
    origin_rows(zeros)(&mut ev);
    let written = crate::json::text(ev.file("origin.jsonl"));
    assert_eq!(
        written,
        r#"[{"time":0.0,"key":"img/a"},{"time":-0.0,"key":"img/z"}]"#
    );
    let odd = "a \"quoted\" name with \\n in it";
    let mut ev = Fixture::held();
    receipt(int(200), odd, "s2")(&mut ev);
    let planted_receipt = ev.rows("records/receipts.jsonl").last().expect("a receipt");
    assert_eq!(*field(planted_receipt, "principal"), text(odd));
    assert_eq!(*field(planted_receipt, "time"), int(200));
    let mut ev = Fixture::held();
    origin_row(250, odd)(&mut ev);
    let row = ev
        .rows("origin.jsonl")
        .iter()
        .find(|row| *field(row, "time") == int(250))
        .expect("the planted row");
    assert_eq!(*field(row, "key"), text(odd));
    let alone = Judging::blocked_alone();
    assert!(alone.blocked);
    assert_eq!(alone.catalog, Judging::both()[0].catalog);
    let (_, record) = alone.record(&planted(&[&volume]));
    assert_eq!(
        crate::gameday::test_support::result(&record, "takeover"),
        text("disproven")
    );
    assert_eq!(
        *entry(&record, "takeover"),
        *field(field(&record, "rules"), "takeover")
    );
    let words = crate::gameday::test_support::strings(&value(r#"["a", "b"]"#));
    assert_eq!(words, ["a", "b"]);
    assert_eq!(
        detail(&record, "takeover"),
        crate::gameday::test_support::strings(field(entry(&record, "takeover"), "detail"))
    );
    let mut ev = Fixture::held();
    restored(Value::Float(141.5))(&mut ev);
    receipt(Value::Float(200.2), "reconciler", "s2")(&mut ev);
    witness_rows("img/k1", &[("h2", Value::Float(123.5), "hit")])(&mut ev);
    assert_eq!(
        *field(ev.file("injection/restoration.json"), "time"),
        Value::Float(141.5)
    );
    assert_eq!(
        *field(
            ev.rows("records/receipts.jsonl").last().expect("a receipt"),
            "time"
        ),
        Value::Float(200.2)
    );
    assert!(
        ev.rows("witness.jsonl")
            .iter()
            .any(|r| *field(r, "time") == Value::Float(123.5))
    );
}

fn shards_s2_first(ev: &mut Fixture) {
    let shards = ["s2", "s1", "s3", "s4", "s5"].map(text).to_vec();
    update(ev.package(), &[("shards", Value::Array(shards))]);
}

#[test]
fn the_gaps_of_several_shards_follow_the_packages_order_of_its_shards() {
    for judging in Judging::both() {
        let fixture = planted(&[
            &shards_s2_first,
            &span("records/s1.jsonl", "from", 104),
            &span("records/s2.jsonl", "from", 104),
            &restored(int(300)),
        ]);
        let (_, record) = judging.record(&fixture);
        assert_eq!(
            detail(&record, "no-generation-change"),
            [
                "the collection of records/s2.jsonl spans [104, 400], short of [100, 300)",
                "the collection of records/s1.jsonl spans [104, 400], short of [100, 300)",
                "observation ends on the restoration at 300",
            ]
        );
    }
}

#[test]
#[should_panic(expected = "no rule is named takeovr")]
fn the_support_refuses_to_replace_a_rule_the_table_lacks() {
    replaced("takeovr");
}

struct Judgment {
    name: &'static str,
    fixture: Fixture,
    status: &'static str,
    verdict: &'static str,
    disproven: &'static [&'static str],
    unobserved: &'static [&'static str],
}

fn judgment(
    name: &'static str,
    plants: &[Plant<'_>],
    (status, verdict): (&'static str, &'static str),
    disproven: &'static [&'static str],
    unobserved: &'static [&'static str],
) -> Judgment {
    Judgment {
        name,
        fixture: planted(plants),
        status,
        verdict,
        disproven,
        unobserved,
    }
}

fn assert_judgments(judging: &Judging, cases: &[Judgment]) -> Vec<(&'static str, Value)> {
    cases
        .iter()
        .map(|case| {
            let record = judging.assert_pair(&case.fixture, case.status, case.verdict);
            let sets = (
                results(&record, "disproven"),
                results(&record, "unobserved"),
            );
            let expected = (names(case.disproven), names(case.unobserved));
            assert_eq!(sets, expected, "{}", case.name);
            (case.name, record)
        })
        .collect()
}

fn record_of<'r>(records: &'r [(&'static str, Value)], name: &str) -> &'r Value {
    records
        .iter()
        .find(|(case, _)| *case == name)
        .map(|(_, record)| record)
        .unwrap_or_else(|| panic!("no case is named {name}"))
}

/// `collected_from` keeps the rows of `rel` stamped at or after `from` and declares its collection to
/// start there.
fn collected_from(rel: &'static str, from: i64) -> impl Fn(&mut Fixture) {
    move |ev: &mut Fixture| {
        let start = crate::gameday::package::number(&int(from));
        ev.rows(rel)
            .retain(|row| crate::gameday::order::time(row) >= start);
        span(rel, "from", from)(ev);
    }
}

fn third_attempt(ev: &mut Fixture) {
    ev.version("s1", 150, &[("attempts", int(3))]);
}

fn later_hit_on_h4(ev: &mut Fixture) {
    let row = ev.rows("witness.jsonl").last_mut().expect("a witness row");
    update(row, &[("host", text("h4"))]);
}

fn s1_blocker(ev: &mut Fixture) {
    let mut row = Object::new();
    row.insert("shard", text("s1"));
    row.insert("time", int(130));
    row.insert("name", text("a blocker of s1 inside its drain"));
    let rows = ev.rows("blockers.jsonl");
    rows.push(Value::Object(row));
    rows.sort_by_key(crate::gameday::order::time);
}

const COMPLETED_HELD: (&str, &str) = ("COMPLETED", "HELD");
const COMPLETED_DISPROVEN: (&str, &str) = ("COMPLETED", "DISPROVEN");
const COMPLETED_INCONCLUSIVE: (&str, &str) = ("COMPLETED", "INCONCLUSIVE");
const UNMET_INCONCLUSIVE: (&str, &str) = ("FAILED_TO_INJECT", "INCONCLUSIVE");

/// For a collection that starts late, the judgment reads only the rows stamped at or after its start.
/// The baseline window here lies ahead of every graded interval, so a request that `origin.jsonl` may lack in it
/// raises the baseline's rate alone, and the excess over a log from 75 is withheld with no guardrail.
fn partial_collections() -> Vec<Judgment> {
    let late_records = collected_from("records/s1.jsonl", 140);
    let late_witness = collected_from("witness.jsonl", 141);
    let late_baseline = collected_from("origin.jsonl", 75);
    let late_blockers = collected_from("blockers.jsonl", 140);
    let (busy, flooded) = (flood(0.0, 400, "base"), flood(190.0, 100, "flood"));
    let clipped = span("blockers.jsonl", "to", 200);
    let unnamed_first_version = |ev: &mut Fixture| {
        update(&mut ev.records("s1")[0], &[("standby", text("h3"))]);
        ev.records("s1").remove(1);
    };
    let records_from_140 = span("records/s1.jsonl", "from", 140);
    vec![
        judgment(
            "a third attempt with every version collected",
            &[&third_attempt],
            COMPLETED_HELD,
            &[],
            &[],
        ),
        judgment(
            "a third attempt whose earlier versions precede the records' late start",
            &[&third_attempt, &late_records],
            UNMET_INCONCLUSIVE,
            &[],
            &[
                "takeover",
                "others-keep-owner",
                "no-generation-change",
                "one-owner-per-tenure",
                "standby-again",
                "origin-load",
                "witness-first-hit",
                "no-origin-before-hit",
                "changes-hands-once",
            ],
        ),
        judgment(
            "a later hit on h4 with every hit collected",
            &[&later_hit_on_h4],
            COMPLETED_HELD,
            &[],
            &[],
        ),
        judgment(
            "a later hit on h4 whose earlier hit precedes the witness collection's late start",
            &[&later_hit_on_h4, &late_witness],
            COMPLETED_INCONCLUSIVE,
            &[],
            &["witness-first-hit", "no-origin-before-hit"],
        ),
        judgment(
            "a busy baseline collected whole",
            &[&busy, &flooded],
            COMPLETED_HELD,
            &[],
            &[],
        ),
        judgment(
            "a busy baseline collected from 75",
            &[&busy, &flooded, &late_baseline],
            COMPLETED_INCONCLUSIVE,
            &[],
            &["origin-load"],
        ),
        judgment(
            "a busy baseline collected from 75 under an unmet reach",
            &[&stands_by_for_none, &busy, &flooded, &late_baseline],
            UNMET_INCONCLUSIVE,
            &[],
            &UNGRADED,
        ),
        judgment(
            "a drain past blockers collected to 200 under a reach unmet before a shown stop",
            &[&stands_by_for_none, &unenrolled, &clipped],
            UNMET_INCONCLUSIVE,
            &[],
            &UNGRADED,
        ),
        judgment(
            "a blocker inside the drain",
            &[&unenrolled, &s1_blocker],
            COMPLETED_HELD,
            &[],
            &[],
        ),
        judgment(
            "a blocker inside the drain that precedes the blockers' late start",
            &[&unenrolled, &s1_blocker, &late_blockers],
            COMPLETED_INCONCLUSIVE,
            &[],
            &["standby-again"],
        ),
        judgment(
            "a blocker before the blockers' late start under a reach unmet before a shown stop",
            &[
                &stands_by_for_none,
                &unenrolled,
                &s1_blocker,
                &late_blockers,
            ],
            UNMET_INCONCLUSIVE,
            &[],
            &UNGRADED,
        ),
        judgment(
            "a third attempt behind an unnamed version that precedes the records' late start",
            &[&third_attempt, &unnamed_first_version, &records_from_140],
            UNMET_INCONCLUSIVE,
            &[],
            &[
                "takeover",
                "others-keep-owner",
                "no-generation-change",
                "one-owner-per-tenure",
                "standby-again",
                "origin-load",
                "witness-first-hit",
                "no-origin-before-hit",
                "changes-hands-once",
            ],
        ),
    ]
}

#[test]
fn the_judgment_reads_the_rows_a_collection_holds_from_its_start_to_its_end() {
    for judging in Judging::both() {
        let records = assert_judgments(&judging, &partial_collections());
        let of = |name: &str| record_of(&records, name);
        let late_baseline = "the collection of origin.jsonl spans [75, 400], short of [0, 400)";
        let unverified = "an excess of [190, 220) above the baseline's rate is not established: the \
                          collection of origin.jsonl leaves out [0, 75) of the baseline window [0, 100), and \
                          requests at 0 would undo it, with no cap on their count";
        let late_s1 = "the collection of records/s1.jsonl spans [140, 400], short of [0, 400)";
        let late_witness = "the collection of witness.jsonl spans [141, 400], short of [100, 400)";
        let late_blockers =
            "the collection of blockers.jsonl spans [140, 400], short of [100, 400)";
        let short_blockers = "the collection of blockers.jsonl spans [0, 200], short of [100, 400)";
        assert_eq!(
            detail(
                of("a third attempt whose earlier versions precede the records' late start"),
                "one-owner-per-tenure"
            ),
            [late_s1]
        );
        assert_eq!(
            detail(
                of(
                    "a later hit on h4 whose earlier hit precedes the witness collection's late start"
                ),
                "witness-first-hit"
            ),
            [late_witness]
        );
        let both = "held on 9 rules; unobserved: witness-first-hit, no-origin-before-hit";
        assert_eq!(
            *field(
                of(
                    "a later hit on h4 whose earlier hit precedes the witness collection's late start"
                ),
                "result"
            ),
            text(both)
        );
        assert_eq!(
            detail(
                of(
                    "a later hit on h4 whose earlier hit precedes the witness collection's late start"
                ),
                "no-origin-before-hit"
            ),
            [late_witness]
        );
        assert_eq!(
            detail(of("a busy baseline collected from 75"), "origin-load"),
            [late_baseline, unverified]
        );
        assert_eq!(
            named(of("a busy baseline collected from 75"), "origin-load"),
            (text("unobserved"), Value::Null, Value::Bool(false))
        );
        assert_eq!(
            detail(
                of("a busy baseline collected from 75 under an unmet reach"),
                "origin-load"
            ),
            [UNMET, late_baseline, unverified]
        );
        assert_eq!(
            named(
                of("a busy baseline collected from 75 under an unmet reach"),
                "origin-load"
            ),
            (text("unobserved"), Value::Null, Value::Bool(false))
        );
        assert_eq!(
            detail(
                of(
                    "a drain past blockers collected to 200 under a reach unmet before a shown stop"
                ),
                "standby-again"
            ),
            [UNMET, short_blockers]
        );
        assert_eq!(
            named(
                of(
                    "a drain past blockers collected to 200 under a reach unmet before a shown stop"
                ),
                "standby-again"
            ),
            (text("unobserved"), Value::Null, Value::Bool(false))
        );
        assert_eq!(
            detail(
                of("a blocker inside the drain that precedes the blockers' late start"),
                "standby-again"
            ),
            [late_blockers]
        );
        let unmet =
            "a blocker before the blockers' late start under a reach unmet before a shown stop";
        assert_eq!(detail(of(unmet), "standby-again"), [UNMET, late_blockers]);
        assert_eq!(
            named(of(unmet), "standby-again"),
            (text("unobserved"), Value::Null, Value::Bool(false))
        );
        let admitted =
            "a third attempt behind an unnamed version that precedes the records' late start";
        assert_eq!(detail(of(admitted), "one-owner-per-tenure"), [late_s1]);
        assert_eq!(
            named(
                of("a blocker inside the drain that precedes the blockers' late start"),
                "standby-again"
            ),
            (text("unobserved"), Value::Null, Value::Bool(false))
        );
    }
}

/// What the judge decides on the held fixture where the target stands by for no shard, each rule's text left
/// out.
const DECIDED_UNMET: &str = r#"{
 "run_status": "FAILED_TO_INJECT",
 "verdict": "INCONCLUSIVE",
 "reach": {"met": false, "detail": ["the target stands by for 0 shards, fewer than 1"]},
 "abort": null,
 "result": null,
 "rules": {
  "takeover": {"result": "unobserved", "guardrail": null, "past_stop_condition": false,
   "detail": ["the reach oracle is unmet, so the phase grades none of its clauses"]},
  "others-keep-owner": {"result": "unobserved", "guardrail": null, "past_stop_condition": false,
   "detail": ["the reach oracle is unmet, so the phase grades none of its clauses"]},
  "no-volume-created": {"result": "held", "guardrail": null, "past_stop_condition": false,
   "detail": ["the provider lists no volume created and no CreateVolume by the reconciler principal in the run window"]},
  "no-generation-change": {"result": "held", "guardrail": null, "past_stop_condition": false,
   "detail": ["no shard's generation changes after its reference version"]},
  "one-owner-per-tenure": {"result": "held", "guardrail": null, "past_stop_condition": false,
   "detail": ["each tenure has one owner, and each activation is made once by its owner at twice its attempt counter"]},
  "standby-again": {"result": "unobserved", "guardrail": null, "past_stop_condition": false,
   "detail": ["the reach oracle is unmet, so the phase grades none of its clauses"]},
  "origin-load": {"result": "unobserved", "guardrail": null, "past_stop_condition": false,
   "detail": ["the reach oracle is unmet, so the phase grades none of its clauses"]},
  "witness-first-hit": {"result": "unobserved", "guardrail": null, "past_stop_condition": false,
   "detail": ["the reach oracle is unmet, so the phase grades none of its clauses"]},
  "no-origin-before-hit": {"result": "unobserved", "guardrail": null, "past_stop_condition": false,
   "detail": ["the reach oracle is unmet, so the phase grades none of its clauses"]},
  "no-replacement-receipt": {"result": "held", "guardrail": null, "past_stop_condition": false,
   "detail": ["no replacement receipt by the reconciler principal in the run window"]},
  "changes-hands-once": {"result": "held", "guardrail": null, "past_stop_condition": false,
   "detail": ["no shard changes hands more than once in the versions the rules read"]}
 }
}"#;

/// The members of `record` that [`DECIDED_UNMET`] holds.
fn decided(record: &Value) -> Value {
    let mut decided = Object::new();
    for key in ["run_status", "verdict", "reach", "abort", "result"] {
        decided.insert(key, field(record, key).clone());
    }
    let mut rules = Object::new();
    for (name, rule) in object(field(record, "rules")).iter() {
        rules.insert(name.clone(), Value::Object(object(rule).without("text")));
    }
    decided.insert("rules", Value::Object(rules));
    Value::Object(decided)
}

/// The absence of an enrollment and a blocker is what contradicts `standby-again`. Where s1 is never enrolled
/// again, its drain runs from its takeover write at 125, and a blocker of it at 130 satisfies the rule. A log
/// that may lack one reads alike with and without it, so the guardrail is named only where the collections
/// hold each stamp that can lie in the drain.
#[test]
fn a_drain_meets_its_guardrail_only_where_no_collection_may_lack_a_mark_inside_it() {
    type Row<'p> = (&'p str, Vec<Plant<'p>>, Option<bool>, Vec<String>);
    for judging in Judging::both() {
        let end = 125 + whole(&judging.bound("re-enrollment-drain"));
        let absent = format!("s1 names no enrolled standby and no blocker in [125, {end}]");
        let error = clock_error(int(1));
        let blockers_from = |from: i64| collected_from("blockers.jsonl", from);
        let blockers_to = |to: i64| collected("blockers.jsonl", "to", int(to));
        let (from_140, from_125, from_126) =
            (blockers_from(140), blockers_from(125), blockers_from(126));
        let (from_124, to_the_end, to_before, to_past) = (
            blockers_from(124),
            blockers_to(end),
            blockers_to(end - 1),
            blockers_to(end + 1),
        );
        let short = |from: i64, to: i64| {
            vec![format!(
                "the collection of blockers.jsonl spans [{from}, {to}], short of [100, 400)"
            )]
        };
        let drain = aborted("guardrail", Some(guardrail("standby-again")), 390);
        let generation = aborted("guardrail", Some(guardrail("no-generation-change")), 390);
        let rows: Vec<Row<'_>> = vec![
            (
                "every blocker collected, and none of s1",
                vec![],
                Some(true),
                vec![absent.clone()],
            ),
            (
                "every blocker collected, one of s1 at 130 among them",
                vec![&s1_blocker],
                None,
                vec![],
            ),
            (
                "blockers collected from 140, without the one of s1 at 130",
                vec![&s1_blocker, &from_140],
                None,
                short(140, 400),
            ),
            (
                "blockers collected from the drain's start",
                vec![&from_125],
                Some(true),
                vec![absent.clone()],
            ),
            (
                "blockers collected from behind the drain's start",
                vec![&from_126],
                None,
                short(126, 400),
            ),
            (
                "blockers collected to the drain's end",
                vec![&to_the_end],
                Some(true),
                vec![absent.clone()],
            ),
            (
                "blockers collected to ahead of the drain's end",
                vec![&to_before],
                None,
                short(0, end - 1),
            ),
            (
                "under a clock error of 1, blockers collected from the drain's start",
                vec![&error, &from_125],
                None,
                short(125, 400),
            ),
            (
                "under a clock error of 1, blockers collected from 1 s ahead of the drain's start",
                vec![&error, &from_124],
                Some(true),
                vec![absent.clone()],
            ),
            (
                "under a clock error of 1, blockers collected to the drain's end",
                vec![&error, &to_the_end],
                None,
                short(0, end),
            ),
            (
                "under a clock error of 1, blockers collected to 1 s behind the drain's end",
                vec![&error, &to_past],
                Some(true),
                vec![absent.clone()],
            ),
            (
                "an abort mark that names this guardrail",
                vec![&drain],
                Some(false),
                vec![absent.clone()],
            ),
            (
                "an abort mark that names another guardrail",
                vec![&generation],
                Some(true),
                vec![absent.clone()],
            ),
            (
                "an abort mark that names this guardrail, and blockers collected from 140",
                vec![&drain, &from_140],
                None,
                short(140, 400),
            ),
        ];
        for (name, plants, past, lines) in rows {
            let mut expected = value(DECIDED_UNMET);
            let detail = [vec![UNMET.to_owned()], lines].concat();
            let named = past.map(|_| guardrail("standby-again"));
            let standby = [
                ("guardrail", named.map_or(Value::Null, text)),
                ("past_stop_condition", Value::Bool(past == Some(true))),
                (
                    "detail",
                    Value::Array(detail.iter().map(|line| text(line)).collect()),
                ),
            ];
            update(
                field_mut(field_mut(&mut expected, "rules"), "standby-again"),
                &standby,
            );
            let named = match (named, past) {
                (Some(named), Some(true)) => {
                    format!(" (guardrail \"{named}\", past its stop condition)")
                }
                (Some(named), _) => format!(" (guardrail \"{named}\")"),
                (None, _) => String::new(),
            };
            let result = format!(
                "held on 5 rules; unobserved: takeover, others-keep-owner, standby-again{named}, origin-load, \
                 witness-first-hit, no-origin-before-hit"
            );
            let mut all: Vec<Plant<'_>> = vec![&stands_by_for_none, &unenrolled];
            all.extend(plants);
            let mut files = planted(&all).bytes();
            let abort = files.remove(&Text::from("injection/abort.json"));
            let abort = abort.map_or(Value::Null, |mark| {
                let mark = value(std::str::from_utf8(&mark).expect("the mark is UTF-8"));
                let mut mark = object(&mark).without("time").without("detail");
                mark.insert("before_stop", Value::Bool(false));
                Value::Object(mark)
            });
            update(
                &mut expected,
                &[("result", text(&result)), ("abort", abort)],
            );
            let (_, record) = judging.record(&planted(&all));
            assert_eq!(
                text_sorted(&decided(&record)),
                text_sorted(&expected),
                "{name}"
            );
        }
        // A shard's own versions are read from the roles read on, and another shard's are no part of its drain. With
        // no stop the rule grades no drain.
        let (to_before, to_the_end, s2_to_170) = (
            collected("records/s1.jsonl", "to", int(end - 1)),
            collected("records/s1.jsonl", "to", int(end)),
            collected("records/s2.jsonl", "to", int(170)),
        );
        let (no_request, no_report) = (
            drop_rel("injection/stop.json"),
            drop_rel("injection/stopped.json"),
        );
        let s1_short = format!(
            "the collection of records/s1.jsonl spans [0, {}], short of [100, 400)",
            end - 1
        );
        let rows: [Row<'_>; 3] = [
            (
                "s1's versions collected to ahead of the drain's end",
                vec![&to_before],
                None,
                vec![s1_short],
            ),
            (
                "s1's versions collected to the drain's end, and s2's to behind its enrollment at 160",
                vec![&to_the_end, &s2_to_170],
                Some(true),
                vec![absent.clone()],
            ),
            (
                "no stop, and blockers collected from 140",
                vec![&no_request, &no_report, &from_140],
                None,
                vec![],
            ),
        ];
        for (name, plants, past, lines) in rows {
            let mut all: Vec<Plant<'_>> = vec![&stands_by_for_none, &unenrolled];
            all.extend(plants);
            let (_, record) = judging.record(&planted(&all));
            let found = (
                named(&record, "standby-again"),
                detail(&record, "standby-again"),
            );
            let guard = past.map_or(Value::Null, |_| text(guardrail("standby-again")));
            let flag = Value::Bool(past == Some(true));
            let lines = [vec![UNMET.to_owned()], lines].concat();
            assert_eq!(found, ((text("unobserved"), guard, flag), lines), "{name}");
        }
    }
}

/// One gap withholds the guardrail of the rule that reads it and no other: a receipt of the reconciler in the
/// run window is one row that no missing row undoes, so it still disproves the day.
#[test]
fn a_gap_of_one_rule_leaves_the_witness_of_another_standing() {
    let replaced = receipt(int(200), "reconciler", "s1");
    for judging in Judging::both() {
        let late = collected_from("blockers.jsonl", 140);
        let drained: [Plant<'_>; 3] = [&stands_by_for_none, &unenrolled, &late];
        let gap = "the collection of blockers.jsonl spans [140, 400], short of [100, 400)";
        let standby = (text("unobserved"), Value::Null, Value::Bool(false));
        let record = judging.assert_pair(
            &planted(&[drained.as_slice(), &[&replaced]].concat()),
            "HALTED",
            "DISPROVEN",
        );
        assert_eq!(named(&record, "standby-again"), standby);
        assert_eq!(detail(&record, "standby-again"), [UNMET, gap]);
        assert_eq!(
            named(&record, "no-replacement-receipt"),
            (
                text("disproven"),
                text(guardrail("no-replacement-receipt")),
                Value::Bool(true)
            )
        );
        assert_eq!(
            detail(&record, "no-replacement-receipt"),
            ["a replacement receipt of s1 by reconciler at 200"]
        );
        let record = judging.assert_pair(&planted(&drained), "FAILED_TO_INJECT", "INCONCLUSIVE");
        assert_eq!(named(&record, "standby-again"), standby);
    }
}

fn outside_alone(needs: &'static str) -> impl Fn(&mut Fixture) {
    move |ev: &mut Fixture| {
        let (_, reason) = crate::gameday::test_support::OUTSIDE_REASONS
            .into_iter()
            .find(|(name, _)| *name == needs)
            .expect("an observation a world can lack");
        let mut outside = Object::new();
        outside.insert(needs, text(reason));
        update(
            ev.package(),
            &[
                ("kind", text("simulation")),
                ("outside", Value::Object(outside)),
            ],
        );
        let (_, rel) = crate::gameday::constants::OBSERVATION_FILES
            .into_iter()
            .find(|(name, _)| *name == needs)
            .expect("the observation's file");
        ev.drop_file(rel);
    }
}

fn read_at_the_run_start(ev: &mut Fixture) {
    update(ev.roles(), &[("time", Value::Float(100.0))]);
}

fn further_edges() -> Vec<Judgment> {
    let late_provider = span("provider.jsonl", "from", 104);
    let reconciler = control("no-volume-created");
    let (provider_at_run, receipts_at_run) = (
        span("provider.jsonl", "from", 100),
        span("records/receipts.jsonl", "from", 100),
    );
    let (provider_at_80, receipts_at_80) = (
        span("provider.jsonl", "from", 80),
        span("records/receipts.jsonl", "from", 80),
    );
    let (witness_at_80, blockers_at_80, origin_at_80) = (
        span("witness.jsonl", "from", 80),
        span("blockers.jsonl", "from", 80),
        span("origin.jsonl", "from", 80),
    );
    let late_s1 = span("records/s1.jsonl", "from", 104);
    let short_activations = span("activations.jsonl", "to", 250);
    let signal = aborted("signal", None, 105);
    let (origin, provider, re_enrollment) = (
        outside_alone("origin"),
        outside_alone("provider"),
        outside_alone("re-enrollment"),
    );
    let ungraded = &UNGRADED;
    let (no_stop, another_request) = (
        drop_rel("injection/stop.json"),
        requested_by("another-role"),
    );
    vec![
        judgment(
            "a reconciler call after the provider's late start",
            &[&late_provider, &reconciler],
            COMPLETED_DISPROVEN,
            &["no-volume-created"],
            &[],
        ),
        judgment(
            "provider rows collected from the run window's start",
            &[&provider_at_run],
            COMPLETED_HELD,
            &[],
            &[],
        ),
        judgment(
            "receipts collected from the run window's start",
            &[&receipts_at_run],
            COMPLETED_HELD,
            &[],
            &[],
        ),
        judgment(
            "provider rows collected from 80 after a roles read at 60",
            &[&read_at(60), &provider_at_80],
            COMPLETED_HELD,
            &[],
            &[],
        ),
        judgment(
            "receipts collected from 80 after a roles read at 60",
            &[&read_at(60), &receipts_at_80],
            COMPLETED_HELD,
            &[],
            &[],
        ),
        judgment(
            "witness rows collected from 80 after a roles read at 60",
            &[&read_at(60), &witness_at_80],
            COMPLETED_HELD,
            &[],
            &[],
        ),
        judgment(
            "blockers collected from 80 after a roles read at 60",
            &[&read_at(60), &blockers_at_80],
            COMPLETED_HELD,
            &[],
            &[],
        ),
        judgment(
            "origin rows collected from 80 after a roles read at 60",
            &[&read_at(60), &origin_at_80],
            COMPLETED_INCONCLUSIVE,
            &[],
            &["origin-load"],
        ),
        judgment(
            "witness rows collected from after the run window's start",
            &[&span("witness.jsonl", "from", 104)],
            COMPLETED_INCONCLUSIVE,
            &[],
            &["witness-first-hit", "no-origin-before-hit"],
        ),
        judgment(
            "blockers collected from after the run window's start",
            &[&span("blockers.jsonl", "from", 104)],
            COMPLETED_INCONCLUSIVE,
            &[],
            &["standby-again"],
        ),
        judgment(
            "a roles read at the run window's start spelled as a float",
            &[&read_at_the_run_start, &late_s1],
            UNMET_INCONCLUSIVE,
            &[],
            &[
                "takeover",
                "others-keep-owner",
                "no-generation-change",
                "one-owner-per-tenure",
                "standby-again",
                "origin-load",
                "witness-first-hit",
                "no-origin-before-hit",
                "changes-hands-once",
            ],
        ),
        judgment(
            "an unowned activation before a short collection's end under a restoration at 300",
            &[
                &restored(int(300)),
                &unowned_activation(200),
                &short_activations,
            ],
            COMPLETED_INCONCLUSIVE,
            &[],
            &[
                "takeover",
                "others-keep-owner",
                "no-volume-created",
                "no-generation-change",
                "one-owner-per-tenure",
                "origin-load",
                "no-replacement-receipt",
                "changes-hands-once",
            ],
        ),
        judgment(
            "an abort mark with no stop request",
            &[&no_stop, &signal],
            UNMET_INCONCLUSIVE,
            &[],
            ungraded,
        ),
        judgment(
            "a stopped report whose request names another identity",
            &[&stands_by_for_none, &unenrolled, &another_request],
            UNMET_INCONCLUSIVE,
            &[],
            ungraded,
        ),
        judgment(
            "origin alone outside the world",
            &[&origin],
            COMPLETED_HELD,
            &[],
            &[],
        ),
        judgment(
            "the provider alone outside the world",
            &[&provider],
            COMPLETED_HELD,
            &[],
            &[],
        ),
        judgment(
            "re-enrollment alone outside the world",
            &[&re_enrollment],
            COMPLETED_HELD,
            &[],
            &[],
        ),
        judgment(
            "origin alone outside the world under an unmet reach",
            &[&stands_by_for_none, &origin],
            UNMET_INCONCLUSIVE,
            &[],
            &[
                "takeover",
                "others-keep-owner",
                "standby-again",
                "witness-first-hit",
            ],
        ),
        judgment(
            "the provider alone outside the world under an unmet reach",
            &[&stands_by_for_none, &provider],
            UNMET_INCONCLUSIVE,
            &[],
            ungraded,
        ),
        judgment(
            "re-enrollment alone outside the world under an unmet reach",
            &[&stands_by_for_none, &re_enrollment],
            UNMET_INCONCLUSIVE,
            &[],
            &[
                "takeover",
                "others-keep-owner",
                "origin-load",
                "witness-first-hit",
                "no-origin-before-hit",
            ],
        ),
    ]
}

const OUTSIDE: [(&str, &[&str]); 3] = [
    ("origin", &["origin-load", "no-origin-before-hit"]),
    ("provider", &["no-volume-created"]),
    ("re-enrollment", &["standby-again"]),
];

#[test]
fn the_edges_of_a_late_start_an_abort_with_no_stop_and_a_world_lacking_one_observation() {
    for judging in Judging::both() {
        let records = assert_judgments(&judging, &further_edges());
        let of = |name: &str| record_of(&records, name);
        assert_eq!(
            detail(
                of("a reconciler call after the provider's late start"),
                "no-volume-created"
            ),
            ["CreateVolume by reconciler at 200"]
        );
        assert_eq!(
            detail(
                of("a roles read at the run window's start spelled as a float"),
                "no-generation-change"
            ),
            ["the collection of records/s1.jsonl spans [104, 400], short of [100, 400)"]
        );
        let short =
            "an unowned activation before a short collection's end under a restoration at 300";
        assert_eq!(
            detail(of(short), "one-owner-per-tenure"),
            [
                "the collection of activations.jsonl spans [0, 250], short of [0, 300)",
                "observation ends on the restoration at 300",
            ]
        );
        let unstopped = of("an abort mark with no stop request");
        let mut mark = Object::new();
        mark.insert("before_stop", Value::Bool(false));
        mark.insert("cause", text("signal"));
        mark.insert("guardrail", Value::Null);
        assert_eq!(*field(unstopped, "abort"), Value::Object(mark));
        let summary = "held on 5 rules; unobserved: takeover, others-keep-owner, standby-again, \
                       origin-load, witness-first-hit, no-origin-before-hit";
        assert_eq!(*field(unstopped, "result"), text(summary));
        let origin = of("origin rows collected from 80 after a roles read at 60");
        assert_eq!(
            detail(origin, "origin-load"),
            ["the collection of origin.jsonl spans [80, 400], short of [0, 400)"]
        );
        assert_eq!(
            detail(
                of("witness rows collected from after the run window's start"),
                "witness-first-hit"
            ),
            ["the collection of witness.jsonl spans [104, 400], short of [100, 400)"]
        );
        assert_eq!(
            detail(
                of("blockers collected from after the run window's start"),
                "standby-again"
            ),
            ["the collection of blockers.jsonl spans [104, 400], short of [100, 400)"]
        );
        let another = of("a stopped report whose request names another identity");
        assert_eq!(detail(another, "standby-again"), [UNMET]);
        assert_eq!(
            named(another, "standby-again"),
            (text("unobserved"), Value::Null, Value::Bool(false))
        );
        for (needs, rules) in OUTSIDE {
            let (_, reason) = crate::gameday::test_support::OUTSIDE_REASONS
                .into_iter()
                .find(|(name, _)| *name == needs)
                .expect("a reason for each observation");
            let alone = match needs {
                "provider" => "the provider alone outside the world".to_owned(),
                _ => format!("{needs} alone outside the world"),
            };
            let unmet = format!("{alone} under an unmet reach");
            for record in [of(&alone), of(&unmet)] {
                assert_eq!(results(record, "outside"), names(rules), "{needs}");
                for rule in rules {
                    let words = format!("the package names {needs} outside its world: {reason}");
                    assert_eq!(detail(record, rule), [words]);
                    assert_eq!(
                        named(record, rule),
                        (text("outside"), Value::Null, Value::Bool(false))
                    );
                }
            }
        }
    }
}
