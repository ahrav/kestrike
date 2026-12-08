#![cfg(target_os = "linux")]

use super::super::super::core::evidence_support::{merged, object};
use super::super::super::core::{
    BROKEN, Code, Count, Family as _, HELD, INCOMPLETE, INVALID, Section,
};
use super::super::shared::SCOPE;
use super::super::sweep_support::{
    CONTROL, ENTRY, LABEL, NONE, RULE, judged, judged_on, row, scenario, sweep,
};
use super::{Reach, disagreement, listed, planted};
use crate::json::{Text, Value};

const ZERO: &str = r#"{"runs": 0, "total": 0}"#;
const EXIT_1: &str = r#"{"sweep_exit": 1}"#;

fn reach(record: &str, status: &str) -> (Code, String) {
    judged(&mut Reach, &row(), record, status, "")
}

fn refused(record: &str, status: &str) -> String {
    let (code, detail) = reach(record, status);
    assert_eq!(code, INVALID, "{detail}");
    detail
}

fn on_row(changes: &str) -> (Code, String) {
    let row = merged(&row(), &object(changes));
    judged(&mut Reach, &row, "{}", "{}", "")
}

/// `zero` returns a JSON member fragment for insertion inside a status object.
fn zero(profile: &str, event: &str) -> String {
    format!(r#""profiles": {{"{profile}": {{"reached": {{"{event}": {ZERO}}}}}}}"#)
}

#[test]
fn a_sweep_whose_profiles_reach_each_required_event_at_the_floor_is_held() {
    let head = "required events reached: no unreached, no_pass or alarm; each profile has at least 64 \
                covered passes and, for each coverage counter outside the excused pairs, a covered pass \
                that reached it: ";
    let parts = "cluster-swarm 80 covered passes; cluster-broad 80 covered passes; cluster-pressure 80 \
                 covered passes; reached faults";
    assert_eq!(reach("{}", "{}"), (HELD, format!("{head}{parts}; {NONE}")));
    assert_eq!(Reach.scope(), Some(SCOPE));
    assert_eq!(Reach.section(), Section::Invariants);
    let at_floor = r#"{"profiles": {"cluster-broad": {"covered": 64}}}"#;
    let (code, detail) = reach("{}", at_floor);
    assert_eq!(code, HELD, "{detail}");
    assert!(
        detail.contains("cluster-broad 64 covered passes"),
        "{detail}"
    );
}

#[test]
fn the_held_detail_opens_with_the_row_s_witness_text_as_it_reads() {
    let absent = on_row(r#"{"witness": null}"#).1;
    assert!(absent.starts_with(": no unreached"), "{absent}");
    let number = on_row(r#"{"witness": {"expect": 5}}"#).1;
    assert!(number.starts_with("5: no unreached"), "{number}");
}

#[test]
fn a_listed_profile_of_the_scenario_breaks_the_row_with_its_property_text() {
    let listed = format!(
        r#"{{"unreached": {{"cluster-swarm": ["hits"]}}, {}}}"#,
        zero("cluster-swarm", "hits")
    );
    let tail = format!("; the row's property: \"{RULE}\"; {NONE}");
    let expected = format!("unreached cluster-swarm: hits{tail}");
    assert_eq!(reach(EXIT_1, &listed), (BROKEN, expected));
    let zeros: Vec<String> = super::COVERAGE
        .iter()
        .map(|event| format!(r#""{event}": {ZERO}"#))
        .collect();
    let unpassed = format!(
        r#"{{"no_pass": ["cluster-broad"], "profiles": {{"cluster-broad": {{"pass": 0, "covered": 0,
            "reached": {{{}}}}}}}}}"#,
        zeros.join(", ")
    );
    let expected = format!("no_pass cluster-broad{tail}");
    assert_eq!(reach(EXIT_1, &unpassed), (BROKEN, expected));
}

#[test]
fn a_control_is_broken_on_its_planted_pair_which_its_detail_names_first() {
    let tail = format!("; the row's property: \"{RULE}\"; {NONE}");
    let expected = format!("unreached cluster-pressure: invalidated{tail}");
    assert_eq!(reach(CONTROL.0, CONTROL.1), (BROKEN, expected));
    let both = format!(
        r#"{{"unreached": {{"cluster-pressure": ["hits", "invalidated"]}}, {}}}"#,
        zero("cluster-pressure", "hits")
    );
    let expected = format!("unreached cluster-pressure: invalidated, hits{tail}");
    assert_eq!(reach(CONTROL.0, &both), (BROKEN, expected));
}

#[test]
fn a_profile_under_the_floor_with_no_listed_break_is_incomplete() {
    let short = r#"{"profiles": {"cluster-broad": {"covered": 63}, "cluster-pressure": {"covered": 60,
        "reached": {"cancelled": {"runs": 3, "total": 3}}}}}"#;
    let expected = "covered passes under the row's floor of 64: cluster-broad 63, cluster-pressure 60, so \
                    the required-event gate was not armed for each profile; excused pairs reached: \
                    cluster-pressure: cancelled by 3 covered passes";
    assert_eq!(reach("{}", short), (INCOMPLETE, expected.to_owned()));
}

#[test]
fn an_unreached_entry_that_the_counts_or_the_table_contradict_is_invalid() {
    let listed = r#"{"unreached": {"cluster-swarm": ["hits"]}}"#;
    assert_eq!(
        refused(EXIT_1, listed),
        "the status lists cluster-swarm: hits under unreached, and 50 covered passes reached it"
    );
    let under = format!(
        r#"{{"unreached": {{"cluster-swarm": ["hits"]}}, "profiles": {{"cluster-swarm": {{"covered": 63,
            "reached": {{"hits": {ZERO}}}}}}}}}"#
    );
    assert_eq!(
        refused(EXIT_1, &under),
        "the status lists cluster-swarm: hits under unreached, and the profile is under the row's \
         covered-pass floor, where the gate is not armed"
    );
    assert_eq!(
        refused(EXIT_1, CONTROL.1),
        "the status lists cluster-pressure: invalidated under unreached, and the committed table excuses \
         it, and the run's table requires it only in the control that plants it"
    );
}

#[test]
fn a_required_event_that_no_pass_reached_and_the_status_does_not_list_is_invalid() {
    let silent = format!("{{{}}}", zero("cluster-swarm", "hits"));
    assert_eq!(
        refused("{}", &silent),
        "no covered pass of cluster-swarm reached hits, which the committed table requires, and the status \
         lists no unreached entry for it"
    );
    let under = r#"{"profiles": {"cluster-swarm": {"covered": 63, "reached": {"reused": {"runs": 0, "total": 0}}}}}"#;
    assert_eq!(reach("{}", under).0, INCOMPLETE);
}

#[test]
fn a_control_whose_sweep_does_not_show_its_planted_pair_is_invalid() {
    let clean = r#"{"mode": "control", "defect": "requires-invalidated-of-cluster-pressure"}"#;
    assert_eq!(
        refused(clean, "{}"),
        "the control's sweep lists no unreached entry for its planted pair cluster-pressure: invalidated, \
         which no covered pass reached, so the plant shows no effect"
    );
    let reached = r#""cluster-pressure": {"reached": {"invalidated": {"runs": 5, "total": 5}}}"#;
    let other = format!(
        r#"{{"unreached": {{"cluster-swarm": ["hits"]}}, "profiles": {{{reached},
            "cluster-swarm": {{"reached": {{"hits": {ZERO}}}}}}}}}"#
    );
    assert_eq!(
        refused(CONTROL.0, &other),
        "the control's sweep lists unreached cluster-swarm: hits and not its planted pair \
         cluster-pressure: invalidated, so the break is no effect of the plant"
    );
    let none = format!(r#"{{"profiles": {{{reached}}}}}"#);
    assert_eq!(
        refused(clean, &none),
        "the control's sweep lists no unreached entry, so its planted pair cluster-pressure: invalidated \
         shows no effect"
    );
}

#[test]
fn reach_keys_that_name_no_profile_of_the_scenario_are_invalid() {
    let outside = r#"{"no_pass": ["h-one"], "profiles": {"h-one": {"control": false, "runs": 70,
        "pass": 0, "covered": 0, "caught": 0, "replays": 0, "missed": 0, "next": 70, "suspects": 0,
        "suspect_keys": {}, "uncredited": {}, "reached": {}}}}"#;
    assert_eq!(
        refused(EXIT_1, outside),
        "campaign sweep exited 1 on unreached [] and no_pass [\"h-one\"], which name no profile of the \
         scenario"
    );
}

#[test]
fn the_row_states_the_floor_the_scenario_states_one_reaching_pass_and_a_property_text() {
    let told = |changes: &str| {
        let (code, detail) = on_row(changes);
        assert_eq!(code, INVALID, "{detail}");
        detail
    };
    assert_eq!(
        told(r#"{"threshold": {"min_reaching_passes": 2}}"#),
        "i-reach: threshold.min_reaching_passes is 2, and the gate reads one covered pass as reaching an \
         event"
    );
    assert_eq!(
        told(r#"{"threshold": {"min_covered_passes": 65}}"#),
        "s-reach: load_delivery.min_covered_per_profile is 64, and the row's covered-pass floor is 65"
    );
    assert_eq!(
        told(r#"{"threshold": {"min_covered_passes": 0}}"#),
        "i-reach: threshold.min_covered_passes is 0: a minimum is an integer of at least 1"
    );
    for text in [r#"{"property": {"text": ""}}"#, r#"{"property": null}"#] {
        assert_eq!(told(text), "i-reach: the row holds no property text");
    }
}

#[test]
fn a_scenario_profile_without_a_row_of_the_table_is_invalid() {
    let mut wider = scenario();
    let load = r#"{"reference": "cluster-swarm,cluster-broad,cluster-pressure,alpha; one more",
        "workers": 2, "batch_s": 5, "for_s": 10, "count_restarts": 3}"#;
    wider.insert("load", Value::Object(object(load)));
    let record = r#"{"profiles": ["cluster-swarm", "cluster-broad", "cluster-pressure", "alpha"],
        "runs": {"alpha": {"first": 0, "next": 100}},
        "listing": {"alpha": {"class": "live", "cluster": true, "fails": null}},
        "commands": {"sweep": ["/c", "sweep", "--root", "/roots/r", "--archive", "/a", "--campaign", "r-one",
            "--profiles", "cluster-swarm,cluster-broad,cluster-pressure,alpha", "--workers", "2",
            "--batch", "5", "--for", "10", "--set", "restarts=3"]}}"#;
    let status = format!(r#"{{"profiles": {{"alpha": {ENTRY}}}}}"#);
    let (code, detail) = judged_on(&mut Reach, &row(), &wider, [record, &status, ""]);
    let expected = "the committed required-event table has no row for the scenario's profile alpha";
    assert_eq!((code, detail.as_str()), (INVALID, expected));
}

fn plant_of(label: &str) -> Result<Option<(&'static str, &'static str)>, String> {
    let record = format!(r#"{{"mode": "control", "defect": "{label}"}}"#);
    let (_run, evidence) = sweep(&record, "{}", "");
    let row = merged(
        &row(),
        &object(&format!(r#"{{"control": {{"defect": "{label}"}}}}"#)),
    );
    planted(&row, &evidence).map_err(|verdict| verdict.detail().to_string())
}

#[test]
fn a_control_s_label_names_an_excused_pair_of_the_table() {
    let (_run, live) = sweep("{}", "{}", "");
    assert_eq!(planted(&row(), &live), Ok(None));
    assert_eq!(
        plant_of(LABEL),
        Ok(Some(("cluster-pressure", "invalidated")))
    );
    assert_eq!(
        plant_of("requires-cancelled-of-cluster-pressure"),
        Ok(Some(("cluster-pressure", "cancelled")))
    );
    let no_form = "i-reach: control.defect names no pair as requires-<event>-of-<profile>";
    for label in [
        "invalidated-of-cluster-pressure",
        "requires-invalidated",
        "requires-a1-of-cluster-pressure",
        "requires-in-validated-of-cluster-pressure",
        "requires-of-cluster-pressure",
    ] {
        assert_eq!(plant_of(label), Err(no_form.to_owned()), "{label}");
    }
    for (label, pair) in [
        (
            "requires-hits-of-cluster-pressure",
            "cluster-pressure: hits",
        ),
        (
            "requires-invalidated-of-cluster-swarm",
            "cluster-swarm: invalidated",
        ),
        ("requires-invalidated-of-alpha", "alpha: invalidated"),
        (
            "requires-invalidated-of-cluster-pressure-of-x",
            "cluster-pressure-of-x: invalidated",
        ),
    ] {
        let expected = format!(
            "i-reach: control.defect plants {pair}, and the committed table excuses no such pair"
        );
        assert_eq!(plant_of(label), Err(expected), "{label}");
    }
    let (_run, control) = sweep(CONTROL.0, CONTROL.1, "");
    let other = merged(&row(), &object(r#"{"control": {"defect": 5}}"#));
    let refused = planted(&other, &control).expect_err("another defect");
    assert_eq!(
        refused.detail().to_string(),
        format!("the control run's defect \"{LABEL}\" is not the row's control 5")
    );
}

#[test]
fn an_unreached_entry_disagrees_under_the_floor_then_on_a_reaching_pass_then_on_an_excuse() {
    let floor = "the profile is under the row's covered-pass floor, where the gate is not armed";
    let (none, three) = (Count::ZERO, Count::from(3));
    assert_eq!(disagreement(&three, false, false).as_deref(), Some(floor));
    assert_eq!(
        disagreement(&three, true, false).as_deref(),
        Some("3 covered passes reached it")
    );
    let excused = disagreement(&none, true, false).expect("an excused event");
    assert!(
        excused.starts_with("the committed table excuses it"),
        "{excused}"
    );
    assert_eq!(disagreement(&none, true, true), None);
}

#[test]
fn a_break_clause_names_the_profile_s_planted_event_once_and_first() {
    let events = [Text::from("hits"), Text::from("invalidated")];
    let plant = Some(("cluster-pressure", "invalidated"));
    assert_eq!(
        listed("cluster-pressure", &events, plant),
        "unreached cluster-pressure: invalidated, hits"
    );
    assert_eq!(
        listed("cluster-swarm", &events, plant),
        "unreached cluster-swarm: hits, invalidated"
    );
    assert_eq!(
        listed("cluster-swarm", &events[..1], None),
        "unreached cluster-swarm: hits"
    );
}

fn zeros() -> String {
    let zeros: Vec<String> = super::COVERAGE
        .iter()
        .map(|event| format!(r#""{event}": {ZERO}"#))
        .collect();
    zeros.join(", ")
}

#[test]
fn a_profile_at_exactly_the_floor_is_armed() {
    let at_floor = format!(
        r#""profiles": {{"cluster-swarm": {{"covered": 64, "reached": {{"hits": {ZERO}}}}}}}"#
    );
    let listed = format!(r#"{{"unreached": {{"cluster-swarm": ["hits"]}}, {at_floor}}}"#);
    let (code, detail) = reach(EXIT_1, &listed);
    assert_eq!(code, BROKEN, "{detail}");
    assert_eq!(
        refused("{}", &format!("{{{at_floor}}}")),
        "no covered pass of cluster-swarm reached hits, which the committed table requires, and the status \
         lists no unreached entry for it"
    );
}

#[test]
fn the_gate_is_armed_at_the_floor_the_row_and_the_scenario_state() {
    let on_floor = |floor: u64, status: &str| {
        let threshold = format!(r#"{{"threshold": {{"min_covered_passes": {floor}}}}}"#);
        let delivery = format!(r#"{{"load_delivery": {{"min_covered_per_profile": {floor}}}}}"#);
        let row = merged(&row(), &object(&threshold));
        let scenario = merged(&scenario(), &object(&delivery));
        judged_on(&mut Reach, &row, &scenario, ["{}", status, ""])
    };
    let (code, detail) = on_floor(90, "{}");
    let head = "covered passes under the row's floor of 90: cluster-swarm 80, cluster-broad 80, \
                cluster-pressure 80, so";
    assert_eq!(code, INCOMPLETE, "{detail}");
    assert!(detail.starts_with(head), "{detail}");
    let (code, detail) = on_floor(10, r#"{"profiles": {"cluster-broad": {"covered": 63}}}"#);
    assert_eq!(code, HELD, "{detail}");
    assert!(
        detail.contains("each profile has at least 10 covered passes"),
        "{detail}"
    );
}

#[test]
fn reach_keys_outside_the_scenario_come_ahead_of_the_floor_and_the_floor_ahead_of_a_missing_plant()
{
    let outside = r#"{"no_pass": ["h-one"], "profiles": {"cluster-broad": {"covered": 63},
        "h-one": {"control": false, "runs": 70, "pass": 0, "covered": 0, "caught": 0, "replays": 0,
            "missed": 0, "next": 70, "suspects": 0, "suspect_keys": {}, "uncredited": {}, "reached": {}}}}"#;
    assert_eq!(
        refused(EXIT_1, outside),
        "campaign sweep exited 1 on unreached [] and no_pass [\"h-one\"], which name no profile of the \
         scenario"
    );
    let clean = r#"{"mode": "control", "defect": "requires-invalidated-of-cluster-pressure"}"#;
    let short = r#"{"profiles": {"cluster-pressure": {"covered": 63}}}"#;
    let expected = format!(
        "covered passes under the row's floor of 64: cluster-pressure 63, so the required-event gate was not \
         armed for each profile; {NONE}"
    );
    assert_eq!(reach(clean, short), (INCOMPLETE, expected));
}

/// `minimum` in `chaos/judges/core/common.py` accepts integers of at least 1, including 2^64, and
/// `decide` in `chaos/judges/reach/reach.py` gives incomplete for profiles under the row's floor.
#[test]
fn a_floor_of_2_to_the_64_covered_passes_leaves_the_gate_unarmed_as_the_script_judges_it() {
    let wide = "18446744073709551616";
    let floor = format!(r#"{{"threshold": {{"min_covered_passes": {wide}}}}}"#);
    let stated = format!(r#"{{"load_delivery": {{"min_covered_per_profile": {wide}}}}}"#);
    let (row, scenario) = (
        merged(&row(), &object(&floor)),
        merged(&scenario(), &object(&stated)),
    );
    let expected = format!(
        "covered passes under the row's floor of {wide}: cluster-swarm 80, cluster-broad 80, \
         cluster-pressure 80, so the required-event gate was not armed for each profile; {NONE}"
    );
    assert_eq!(
        judged_on(&mut Reach, &row, &scenario, ["{}", "{}", ""]),
        (INCOMPLETE, expected)
    );
    let differs = format!(
        "s-reach: load_delivery.min_covered_per_profile is 64, and the row's covered-pass floor is {wide}"
    );
    assert_eq!(on_row(&floor), (INVALID, differs));
    let reaching = format!(r#"{{"threshold": {{"min_reaching_passes": {wide}}}}}"#);
    let sentence = format!(
        "i-reach: threshold.min_reaching_passes is {wide}, and the gate reads one covered pass as \
         reaching an event"
    );
    assert_eq!(on_row(&reaching), (INVALID, sentence));
}

#[test]
fn a_control_s_verdict_follows_the_pair_its_row_s_label_names() {
    let label = "requires-cancelled-of-cluster-pressure";
    let row = merged(
        &row(),
        &object(&format!(r#"{{"control": {{"defect": "{label}"}}}}"#)),
    );
    let record = format!(r#"{{"mode": "control", "defect": "{label}", "sweep_exit": 1}}"#);
    let cancelled = r#"{"unreached": {"cluster-pressure": ["cancelled"]}}"#;
    let expected =
        format!("unreached cluster-pressure: cancelled; the row's property: \"{RULE}\"; {NONE}");
    assert_eq!(
        judged(&mut Reach, &row, &record, cancelled, ""),
        (BROKEN, expected)
    );
    let (code, detail) = judged(&mut Reach, &row, &record, CONTROL.1, "");
    let head = "the status lists cluster-pressure: invalidated under unreached, and the committed table \
                excuses it";
    assert_eq!(code, INVALID, "{detail}");
    assert!(detail.starts_with(head), "{detail}");
}

#[test]
fn the_breaks_stand_in_the_scenario_s_order_with_no_pass_behind_unreached() {
    let status = format!(
        r#"{{"unreached": {{"cluster-broad": ["faults", "misses"], "cluster-swarm": ["hits"]}},
            "no_pass": ["cluster-pressure"],
            "profiles": {{"cluster-broad": {{"reached": {{"faults": {ZERO}, "misses": {ZERO}}}}},
                "cluster-swarm": {{"reached": {{"hits": {ZERO}}}}},
                "cluster-pressure": {{"pass": 0, "covered": 0, "reached": {{{}}}}}}}}}"#,
        zeros()
    );
    let expected = format!(
        "unreached cluster-swarm: hits; unreached cluster-broad: faults, misses; no_pass cluster-pressure; \
         the row's property: \"{RULE}\"; {NONE}"
    );
    assert_eq!(reach(EXIT_1, &status), (BROKEN, expected));
}

#[test]
fn a_planted_pair_listed_for_a_profile_outside_the_scenario_counts_as_shown() {
    let narrow = r#"{"load": {"reference": "cluster-swarm,cluster-broad; two rows"}}"#;
    let narrow = merged(&scenario(), &object(narrow));
    let record = r#"{"mode": "control", "defect": "requires-invalidated-of-cluster-pressure", "sweep_exit": 1,
        "profiles": ["cluster-swarm", "cluster-broad"], "runs": {"cluster-pressure": null},
        "commands": {"sweep": ["/c", "sweep", "--root", "/roots/r", "--archive", "/a", "--campaign", "r-one",
            "--profiles", "cluster-swarm,cluster-broad", "--workers", "2", "--batch", "5", "--for", "10",
            "--set", "restarts=3"]}}"#;
    let status = format!(
        r#"{{"unreached": {{"cluster-pressure": ["invalidated"], "cluster-swarm": ["hits"]}}, {}}}"#,
        zero("cluster-swarm", "hits")
    );
    let expected = format!("unreached cluster-swarm: hits; the row's property: \"{RULE}\"; {NONE}");
    let judged = judged_on(&mut Reach, &row(), &narrow, [record, &status, ""]);
    assert_eq!(judged, (BROKEN, expected));
}

#[test]
fn a_break_of_the_planted_profile_by_another_event_names_the_planted_event_in_both_clauses() {
    let status = format!(
        r#"{{"unreached": {{"cluster-pressure": ["hits"]}}, "profiles": {{"cluster-pressure":
            {{"reached": {{"hits": {ZERO}, "invalidated": {{"runs": 5, "total": 5}}}}}}}}}}"#
    );
    assert_eq!(
        refused(CONTROL.0, &status),
        "the control's sweep lists unreached cluster-pressure: invalidated, hits and not its planted pair \
         cluster-pressure: invalidated, so the break is no effect of the plant"
    );
}

/// Under Python 3.9.25, `chaos/judges/reach/reach.py` reads a sweep status of 989 nested arrays: 994
/// less the call depth the family names.
#[test]
fn the_reach_judge_names_the_call_depth_at_which_its_script_first_reads_the_status() {
    assert_eq!(Reach.status_frame(), 5);
}
