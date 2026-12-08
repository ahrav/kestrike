#![cfg(target_os = "linux")]

use super::super::evidence_support::{CONTROL, Run, merged, object, scenario, sweep, told};
use super::super::{INCOMPLETE, INVALID};
use super::{SWEEP_FLAGS, held_run, reached, trusted, validity, witnessed};
use crate::json::{Object, Value};

fn judged(record: &str, status: &str) -> Result<String, String> {
    let profiles = object(record).get("profiles").cloned();
    let swept = profiles.is_some_and(|profiles| crate::json::line(&profiles).contains("d-one"));
    let more: &[(&str, u64)] = if swept { &[("d-one", 4)] } else { &[] };
    let (_run, mut evidence) = sweep(record, status, more);
    let valid = validity(&scenario(), &mut evidence);
    valid.map(|detail| detail.to_string()).map_err(|verdict| {
        let (code, detail) = told(&verdict);
        assert_eq!(code, INVALID, "{detail}");
        detail
    })
}

fn control(record: &str, status: &str) -> Result<String, String> {
    let record = merged(&object(CONTROL.0), &object(record));
    let status = merged(&object(CONTROL.1), &object(status));
    let text = |object: Object| crate::json::line(&crate::json::Value::Object(object));
    judged(&text(record), &text(status))
}

#[test]
fn a_sound_sweep_is_valid_with_one_clause_for_each_rule_it_met() {
    assert_eq!(
        judged("{}", "{}"),
        Ok("valid: alpha 8 covered of 1 required, 1 replays".to_owned())
    );
    let controlled = "valid: alpha 8 covered of 1 required, 1 replays; 4 control runs, 3 caught; control \
                      d-one 4 runs, 2 replays, none missed";
    assert_eq!(control("{}", "{}"), Ok(controlled.to_owned()));
}

#[test]
fn the_totals_carry_no_verdict_flag_and_the_sweep_exited_0() {
    let flags = [
        (r#"{"alarm": false}"#, r#"{"alarm": false}"#),
        (
            r#"{"unreached": {"alpha": ["hits"]}, "no_pass": []}"#,
            r#"{"no_pass": [], "unreached": {"alpha": ["hits"]}}"#,
        ),
    ];
    for (status, carried) in flags {
        assert_eq!(
            judged("{}", status),
            Err(format!("the totals carry {carried}")),
            "{status}"
        );
    }
    let long = format!(r#"{{"alarm": "{}"}}"#, "x".repeat(400));
    let detail = judged("{}", &long).expect_err("refused");
    assert_eq!(detail.len(), "the totals carry ".len() + 300);
    let exit = "campaign sweep exited 1 and its totals carry none of alarm, no_pass, unreached";
    assert_eq!(judged(r#"{"sweep_exit": 1}"#, "{}"), Err(exit.to_owned()));
    let flagged = judged(
        r#"{"sweep_exit": 1}"#,
        r#"{"alarm": "1 control runs were missed"}"#,
    );
    assert_eq!(
        flagged,
        Err(r#"the totals carry {"alarm": "1 control runs were missed"}"#.to_owned())
    );
    for flag in SWEEP_FLAGS {
        let run = Run::new("r-one");
        let mut status = run.status();
        status.insert(flag, Value::Null);
        run.fill(&status, &run.history("alpha", 8), "", r#"{"findings": []}"#);
        let mut evidence = run.opened(&run.record());
        let refused = validity(&scenario(), &mut evidence).expect_err("a null flag");
        let carried = format!(r#"the totals carry {{"{flag}": null}}"#);
        assert_eq!(told(&refused), (INVALID, carried));
    }
}

#[test]
fn a_control_run_swept_its_defect_with_runs_a_replay_no_miss_and_violations_alone() {
    let label = r#"{"profiles": ["alpha"], "runs": {"d-one": null}, "commands": {"sweep": ["/c", "sweep",
        "--root", "/roots/r", "--archive", "/a", "--campaign", "r-one", "--profiles", "alpha",
        "--workers", "2", "--batch", "5", "--for", "10", "--set", "restarts=3"]}}"#;
    let unswept = control(label, "{}");
    assert_eq!(
        unswept,
        Err("the control d-one is the run's label and no swept profile".to_owned())
    );
    let rule = "; a valid control run has runs, a replay and no miss";
    let counts = [
        (
            r#"{"runs": 0, "caught": 0, "caught_rules": {"the rule": 0}, "uncredited": {"no effect": 0}}"#,
            r#"{"runs": 0, "caught": 0, "no_effect": 0}"#,
            "0 runs, 2 replays and 0 missed",
        ),
        (r#"{"replays": 0}"#, "{}", "4 runs, 0 replays and 0 missed"),
    ];
    for (entry, totals, words) in counts {
        let status = format!(r#"{{"profiles": {{"d-one": {entry}}}, "controls": {totals}}}"#);
        assert_eq!(
            control("{}", &status),
            Err(format!("the control d-one has {words}{rule}")),
            "{entry}"
        );
    }
    let missed = control(
        "{}",
        r#"{"profiles": {"d-one": {"missed": 1, "caught": 2, "caught_rules": {"the rule": 2}}}, "controls": {"caught": 2, "missed": 1}}"#,
    );
    assert_eq!(
        missed,
        Err(format!(
            "the control d-one has 4 runs, 2 replays and 1 missed{rule}"
        ))
    );
    let ended = control(
        "{}",
        r#"{"profiles": {"d-one": {"suspects": 1, "suspect_keys": {"limit: wall": 1}}}}"#,
    );
    let sentence = "the control d-one has a suspect of class 'limit': a run or replay of it ended other than \
                    by its own exit, so it is no replay of the control";
    assert_eq!(ended, Err(sentence.to_owned()));
    let class = format!("\u{e9}{}d", "c".repeat(119));
    let long = control(
        "{}",
        &format!(
            r#"{{"profiles": {{"d-one": {{"suspects": 1, "suspect_keys": {{"{class}: wall": 1}}}}}}}}"#
        ),
    );
    let cut = format!(
        "the control d-one has a suspect of class '\u{e9}{}': ",
        "c".repeat(119)
    );
    assert!(long.expect_err("a long class").starts_with(&cut));
    let violations = r#"{"suspects": 1, "suspect_keys": {"violation: z": 1}}"#;
    let violated = control(
        "{}",
        &format!(r#"{{"profiles": {{"alpha": {violations}, "d-one": {violations}}}}}"#),
    );
    assert_eq!(violated, control("{}", "{}"));
    assert!(violated.is_ok());
}

#[test]
fn no_entry_of_the_status_counts_a_missed_run() {
    let status = r#"{"profiles": {"gamma": {"control": true, "runs": 2, "caught": 1, "missed": 1, "next": 0,
        "suspects": 0, "suspect_keys": {}, "uncredited": {}}},
        "controls": {"profiles": 1, "runs": 2, "caught": 1, "missed": 1}}"#;
    let sentence = "gamma counts 1 missed runs: a control's plant met no check, or a history that declares \
                    its failure passed";
    assert_eq!(judged("{}", status), Err(sentence.to_owned()));
    let none = judged("{}", r#"{"profiles": {"alpha": {"missed": null}}}"#);
    assert_eq!(
        none,
        Err("profile alpha records missed as None, which is no count".to_owned())
    );
}

#[test]
fn each_profile_meets_the_minimum_of_its_kind_with_a_replay_and_violations_alone() {
    let unmet = |status: &str, record: &str| judged(record, status).expect_err("unmet");
    let covered = unmet(r#"{"profiles": {"alpha": {"covered": 0}}}"#, "{}");
    assert_eq!(
        covered,
        "minimum unmet: alpha has 0 runs under covered, and the row requires 1"
    );
    let plain = r#"{"listing": {"alpha": {"class": "plain", "cluster": false}}}"#;
    let passes = unmet(
        r#"{"profiles": {"alpha": {"pass": 0, "covered": 0}}}"#,
        plain,
    );
    assert_eq!(
        passes,
        "minimum unmet: alpha has 0 runs under pass, and the row requires 1"
    );
    assert_eq!(
        judged(plain, "{}"),
        Ok("valid: alpha 8 pass of 1 required, 1 replays".to_owned())
    );
    let history = r#"{"listing": {"alpha": {"class": "history", "cluster": true, "fails": "violation 7 r"}}}"#;
    let failing = r#"{"profiles": {"alpha": {"failing_history": true, "history": true}}}"#;
    let caught = unmet(failing, history);
    assert_eq!(
        caught,
        "minimum unmet: alpha has 0 runs under caught, and the row requires 1"
    );
    let replay = unmet(r#"{"profiles": {"alpha": {"replays": 0}}}"#, "{}");
    assert_eq!(
        replay,
        "alpha has no replay, so no run of it was shown to replay in a fresh process"
    );
    let (_run, evidence) = sweep("{}", "{}", &[]);
    let status = object(
        r#"{"profiles": {"alpha": {"covered": 8, "replays": 1, "suspect_keys": {"violation: z": 1, "limit: b": 1, "limit: a": 2}}}}"#,
    );
    let other = witnessed(&scenario(), &evidence, &status).expect_err("another class");
    let sentence = "alpha has a suspect of another class than violation: limit: a";
    assert_eq!(told(&other), (INVALID, sentence.to_owned()));
    let key = format!("limit: \u{e9}{}z", "k".repeat(192));
    let long = format!(
        r#"{{"profiles": {{"alpha": {{"covered": 8, "replays": 1, "suspect_keys": {{"{key}": 1}}}}}}}}"#
    );
    let other = witnessed(&scenario(), &evidence, &object(&long)).expect_err("a long key");
    let cut = format!(
        "{}limit: \u{e9}{}",
        &sentence[..sentence.len() - 8],
        "k".repeat(192)
    );
    assert_eq!(told(&other), (INVALID, cut));
    let absent =
        witnessed(&scenario(), &evidence, &object(r#"{"profiles": {}}"#)).expect_err("no entry");
    let sentence = "the status holds no entry for the scenario's profile alpha";
    assert_eq!(told(&absent), (INVALID, sentence.to_owned()));
}

fn reach_of(row: &str, status: &str) -> Result<Vec<String>, String> {
    let (_run, evidence) = sweep("{}", "{}", &[]);
    let row = merged(&scenario(), &object(row));
    let status = merged(&object(r#"{"profiles": {"alpha": {}}}"#), &object(status));
    let parts = reached(&row, &evidence, &status);
    parts
        .map(|parts| parts.iter().map(ToString::to_string).collect())
        .map_err(|verdict| {
            let (code, detail) = told(&verdict);
            assert_eq!(code, INVALID, "{detail}");
            detail
        })
}

#[test]
fn a_faulted_row_names_a_reach_event_and_each_cluster_profile_meets_each_minimum() {
    assert_eq!(reach_of("{}", "{}"), Ok(Vec::new()));
    assert_eq!(reach_of(r#"{"reach": null}"#, "{}"), Ok(Vec::new()));
    let (_run, evidence) = sweep("{}", "{}", &[]);
    let mut null = scenario();
    null.insert("reach", Value::Null);
    let refused = reached(&null, &evidence, &object(r#"{"profiles": {"alpha": {}}}"#));
    let sentence = "s-one: reach is no object or fault names no kind";
    assert_eq!(
        refused.map_err(|verdict| told(&verdict)),
        Err((INVALID, sentence.to_owned()))
    );
    assert_eq!(
        reach_of(r#"{"reach": {"text": "words"}}"#, "{}"),
        Ok(Vec::new())
    );
    let form = Err("s-one: reach is no object or fault names no kind".to_owned());
    assert_eq!(reach_of(r#"{"reach": []}"#, "{}"), form);
    assert_eq!(reach_of(r#"{"fault": null}"#, "{}"), form);
    assert_eq!(reach_of(r#"{"fault": {"kind": 7}}"#, "{}"), form);
    let undelivered = |kind: &str| {
        Err(format!(
            "s-one: the row's fault {kind} names no reach event the core judge counts, so no run of it \
             shows the fault delivered"
        ))
    };
    assert_eq!(
        reach_of(r#"{"fault": {"kind": "crash"}}"#, "{}"),
        undelivered("crash")
    );
    let links = r#"{"fault": {"kind": "link-faults"}, "reach": {"hits": 1}}"#;
    assert_eq!(reach_of(links, "{}"), undelivered("link-faults"));
    let row =
        r#"{"fault": {"kind": "link-faults"}, "reach": {"hits": 2, "faults": 1, "text": "t"}}"#;
    let met =
        r#"{"profiles": {"alpha": {"reached": {"hits": {"runs": 2}, "faults": {"runs": 1}}}}}"#;
    assert_eq!(
        reach_of(row, met),
        Ok(vec!["reached faults, hits".to_owned()])
    );
    let short =
        r#"{"profiles": {"alpha": {"reached": {"hits": {"runs": 1}, "faults": {"runs": 1}}}}}"#;
    let unmet = "reach unmet: 1 covered passes of alpha reached hits, and the row requires 2";
    assert_eq!(reach_of(row, short), Err(unmet.to_owned()));
    let none = "alpha's reached.faults records runs as None, which is no count";
    assert_eq!(reach_of(row, "{}"), Err(none.to_owned()));
    let floor = "s-one: reach.hits is 0: a minimum is an integer of at least 1";
    assert_eq!(
        reach_of(r#"{"reach": {"hits": 0}}"#, met),
        Err(floor.to_owned())
    );
}

#[test]
fn reach_events_need_a_cluster_profile_of_the_scenario() {
    let plain = r#"{"listing": {"alpha": {"class": "plain", "cluster": false}}}"#;
    let (_run, evidence) = sweep(plain, "{}", &[]);
    let row = merged(&scenario(), &object(r#"{"reach": {"hits": 1}}"#));
    let status = object(r#"{"profiles": {"alpha": {}}}"#);
    let refused = reached(&row, &evidence, &status).expect_err("no cluster profile");
    let sentence = "the row's reach names coverage events and no profile of the scenario is a cluster \
                    profile";
    assert_eq!(told(&refused), (INVALID, sentence.to_owned()));
}

#[test]
fn a_root_with_controls_has_control_runs_and_a_caught_one() {
    let held = |status: &str| {
        let (run, evidence) = sweep("{}", "{}", &[]);
        let status = merged(&run.status(), &object(status));
        let detail = held_run(&scenario(), &evidence, &status);
        detail.map(|detail| detail.to_string()).map_err(|verdict| {
            let (code, detail) = told(&verdict);
            assert_eq!(code, INVALID, "{detail}");
            detail
        })
    };
    let entry = r#""profiles": {"gamma": {"control": true}}"#;
    let counted = held(r#"{"controls": {"runs": 5, "caught": 2}}"#);
    let clause = "valid: alpha 8 covered of 1 required, 1 replays; 5 control runs, 2 caught";
    assert_eq!(counted, Ok(clause.to_owned()));
    let none = held(&format!("{{{entry}}}"));
    let sentence = "the root holds controls of the scenario's profiles and controls.runs is 0";
    assert_eq!(none, Err(sentence.to_owned()));
    let uncaught = held(&format!(r#"{{{entry}, "controls": {{"runs": 5}}}}"#));
    let sentence = "the root's 5 control runs caught none, so no check of this build was shown to fail on a \
                    planted defect";
    assert_eq!(uncaught, Err(sentence.to_owned()));
    let totals = held(r#"{"controls": null}"#);
    let sentence = "the status's controls records runs as None, which is no count";
    assert_eq!(totals, Err(sentence.to_owned()));
}

#[test]
fn trusted_returns_the_status_that_recorded_gave() {
    let (run, mut evidence) = sweep("{}", "{}", &[]);
    assert_eq!(
        trusted(&scenario(), &mut evidence).map_err(|v| told(&v)),
        Ok(run.status())
    );
    let (_run, mut stopped) = sweep(r#"{"complete": false}"#, "{}", &[]);
    let unfinished = validity(&scenario(), &mut stopped).expect_err("an unfinished run");
    assert_eq!(unfinished.code(), INCOMPLETE);
    let build = format!(r#"{{"root_build": "{}"}}"#, "b".repeat(64));
    let sentence = format!(
        "the root names build '{}' and the archive's build is {}",
        "b".repeat(64),
        "a".repeat(64)
    );
    assert_eq!(judged(&build, "{}"), Err(sentence));
    let fault = r#"{"fault": {"kind": "link-faults"}, "reach": {"faults": 2}}"#;
    let row = merged(&scenario(), &object(fault));
    let record = format!(
        r#"{{"scenario_row": "{}"}}"#,
        super::super::row_digest(&row)
    );
    let reach = |runs: u64| {
        let status = format!(
            r#"{{"profiles": {{"alpha": {{"reached": {{"faults": {{"runs": {runs}, "total": 2}}}}}}}}}}"#
        );
        let (_run, mut evidence) = sweep(&record, &status, &[]);
        let valid = validity(&row, &mut evidence);
        valid.map(|detail| detail.to_string()).map_err(|v| told(&v))
    };
    let met = "valid: alpha 8 covered of 1 required, 1 replays; reached faults";
    assert_eq!(reach(2), Ok(met.to_owned()));
    let unmet = "reach unmet: 1 covered passes of alpha reached faults, and the row requires 2";
    assert_eq!(reach(1), Err((INVALID, unmet.to_owned())));
}
