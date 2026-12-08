use std::path::Path;

use super::super::super::core::evidence_support::{merged, object, told};
use super::super::super::core::values::{member, natural, string};
use super::super::super::core::{BROKEN, Code, Family as _, HELD, INCOMPLETE, INVALID};
use super::super::sweep_support::{RULE, row, scenario, sweep};
use super::{Figure, MOST_RUNS};
use crate::json::{Object, Value};

/// What a case plants on the sound sweep of the two controls.
#[derive(Default)]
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

#[test]
fn a_sweep_that_caught_each_control_is_held_with_the_figure_and_the_scope() {
    let (code, detail, key) = status("{}");
    assert_eq!(code, HELD, "{detail}");
    let head = "each planted ordering control caught under the row's rule \"the rule\": order-1 (depth 1, n \
                20, k 12): runs 10, caught 4, no effect 5, missed 0, other 1; rate 0.4, 95% lower bound ";
    assert!(detail.starts_with(head), "{detail}");
    assert!(detail.contains(
        "; yardstick 0.05, a comparison not applicable; order-2 (depth 2, n 20, k 12): "
    ));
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
    let lines = match key.get("figure") {
        Some(Value::Array(lines)) => lines,
        other => panic!("{other:?} is no list of lines"),
    };
    let first = &lines[0];
    assert_eq!(natural(member(first, "eligible")), Some(9));
    assert_eq!(natural(member(first, "other")), Some(1));
    assert_eq!(*member(first, "rate"), Value::Float(0.4));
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
    let missed = r#"{"profiles": {"order-1": {"missed": 1, "suspects": 1, "suspect_keys": {"control passed: p": 1},
        "uncredited": {"limit: wall": null}}},
        "controls": {"missed": 1, "other": 0}, "alarm": "1 control runs were missed"}"#;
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
    assert_eq!(labelled("order-1", "{}").0, INVALID);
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
    let (code, detail, _) = status(
        r#"{"profiles": {"order-1": {"suspects": 0, "uncredited": {"limit: wall": 2}}}, "controls": {"other": 2}}"#,
    );
    let sentence = "order-1 counts 4 caught, 0 missed, 5 with no effect, 2 under other endings and 0 suspects, \
                    which do not account for its 10 runs";
    assert_eq!((code, detail.as_str()), (INVALID, sentence));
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
    let wide = judged(r#"{"threshold": {"order-2.n": 9007199254740992}}"#);
    assert_eq!(
        wide,
        "i-ord: threshold.order-2.n and k give more than 2^53 orders, past the yardstick's arithmetic"
    );
    let many = format!(
        r#"{{"profiles": {{"order-1": {{"runs": {0}, "next": {0}, "caught": {0}, "caught_rules": {{"the rule": {0}}},
            "uncredited": {{"unsuccessful: the control's plant took no effect": null, "limit: wall": null}}}}}},
            "controls": {{"runs": {1}, "caught": {2}, "no_effect": 7, "other": 0}}}}"#,
        MOST_RUNS + 1,
        MOST_RUNS + 9,
        MOST_RUNS + 2
    );
    let record = format!(
        r#"{{"runs": {{"order-1": {{"next": {}}}}}}}"#,
        MOST_RUNS + 1
    );
    let (_run, mut evidence) =
        super::super::sweep_support::sweep_with(&record, &many, "", [MOST_RUNS + 1, 8]);
    let refused = Figure::default()
        .decide(&row(), &scenario(), &mut evidence)
        .expect_err("too many runs");
    let sentence =
        "order-1 has 10000001 runs, and the lower bound's arithmetic is checked up to 10000000";
    assert_eq!(told(&refused), (INVALID, sentence.to_owned()));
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
            [Some(depth), Some(n), Some(k)],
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
    assert_ne!(RULE, rule);
}
