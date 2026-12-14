use crate::chaos_contract::{Arguments, Checker};
use crate::json::{self, Text, Value};

const LEDGER: &str = r#"{"schema": 1, "system": "s",
 "fences": [{"id": "f"}],
 "invariants": [{"id": "i", "judge": "k.py"}],
 "scenarios": [
  {"id": "a"},
  {"id": "b", "text": "t", "source": {"kind": "owner", "ref": "r"}, "load": {"reference": "x", "multiple": 2},
   "fault": {"kind": "kill"}, "load_delivery": {"p99_ms": 5}, "restoration": "r", "stop_conditions": ["x", " "],
   "deadline_s": 0, "judge": "j.py", "invariants": ["i", "x", 1], "runs_required": 2.0, "status": "held"},
  {"id": "c", "parent": "b", "text": "t", "source": {"kind": "owner", "ref": "r"}, "load": {"reference": "y", "multiple": 2},
   "fault": {"kind": "kill", "target": "z"}, "judge": "j.py c", "invariants": []},
  {"id": "d", "parent": "nope"}
 ],
 "excluded": [{"property": "p", "reason": "hypothesis", "detail": "d"}, 5, {"property": "p", "reason": "why", "extra": 1}]
}"#;

fn checker(ledger: &str, root: Option<&str>) -> Checker {
    let Value::Object(doc) = json::parse(ledger).expect("JSON") else {
        panic!("an object");
    };
    let args = Arguments {
        root: root.map(Text::from),
        ..Arguments::default()
    };
    Checker::new(doc, args)
}

fn findings(checker: &Checker) -> Vec<String> {
    checker.findings().iter().map(Text::to_string).collect()
}

const BARE: [&str; 12] = [
    "missing-text: the scenario needs one sentence saying what happens",
    "missing-source: source needs kind (owner, incident, survey) and ref: where the owner accepted it",
    "missing-load: load needs reference (the real traffic figure and its source) and multiple",
    "missing-fault: fault.kind is required; write none for a load-only scenario",
    "missing-load-delivery: load_delivery needs the limit below which the load counts as delivered",
    "missing-restoration: say what returns the copy to its state before the run",
    "missing-stop-conditions: stop_conditions lists what ends a run early",
    "missing-deadline: deadline_s is the wall-clock limit after which the harness ends the run as incomplete",
    "missing-judge: the row needs the command that decides it",
    "missing-invariants: a scenario checks at least one invariant",
    "bad-runs-required: runs_required is an integer of at least 2",
    "bad-status: status must be one of open, held, broken, fixed",
];

const B_AND_C: [&str; 19] = [
    "b: missing-fault: fault.target names what the fault is injected on",
    "b: missing-injection-oracle: say what independent observation shows the fault happened on its target",
    "b: missing-reach: reach.text states the activity the fault must land in",
    "b: missing-stop-conditions: stop_conditions lists what ends a run early",
    "b: missing-deadline: deadline_s is the wall-clock limit after which the harness ends the run as incomplete",
    "b: unknown-invariant: 'x' is not an invariant row",
    "b: unknown-invariant: 1 is not an invariant row",
    "b: bad-runs-required: runs_required is an integer of at least 2",
    "b: status-unchecked: status held was not compared with receipts; pass --receipts",
    "c: missing-injection-oracle: say what independent observation shows the fault happened on its target",
    "c: missing-reach: reach.text states the activity the fault must land in",
    "c: missing-load-delivery: load_delivery needs the limit below which the load counts as delivered",
    "c: missing-restoration: say what returns the copy to its state before the run",
    "c: missing-stop-conditions: stop_conditions lists what ends a run early",
    "c: missing-deadline: deadline_s is the wall-clock limit after which the harness ends the run as incomplete",
    "c: missing-invariants: a scenario checks at least one invariant",
    "c: bad-runs-required: runs_required is an integer of at least 2",
    "c: bad-status: status must be one of open, held, broken, fixed",
    "c: outside-envelope: a derived scenario has its own id, text and source, its parent's judge command under \
     its own id, its parent's invariants or more, and other parameters of the same fault, and equals its parent \
     in every other field; this one has another deadline_s, another load, another load_delivery, another \
     restoration, another runs_required, another stop_conditions, another judge command, another fault target, \
     fewer invariants, so it is a new scenario for the owner",
];

const EXCLUDED: [&str; 3] = [
    "excluded[1]: bad-excluded: an excluded entry needs property, reason (hypothesis, no-control, no-oracle, \
     out-of-envelope, owner-declined) and detail",
    "excluded[2]: unknown-field: excluded field 'extra' is not part of the schema",
    "excluded[2]: bad-excluded: an excluded entry needs property, reason (hypothesis, no-control, no-oracle, \
     out-of-envelope, owner-declined) and detail",
];

#[test]
fn scenario_rows_derived_and_excluded_add_each_finding_in_order() {
    let mut checker = checker(LEDGER, None);
    checker.scenario_rows().expect("no refusal");
    checker.excluded();
    let mut expected: Vec<String> = BARE.iter().map(|line| format!("a: {line}")).collect();
    expected.extend(B_AND_C.iter().map(|line| (*line).to_owned()));
    expected.extend(BARE.iter().map(|line| format!("d: {line}")));
    expected.push(
        "d: unknown-parent: parent must name a scenario that was agreed with the owner".to_owned(),
    );
    expected.extend(EXCLUDED.iter().map(|line| (*line).to_owned()));
    assert_eq!(findings(&checker), expected);
}

#[test]
fn scenario_rows_stop_at_the_judge_refusal_of_a_row() {
    let ledger = format!(
        r#"{{"scenarios": [{{"id": "a", "judge": "{} b"}}, {{"id": "b"}}]}}"#,
        "n".repeat(300)
    );
    let mut checker = checker(&ledger, Some("/"));
    let refused = checker
        .scenario_rows()
        .expect_err("a component of 300 bytes");
    assert!(
        refused.line().to_string().starts_with(
            "validate_contract: the check itself failed and decided nothing: OSError: "
        )
    );
    let expected: Vec<String> = BARE[..8].iter().map(|line| format!("a: {line}")).collect();
    assert_eq!(findings(&checker), expected);
}

#[test]
fn excluded_refuses_an_object_in_place_of_a_list() {
    let mut checker = checker(r#"{"excluded": {"property": "p"}}"#, None);
    checker.excluded();
    assert_eq!(
        findings(&checker),
        [
            "excluded: bad-excluded: excluded is a list of entries, empty when no property was left out"
        ]
    );
}
