#![cfg(target_os = "linux")]

use super::super::sweep_support::{WIDE, scenario, sweep, sweep_of, wide};
use super::Validity;
use crate::chaos_judges::core::evidence_support::{merged, object, told};
use crate::chaos_judges::core::{Family as _, HELD, INVALID, Section};
use crate::json::Object;

fn judged(record: &str, status: &str) -> (super::Code, String) {
    let (_run, mut evidence) = sweep(record, status, "");
    let read = evidence.full_run().unwrap().into_owned();
    let decided = Validity.decide(&Object::new(), &scenario(), &mut evidence);
    assert_eq!(*evidence.full_run().unwrap(), read);
    match decided {
        Ok((code, detail)) => (code, detail.to_string()),
        Err(verdict) => told(&verdict),
    }
}

#[test]
fn a_sweep_of_the_controls_is_valid_on_each_control_s_own_counts() {
    let detail = "valid: order-1 10 runs of 2 required, 1 replays, 3 link faults; order-2 8 runs of 2 required, \
                  1 replays, 2 link faults";
    assert_eq!(judged("{}", "{}"), (HELD, detail.to_owned()));
}

#[test]
fn a_control_run_s_defect_is_a_label_that_no_swept_profile_carries() {
    let (code, detail) = judged(r#"{"mode": "control", "defect": "order-1-plant"}"#, "{}");
    let label = format!("; control order-1-plant on build {}", "a".repeat(64));
    assert_eq!(code, HELD, "{detail}");
    assert!(detail.ends_with(&label), "{detail}");
}

#[test]
fn each_control_has_the_row_s_runs_a_replay_no_suspect_and_a_delivered_link_fault() {
    let refused = |status: &str| {
        let (code, detail) = judged("{}", status);
        assert_eq!(code, INVALID, "{detail}");
        detail
    };
    let few = r#"{"profiles": {"order-2": {"runs": 1, "next": 1, "caught": 1, "uncredited": {"unsuccessful: the control's plant took no effect": 0}}}, "controls": {"runs": 11, "no_effect": 5}}"#;
    let (_run, mut evidence) = super::super::sweep_support::sweep_with(
        r#"{"runs": {"order-2": {"next": 1}}}"#,
        few,
        "",
        [10, 1],
    );
    let short = Validity
        .decide(&Object::new(), &scenario(), &mut evidence)
        .expect_err("under the minimum");
    let sentence = "minimum unmet: order-2 has 1 runs, and the row requires 2";
    assert_eq!(told(&short), (INVALID, sentence.to_owned()));
    let replay = refused(r#"{"profiles": {"order-1": {"replays": 0}}}"#);
    assert_eq!(
        replay,
        "order-1 has no replay, so no run of it was shown to replay in a fresh process"
    );
    let faults = refused(r#"{"profiles": {"order-2": {"faults_delivered": 0}}}"#);
    assert_eq!(
        faults,
        "order-2 delivered no link fault, so the row's injection oracle saw no fault"
    );
    let flags = refused(r#"{"no_window": ["order-1"]}"#);
    assert_eq!(
        flags,
        "the totals carry the flags ['no_window'], and the sweep of a valid run exits 0 with none"
    );
    let alarm = refused(r#"{"alarm": "1 control runs were missed"}"#);
    assert_eq!(
        alarm,
        r#"the totals carry {"alarm": "1 control runs were missed"}"#
    );
    let floor = refused(r#"{"profiles": {"order-1": {"faults_delivered": null}}}"#);
    assert_eq!(
        floor,
        "control order-1 records faults_delivered as None, which is no count"
    );
}

#[test]
fn a_control_with_the_row_s_minimum_of_runs_and_no_caught_run_is_valid() {
    let status = r#"{"profiles": {"order-2": {"caught": 0, "caught_rules": null, "faults_delivered": 1,
            "uncredited": {"unsuccessful: the control's plant took no effect": 8}}},
        "controls": {"caught": 4, "no_effect": 13}}"#;
    let judged = |floor: u64| {
        let floor = format!(r#"{{"load_delivery": {{"min_runs_per_profile": {floor}}}}}"#);
        let row = merged(&scenario(), &object(&floor));
        let (_run, mut evidence) = sweep_of(&row, ["{}", status, ""], [10, 8], ("", "{}"));
        match Validity.decide(&Object::new(), &row, &mut evidence) {
            Ok((code, detail)) => (code, detail.to_string()),
            Err(verdict) => told(&verdict),
        }
    };
    let detail = "valid: order-1 10 runs of 8 required, 1 replays, 3 link faults; order-2 8 runs of 8 required, \
                  1 replays, 1 link faults";
    assert_eq!(judged(8), (HELD, detail.to_owned()));
    let sentence = "minimum unmet: order-2 has 8 runs, and the row requires 9";
    assert_eq!(judged(9), (INVALID, sentence.to_owned()));
}

#[test]
fn a_record_that_an_ordering_check_refuses_makes_the_run_invalid() {
    let class = judged(r#"{"listing": {"order-1": {"class": "cluster"}}}"#, "{}");
    let sentence = "run.json's listing does not list order-1 as a control: {'class': 'cluster', 'cluster': True, 'fails': None}";
    assert_eq!(class, (INVALID, sentence.to_owned()));
    let length = r#"{"profiles": {"order-2": {"runs": 7,
            "uncredited": {"unsuccessful: the control's plant took no effect": 6}}},
        "controls": {"runs": 17, "no_effect": 11}}"#;
    let sentence = "scope: the status counts 7 runs of order-2, and its run range holds 8";
    assert_eq!(judged("{}", length), (INVALID, sentence.to_owned()));
    let split = judged("{}", r#"{"controls": {"no_effect": 13, "other": 0}}"#);
    let sentence = "the status's controls count 0 missed, 13 with no effect and 0 under other endings, and its \
                    entries marked as controls hold 0 missed, 12 with no effect and 1 under other endings";
    assert_eq!(split, (INVALID, sentence.to_owned()));
}

#[test]
fn a_status_given_by_an_enclosing_judgement_is_the_one_judged_and_stays_given() {
    let (_run, mut evidence) = sweep("{}", "{}", "");
    let read = evidence.status().expect("the status reads");
    let record = evidence.full_run().unwrap().into_owned();
    let mut given = |changes: &str| {
        let given = merged(&read, &object(changes));
        let inside = evidence.judged_as(record.clone(), Some(given.clone()), |evidence| {
            let decided = Validity
                .decide(&Object::new(), &scenario(), evidence)
                .map(|(code, _)| code)
                .map_err(|verdict| told(&verdict));
            (decided, evidence.status())
        });
        assert_eq!(
            inside.1.map_err(|verdict| told(&verdict)),
            Ok(given),
            "{changes}"
        );
        inside.0
    };
    let sentence =
        "the totals carry the flags ['no_window'], and the sweep of a valid run exits 0 with none";
    assert_eq!(
        given(r#"{"no_window": ["order-1"]}"#),
        Err((INVALID, sentence.to_owned()))
    );
    assert_eq!(given(r#"{"note": "given"}"#), Ok(HELD));
    assert_eq!(
        evidence.status().map_err(|verdict| told(&verdict)),
        Ok(read)
    );
}

#[test]
fn the_judge_names_the_scenarios_section() {
    assert_eq!(Validity.section(), Section::Scenarios);
}

#[test]
fn a_control_with_a_listed_suspect_is_invalid_with_its_first_key() {
    let run = super::super::super::core::evidence_support::Run::new("r-one");
    let lines = format!(
        "{}{}",
        run.suspect("order-2", "violation: b", "violation", 3),
        run.suspect("order-2", "violation: a", "violation", 4)
    );
    let status = r#"{"profiles": {"order-2": {"suspects": 2, "suspect_keys": {"violation: b": 1, "violation: a": 1}}}}"#;
    let (_run, mut evidence) = sweep("{}", status, &lines);
    let refused = Validity
        .decide(&Object::new(), &scenario(), &mut evidence)
        .expect_err("a suspect");
    assert_eq!(
        told(&refused),
        (
            INVALID,
            "order-2 lists 2 suspects: ['violation: a']".to_owned()
        )
    );
}

/// The expected details match `decide` in `chaos/judges/ordering/validity.py` under Python 3.9.25.
/// Python 3.9.25 escapes U+0378 (unassigned) and U+1FAD7 (assigned in Unicode 14.0). The
/// 300-character limit applies after escaping, so a detail can end partway through an escape.
#[test]
fn a_control_s_first_suspect_key_is_quoted_as_python_3_9_escapes_it() {
    let run = super::super::super::core::evidence_support::Run::new("r-one");
    let listed = |keys: &[&str], status: &str| {
        let lines: String = keys
            .iter()
            .zip(3..)
            .map(|(key, at)| run.suspect("order-1", key, "violation", at))
            .collect();
        let (_run, mut evidence) = sweep("{}", status, &lines);
        let refused = Validity
            .decide(&Object::new(), &scenario(), &mut evidence)
            .expect_err("a suspect");
        told(&refused)
    };
    let keys = ["violation: b\u{378}", "violation: a\u{378}\u{1fad7}"];
    let status = r#"{"profiles": {"order-1": {"suspects": 2,
        "suspect_keys": {"violation: b\u0378": 1, "violation: a\u0378\ud83e\uded7": 1}}}}"#;
    let sentence = r"order-1 lists 2 suspects: ['violation: a\u0378\U0001fad7']";
    assert_eq!(listed(&keys, status), (INVALID, sentence.to_owned()));
    let key = format!("violation: {}", "\u{378}".repeat(300));
    let status = format!(
        r#"{{"profiles": {{"order-1": {{"suspects": 1, "suspect_keys": {{"violation: {}": 1}}}}}}}}"#,
        r"\u0378".repeat(300)
    );
    let whole = format!(
        "order-1 lists 1 suspects: ['violation: {}",
        r"\u0378".repeat(300)
    );
    let sentence: String = whole.chars().take(300).collect();
    assert!(sentence.ends_with(r"8\u0378\u0378\u0"));
    assert_eq!(listed(&[&key], &status), (INVALID, sentence));
}

/// `count` in `chaos/judges/core/common.py` accepts nonnegative integers, including 2^64, and `decide`
/// in `chaos/judges/ordering/validity.py` writes each control's runs into the detail.
#[test]
fn a_control_of_2_to_the_64_runs_is_valid_as_the_script_judges_it() {
    let (_run, mut evidence) = wide();
    let held = Validity.decide(&Object::new(), &scenario(), &mut evidence);
    let detail = format!(
        "valid: order-1 {WIDE} runs of 2 required, 1 replays, 3 link faults; order-2 8 runs of 2 \
         required, 1 replays, 2 link faults"
    );
    assert_eq!(
        held.map(|(code, detail)| (code, detail.to_string()))
            .map_err(|verdict| told(&verdict)),
        Ok((HELD, detail))
    );
}
