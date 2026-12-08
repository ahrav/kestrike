#![cfg(target_os = "linux")]

use std::path::Path;

use super::super::super::core::evidence_support::{Run, merged, object, told, value};
use super::super::super::core::values::{member, natural, string};
use super::super::super::core::{BROKEN, Code, Family as _, HELD, INCOMPLETE, INVALID};
use super::super::records::NO_EFFECT;
use super::super::sweep_support::{WIDE, row, scenario, sweep, sweep_with, wide};
use super::{DEEPEST, Figure, MOST_CONFIDENCE, MOST_RUNS, SCOPE, measured};
use crate::json::{Object, Text, Value};

/// What a case plants on the sound sweep of the two controls.
struct Planted<'a> {
    row: &'a str,
    record: &'a str,
    status: &'a str,
    suspects: &'a str,
}

fn decided(planted: &Planted<'_>) -> (Code, String, Object) {
    let (_run, mut evidence) = sweep(planted.record, planted.status, planted.suspects);
    let row = merged(&row(), &object(planted.row));
    let mut figure = Figure::default();
    let (code, detail) = match figure.decide(&row, &scenario(), &mut evidence) {
        Ok((code, detail)) => (code, detail.to_string()),
        Err(verdict) => told(&verdict),
    };
    (code, detail, figure.key())
}

fn status(changes: &str) -> (Code, String, Object) {
    decided(&Planted {
        row: "{}",
        record: "{}",
        status: changes,
        suspects: "",
    })
}

const CAUGHT_NONE: &str = r#"{"profiles": {"order-2": {"caught": 0, "caught_rules": {"the rule": null},
    "uncredited": {"unsuccessful: the control's plant took no effect": 8}}},
    "controls": {"caught": 4, "no_effect": 13}}"#;

/// One missed run of `order-1` in place of its run that ended at a limit, with the alarm that names it.
const MISSED: &str = r#"{"profiles": {"order-1": {"missed": 1, "suspects": 1, "suspect_keys": {"control passed: p": 1},
    "uncredited": {"limit: wall": null}}},
    "controls": {"missed": 1, "other": 0}, "alarm": "1 control runs were missed"}"#;

fn over(base: &str, changes: &str) -> String {
    crate::json::line(&Value::Object(merged(&object(base), &object(changes))))
}

/// `alarmed` defaults `sweep_exit` to 1 before applying `record` and uses `status` with one `order-1`
/// suspect line per key and class of `suspects`.
fn alarmed(
    row: &str,
    record: &str,
    status: &str,
    suspects: &[(&str, &str)],
) -> (Code, String, Object) {
    let run = Run::new("r-one");
    let lines: String = (3..)
        .zip(suspects)
        .map(|(number, (key, class))| run.suspect("order-1", key, class, number))
        .collect();
    drop(run);
    decided(&Planted {
        row,
        record: &over(r#"{"sweep_exit": 1}"#, record),
        status,
        suspects: &lines,
    })
}

const PASSED: (&str, &str) = ("control passed: p", "control passed");

/// `lines` panics if `key["figure"]` is missing or is not an array.
fn lines(key: &Object) -> &[Value] {
    match key.get("figure") {
        Some(Value::Array(lines)) => lines,
        other => panic!("{other:?} is no list of lines"),
    }
}

#[test]
fn a_sweep_that_caught_each_control_is_held_with_the_figure_and_the_scope() {
    let (code, detail, key) = status("{}");
    assert_eq!(code, HELD, "{detail}");
    let head = "each planted ordering control caught under the row's rule \"the rule\": order-1 (depth 1, n \
                20, k 12): runs 10, caught 4, no effect 5, missed 0, other 1; rate 0.4, 95% lower bound \
                0.1500; yardstick 0.05, a comparison not applicable; order-2 (depth 2, n 20, k 12): ";
    assert!(detail.starts_with(head), "{detail}");
    assert!(
        detail.contains("; yardstick 0.004167, a comparison not applicable. Per-run rate at which")
    );
    let sentence = "catches each planted ordering control of depth 1 to 3 beside `cluster-broad`, over 10 and 8 \
                    runs each, with a 95% lower bound: ";
    assert!(detail.contains(sentence), "{detail}");
    assert!(
        detail.contains(", campaign r-one, counts restarts=3, catches"),
        "{detail}"
    );
    let names: Vec<String> = key.iter().map(|(name, _)| name.to_string()).collect();
    assert_eq!(names, ["scope", "figure", "figure_rounding"]);
    let first = &lines(&key)[0];
    assert_eq!(natural(member(first, "eligible")), Some(9.into()));
    assert_eq!(natural(member(first, "other")), Some(1.into()));
    assert_eq!(*member(first, "rate"), Value::Float(0.4));
    // The bisection gives 0.15002824080668012 for 4 of 10 runs at 95%, which the slack lowers to
    // 0.15002822580385605 and the receipt cuts down.
    assert_eq!(*member(first, "lower_bound"), Value::Float(0.150028225));
    assert_eq!(*member(first, "yardstick"), Value::Float(0.05));
    assert_eq!(*member(first, "confidence"), Value::Float(0.95));
    assert_eq!(
        member(first, "other_endings"),
        &Value::Object(object(r#"{"limit: wall": 1}"#))
    );
    assert_eq!(*member(first, "not_found"), Value::Null);
    let scope = key.get("scope").expect("a scope");
    assert_eq!(
        member(scope, "runs"),
        &Value::Object(object(r#"{"order-1": 10, "order-2": 8}"#))
    );
    let sentence = string(member(scope, "sentence")).expect("a sentence");
    assert!(detail.ends_with(&format!(". {sentence}")), "{detail}");
    assert!(SCOPE.contains(&format!(" of depth 1 to {DEEPEST} beside ")));
}

#[test]
fn a_control_with_no_catch_in_the_floor_of_eligible_runs_is_broken() {
    let (code, detail, key) = status(CAUGHT_NONE);
    let sentence = "order-2 (depth 2, n 20, k 12): not found in 8 runs; rate below 3/8 at 95%; runs 8, caught 0, \
                    no effect 8, missed 0, other 0; no run was caught under the row's rule \"the rule\", and the \
                    row requires a catch in 4 runs that ended caught, missed or with no effect";
    assert_eq!((code, detail.as_str()), (BROKEN, sentence));
    assert!(key.get("figure").is_some());
    for change in [r#"{"replays": 0}"#, r#"{"faults_delivered": 0}"#] {
        let changes = merged(
            &object(CAUGHT_NONE),
            &object(&format!(r#"{{"profiles": {{"order-2": {change}}}}}"#)),
        );
        let (code, detail, key) = status(&crate::json::line(&Value::Object(changes)));
        let sentence = "order-2 was caught in none of its runs, and it has no replay or delivered no link fault, \
                        so its runs show no working control";
        assert_eq!((code, detail.as_str()), (INVALID, sentence), "{change}");
        assert!(key.is_empty());
    }
}

#[test]
fn a_control_under_the_floor_of_eligible_runs_is_incomplete_and_keeps_its_figure() {
    let planted = Planted {
        row: r#"{"threshold": {"min_runs_per_control": 9}}"#,
        record: "{}",
        status: "{}",
        suspects: "",
    };
    let (code, detail, key) = decided(&planted);
    let sentence = "order-2 has 8 runs that ended caught, missed or with no effect, of its 8 runs, and the row \
                    requires 9";
    assert_eq!((code, detail.as_str()), (INCOMPLETE, sentence));
    assert_eq!(key.len(), 3);
}

#[test]
fn a_miss_stands_on_exit_1_with_the_alarm_alone_and_a_suspect_of_a_missed_class() {
    let missed = MISSED;
    let line = |run: &super::super::super::core::evidence_support::Run| {
        run.suspect("order-1", "control passed: p", "control passed", 3)
    };
    let judged = |record: &str, status: &str| {
        let run = super::super::super::core::evidence_support::Run::new("r-one");
        let suspects = line(&run);
        drop(run);
        decided(&Planted {
            row: "{}",
            record,
            status,
            suspects: &suspects,
        })
    };
    let (code, detail, _) = judged(r#"{"sweep_exit": 1}"#, missed);
    let head = "order-1 missed 1 runs whose plant took effect and met no check under the row's rule \"the rule\": \
                order-1 (depth 1, n 20, k 12): runs 10, caught 4, no effect 5, missed 1, other 0; rate 0.4, ";
    assert_eq!(code, BROKEN, "{detail}");
    assert!(detail.starts_with(head), "{detail}");
    let stands =
        "; a miss stands on exit 1 with the alarm alone, which names the status's missed runs";
    let (code, detail, _) = judged("{}", missed);
    let sentence = format!(
        "order-1 missed 1 runs, and campaign sweep exited 0 with the totals flags ['alarm'] and the alarm '1 \
         control runs were missed'{stands}"
    );
    assert_eq!((code, detail), (INVALID, sentence));
    let other = merged(
        &object(missed),
        &object(r#"{"alarm": "2 control runs were missed"}"#),
    );
    let (code, detail, _) = judged(
        r#"{"sweep_exit": 1}"#,
        &crate::json::line(&Value::Object(other)),
    );
    assert_eq!(code, INVALID);
    assert!(
        detail.contains("and the alarm '2 control runs were missed'"),
        "{detail}"
    );
    let flagged = merged(&object(missed), &object(r#"{"no_window": ["x"]}"#));
    let (code, detail, _) = judged(
        r#"{"sweep_exit": 1}"#,
        &crate::json::line(&Value::Object(flagged)),
    );
    assert_eq!(code, INVALID);
    assert!(
        detail.contains("with the totals flags ['alarm', 'no_window'] and"),
        "{detail}"
    );
    let unshown = merged(
        &object(missed),
        &object(
            r#"{"profiles": {"order-1": {"suspect_keys": {"control passed: p": null, "violation: v": 1}}}}"#,
        ),
    );
    let run = super::super::super::core::evidence_support::Run::new("r-one");
    let suspects = run.suspect("order-1", "violation: v", "violation", 3);
    let planted = Planted {
        row: "{}",
        record: r#"{"sweep_exit": 1}"#,
        status: &crate::json::line(&Value::Object(unshown)),
        suspects: &suspects,
    };
    let (code, detail, _) = decided(&planted);
    assert_eq!(code, INVALID);
    assert!(
        detail.starts_with(
            "order-1 counts missed runs, and its suspect_keys count no suspect of the classes"
        ),
        "{detail}"
    );
}

#[test]
fn a_figure_without_a_miss_stands_on_exit_0_with_no_flag_and_no_suspect() {
    let (code, detail, _) = decided(&Planted {
        row: "{}",
        record: r#"{"sweep_exit": 1}"#,
        status: "{}",
        suspects: "",
    });
    let sentence = "campaign sweep exited 1 with the totals flags [], and no control of the scenario missed a run; \
                    a figure without a miss stands on exit 0 with no flag";
    assert_eq!((code, detail.as_str()), (INVALID, sentence));
    let (code, detail, _) = status(r#"{"unreached": {}}"#);
    assert_eq!(code, INVALID);
    assert!(
        detail.starts_with("campaign sweep exited 0 with the totals flags ['unreached'], and"),
        "{detail}"
    );
    let run = super::super::super::core::evidence_support::Run::new("r-one");
    let suspects = run.suspect("order-2", "violation: v", "violation", 3);
    let listed = r#"{"profiles": {"order-2": {"suspects": 1, "suspect_keys": {"violation: v": 1},
        "uncredited": {"unsuccessful: the control's plant took no effect": 6}}},
        "controls": {"no_effect": 11}}"#;
    let planted = Planted {
        row: "{}",
        record: "{}",
        status: listed,
        suspects: &suspects,
    };
    let (code, detail, _) = decided(&planted);
    let sentence = "order-2 lists 1 suspects and no control of the scenario missed a run; a figure without a miss \
                    stands on runs that each ended";
    assert_eq!((code, detail.as_str()), (INVALID, sentence));
}

#[test]
fn a_control_run_s_label_names_the_one_control_its_build_leaves_uncaught() {
    let labelled = |label: &str, status: &str| {
        let record = format!(r#"{{"mode": "control", "defect": "{label}"}}"#);
        decided(&Planted {
            row: "{}",
            record: &record,
            status,
            suspects: "",
        })
    };
    let (code, detail, _) = labelled("order-3-plant", "{}");
    let sentence = "the control run's label 'order-3-plant' begins with the name of no one control of the \
                    scenario, so it names no control its build leaves uncaught";
    assert_eq!((code, detail.as_str()), (INVALID, sentence));
    let (code, detail, _) = labelled("order-2", CAUGHT_NONE);
    let sentence = "the control run's label 'order-2' begins with the name of no one control of the scenario, \
                    so it names no control its build leaves uncaught";
    assert_eq!((code, detail.as_str()), (INVALID, sentence));
    let (code, detail, _) = labelled("order-2-plant", "{}");
    let sentence = "order-2 was caught in 1 of its 8 runs, and the control run 'order-2-plant' names it as the \
                    control its build leaves uncaught";
    assert_eq!((code, detail.as_str()), (INVALID, sentence));
    let (code, detail, _) = labelled("order-2-plant", CAUGHT_NONE);
    assert_eq!(code, BROKEN, "{detail}");
    assert!(
        detail.starts_with("order-2 (depth 2, n 20, k 12): not found in 8 runs;"),
        "{detail}"
    );
    let first_uncaught = r#"{"profiles": {"order-1": {"caught": 0, "caught_rules": {"the rule": null},
        "uncredited": {"unsuccessful: the control's plant took no effect": 9}},
        "order-2": {"caught": 0, "caught_rules": {"the rule": null},
        "uncredited": {"unsuccessful: the control's plant took no effect": 8}}},
        "controls": {"caught": 0, "no_effect": 17}}"#;
    let (code, detail, _) = labelled("order-2-plant", first_uncaught);
    assert_eq!(code, BROKEN, "{detail}");
    assert!(!detail.contains("order-1 (depth 1"), "{detail}");
    let (code, detail, _) = status(first_uncaught);
    assert_eq!(code, BROKEN);
    assert!(
        detail.contains("order-1 (depth 1") && detail.contains("; order-2 (depth 2"),
        "{detail}"
    );
}

#[test]
fn every_caught_run_of_a_control_counts_under_the_row_s_rule() {
    let (code, detail, _) =
        status(r#"{"profiles": {"order-1": {"caught_rules": {"the rule": 3, "another": 1}}}}"#);
    let sentence = "order-1 counts 4 caught runs and caught_rules {'the rule': 3, 'another': 1}; every caught run \
                    of the figure counts under the row's rule \"the rule\"";
    assert_eq!((code, detail.as_str()), (INVALID, sentence));
    let long = format!(
        r#"{{"profiles": {{"order-1": {{"caught_rules": {{"{}": 4, "the rule": null}}}}}}}}"#,
        "r".repeat(700)
    );
    let (code, detail, _) = status(&long);
    assert_eq!((code, detail.chars().count()), (INVALID, 600));
    let (code, detail, _) =
        status(r#"{"profiles": {"order-1": {"caught_rules": {"the rule": 3}}}}"#);
    let sentence = "order-1 counts 4 caught runs and caught_rules {'the rule': 3}; every caught run of the \
                    figure counts under the row's rule \"the rule\"";
    assert_eq!((code, detail.as_str()), (INVALID, sentence));
    let (code, detail, _) =
        status(r#"{"profiles": {"order-1": {"caught_rules": {"another": 0}}}}"#);
    assert_eq!(code, HELD, "{detail}");
}

/// `confidence_of` and `measured` of `chaos/judges/ordering/figure.py` under Python 3.9.25 gave each
/// detail for the planted value. Python 3.9.25 escapes U+0378, which Unicode leaves unassigned, and
/// the 600-character limit applies after escaping.
#[test]
fn the_figure_quotes_a_code_point_unicode_13_leaves_unassigned_as_python_3_9_escapes_it() {
    let (code, detail, _) = decided(&Planted {
        row: r#"{"threshold": {"confidence": "\u03780.95"}}"#,
        record: "{}",
        status: "{}",
        suspects: "",
    });
    let sentence =
        r"i-ord: threshold.confidence is '\u03780.95', which is no share from 0.5 to 0.9999999";
    assert_eq!((code, detail.as_str()), (INVALID, sentence));
    let (code, detail, _) = status(
        r#"{"profiles": {"order-1": {"caught_rules": {"the rule": 3, "other \u0378": 1}}}}"#,
    );
    let sentence = "order-1 counts 4 caught runs and caught_rules {'the rule': 3, 'other \\u0378': 1}; every \
                    caught run of the figure counts under the row's rule \"the rule\"";
    assert_eq!((code, detail.as_str()), (INVALID, sentence));
    let long = format!(
        r#"{{"profiles": {{"order-1": {{"caught_rules": {{"the rule": 3, "{}": 1}}}}}}}}"#,
        r"\u0378".repeat(600)
    );
    let (code, detail, _) = status(&long);
    let whole = format!(
        "order-1 counts 4 caught runs and caught_rules {{'the rule': 3, '{}",
        r"\u0378".repeat(600)
    );
    let sentence: String = whole.chars().take(600).collect();
    assert!(sentence.ends_with(r"u0378\u0378\u0"));
    assert_eq!((code, detail), (INVALID, sentence));
}

#[test]
fn a_control_s_endings_and_its_suspects_other_than_misses_account_for_its_runs() {
    let (code, detail, _) = status(
        r#"{"profiles": {"order-1": {"suspects": 0, "uncredited": {"limit: wall": 2}}}, "controls": {"other": 2}}"#,
    );
    let sentence = "order-1 counts 4 caught, 0 missed, 5 with no effect, 2 under other endings and 0 suspects, \
                    which do not account for its 10 runs";
    assert_eq!((code, detail.as_str()), (INVALID, sentence));
    let (code, detail, key) = status(
        r#"{"profiles": {"order-1": {"uncredited": {"limit: wall": null}}}, "controls": {"other": 0}}"#,
    );
    let sentence = "order-1 counts 4 caught, 0 missed, 5 with no effect, 0 under other endings and 0 suspects, \
                    which do not account for its 10 runs";
    assert_eq!((code, detail.as_str()), (INVALID, sentence));
    assert!(key.is_empty());
    let fewer = r#"{"profiles": {"order-1": {"uncredited": {"unsuccessful: the control's plant took no effect": 4}}},
        "controls": {"no_effect": 11}}"#;
    let (code, detail, key) = alarmed("{}", "{}", &over(MISSED, fewer), &[PASSED]);
    let sentence = "order-1 counts 4 caught, 1 missed, 4 with no effect, 0 under other endings and 1 suspects, \
                    which do not account for its 10 runs";
    assert_eq!((code, detail.as_str()), (INVALID, sentence));
    assert!(key.is_empty());
    let listed = r#"{"profiles": {"order-1": {"suspects": 2,
        "suspect_keys": {"control passed: p": 1, "violation: v": 1}}}}"#;
    let status = over(&over(MISSED, fewer), listed);
    let (code, detail, key) = alarmed(
        "{}",
        "{}",
        &status,
        &[PASSED, ("violation: v", "violation")],
    );
    let sentence = "order-1 missed 1 runs whose plant took effect and met no check under the row's rule \"the \
                    rule\": order-1 (depth 1, n 20, k 12): runs 10, caught 4, no effect 4, missed 1, other 0, \
                    suspects under no ending 1; no rate, since 1 of its runs have no ending";
    assert_eq!((code, detail.as_str()), (BROKEN, sentence));
    let Value::Object(first) = &lines(&key)[0] else {
        panic!("a line is an object");
    };
    for member in ["rate", "lower_bound", "not_found"] {
        assert_eq!(first.get(member), Some(&Value::Null), "{member}");
    }
    let idle = r#"{"profiles": {"order-2": {"runs": 0, "next": 0, "caught": 0, "caught_rules": {"the rule": null},
        "uncredited": {"unsuccessful: the control's plant took no effect": null}}},
        "controls": {"runs": 10, "caught": 4, "no_effect": 5}}"#;
    let record = r#"{"runs": {"order-2": {"next": 0}}}"#;
    let (_run, mut evidence) = sweep_with(record, idle, "", [10, 0]);
    let mut figure = Figure::default();
    let short = figure
        .decide(&row(), &scenario(), &mut evidence)
        .expect_err("a control without a run is under the floor");
    let sentence = "order-2 has 0 runs that ended caught, missed or with no effect, of its 0 runs, and the row \
                    requires 4";
    assert_eq!(told(&short), (INCOMPLETE, sentence.to_owned()));
    let key = figure.key();
    let Value::Object(second) = &lines(&key)[1] else {
        panic!("a line is an object");
    };
    for member in ["rate", "lower_bound", "not_found"] {
        assert_eq!(second.get(member), Some(&Value::Null), "{member}");
    }
}

#[test]
fn the_row_states_a_rule_a_floor_a_confidence_and_each_control_s_depth_n_and_k() {
    let judged = |row: &str| {
        let (code, detail, _) = decided(&Planted {
            row,
            record: "{}",
            status: "{}",
            suspects: "",
        });
        assert_eq!(code, INVALID, "{row}");
        detail
    };
    let rule = judged(r#"{"control": {"expect": ""}}"#);
    assert_eq!(
        rule,
        "i-ord: the row needs the rule text a caught run counts under as control.expect"
    );
    let share = |shown: &str| {
        format!("i-ord: threshold.confidence is {shown}, which is no share from 0.5 to 0.9999999")
    };
    assert_eq!(judged(r#"{"threshold": {"confidence": 1}}"#), share("1"));
    assert_eq!(
        judged(r#"{"threshold": {"confidence": 0.49}}"#),
        share("0.49")
    );
    assert_eq!(
        judged(r#"{"threshold": {"confidence": 0.99999991}}"#),
        share("0.99999991")
    );
    assert_eq!(
        judged(r#"{"threshold": {"confidence": null}}"#),
        share("None")
    );
    let depth = judged(r#"{"threshold": {"order-2.depth": 4}}"#);
    assert_eq!(
        depth,
        "i-ord: threshold.order-2.depth is 4, and the figure covers depth 1 to 3"
    );
    let none = judged(r#"{"threshold": {"order-1.k": 0}}"#);
    assert_eq!(
        none,
        "i-ord: threshold.order-1.k is 0: a minimum is an integer of at least 1"
    );
    let (_run, mut evidence) = most(MOST_RUNS + 1);
    let refused = Figure::default()
        .decide(&row(), &scenario(), &mut evidence)
        .expect_err("too many runs");
    let sentence =
        "order-1 has 10000001 runs, and the lower bound's arithmetic is checked up to 10000000";
    assert_eq!(told(&refused), (INVALID, sentence.to_owned()));
}

/// `measured` in `chaos/judges/ordering/figure.py` refuses a control of more runs than `MOST_RUNS` and
/// endings that sum past its runs, each with the counts as it read them, and `decide` compares the
/// eligible runs with the row's floor as integers.
#[test]
fn the_figure_reads_counts_and_floors_of_2_to_the_64_as_the_script_does() {
    let (_run, mut evidence) = wide();
    let refused = Figure::default()
        .decide(&row(), &scenario(), &mut evidence)
        .expect_err("too many runs");
    let sentence = format!(
        "order-1 has {WIDE} runs, and the lower bound's arithmetic is checked up to 10000000"
    );
    assert_eq!(told(&refused), (INVALID, sentence));
    let ended = format!(
        r#"{{"profiles": {{"order-1": {{"uncredited": {{"limit: wall": {WIDE}}}}}}},
            "controls": {{"other": 18446744073709551615}}}}"#
    );
    let (code, detail, _) = status(&ended);
    let sentence = format!(
        "order-1 counts 4 caught, 0 missed, 5 with no effect, {WIDE} under other endings and 0 \
         suspects, which do not account for its 10 runs"
    );
    assert_eq!((code, detail), (INVALID, sentence));
    let missed = format!(
        r#"{{"profiles": {{"order-1": {{"missed": {WIDE}}}}}, "controls": {{"missed": 18446744073709551615}}}}"#
    );
    let (code, detail, _) = status(&missed);
    let sentence = format!(
        "order-1 counts 4 caught, {WIDE} missed, 5 with no effect, 1 under other endings and 0 \
         suspects, which do not account for its 10 runs"
    );
    assert_eq!((code, detail), (INVALID, sentence));
    let last = "9".repeat(4300);
    let past = format!(
        r#"{{"profiles": {{"order-1": {{"uncredited": {{"limit: wall": {last}, "limit: cpu": {last}}}}}}},
            "controls": {{"other": 18446744073709551615}}}}"#
    );
    let (code, detail, key) = status(&past);
    let fault = "judge fault: ValueError: Exceeds the limit (4300) for integer string conversion; use \
                 sys.set_int_max_str_digits() to increase the limit";
    assert_eq!((code, detail.as_str()), (INVALID, fault));
    assert!(key.is_empty());
    let on_row = |threshold: &str, status: &str| {
        decided(&Planted {
            row: &format!(r#"{{"threshold": {{{threshold}}}}}"#),
            record: "{}",
            status,
            suspects: "",
        })
    };
    let floor = format!(r#""min_runs_per_control": {WIDE}"#);
    let short = format!(
        "order-1 has 9 runs that ended caught, missed or with no effect, of its 10 runs, and the row \
         requires {WIDE}; order-2 has 8 runs that ended caught, missed or with no effect, of its 8 \
         runs, and the row requires {WIDE}"
    );
    for status in ["{}", CAUGHT_NONE] {
        let (code, detail, key) = on_row(&floor, status);
        assert_eq!((code, detail), (INCOMPLETE, short.clone()), "{status}");
        assert_eq!(lines(&key).len(), 2, "{status}");
    }
    let (code, detail, _) = on_row(&format!(r#""order-2.depth": {WIDE}"#), "{}");
    let sentence =
        format!("i-ord: threshold.order-2.depth is {WIDE}, and the figure covers depth 1 to 3");
    assert_eq!((code, detail), (INVALID, sentence));
    let (code, detail, key) = on_row(&format!(r#""order-1.k": {WIDE}"#), "{}");
    assert_eq!(code, HELD, "{detail}");
    let head = format!("order-1 (depth 1, n 20, k {WIDE}): runs 10, ");
    assert!(detail.contains(&head), "{detail}");
    assert_eq!(*member(&lines(&key)[0], "k"), value(WIDE));
}

/// `measured` and `shown` of `chaos/judges/ordering/figure.py` under Python 3.9.25 gave each row's
/// written yardstick and the clause's head and end for the planted `n` and `k`.
#[test]
fn a_row_whose_n_and_k_give_more_than_2_to_the_53_orders_is_measured_as_the_script_measures_it() {
    let ten = |zeros: usize| format!("1{}", "0".repeat(zeros));
    let nines = "9".repeat(4300);
    let one = "runs 10, caught 4, no effect 5, missed 0, other 1; rate 0.4, 95% lower bound 0.1500";
    let two =
        "runs 8, caught 1, no effect 7, missed 0, other 0; rate 0.125, 95% lower bound 0.006391";
    let rows: [(usize, &str, &str, f64, &str); 9] = [
        (1, "9007199254740992", "12", 9.25185854e-18, "9.252e-18"),
        (0, "9007199254740993", "12", 1.11022302e-16, "1.11e-16"),
        (1, "9007199254740993", "3", 3.70074342e-17, "3.701e-17"),
        (1, "20", WIDE, 2.71050543e-21, "2.711e-21"),
        (0, WIDE, "12", 5.42101086e-20, "5.421e-20"),
        (0, "1152921504606859321", "12", 8.67361738e-19, "8.674e-19"),
        (1, "7", &ten(160), 1.42857143e-161, "1.429e-161"),
        (0, &ten(400), "12", 0.0, "0"),
        (1, &nines, &nines, 0.0, "0"),
    ];
    for (control, n, k, yardstick, shown) in rows {
        let (name, depth, counts) = [("order-1", 1, one), ("order-2", 2, two)][control];
        let row = format!(r#"{{"threshold": {{"{name}.n": {n}, "{name}.k": {k}}}}}"#);
        let (code, detail, key) = decided(&Planted {
            row: &row,
            record: "{}",
            status: "{}",
            suspects: "",
        });
        assert_eq!(code, HELD, "{detail}");
        let clause = format!(
            "{name} (depth {depth}, n {n}, k {k}): {counts}; yardstick {shown}, a comparison not \
             applicable"
        );
        assert!(detail.contains(&clause), "{detail}");
        let line = &lines(&key)[control];
        assert_eq!(*member(line, "yardstick"), Value::Float(yardstick));
        assert_eq!(*member(line, "n"), value(n));
        assert_eq!(*member(line, "k"), value(k));
    }
}

#[test]
fn a_weighted_sweep_list_gives_a_line_and_a_run_count_for_each_of_its_names() {
    let reference = r#"{"load": {"reference": "order-1,order-2,order-1; the controls"}}"#;
    let weighted = merged(&scenario(), &object(reference));
    let judged = |range: &str, status: &str, line: &str, label: &str| {
        let record = format!(
            r#"{{{label}"profiles": ["order-1", "order-2", "order-1"], "runs": {{"order-1": {range}}},
                "commands": {{"sweep": ["/c", "sweep", "--root", "/roots/r", "--archive", "/a",
                    "--campaign", "r-one", "--profiles", "order-1,order-2,order-1", "--workers", "2",
                    "--batch", "5", "--for", "10", "--set", "restarts=3"]}}}}"#
        );
        let files = [record.as_str(), status, ""];
        let (_run, mut evidence) =
            super::super::sweep_support::sweep_of(&weighted, files, [10, 8], ("order-1", line));
        let mut figure = Figure::default();
        let decided = match figure.decide(&row(), &weighted, &mut evidence) {
            Ok((code, detail)) => (code, detail.to_string()),
            Err(verdict) => told(&verdict),
        };
        (decided, figure.key())
    };
    let ((code, detail), key) = judged("{}", "{}", "{}", "");
    assert_eq!(code, HELD, "{detail}");
    assert!(
        detail.contains(", over 10, 8 and 10 runs each, "),
        "{detail}"
    );
    let figure = lines(&key);
    assert_eq!(figure.len(), 3);
    assert!(figure[0] == figure[2] && figure[0] != figure[1]);
    let runs = member(key.get("scope").expect("a scope"), "runs");
    assert_eq!(*runs, value(r#"{"order-1": 10, "order-2": 8}"#));
    let label = r#""mode": "control", "defect": "order-1-plant", "#;
    let ((code, detail), key) = judged("{}", "{}", "{}", label);
    let sentence = "the control run's label 'order-1-plant' begins with the name of no one control of the \
                    scenario, so it names no control its build leaves uncaught";
    assert_eq!((code, detail.as_str()), (INVALID, sentence));
    assert!(key.is_empty());
    let last = "9".repeat(4300);
    let range = format!(r#"{{"next": {last}}}"#);
    let status = format!(
        r#"{{"profiles": {{"order-1": {{"runs": {last}, "next": {last}}}}},
            "controls": {{"runs": 18446744073709551615}}}}"#
    );
    let line = format!(r#"{{"runs": {range}}}"#);
    let ((code, detail), key) = judged(&range, &status, &line, "");
    let sentence = format!(
        "order-1 has {last} runs, and the lower bound's arithmetic is checked up to 10000000"
    );
    assert_eq!((code, detail), (INVALID, sentence));
    assert!(key.is_empty());
}

/// The evidence of a sweep in which each of `runs` runs of `order-1` was caught.
fn most(runs: u64) -> (Run, super::super::super::core::Evidence) {
    let status = format!(
        r#"{{"profiles": {{"order-1": {{"runs": {0}, "next": {0}, "caught": {0}, "caught_rules": {{"the rule": {0}}},
            "uncredited": {{"unsuccessful: the control's plant took no effect": null, "limit: wall": null}}}}}},
            "controls": {{"runs": {1}, "caught": {2}, "no_effect": 7, "other": 0}}}}"#,
        runs,
        runs + 8,
        runs + 1
    );
    let record = format!(r#"{{"runs": {{"order-1": {{"next": {runs}}}}}}}"#);
    sweep_with(&record, &status, "", [runs, 8])
}

#[test]
fn a_row_and_a_sweep_at_each_limit_of_the_figure_are_measured() {
    let held = |row: &str| {
        let (code, detail, key) = decided(&Planted {
            row,
            record: "{}",
            status: "{}",
            suspects: "",
        });
        assert_eq!(code, HELD, "{row}: {detail}");
        (detail, key)
    };
    let (detail, key) = held(r#"{"threshold": {"order-2.depth": 3}}"#);
    assert!(
        detail.contains("order-2 (depth 3, n 20, k 12): ")
            && detail.contains("; yardstick 0.0003472,"),
        "{detail}"
    );
    assert_eq!(
        *member(&lines(&key)[1], "yardstick"),
        Value::Float(0.000347222)
    );
    let (detail, _) = held(r#"{"threshold": {"confidence": 0.5}}"#);
    assert!(detail.contains("rate 0.4, 50% lower bound "), "{detail}");
    let (detail, key) = held(&format!(
        r#"{{"threshold": {{"confidence": {MOST_CONFIDENCE}}}}}"#
    ));
    assert!(
        detail.contains("rate 0.4, 99.99999% lower bound "),
        "{detail}"
    );
    assert_eq!(
        *member(&lines(&key)[0], "confidence"),
        Value::Float(MOST_CONFIDENCE)
    );
    let (_, key) = held(r#"{"threshold": {"order-1.n": 9007199254740992}}"#);
    assert_eq!(
        *member(&lines(&key)[0], "yardstick"),
        Value::Float(1.11022302e-16)
    );
    let (_run, mut evidence) = most(MOST_RUNS);
    let mut figure = Figure::default();
    let (code, detail) = figure
        .decide(&row(), &scenario(), &mut evidence)
        .expect("a sweep of the most runs is measured");
    assert_eq!(code, HELD, "{detail}");
    assert_eq!(
        natural(member(&lines(&figure.key())[0], "runs")),
        Some(MOST_RUNS.into())
    );
}

#[test]
fn the_floor_counts_eligible_runs_and_a_control_at_it_without_a_catch_is_broken() {
    let floor = |need: u64, status: &str| {
        let row = format!(r#"{{"threshold": {{"min_runs_per_control": {need}}}}}"#);
        let (code, detail, _) = decided(&Planted {
            row: &row,
            record: "{}",
            status,
            suspects: "",
        });
        (code, detail)
    };
    let (code, detail) = floor(8, CAUGHT_NONE);
    let tail = "the row requires a catch in 8 runs that ended caught, missed or with no effect";
    assert_eq!(code, BROKEN, "{detail}");
    assert!(detail.ends_with(tail), "{detail}");
    let short = "order-2 has 8 runs that ended caught, missed or with no effect, of its 8 runs, and the row \
                 requires 9";
    assert_eq!(floor(9, CAUGHT_NONE), (INCOMPLETE, short.to_owned()));
    let limited = r#"{"profiles": {"order-2": {"caught": 0, "caught_rules": {"the rule": null},
        "uncredited": {"limit: wall": 1}}}, "controls": {"caught": 4, "other": 2}}"#;
    let short = "order-2 has 7 runs that ended caught, missed or with no effect, of its 8 runs, and the row \
                 requires 8";
    assert_eq!(floor(8, limited), (INCOMPLETE, short.to_owned()));
}

#[test]
fn a_miss_decides_ahead_of_a_control_without_a_catch_which_decides_ahead_of_a_control_under_the_floor()
 {
    let uncaught = r#"{"profiles": {"order-1": {"caught": 0, "caught_rules": {"the rule": null},
        "uncredited": {"unsuccessful: the control's plant took no effect": 9}}},
        "controls": {"caught": 1, "no_effect": 16}}"#;
    let nine = r#"{"threshold": {"min_runs_per_control": 9}}"#;
    let (code, detail, _) = decided(&Planted {
        row: nine,
        record: "{}",
        status: uncaught,
        suspects: "",
    });
    let sentence = "order-1 (depth 1, n 20, k 12): not found in 10 runs; rate below 3/10 at 95%; runs 10, caught \
                    0, no effect 9, missed 0, other 1; no run was caught under the row's rule \"the rule\", and \
                    the row requires a catch in 9 runs that ended caught, missed or with no effect";
    assert_eq!((code, detail.as_str()), (BROKEN, sentence));
    let idle = over(CAUGHT_NONE, r#"{"profiles": {"order-2": {"replays": 0}}}"#);
    let (code, detail, _) = alarmed("{}", "{}", &over(MISSED, &idle), &[PASSED]);
    assert_eq!(code, BROKEN, "{detail}");
    assert!(
        detail.starts_with("order-1 missed 1 runs whose plant took effect and met no check under "),
        "{detail}"
    );
    assert!(
        !detail.contains("no run was caught") && !detail.contains("order-2"),
        "{detail}"
    );
    let (code, detail, _) = alarmed(
        r#"{"threshold": {"min_runs_per_control": 100}}"#,
        "{}",
        MISSED,
        &[PASSED],
    );
    assert_eq!(code, BROKEN, "{detail}");
    assert!(detail.starts_with("order-1 missed 1 runs "), "{detail}");
    let label = r#"{"mode": "control", "defect": "order-3-plant"}"#;
    let (code, detail, _) = alarmed("{}", label, MISSED, &[PASSED]);
    let sentence = "the control run's label 'order-3-plant' begins with the name of no one control of the \
                    scenario, so it names no control its build leaves uncaught";
    assert_eq!((code, detail.as_str()), (INVALID, sentence));
}

#[test]
fn a_sweep_whose_records_a_shared_check_refuses_is_invalid_with_that_check_s_sentence() {
    let history = r#"{"profiles": {"hist": {"control": false, "history": true, "runs": 5, "next": 5, "missed": 1,
        "suspects": 0, "suspect_keys": {}}}, "histories": {"profiles": 1, "ran": 1, "runs": 5}}"#;
    let refused = [
        (
            r#"{"restored": {"left_a_process": 1}}"#,
            "{}",
            "restoration not shown: run.json records ",
        ),
        (
            "{}",
            r#"{"profiles": {"order-1": {"control": 1}}}"#,
            "the status does not count order-1 as a control: ",
        ),
        (
            "{}",
            r#"{"profiles": {"order-2": {"runs": 7}}}"#,
            "scope: the status counts 7 runs of order-2, ",
        ),
        (
            "{}",
            r#"{"controls": {"no_effect": 13, "other": 0}}"#,
            "the status's controls count 0 missed, 13 with ",
        ),
        (
            "{}",
            history,
            "the status's profiles call for the alarm '1 control runs were missed', ",
        ),
    ];
    for (record, status, head) in refused {
        let (code, detail, key) = decided(&Planted {
            row: "{}",
            record,
            status,
            suspects: "",
        });
        assert_eq!(code, INVALID, "{detail}");
        assert!(detail.starts_with(head), "{detail}");
        assert!(key.is_empty());
    }
}

#[test]
fn the_written_bound_lies_at_or_below_the_exact_bound_and_within_three_slacks_of_it() {
    // Each exact bound is a bisection of the binomial sum in decimals of 60 digits.
    let values = [
        (4, 10, 0.95, 0.15002824080668),
        (3, 85_653, 0.95, 9.54662522889823e-06),
        (3, 2999, MOST_CONFIDENCE, 2.8192635748294605e-06),
        (5, 85_653, MOST_CONFIDENCE, 1.2323498021101772e-06),
    ];
    for (caught, runs, confidence, exact) in values {
        let entry = value(&format!(
            r#"{{"runs": {runs}, "caught": {caught}, "missed": 0, "suspects": 0,
                "caught_rules": {{"the rule": {caught}}}, "uncredited": {{"{NO_EFFECT}": {}}}}}"#,
            runs - caught
        ));
        let line = measured(
            &row(),
            "order-1",
            &entry,
            &Text::from("the rule"),
            confidence,
        )
        .unwrap_or_else(|verdict| panic!("{:?}", told(&verdict)));
        let (_, bound) = line.sampled.expect("a line whose runs each ended");
        assert!(
            bound <= exact && bound > exact * 0.999_999_7,
            "{caught} of {runs} at {confidence}: {bound:e} against {exact:e}"
        );
    }
}

#[test]
fn a_decision_that_measures_no_run_keeps_no_figure_of_the_decision_before() {
    let (_run, mut evidence) = sweep("{}", "{}", "");
    let mut figure = Figure::default();
    let held = figure.decide(&row(), &scenario(), &mut evidence);
    assert_eq!(held.map(|(code, _)| code).ok(), Some(HELD));
    assert_eq!(figure.key().len(), 3);
    let unruled = merged(&row(), &object(r#"{"control": null}"#));
    let refused = figure
        .decide(&unruled, &scenario(), &mut evidence)
        .expect_err("a row without a rule");
    assert_eq!(told(&refused).0, INVALID);
    assert!(figure.key().is_empty());
}

/// The numbers of one field of the supervisor's `ordering` premise, `<field>: <number>,`.
fn premise(source: &str, field: &str) -> u64 {
    let body = &source[source
        .find("const fn ordering(")
        .expect("the control table declares ordering")..];
    let head = format!(" {field}: ");
    let at = body
        .find(&head)
        .unwrap_or_else(|| panic!("ordering states no {field}"))
        + head.len();
    let digits: String = body[at..]
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '_')
        .filter(char::is_ascii_digit)
        .collect();
    digits.parse().expect("a number")
}

#[test]
fn the_ledger_row_s_depth_n_and_k_equal_the_supervisor_s_control_table() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let source = std::fs::read_to_string(
        top.join("crates/campaign-supervisor/src/campaign/calibration/controls.rs"),
    )
    .expect("the control table reads");
    let ledger = std::fs::read_to_string(top.join("chaos/ledger.json")).expect("the ledger reads");
    let ledger = super::super::super::core::parse(ledger.as_bytes()).expect("the ledger parses");
    let rows = |section: &str| match member(&ledger, section) {
        Value::Array(rows) => rows.clone(),
        other => panic!("{other:?} is no list of rows"),
    };
    let named = |rows: Vec<Value>, id: &str| {
        let found = rows
            .into_iter()
            .find(|row| string(member(row, "id")).is_some_and(|name| *name == id));
        found.unwrap_or_else(|| panic!("the ledger holds no row {id}"))
    };
    let row = named(rows("invariants"), "ks-ordering-controls-caught");
    let rule = string(member(member(&row, "control"), "expect"))
        .expect("a rule text")
        .to_string();
    assert!(
        source.contains(&format!("const FOREIGN: &str = \"{rule}\";")),
        "{rule}"
    );
    let (n, k) = (premise(&source, "n"), premise(&source, "k"));
    let mut controls = Vec::new();
    for (at, _) in source.match_indices("ordering(\"cluster-order-") {
        let call = &source[at + "ordering(\"".len()..];
        let (name, rest) = call.split_once("\", ").expect("a name and a depth");
        let depth: u64 = rest[..rest.find(')').expect("the call closes")]
            .parse()
            .expect("a depth");
        let threshold = member(&row, "threshold");
        let held = |key: &str| natural(member(threshold, &format!("{name}.{key}")));
        assert_eq!(
            [held("depth"), held("n"), held("k")],
            [Some(depth), Some(n), Some(k)].map(|held| held.map(Into::into)),
            "{name}"
        );
        controls.push(name.to_owned());
    }
    assert_eq!(controls.len(), 3);
    let scenario = named(rows("scenarios"), "ks-ordering-figure");
    let reference = string(member(member(&scenario, "load"), "reference"))
        .expect("a reference")
        .to_string();
    assert_eq!(
        reference.split(';').next(),
        Some(controls.join(",").as_str())
    );
}

/// Under Python 3.9.25, `chaos/judges/ordering/figure.py` reads a sweep status of 990 nested arrays:
/// 994 less the call depth the family names.
#[test]
fn the_figure_names_the_call_depth_at_which_its_script_first_reads_the_status() {
    assert_eq!(Figure::default().status_frame(), 4);
}
