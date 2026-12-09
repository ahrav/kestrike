#![cfg(target_os = "linux")]

use super::super::evidence_support::{CONTROL, Run, merged, object, scenario, told};
use super::super::{BROKEN, Code, Family as _, HELD, INVALID, Section, rule_digest};
use super::{Invariant, Validity};
use crate::json::{Object, Text, Value};

const ROW: &str =
    r#"{"id": "i-one", "control": {"expect": "the rule"}, "witness": {"obligation": 7}}"#;

/// The suspect key of a violation of obligation 7 under `the rule`.
fn key() -> String {
    let digest = rule_digest(&Text::from("the rule")).expect("a digest");
    format!(
        "violation: 020107{}{digest}{}",
        "0".repeat(8),
        "0".repeat(10)
    )
}

/// What a case plants beside a sound sweep; `None` keeps the sound file.
#[derive(Default)]
struct Planted<'a> {
    row: &'a str,
    record: &'a str,
    status: &'a str,
    suspects: Option<String>,
    findings: Option<String>,
    more: &'a [(&'a str, u64)],
}

fn decided(planted: &Planted<'_>) -> (Code, String) {
    let run = Run::new("r-one");
    let status = merged(&run.status(), &object(planted.status));
    let mut history = run.history("alpha", 8);
    for (profile, next) in planted.more {
        history.push_str(&run.history(profile, *next));
    }
    let findings = planted
        .findings
        .clone()
        .unwrap_or_else(|| r#"{"findings": []}"#.to_owned());
    run.fill(
        &status,
        &history,
        planted.suspects.as_deref().unwrap_or(""),
        &findings,
    );
    let mut evidence = run.opened(&merged(&run.record(), &object(planted.record)));
    let row = merged(&object(ROW), &object(planted.row));
    evidence.read_as(Invariant.frames());
    match Invariant.decide(&row, &scenario(), &mut evidence) {
        Ok((code, detail)) => (code, detail.to_string()),
        Err(verdict) => told(&verdict),
    }
}

fn text(object: Object) -> String {
    crate::json::line(&Value::Object(object))
}

fn control(status: &str) -> (Code, String) {
    let status = text(merged(&object(CONTROL.1), &object(status)));
    let more = &[("d-one", 4)];
    decided(&Planted {
        row: "{}",
        record: CONTROL.0,
        status: &status,
        more,
        ..Planted::default()
    })
}

#[test]
fn the_row_carries_its_rule_text_and_an_obligation_code_of_1_to_255() {
    let sentence = "i-one: the row needs its rule text as control.expect and its obligation code, 1 to 255, \
                    as witness.obligation";
    for row in [
        r#"{"control": {"expect": ""}}"#,
        r#"{"control": {"expect": 7}}"#,
        r#"{"control": 7}"#,
        r#"{"witness": {"obligation": 0}}"#,
        r#"{"witness": {"obligation": 256}}"#,
        r#"{"witness": {"obligation": 7.0}}"#,
        r#"{"witness": {"obligation": true}}"#,
        r#"{"witness": []}"#,
    ] {
        let planted = Planted {
            row,
            record: "{}",
            status: "{}",
            ..Planted::default()
        };
        assert_eq!(decided(&planted), (INVALID, sentence.to_owned()), "{row}");
    }
    for row in [
        r#"{"witness": {"obligation": 1}}"#,
        r#"{"witness": {"obligation": 255}}"#,
    ] {
        let bound = Planted {
            row,
            record: "{}",
            status: "{}",
            ..Planted::default()
        };
        assert_eq!(decided(&bound).0, HELD, "{row}");
    }
    let surrogate = Planted {
        row: r#"{"control": {"expect": "\ud800"}}"#,
        record: "{}",
        status: "{}",
        ..Planted::default()
    };
    let fault = "judge fault: UnicodeEncodeError: 'utf-8' codec can't encode character '\\ud800' \
                 in position 0: surrogates not allowed";
    assert_eq!(decided(&surrogate), (INVALID, fault.to_owned()));
    let surrogates = Planted {
        row: r#"{"control": {"expect": "ab\udc80\udc81c"}}"#,
        record: "{}",
        status: "{}",
        ..Planted::default()
    };
    let fault = "judge fault: UnicodeEncodeError: 'utf-8' codec can't encode characters in \
                 position 2-3: surrogates not allowed";
    assert_eq!(decided(&surrogates), (INVALID, fault.to_owned()));
}

#[test]
fn a_live_run_without_a_suspect_under_the_rule_is_held_with_the_valid_run_s_detail() {
    let planted = Planted {
        row: "{}",
        record: "{}",
        status: "{}",
        ..Planted::default()
    };
    let detail = "no violation under the row's rule: no violation suspect of alpha carries the rule \"the \
                  rule\" (obligation 7); valid: alpha 8 covered of 1 required, 1 replays";
    assert_eq!(decided(&planted), (HELD, detail.to_owned()));
    let unwitnessed = Planted {
        row: "{}",
        record: "{}",
        status: r#"{"profiles": {"alpha": {"replays": 0}}}"#,
        ..Planted::default()
    };
    let sentence = "alpha has no replay, so no run of it was shown to replay in a fresh process";
    assert_eq!(decided(&unwitnessed), (INVALID, sentence.to_owned()));
}

#[test]
fn a_control_is_broken_by_a_caught_run_under_the_row_s_rule_alone() {
    let caught =
        "the control d-one was caught 3 times under the row's rule \"the rule\" (obligation 7)";
    assert_eq!(control("{}"), (BROKEN, caught.to_owned()));
    let other = control(
        r#"{"profiles": {"d-one": {"caught_rules": {"the rule": 0, "z rule": 2, "a rule": 1}}}}"#,
    );
    let sentence = "the control d-one has no caught run under the row's rule \"the rule\" (obligation 7); it \
                    was caught under ['a rule', 'the rule', 'z rule']";
    assert_eq!(other, (INVALID, sentence.to_owned()));
    let long = format!(
        r#"{{"profiles": {{"d-one": {{"caught_rules": {{"the rule": 0, "{}": 3}}}}}}}}"#,
        "r".repeat(700)
    );
    let (code, detail) = control(&long);
    assert_eq!((code, detail.chars().count()), (INVALID, 600));
    let none = control(r#"{"profiles": {"d-one": {"caught_rules": null}}}"#);
    assert_eq!(
        none,
        (
            INVALID,
            "the control d-one records no caught_rules".to_owned()
        )
    );
    let over = control(
        r#"{"profiles": {"d-one": {"caught_rules": {"the rule": 3, "b": 0}, "caught": 2}}, "controls": {"caught": 2}}"#,
    );
    let counts = "d-one records counts no sweep writes: {\"caught\": 2, \"replays\": 2, \"runs\": 4}, \
                  caught_rules summing to 3";
    assert_eq!(over, (INVALID, counts.to_owned()));
}

#[test]
fn a_control_s_caught_run_breaks_no_row_on_records_no_verdict_rests_on() {
    let unreplayed = control(r#"{"profiles": {"d-one": {"replays": 0}}}"#);
    let sentence = "the control d-one has 4 runs, 0 replays and 0 missed; a valid control run has runs, a \
                    replay and no miss";
    assert_eq!(unreplayed, (INVALID, sentence.to_owned()));
    let marked = control(r#"{"profiles": {"d-one": {"failing_history": true}}}"#);
    let sentence = "the status marks d-one's failing_history True and the worker's listing declares no \
                    failure of it";
    assert_eq!(marked, (INVALID, sentence.to_owned()));
    let beside = control(r#"{"profiles": {"alpha": {"history": true}}}"#);
    let sentence =
        "the status marks alpha's history True and the worker's listing gives it class 'cluster'";
    assert_eq!(beside, (INVALID, sentence.to_owned()));
}

#[test]
fn a_control_that_declares_another_violation_than_the_row_s_is_invalid() {
    let declared = |fails: &str| {
        let record = merged(
            &object(CONTROL.0),
            &object(&format!(
                r#"{{"listing": {{"d-one": {{"class": "history", "fails": "{fails}"}}}}}}"#
            )),
        );
        let status = merged(
            &object(CONTROL.1),
            &object(
                r#"{"profiles": {"d-one": {"control": false, "failing_history": true, "history": true}},
                    "controls": {"profiles": 0, "runs": 0, "caught": 0, "no_effect": 0}}"#,
            ),
        );
        let (record, status) = (text(record), text(status));
        let more = &[("d-one", 4)];
        decided(&Planted {
            row: "{}",
            record: &record,
            status: &status,
            more,
            ..Planted::default()
        })
    };
    assert_eq!(declared("violation 7 the rule").0, BROKEN);
    for fails in [
        "violation 8 the rule",
        "violation 7 another rule",
        "unsuccessful the rule",
    ] {
        let sentence = format!(
            "the control d-one declares '{fails}', and the row checks the violation \"the rule\" (obligation 7)"
        );
        assert_eq!(declared(fails), (INVALID, sentence), "{fails}");
    }
}

/// A verified finding whose job is run 7 of `alpha` at seed 5 and whose observed identity is `key`'s.
fn finding(id: &str, changes: &str) -> String {
    let identity = key()["violation: ".len()..].to_owned();
    let base = object(&format!(
        r#"{{"id": "{id}", "resolved": false, "blocker": true, "verified": {{"kind": "violation",
            "admission": {{"job": {{"seed": 5, "experiment": {{"campaign": "r-one", "profile": "alpha",
                "run": 7, "pins": {{"build": "{}"}}, "counts": {{"restarts": 3, "more": 1}}}}}}}},
            "artifact": {{"summary": {{"identity": "{identity}"}}}}}}}}"#,
        "a".repeat(64)
    ));
    text(merged(&base, &object(changes)))
}

fn live(status: &str, lines: &[(&str, u64)], findings: &[String]) -> (Code, String) {
    let run = Run::new("r-one");
    let suspects: String = lines
        .iter()
        .map(|(key, number)| run.suspect("alpha", key, "violation", *number))
        .collect();
    live_on("{}", status, suspects, findings)
}

/// `live_on` defaults to two `alpha` suspects under [`key`]; `record` and `status` merge into the
/// run's record and status.
fn live_on(record: &str, status: &str, suspects: String, findings: &[String]) -> (Code, String) {
    let findings = format!(r#"{{"findings": [{}]}}"#, findings.join(", "));
    let counted = format!(
        r#"{{"profiles": {{"alpha": {{"suspects": 2, "suspect_keys": {{"{}": 2}}}}}}}}"#,
        key()
    );
    let status = text(merged(&object(&counted), &object(status)));
    let planted = Planted {
        row: "{}",
        record,
        status: &status,
        suspects: Some(suspects),
        findings: Some(findings),
        more: &[],
    };
    decided(&planted)
}

#[test]
fn a_suspect_under_the_rule_that_confirm_reproduced_breaks_the_row() {
    let key = key();
    let listed = [(key.as_str(), 7), (key.as_str(), 3)];
    let broken = live(
        "{}",
        &listed,
        &[finding("f-one", "{}"), finding("f-two", "{}")],
    );
    let detail = "2 suspects of alpha ended in the violation of the row's rule \"the rule\" (obligation 7); \
                  campaign confirm reproduced 2 as findings f-one, f-two";
    assert_eq!(broken, (BROKEN, detail.to_owned()));
    let known = format!(
        r#"{{"known": [{{"issue": 12, "keys": {{"alpha": ["{key}"]}}}}, {{"issue": 0, "keys": {{"alpha": ["{key}"]}}}},
            {{"issue": 13, "keys": {{"beta": ["{key}"]}}}}, {{"issue": 14, "keys": {{"alpha": ["x", "{key}"]}}}}]}}"#
    );
    let cited = live(&known, &listed, &[finding("f-one", "{}")]);
    let detail = "2 suspects of alpha ended in the violation of the row's rule \"the rule\" (obligation 7); \
                  campaign confirm reproduced 1 as findings f-one; the known-findings rows of #12, #14 explain \
                  them";
    assert_eq!(cited, (BROKEN, detail.to_owned()));
    let later = live(
        "{}",
        &[(key.as_str(), 3), (key.as_str(), 7)],
        &[finding("f-two", "{}"), finding("f-one", "{}")],
    );
    let detail = "2 suspects of alpha ended in the violation of the row's rule \"the rule\" (obligation 7); \
                  campaign confirm reproduced 2 as findings f-two, f-one";
    assert_eq!(later, (BROKEN, detail.to_owned()));
    let run = Run::new("r-one");
    let line = run.suspect("alpha", &key, "violation", 7);
    let twice = format!("{}{line}", line.replace(r#""seed": 5"#, r#""seed": 6"#));
    let second = live_on("{}", "{}", twice, &[finding("f-one", "{}")]);
    let detail = "2 suspects of alpha ended in the violation of the row's rule \"the rule\" (obligation 7); \
                  campaign confirm reproduced 1 as findings f-one";
    assert_eq!(second, (BROKEN, detail.to_owned()));
    let unwitnessed = r#"{"profiles": {"alpha": {"replays": 0}}}"#;
    let unreplayed = live(unwitnessed, &listed, &[finding("f-one", "{}")]);
    assert_eq!(unreplayed, (BROKEN, detail.to_owned()));
    let suspects: String = listed
        .iter()
        .map(|(key, number)| run.suspect("alpha", key, "violation", *number))
        .collect();
    let exited = live_on(
        r#"{"sweep_exit": 1}"#,
        "{}",
        suspects,
        &[finding("f-one", "{}")],
    );
    let sentence = "campaign sweep exited 1 and its totals carry none of alarm, no_pass, unreached";
    assert_eq!(exited, (INVALID, sentence.to_owned()));
}

#[test]
fn the_suspects_of_two_matched_keys_are_summed_past_2_to_the_64() {
    let key = key();
    let second = key.replace("violation: 0201", "violation: 0202");
    let status = format!(
        r#"{{"profiles": {{"alpha": {{"suspects": 18446744073709551618,
            "suspect_keys": {{"{second}": 18446744073709551616}}}}}}}}"#
    );
    let broken = live(&status, &[(key.as_str(), 7)], &[finding("f-one", "{}")]);
    let detail = "18446744073709551618 suspects of alpha ended in the violation of the row's rule \"the \
                  rule\" (obligation 7); campaign confirm reproduced 1 as findings f-one";
    assert_eq!(broken, (BROKEN, detail.to_owned()));
    let unreproduced = live(&status, &[(key.as_str(), 7)], &[]);
    let detail = "18446744073709551618 suspects of alpha carry the row's rule \"the rule\" (obligation \
                  7), and campaign confirm reproduced none of their 1 listed runs as a finding";
    assert_eq!(unreproduced, (INVALID, detail.to_owned()));
}

#[test]
fn a_finding_of_another_job_reproduces_no_listed_suspect() {
    let key = key();
    let listed = [(key.as_str(), 7), (key.as_str(), 3)];
    let unreproduced = "2 suspects of alpha carry the row's rule \"the rule\" (obligation 7), and campaign \
                        confirm reproduced none of their 2 listed runs as a finding";
    let others = [
        r#"{"verified": {"kind": "unsuccessful"}}"#,
        r#"{"verified": {"admission": {"job": {"seed": 6}}}}"#,
        r#"{"verified": {"admission": {"job": {"seed": 5.0}}}}"#,
        r#"{"verified": {"admission": {"job": {"experiment": {"campaign": "r-two"}}}}}"#,
        r#"{"verified": {"admission": {"job": {"experiment": {"profile": "beta"}}}}}"#,
        r#"{"verified": {"admission": {"job": {"experiment": {"run": 8}}}}}"#,
        r#"{"verified": {"admission": {"job": {"experiment": {"pins": {"build": "b"}}}}}}"#,
        r#"{"verified": {"admission": {"job": {"experiment": {"counts": {"restarts": 4}}}}}}"#,
        r#"{"verified": {"admission": {"job": {"experiment": {"counts": {"restarts": null}}}}}}"#,
        r#"{"verified": {"admission": {"job": {"experiment": {"counts": {"restarts": 3.0}}}}}}"#,
        r#"{"verified": {"artifact": {"summary": {"identity": "0201"}}}}"#,
        r#"{"verified": {"artifact": null}}"#,
    ];
    for change in others {
        let judged = live("{}", &listed, &[finding("f-one", change)]);
        assert_eq!(judged, (INVALID, unreproduced.to_owned()), "{change}");
    }
    let held = finding("f-one", "{}")
        .replace(r#""resolved": false, "#, "")
        .replace(r#""verified""#, r#""held": "why", "held_code": "c", "was""#);
    assert_eq!(
        live("{}", &listed, &[held]),
        (INVALID, unreproduced.to_owned())
    );
    assert_eq!(live("{}", &listed, &[]), (INVALID, unreproduced.to_owned()));
}

#[test]
fn a_violation_key_of_another_rule_or_an_unreadable_one_gives_no_break() {
    let other = key().replace("020107", "020108");
    let status = format!(
        r#"{{"profiles": {{"alpha": {{"suspect_keys": {{"{}": null, "{other}": 2}}}}}}}}"#,
        key()
    );
    let judged = live(
        &status,
        &[(other.as_str(), 7), (other.as_str(), 3)],
        &[finding("f-one", "{}")],
    );
    assert_eq!(judged.0, HELD, "{}", judged.1);
    let digest = rule_digest(&Text::from("another rule")).expect("a digest");
    let other = format!(
        "violation: 020107{}{digest}{}",
        "0".repeat(8),
        "0".repeat(10)
    );
    let status = format!(
        r#"{{"profiles": {{"alpha": {{"suspect_keys": {{"{}": null, "{other}": 2}}}}}}}}"#,
        key()
    );
    let observed = format!(
        r#"{{"verified": {{"artifact": {{"summary": {{"identity": "{}"}}}}}}}}"#,
        &other["violation: ".len()..]
    );
    let judged = live(
        &status,
        &[(other.as_str(), 7), (other.as_str(), 3)],
        &[finding("f-one", &observed)],
    );
    assert_eq!(judged.0, HELD, "{}", judged.1);
    let odd = "violation: 0201";
    let status = format!(
        r#"{{"profiles": {{"alpha": {{"suspect_keys": {{"{}": null, "{odd}": 2}}}}}}}}"#,
        key()
    );
    let judged = live(&status, &[(odd, 7), (odd, 3)], &[]);
    let sentence = "alpha counts a violation whose rule the judge cannot read: 'violation: 0201'";
    assert_eq!(judged, (INVALID, sentence.to_owned()));
    let audit = key().replace("020107", "020407");
    let status = format!(
        r#"{{"profiles": {{"alpha": {{"suspect_keys": {{"{}": null, "{audit}": 2}}}}}}}}"#,
        key()
    );
    let judged = live(&status, &[(audit.as_str(), 7), (audit.as_str(), 3)], &[]);
    assert_eq!(judged.0, HELD, "{}", judged.1);
}

/// `declared_history` judges a live run whose `alpha` is a history that declares the row's violation
/// and defaults to `caught: 8`; `entry` overrides fields in `alpha`'s status entry.
fn declared_history(entry: &str, suspects: String) -> (Code, String) {
    let record = r#"{"listing": {"alpha": {"class": "history", "cluster": false, "fails": "violation 7 the rule"}}}"#;
    let base = r#"{"profiles": {"alpha": {"failing_history": true, "history": true, "pass": 0, "covered": 0, "caught": 8}}}"#;
    let status = text(merged(
        &object(base),
        &object(&format!(r#"{{"profiles": {{"alpha": {entry}}}}}"#)),
    ));
    decided(&Planted {
        row: "{}",
        record,
        status: &status,
        suspects: Some(suspects),
        ..Planted::default()
    })
}

#[test]
fn a_shown_break_stands_ahead_of_each_reason_that_refuses_held_and_the_reasons_keep_their_order() {
    let key = key();
    let listed = [(key.as_str(), 7), (key.as_str(), 3)];
    let unread =
        r#"{"profiles": {"alpha": {"suspects": 3, "suspect_keys": {"violation: 0201": 1}}}}"#;
    let reproduced = "2 suspects of alpha ended in the violation of the row's rule \"the rule\" (obligation \
                      7); campaign confirm reproduced 1 as findings f-one";
    assert_eq!(
        live(unread, &listed, &[finding("f-one", "{}")]),
        (BROKEN, reproduced.to_owned())
    );
    let unreproduced = "2 suspects of alpha carry the row's rule \"the rule\" (obligation 7), and campaign \
                        confirm reproduced none of their 2 listed runs as a finding";
    assert_eq!(
        live(unread, &listed, &[]),
        (INVALID, unreproduced.to_owned())
    );
    let caught = "the history alpha of the scenario declares the row's violation and was caught 8 times \
                  under the row's rule \"the rule\" (obligation 7)";
    let beside = declared_history(
        r#"{"caught_rules": {"the rule": 8}, "suspects": 1, "suspect_keys": {"violation: 0201": 1}}"#,
        String::new(),
    );
    assert_eq!(beside, (BROKEN, caught.to_owned()));
    let elsewhere = declared_history(
        r#"{"caught_rules": {"another": 8}, "suspects": 1, "suspect_keys": {"violation: 0201": 1}}"#,
        String::new(),
    );
    let unreadable = "alpha counts a violation whose rule the judge cannot read: 'violation: 0201'";
    assert_eq!(elsewhere, (INVALID, unreadable.to_owned()));
    let run = Run::new("r-one");
    let suspects: String = listed
        .iter()
        .map(|(key, number)| run.suspect("alpha", key, "violation", *number))
        .collect();
    let entry = format!(
        r#"{{"caught_rules": {{"the rule": 8}}, "suspects": 2, "suspect_keys": {{"{key}": 2}}}}"#
    );
    assert_eq!(
        declared_history(&entry, suspects),
        (BROKEN, caught.to_owned())
    );
}

#[test]
fn a_history_that_declares_the_row_s_violation_breaks_it_by_a_caught_run_under_the_text() {
    let history = |entry: &str| declared_history(entry, String::new());
    let broken = "the history alpha of the scenario declares the row's violation and was caught 8 times \
                  under the row's rule \"the rule\" (obligation 7)";
    assert_eq!(
        history(r#"{"caught_rules": {"the rule": 8}}"#),
        (BROKEN, broken.to_owned())
    );
    let elsewhere = "the history alpha declares the row's violation \"the rule\" (obligation 7) and has 8 \
                     caught runs, none of which caught_rules counts under the row's text";
    assert_eq!(
        history(r#"{"caught_rules": {"another": 8}}"#),
        (INVALID, elsewhere.to_owned())
    );
    let uncaught = history(r#"{"caught": 0, "pass": 8, "caught_rules": {}}"#);
    let unmet = "minimum unmet: alpha has 0 runs under caught, and the row requires 1";
    assert_eq!(uncaught, (INVALID, unmet.to_owned()));
    let unmarked = history(r#"{"caught_rules": {"the rule": 8}, "failing_history": false}"#);
    let sentence = "the status marks alpha's failing_history False and the worker's listing declares \
                    failure of it";
    assert_eq!(unmarked, (INVALID, sentence.to_owned()));
    let other = r#"{"listing": {"alpha": {"class": "history", "cluster": false, "fails": "violation 8 the rule"}}}"#;
    let status = r#"{"profiles": {"alpha": {"failing_history": true, "history": true, "pass": 0, "covered": 0, "caught": 8, "caught_rules": {"the rule": 8}}}}"#;
    let judged = decided(&Planted {
        row: "{}",
        record: other,
        status,
        ..Planted::default()
    });
    assert_eq!(judged.0, HELD, "{}", judged.1);
}

#[test]
fn the_validity_judge_holds_a_valid_run_and_gives_no_other_verdict_of_its_own() {
    let (_run, mut evidence) = super::super::evidence_support::sweep("{}", "{}", &[]);
    let held = Validity.decide(&Object::new(), &scenario(), &mut evidence);
    let detail = Text::from("valid: alpha 8 covered of 1 required, 1 replays");
    assert_eq!(held.map_err(|verdict| told(&verdict)), Ok((HELD, detail)));
    let (_run, mut evidence) =
        super::super::evidence_support::sweep(r#"{"sweep_exit": 1}"#, "{}", &[]);
    let refused = Validity
        .decide(&Object::new(), &scenario(), &mut evidence)
        .expect_err("no verdict");
    assert_eq!(refused.code(), INVALID);
}

#[test]
fn each_judge_names_the_ledger_section_of_its_rows() {
    assert_eq!(Invariant.section(), Section::Invariants);
    assert_eq!(Validity.section(), Section::Scenarios);
}

const WIDE: &str = "18446744073709551616";

/// The fixture sets `alpha`'s `runs`, `pass`, `covered` and `next` counts to 2^64 in the status and
/// `next` to 2^64 in the run range and the history line. Across 2^64 covered passes, `alpha` reaches
/// `hits` a total of `total` times.
fn wide(total: &str) -> (Run, super::super::Evidence) {
    let run = Run::new("r-one");
    let entry = format!(
        r#"{{"runs": {WIDE}, "pass": {WIDE}, "covered": {WIDE}, "next": {WIDE},
            "reached": {{"hits": {{"runs": {WIDE}, "total": {total}}}}}}}"#
    );
    let status = format!(r#"{{"profiles": {{"alpha": {entry}}}}}"#);
    let status = merged(&run.status(), &object(&status));
    let history = run.history("alpha", WIDE);
    run.fill(&status, &history, "", r#"{"findings": []}"#);
    let range = format!(r#"{{"runs": {{"alpha": {{"next": {WIDE}}}}}}}"#);
    let evidence = run.opened(&merged(&run.record(), &object(&range)));
    (run, evidence)
}

/// `count` in `chaos/judges/core/common.py` accepts nonnegative integers, including 2^64. The script's
/// validity judge refuses a `hits.total` above `hits.runs * (2^32 - 1)`.
#[test]
fn a_sweep_of_2_to_the_64_covered_passes_is_valid_as_the_script_judges_it() {
    let (_run, mut evidence) = wide("79228162495817593519834398720");
    let held = Validity.decide(&Object::new(), &scenario(), &mut evidence);
    let detail = format!("valid: alpha {WIDE} covered of 1 required, 1 replays");
    assert_eq!(
        held.map_err(|verdict| told(&verdict)),
        Ok((HELD, Text::from(detail)))
    );
    let (_run, mut evidence) = wide("79228162495817593519834398721");
    let refused = Validity
        .decide(&Object::new(), &scenario(), &mut evidence)
        .expect_err("a total past the runs times 2^32 - 1");
    let sentence = format!(
        "alpha records {WIDE} passes that reached hits 79228162495817593519834398721 times, which no \
         sweep writes"
    );
    assert_eq!(told(&refused), (INVALID, sentence));
}
