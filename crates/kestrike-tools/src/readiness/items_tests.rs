use std::collections::BTreeSet;
use std::sync::LazyLock;

use super::*;
use crate::hit_gate::Kind;
use crate::hit_gate::test_support::top;
use crate::json::{self, MAX_DEPTH};
use crate::measurement_frame::edits_support::{apply, name, string};
use crate::measurement_frame::test_support::{items, members};
use crate::readiness::check_classes;
use crate::readiness::record_support::{CONTEXT, admitted_rows, edited, packages, runbook_ids};

const ROWS: &str = include_str!("items_recorded.json");

static ROWS_FILE: LazyLock<Object> =
    LazyLock::new(|| admitted_rows(ROWS, CONTEXT).unwrap_or_else(|why| panic!("{why}")));

fn rows() -> &'static [Value] {
    items(ROWS_FILE.get("rows").expect("the rows file holds its rows"))
}

fn row(named: &str) -> &'static Value {
    rows()
        .iter()
        .find(|row| name(row) == named)
        .unwrap_or_else(|| panic!("the rows hold {named}"))
}

fn member<'a>(row: &'a Value, key: &str) -> Option<&'a Value> {
    members(row).get(key)
}

fn function(row: &Value) -> String {
    string(member(row, "function").expect("a row names its function")).to_string()
}

fn expected(row: &Value) -> &Object {
    members(member(row, "expected").expect("a row records its result"))
}

fn edit(value: &mut Value, row: &Value, key: &str) {
    if let Some(steps) = member(row, key) {
        apply(value, steps);
    }
}

fn object_of(value: Value, what: &str) -> Object {
    match value {
        Value::Object(object) => object,
        other => panic!("the {what} are an object, not {other:?}"),
    }
}

/// `ids_of` uses the row's `runbook_ids` when present and the recorded context's otherwise.
fn ids_of(row: &Value) -> BTreeSet<Text> {
    match member(row, "runbook_ids") {
        Some(ids) => items(ids).iter().map(string).cloned().collect(),
        None => runbook_ids(),
    }
}

/// `inputs` returns the edited record, the context and the runbook ids. Each list under `acceptance`,
/// `fis`, `gamedays`, `catalog` and `packages` edits that member of the context, and the ids come from
/// [`ids_of`].
fn inputs(row: &Value) -> (Object, Context, BTreeSet<Text>) {
    let (record, mut ctx) = edited(row, top());
    edit(&mut ctx.acceptance, row, "acceptance");
    edit(&mut ctx.fis, row, "fis");
    let mut gamedays = ctx.gamedays.take().unwrap_or(Value::Null);
    edit(&mut gamedays, row, "gamedays");
    ctx.gamedays = (!matches!(gamedays, Value::Null)).then_some(gamedays);
    let mut catalog = Value::Object(ctx.catalog);
    edit(&mut catalog, row, "catalog");
    ctx.catalog = object_of(catalog, "catalog records");
    let mut listed = Value::Object(packages());
    edit(&mut listed, row, "packages");
    ctx.packages = match listed {
        Value::Null => None,
        listed => Some(object_of(listed, "packages")),
    };
    (record, ctx, ids_of(row))
}

fn called(row: &Value) -> Result<Value, Refusal> {
    let (record, ctx, ids) = inputs(row);
    match function(row).as_str() {
        "check_items" => check_items(&record, &ctx, &ids).map(|(report, reasons)| {
            Value::Array(vec![Value::Object(report), Value::Object(reasons)])
        }),
        "check_launch" => check_launch(&record).map(Value::Object),
        "check_classes" => check_classes(&record, &ctx).map(Value::Object),
        alone @ ("check_item" | "item_source") => {
            let [Value::Integer(at)] =
                items(member(row, "arguments").expect("a row names its item"))
            else {
                panic!("{} names one item by its index", name(row));
            };
            let at: usize = at.to_string().parse().expect("an index");
            let item = members(&items(record.get("items").expect("the record holds items"))[at]);
            let checked = if alone == "check_item" {
                check_item(item, &record, &ctx, &ids)
            } else {
                item_source(item, &record, &ctx, &ids)
            };
            checked.map(|()| Value::Null)
        }
        other => panic!("{} calls no function {other}", name(row)),
    }
}

fn at<'a>(mut value: &'a Value, path: &[Value]) -> &'a Value {
    for key in path {
        value = match (value, key) {
            (Value::Array(members), Value::Integer(at)) => {
                &members[at.to_string().parse::<usize>().expect("an index")]
            }
            (Value::Object(members), Value::String(key)) => members
                .get_text(key)
                .unwrap_or_else(|| panic!("the result holds {key:?}")),
            (value, key) => panic!("{key:?} names no member of {value:?}"),
        };
    }
    value
}

fn contains(container: &Value, wanted: &Value) -> bool {
    match (container, wanted) {
        (Value::Array(members), wanted) => members.contains(wanted),
        (Value::Object(members), Value::String(key)) => members.get_text(key).is_some(),
        (container, wanted) => panic!("{container:?} holds no {wanted:?}"),
    }
}

fn assert_outcome(row: &Value, found: &Result<Value, Refusal>) {
    let name = name(row);
    let expected = expected(row);
    match (
        expected.get("value"),
        expected.get("refusal"),
        expected.get("fault"),
        found,
    ) {
        (Some(value), None, None, Ok(found)) => assert_eq!(found, value, "{name}"),
        (None, Some(Value::String(sentence)), None, Err(refusal)) => {
            assert_eq!(refusal.kind(), Kind::Refused, "{name}: {refusal}");
            assert_eq!(refusal.sentence(), &unescaped(row, sentence), "{name}");
        }
        (None, None, Some(Value::String(_)), Err(refusal)) => {
            assert_eq!(refusal.kind(), Kind::Fault, "{name}: {refusal}");
        }
        (_, _, _, found) => panic!("{name}: {found:?} against the recorded {expected:?}"),
    }
}

fn unescaped(row: &Value, sentence: &Text) -> Text {
    match member(row, "escaped").map(items) {
        None => sentence.clone(),
        Some([escape, code]) => sentence.replace(string(escape), string(code)),
        Some(other) => panic!("{}: an escape is a pair, not {other:?}", name(row)),
    }
}

fn checked(row: &Value) -> Result<Value, Refusal> {
    let found = called(row);
    assert_outcome(row, &found);
    let name = name(row);
    if let Some(asserted) = member(row, "asserted") {
        let refusal = found
            .as_ref()
            .expect_err("a row with an asserted sentence refuses");
        assert!(
            refusal
                .sentence()
                .contains(&unescaped(row, string(asserted))),
            "{name}"
        );
    }
    for (key, wanted) in [
        ("part", None),
        ("holds", Some(true)),
        ("lacks", Some(false)),
    ] {
        for entry in member(row, key).map(items).unwrap_or_default() {
            let [path, value] = items(entry) else {
                panic!("{name}: a {key} entry is a path and a value");
            };
            let result = at(
                found
                    .as_ref()
                    .expect("a row with a part of the result passes"),
                items(path),
            );
            match wanted {
                None => assert_eq!(result, value, "{name}"),
                Some(held) => {
                    for one in items(value) {
                        assert_eq!(contains(result, one), held, "{name}: {one:?}");
                    }
                }
            }
        }
    }
    found
}

fn case(case: &str, count: usize) {
    let rows: Vec<&Value> = rows()
        .iter()
        .filter(|row| matches!(member(row, "case"), Some(Value::String(named)) if *named == case))
        .collect();
    assert_eq!(rows.len(), count, "{case}");
    for row in rows {
        let _outcome = checked(row);
    }
}

/// The row and its passing control share `function` and `arguments`, so the row's outcome comes from
/// the edits it holds beyond its control's.
fn beside_its_control(edited: &Value) -> Refusal {
    let found = checked(edited).expect_err("a row beside a control refuses");
    let control =
        row(&string(member(edited, "control").expect("the row names its control")).to_string());
    assert_eq!(function(control), function(edited), "{}", name(edited));
    assert_eq!(
        member(control, "arguments"),
        member(edited, "arguments"),
        "{}",
        name(edited)
    );
    let passed = checked(control);
    assert!(
        passed.is_ok(),
        "{}: the control {} refuses",
        name(edited),
        name(control)
    );
    found
}

fn row_named(named: &Value) -> &'static Value {
    row(&string(named).to_string())
}

fn number(line: &Value) -> u64 {
    match line {
        Value::Integer(line) => line.to_string().parse().expect("a line number"),
        other => panic!("a line is an integer, not {other:?}"),
    }
}

const INPUTS: [&str; 9] = [
    "record",
    "arguments",
    "files",
    "acceptance",
    "fis",
    "gamedays",
    "catalog",
    "packages",
    "runbook_ids",
];

fn hand_row(row: &str) -> Result<Value, json::UniqueError> {
    json::parse_unique(row)
}

fn hand(row: &str) -> Value {
    hand_row(row).unwrap_or_else(|why| panic!("a hand row is JSON with distinct keys: {why}"))
}

fn listed(row: &Value, key: &str) -> Vec<String> {
    let members = member(row, key).map(items).unwrap_or_default();
    members.iter().map(json::line).collect()
}

fn steps(row: &Value, key: &str) -> Vec<Vec<String>> {
    let steps = member(row, key).map(items).unwrap_or_default();
    steps
        .iter()
        .map(|step| items(step).iter().map(json::line).collect())
        .collect()
}

/// Two rows stand one input apart when they call one function and differ in one input alone: in the
/// item they name, in the runbook ids, or in one step of one list of steps. One row holds that step
/// and the other lacks it, or both hold a step for one path that differs in its operation or its
/// member. Two steps are one step where their one-line JSON texts are equal, so the order of an
/// object's keys, the type of a number and the sign of a float zero tell two steps apart, and two
/// steps that set NaN at one path are one step. `one_input_apart` compares `runbook_ids` as sets.
fn one_input_apart(a: &Value, b: &Value) -> bool {
    let differing: Vec<&str> = INPUTS
        .iter()
        .copied()
        .filter(|key| match *key {
            "runbook_ids" => ids_of(a) != ids_of(b),
            key => listed(a, key) != listed(b, key),
        })
        .collect();
    let [key] = differing.as_slice() else {
        return false;
    };
    if function(a) != function(b) {
        return false;
    }
    if matches!(*key, "arguments" | "runbook_ids") {
        return true;
    }
    let (mut short, mut long) = (steps(a, key), steps(b, key));
    if short.len() > long.len() {
        std::mem::swap(&mut short, &mut long);
    }
    if short.len() == long.len() {
        let unequal: Vec<(&Vec<String>, &Vec<String>)> =
            short.iter().zip(&long).filter(|(p, q)| p != q).collect();
        return matches!(unequal.as_slice(), [(p, q)] if p[1] == q[1]);
    }
    long.len() == short.len() + 1
        && (0..long.len()).any(|at| long[..at].iter().chain(&long[at + 1..]).eq(&short))
}

/// Each entry pairs a rule number with a substring that marks that rule's refusal sentence. A row's
/// refusal sentence holds one marker, the values written into it included. The number is the label
/// the rows carry in `line`, `site` and `order`: the rule's line in the script at the commit the
/// rows' head names, less 82, the offset the rows' recording program takes from each line it reads.
const SITES: [(u64, &str); 43] = [
    (938, " source is neither null nor a text"),
    (939, " is a review item whose source "),
    (942, " cites a reviewer but is of kind "),
    (947, " floor item of acceptance class "),
    (952, ", which is no gate"),
    (953, ": a gate source belongs to the activation floor item"),
    (957, ": an acceptance item reads one acceptance kind cell"),
    (959, " cites the retention of "),
    (961, ", a cell the acceptance record cites nothing in"),
    (965, ", which the catalog lacks"),
    (966, " of job "),
    (968, ", whose receipt has two homes"),
    (971, ": a runbook item is a rehearsal of an index entry"),
    (975, ", which names no package of the game-day catalog"),
    (976, ": a game-day item is of the evidence kind"),
    (
        979,
        ": a hit-gate or fault-injection item is hardware evidence",
    ),
    (982, ", which names no source this record grades"),
    (994, " has no criterion"),
    (995, " is none of ['scope-and-support', "),
    (996, " names no class row"),
    (997, " names no requirement"),
    (1000, ", but its class "),
    (1002, " is none of ['model', "),
    (1003, " applicability is neither applicable nor "),
    (1005, " floor item, and only an item off the floors"),
    (1007, ", which excludes "),
    (1009, " invalidators are no distinct list of "),
    (1011, " max_age_days"),
    (1012, " is none of ['activation', "),
    (1013, " names no gap owner"),
    (1020, ": floors ["),
    (1022, "the activation floor is not the items of gates"),
    (1027, " floor lacks "),
    (1032, ", but holds retention floor items "),
    (1035, " is a warm acceptance class"),
    (
        1041,
        " floor items, not at least one and at most one per kind",
    ),
    (1044, " holds no simulation safety floor item"),
    (1052, "items are no list of "),
    (1055, "item ids are no distinct texts"),
    (1060, ": domains ["),
    (1061, "floors are not "),
    (1084, "waves are not one az-color unit"),
    (1087, "authority is not the roles "),
];

/// `rule_of` returns the number of the one rule of [`SITES`] whose marker the refusal's sentence
/// holds.
fn rule_of(refusal: &Refusal) -> u64 {
    let held: Vec<u64> = SITES
        .iter()
        .filter(|(_, words)| refusal.sentence().contains(&Text::from(*words)))
        .map(|(line, _)| *line)
        .collect();
    match held.as_slice() {
        [line] => *line,
        other => panic!(
            "{} holds the words of the rules {other:?}",
            refusal.sentence()
        ),
    }
}

/// Each pair identifies two [`SITES`] rules a row breaks, starting with the rule that refuses. The
/// pairs stand in the order of their rows.
const ORDERS: [(u64, u64); 37] = [
    (994, 995),
    (995, 996),
    (996, 997),
    (997, 1000),
    (1000, 1002),
    (1002, 1003),
    (1003, 1005),
    (1005, 1009),
    (1007, 1009),
    (1009, 1011),
    (1011, 1012),
    (1012, 1013),
    (1013, 938),
    (947, 952),
    (952, 953),
    (947, 957),
    (959, 961),
    (965, 966),
    (966, 968),
    (975, 976),
    (1055, 994),
    (994, 1060),
    (1060, 1061),
    (1061, 1020),
    (1020, 1022),
    (1022, 1027),
    (1027, 1041),
    (1032, 1035),
    (1035, 1041),
    (1041, 1044),
    (1084, 1087),
    (957, 959),
    (1041, 1032),
    (982, 994),
    (1000, 1007),
    (1002, 1007),
    (1002, 1007),
];

#[test]
fn the_rows_hold_the_recorded_rows_and_each_row_holds_its_recorded_result() {
    assert_eq!(rows().len(), 532);
    for row in rows() {
        let _outcome = checked(row);
    }
}

#[test]
fn each_rule_site_fires_beside_a_control_that_passes() {
    let mut lines = BTreeSet::new();
    for row in rows().iter().filter(|row| member(row, "line").is_some()) {
        let refusal = beside_its_control(row);
        assert_eq!(refusal.kind(), Kind::Refused, "{}", name(row));
        let line = number(member(row, "line").expect("a line row names its line"));
        assert_eq!(rule_of(&refusal), line, "{}", name(row));
        assert!(lines.insert(line), "{} repeats its line", name(row));
        let control = row_named(member(row, "control").expect("a line row names its control"));
        let differing = INPUTS
            .iter()
            .filter(|key| member(row, key).map(json::line) != member(control, key).map(json::line))
            .count();
        assert_eq!(
            differing,
            1,
            "{} differs from its control in one input",
            name(row)
        );
    }
    let lines: Vec<u64> = lines.into_iter().collect();
    assert_eq!(lines, SITES.map(|(line, _)| line));
}

#[test]
fn a_refusing_row_that_names_its_site_refuses_by_the_rule_of_that_site() {
    let sited: Vec<&Value> = rows()
        .iter()
        .filter(|row| member(row, "site").is_some() && expected(row).get("refusal").is_some())
        .collect();
    assert_eq!(sited.len(), 39);
    for row in sited {
        let refusal = checked(row).expect_err("a row with a recorded refusal refuses");
        let site = number(member(row, "site").expect("the row names its site"));
        assert_eq!(rule_of(&refusal), site, "{}", name(row));
    }
}

#[test]
fn each_fault_fires_beside_a_control_that_passes() {
    let faults: Vec<&Value> = rows()
        .iter()
        .filter(|row| expected(row).get("fault").is_some())
        .collect();
    assert_eq!(faults.len(), 78);
    for row in faults {
        assert_eq!(beside_its_control(row).kind(), Kind::Fault, "{}", name(row));
    }
}

#[test]
fn of_two_broken_rules_the_earlier_refuses() {
    let ordered: Vec<&Value> = rows()
        .iter()
        .filter(|row| member(row, "order").is_some())
        .collect();
    assert_eq!(ordered.len(), ORDERS.len());
    for (both, pair) in ordered.into_iter().zip(ORDERS) {
        let refusal = checked(both).expect_err("a row of two broken rules refuses");
        assert_eq!(refusal.kind(), Kind::Refused, "{}", name(both));
        let later = row_named(member(both, "later").expect("the row names its twin"));
        let alone = checked(later).expect_err("the later rule alone refuses");
        assert_eq!(alone.kind(), Kind::Refused, "{}", name(later));
        assert_ne!(alone.sentence(), refusal.sentence(), "{}", name(both));
        let [first, second] = items(member(both, "order").expect("an order row names two lines"))
        else {
            panic!("{} names two lines", name(both));
        };
        assert_eq!((number(first), number(second)), pair, "{}", name(both));
        assert_eq!((rule_of(&refusal), rule_of(&alone)), pair, "{}", name(both));
        if let Some(beside) = member(both, "beside") {
            assert_eq!(Some(beside), member(both, "later"), "{}", name(both));
            assert!(one_input_apart(both, later), "{}", name(both));
        }
    }
}

#[test]
fn a_row_beside_a_neighbour_differs_from_it_in_one_input_and_in_its_outcome() {
    let beside: Vec<&Value> = rows()
        .iter()
        .filter(|row| member(row, "beside").is_some())
        .collect();
    assert_eq!(beside.len(), 85);
    let outcome =
        |row: &Value| json::line(member(row, "expected").expect("a row records its result"));
    for row in beside {
        let neighbour = row_named(member(row, "beside").expect("the row names its neighbour"));
        assert!(one_input_apart(row, neighbour), "{}", name(row));
        assert_ne!(outcome(row), outcome(neighbour), "{}", name(row));
        assert!(
            expected(row).get("fault").is_none() || expected(neighbour).get("fault").is_none(),
            "{}: two faults read alike",
            name(row)
        );
        let _outcome = checked(neighbour);
        if member(row, "control").is_some() {
            beside_its_control(row);
        } else {
            let _outcome = checked(row);
        }
    }
    let base = row("the base record");
    assert!(!one_input_apart(base, base));
    assert!(!one_input_apart(
        base,
        row("support-model with a blank id and criterion")
    ));
    assert!(!one_input_apart(base, row("waves of the unit az")));
    let named = row("support-model names R99");
    assert!(!one_input_apart(
        named,
        row("support-model of the domain support")
    ));
    assert!(!one_input_apart(
        named,
        row("support-model with a blank id and criterion")
    ));
    assert!(!one_input_apart(
        base,
        row("route-monotonic cites the bare word record over a catalog with an empty key")
    ));
}

fn aged(member: &str, more: &str) -> Value {
    hand(&format!(
        r#"{{"function": "check_items",
            "record": [["set", ["items", 0, "max_age_days"], {member}]{more}]}}"#
    ))
}

/// The two steps set one float value, since a zero equals a signed zero, and are two JSON texts, so
/// the rows that hold them stand one input apart. A row with one step more stands one input apart
/// from the row whose zero has the same sign alone.
#[test]
fn a_zero_and_a_signed_zero_are_one_value_and_two_steps() {
    let (zero, signed) = (aged("0.0", ""), aged("-0.0", ""));
    assert_eq!(member(&zero, "record"), member(&signed, "record"));
    assert!(one_input_apart(&zero, &signed));
    assert!(!one_input_apart(&zero, &zero));
    assert!(!one_input_apart(&signed, &signed));
    let longer = aged("0.0", r#", ["drop", ["classes"]]"#);
    assert!(one_input_apart(&longer, &zero));
    assert!(one_input_apart(&zero, &longer));
    assert!(!one_input_apart(&longer, &signed));
    assert!(!one_input_apart(&signed, &longer));
}

/// NaN differs from itself as a float value and has one JSON text, so two rows that set it at one
/// path hold the same step.
#[test]
fn two_steps_of_one_nan_are_two_values_and_one_step() {
    let (one, other) = (aged("NaN", ""), aged("NaN", ""));
    assert_ne!(member(&one, "record"), member(&other, "record"));
    assert!(!one_input_apart(&one, &other));
}

#[test]
fn the_order_of_an_objects_keys_and_the_type_of_a_number_tell_two_steps_apart() {
    for (one, other) in [(r#"{"a": 1, "b": 2}"#, r#"{"b": 2, "a": 1}"#), ("1", "1.0")] {
        let (one, other) = (aged(one, ""), aged(other, ""));
        assert!(one_input_apart(&one, &other));
        assert!(!one_input_apart(&one, &one));
        assert!(!one_input_apart(&other, &other));
    }
}

#[test]
fn a_hand_row_that_repeats_a_key_is_refused() {
    for repeating in [
        r#"{"function": "check_items", "record": [], "record": [["drop", ["classes"]]]}"#,
        r#"{"function": "check_items", "expected": {"fault": "KeyError", "fault": "TypeError"}}"#,
    ] {
        assert!(json::parse(repeating).is_ok(), "{repeating}");
        assert!(
            matches!(hand_row(repeating), Err(json::UniqueError::Repeated(..))),
            "{repeating}"
        );
    }
}

#[test]
fn a_null_class_reads_an_empty_class_row() {
    let _passed = checked(row(
        "census-full-safety of a null class names R7, by itself",
    ))
    .expect("an empty class row asks no requirement");
    beside_its_control(row("census-full-safety names R7, by itself"));
    let _passed = checked(row(
        "census-full-safety names R7 under an empty class requirement",
    ))
    .expect("an empty class requirement reads as false");
}

#[test]
fn a_cold_of_one_reads_as_cold_and_a_cold_of_zero_as_warm() {
    beside_its_control(row("host-loss starts cold at 1"));
    beside_its_control(row("actual-volume-loss starts cold at 0"));
    beside_its_control(row("actual-volume-loss starts cold at an empty text"));
    beside_its_control(row("host-loss starts cold at 2"));
    beside_its_control(row("host-loss starts cold at the text no"));
    let _cold = checked(row("actual-volume-loss starts cold at 2")).expect("a cold class passes");
    let _cold =
        checked(row("actual-volume-loss starts cold at the text no")).expect("a cold class passes");
}

#[test]
fn two_roles_read_as_one_person_under_letter_case_alone() {
    let _launch = checked(row(LAUNCH_ROW)).expect("the base plan passes");
    let _passed = checked(row("one role under another case alone")).expect("the plan passes");
    let _passed = checked(row("two roles of one letter apart")).expect("the plan passes");
}

#[test]
fn a_null_kind_and_a_null_job_read_as_none() {
    beside_its_control(row("support-model's source of a null kind"));
    beside_its_control(row("route-monotonic cites a record of a null job"));
}

const LAUNCH_ROW: &str = "the base record's launch plan";

#[test]
fn a_container_of_another_json_type_is_refused_by_its_own_rule() {
    case(
        "a_container_of_another_json_type_is_refused_by_its_own_rule",
        7,
    );
}

#[test]
fn a_rule_names_what_it_refuses_before_a_later_rule_can() {
    case("a_rule_names_what_it_refuses_before_a_later_rule_can", 2);
}

#[test]
fn an_item_with_no_criterion_is_refused() {
    case("an_item_with_no_criterion_is_refused", 3);
}

#[test]
fn a_null_max_age_prints_policy_undefined_under_evidence_age() {
    case(
        "a_null_max_age_prints_policy_undefined_under_evidence_age",
        3,
    );
}

#[test]
fn every_authority_role_is_null_and_an_unset_role_keeps_the_gate_open() {
    case(
        "every_authority_role_is_null_and_an_unset_role_keeps_the_gate_open",
        5,
    );
}

#[test]
fn a_not_applicable_item_is_reported_and_stays_open_until_approved() {
    case(
        "a_not_applicable_item_is_reported_and_stays_open_until_approved",
        4,
    );
}

#[test]
fn an_item_source_names_evidence_of_the_item_kind() {
    case("an_item_source_names_evidence_of_the_item_kind", 19);
}

#[test]
fn a_record_source_reads_its_job_kind() {
    case("a_record_source_reads_its_job_kind", 3);
}

#[test]
fn each_lane_job_reads_as_model_or_simulation_evidence() {
    case("each_lane_job_reads_as_model_or_simulation_evidence", 26);
}

#[test]
fn a_gate_source_belongs_to_the_activation_item_of_that_gate_and_kind() {
    case(
        "a_gate_source_belongs_to_the_activation_item_of_that_gate_and_kind",
        8,
    );
}

#[test]
fn the_floors_cover_activation_safety_retention_the_wave_halt_and_the_safety_alarms() {
    case(
        "the_floors_cover_activation_safety_retention_the_wave_halt_and_the_safety_alarms",
        9,
    );
}

#[test]
fn the_halt_and_alarm_floors_hold_an_item_of_each_named_kind() {
    case(
        "the_halt_and_alarm_floors_hold_an_item_of_each_named_kind",
        5,
    );
}

#[test]
fn two_kinds_share_one_class_floor() {
    case("two_kinds_share_one_class_floor", 1);
}

#[test]
fn a_cold_class_holds_no_retention_item_and_a_warm_acceptance_class_keeps_its_own() {
    case(
        "a_cold_class_holds_no_retention_item_and_a_warm_acceptance_class_keeps_its_own",
        4,
    );
}

#[test]
fn a_row_that_excludes_simulation_keeps_its_staging_safety_item_alone() {
    case(
        "a_row_that_excludes_simulation_keeps_its_staging_safety_item_alone",
        2,
    );
}

#[test]
fn each_delegated_class_and_each_fleet_volume_loss_row_holds_a_containment_item() {
    case(
        "each_delegated_class_and_each_fleet_volume_loss_row_holds_a_containment_item",
        1,
    );
}

#[test]
fn an_applicable_item_holds_no_kind_its_class_excludes() {
    case("an_applicable_item_holds_no_kind_its_class_excludes", 3);
}

#[test]
fn every_domain_holds_an_item_and_the_item_shape_is_fixed() {
    case("every_domain_holds_an_item_and_the_item_shape_is_fixed", 16);
}

#[test]
fn an_item_carries_every_invalidator_label_and_an_age_of_one_day() {
    case(
        "an_item_carries_every_invalidator_label_and_an_age_of_one_day",
        1,
    );
}

#[test]
fn the_report_lists_each_applicable_item_with_no_source_as_a_gap_with_its_owner() {
    case(
        "the_report_lists_each_applicable_item_with_no_source_as_a_gap_with_its_owner",
        1,
    );
}

#[test]
fn only_a_retention_floor_item_may_read_not_applicable() {
    case("only_a_retention_floor_item_may_read_not_applicable", 5);
}

#[test]
fn an_item_names_its_class_requirement_and_typed_fields() {
    case("an_item_names_its_class_requirement_and_typed_fields", 6);
}

#[test]
fn the_wave_plan_is_one_az_color_at_a_time_with_a_fixed_authorization() {
    case(
        "the_wave_plan_is_one_az_color_at_a_time_with_a_fixed_authorization",
        8,
    );
}

#[test]
fn a_runbook_item_of_another_kind_and_a_junk_entry_are_refused() {
    case(
        "a_runbook_item_of_another_kind_and_a_junk_entry_are_refused",
        1,
    );
}

#[test]
fn a_runbook_item_cites_an_index_entry() {
    case("a_runbook_item_cites_an_index_entry", 1);
}

#[test]
fn a_delegated_class_holds_a_floor_item_of_a_kind_outside_the_acceptance_record() {
    case(
        "a_delegated_class_holds_a_floor_item_of_a_kind_outside_the_acceptance_record",
        1,
    );
}

#[test]
fn a_package_grades_exactly_the_items_citing_it() {
    case("a_package_grades_exactly_the_items_citing_it", 1);
}

#[test]
fn a_malformed_item_is_refused_before_a_package_reads_it() {
    case("a_malformed_item_is_refused_before_a_package_reads_it", 2);
}

#[test]
fn a_tabletop_result_never_grades_a_staging_or_floor_item() {
    case("a_tabletop_result_never_grades_a_staging_or_floor_item", 2);
}

#[test]
fn a_floor_item_carries_no_budget_and_a_staging_safety_item_keeps_its_simulation_twin() {
    case(
        "a_floor_item_carries_no_budget_and_a_staging_safety_item_keeps_its_simulation_twin",
        2,
    );
}

#[test]
fn each_item_member_of_each_json_type_reads_as_the_script_reads_it() {
    let swept: Vec<&Value> = rows()
        .iter()
        .filter(|row| member(row, "swept").is_some())
        .collect();
    assert_eq!(swept.len(), ITEM_KEYS.len() * 8);
    for row in swept {
        let _outcome = checked(row);
    }
}

#[test]
fn the_class_rows_domains_floors_and_items_are_walked_in_the_scripts_order() {
    for named in [
        "census-full and attach-slots-exhausted without safety items",
        "host-loss and same-host-restart retention items waived",
        "host-loss-multi-shard without safety and retention items",
        "no security and no performance item",
        "the wave-halt and safety-alarms floors empty",
        "both safety-alarms items moved to the halt floor beside operator-training",
        "the floors in another order",
        "the roles in another order",
        "power-loss excludes every kind and the kind canary",
        "support-model cites a blank source",
        "census-full-safety and host-loss-safety off the floors",
        "host-loss-safety and host-loss-retention off the floors",
    ] {
        let refusal = checked(row(named)).expect_err("each row refuses");
        assert_eq!(refusal.kind(), Kind::Refused, "{named}");
    }
    beside_its_control(row(
        "an isolated-live-owner safety item citing the acceptance record, by itself",
    ));
    let _kept = checked(row("host-loss keeps a rehearsal safety item alone"))
        .expect("a delegated class keeps a safety item of a kind outside the acceptance record");
}

#[test]
fn a_text_with_an_unassigned_code_point_is_written_as_it_stands() {
    let escaped: Vec<&Value> = rows()
        .iter()
        .filter(|row| member(row, "escaped").is_some())
        .collect();
    assert_eq!(escaped.len(), 11);
    for row in escaped {
        let refusal = checked(row).expect_err("each row refuses");
        assert!(
            refusal.sentence().contains(&Text::from("\u{378}")),
            "{}",
            name(row)
        );
    }
}

#[test]
fn membership_in_a_text_and_equality_across_types_read_as_the_script_reads_them() {
    for named in [
        "census-full excludes a text naming staging and simulation",
        "host-loss simulation evidence a text naming safety and containment",
        "host-loss of the acceptance record without simulation evidence",
        "census-full-staging of the kind true citing a package of zero, by itself",
        "the first item with an extra member",
    ] {
        assert_eq!(
            beside_its_control(row(named)).kind(),
            Kind::Refused,
            "{named}"
        );
    }
    let _kept = checked(row(
        "host-loss-multi-shard excludes the text simulation and keeps staging safety alone",
    ))
    .expect("a text of exclusions that holds simulation stands for a simulation exclusion");
}

fn kept_rows(behavior: &str, count: usize) {
    let kept: Vec<&Value> = rows()
        .iter()
        .filter(|row| matches!(member(row, "kept"), Some(Value::String(kept)) if *kept == behavior))
        .collect();
    assert_eq!(kept.len(), count, "{behavior}");
    for passing in kept {
        let _passed = checked(passing).expect("an empty key holds the empty name");
        let beside: Vec<&Value> = rows()
            .iter()
            .filter(|row| member(row, "control") == member(passing, "name"))
            .collect();
        assert_eq!(beside.len(), 1, "{}", name(passing));
        assert_eq!(
            beside_its_control(beside[0]).kind(),
            Kind::Refused,
            "{}",
            name(beside[0])
        );
    }
}

#[test]
fn a_source_without_a_colon_reads_the_empty_name() {
    let kept = rows().iter().filter(|row| member(row, "kept").is_some());
    assert_eq!(kept.count(), 5);
    kept_rows("a source without a colon reads the empty name", 3);
}

#[test]
fn a_source_with_nothing_behind_its_colon_reads_the_empty_name() {
    kept_rows(
        "a source with nothing behind its colon reads the empty name",
        2,
    );
}

#[test]
fn a_read_that_faults_and_a_rule_that_refuses_come_in_the_scripts_order() {
    for (named, kind) in [
        (
            "census-full-safety by itself without a floor and without invalidators",
            Kind::Fault,
        ),
        (
            "census-full-safety by itself without a floor, waived by a text",
            Kind::Refused,
        ),
        (
            "host-loss-retention's source by itself under a cold host-loss without evidence",
            Kind::Refused,
        ),
        (
            "no item cites the acceptance record, which holds no classes",
            Kind::Fault,
        ),
        (
            "no item cites the acceptance record and host-loss-retention is waived",
            Kind::Refused,
        ),
        (
            "no item cites the acceptance record, which holds no classes, and host-loss-retention is waived",
            Kind::Fault,
        ),
    ] {
        assert_eq!(beside_its_control(row(named)).kind(), kind, "{named}");
    }
}

#[test]
fn each_named_floor_item_holds_its_kind_and_the_activation_floor_holds_the_gates_alone() {
    for named in [
        "wave-halt an open gap of the kind simulation",
        "safety-alarm-routing-staging an open gap of the kind simulation",
        "safety-alarm-routing-production an open gap of the kind simulation",
        "support-model on the activation floor",
        "waves authorized in another order",
        "isolated-live-owner of a null delegate excludes all kinds but simulation",
    ] {
        assert_eq!(
            beside_its_control(row(named)).kind(),
            Kind::Refused,
            "{named}"
        );
    }
}

#[test]
fn a_source_is_cut_at_its_first_separator_and_review_and_hit_gate_are_read_whole() {
    for named in [
        "hit-latency cites hit-gate:x",
        "route-monotonic cites a record with a second colon",
        "end-contract cites a gate with a second colon",
        "support-model cites review:x",
        "support-model cites gate",
        "route-monotonic of a class a/b cites its safety, by itself",
        "a minimal simulation item citing review, by itself",
    ] {
        assert_eq!(
            beside_its_control(row(named)).kind(),
            Kind::Refused,
            "{named}"
        );
    }
    let _passed = checked(row("a minimal item of a null source, by itself"))
        .expect("a null source returns before the class is read");
}

#[test]
fn a_class_requirement_reads_by_truth_and_an_age_stops_below_two_to_the_sixty_fourth() {
    for named in [
        "census-full of a blank requirement",
        "census-full of the number 5 requirement",
        "census-full of true requirement",
        "support-model aged 2**64 days",
    ] {
        assert_eq!(
            beside_its_control(row(named)).kind(),
            Kind::Refused,
            "{named}"
        );
    }
}

#[test]
fn a_miss_in_a_kind_table_matches_a_null_kind_alone() {
    for named in [
        "support-model of the kind review on the activation floor citing the gate evidence-age, by itself",
        "route-monotonic citing a record of an unknown job, by itself",
    ] {
        assert_eq!(
            beside_its_control(row(named)).kind(),
            Kind::Refused,
            "{named}"
        );
    }
}

#[test]
fn fault_injection_profiles_of_a_list_or_a_text_hold_a_name_they_contain() {
    for named in [
        "fis-pause with profiles a list of names",
        "fis-pause with profiles a text naming it",
    ] {
        let _passed = checked(row(named)).expect("the citation passes");
    }
}

fn floor_nested(levels: usize) -> Value {
    (1..levels).fold(Value::Array(Vec::new()), |inner, _| {
        Value::Array(vec![inner])
    })
}

/// The record, its item list and the item take three levels of the reader's [`MAX_DEPTH`], so a floor of
/// `MAX_DEPTH - 3` nested arrays stands at the bound.
fn at_bound(levels: usize) -> String {
    let (mut record, _, _) = inputs(row("the base record"));
    let Some(Value::Array(listed)) = record.get_mut("items") else {
        panic!("the record holds its items");
    };
    let Some(Value::Object(item)) = listed.first_mut() else {
        panic!("the first item is an object");
    };
    item.insert("floor", floor_nested(levels));
    json::dump(&Value::Object(record))
}

#[test]
fn an_applicable_item_of_a_floor_nested_at_the_readers_bound_is_refused_at_the_floor_rule() {
    let outcome = std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(|| {
            assert!(json::parse(&at_bound(MAX_DEPTH - 2)).is_err());
            let Value::Object(record) =
                json::parse(&at_bound(MAX_DEPTH - 3)).expect("the reader admits its bound")
            else {
                panic!("the record is an object");
            };
            let (_, ctx, ids) = inputs(row("the base record"));
            let refusal = check_items(&record, &ctx, &ids).expect_err("a nested floor is refused");
            (refusal.kind(), refusal.sentence().to_string())
        })
        .expect("the thread starts")
        .join()
        .expect("the check returns");
    let written = format!(
        "item support-model floor {}{} is none of",
        "[".repeat(MAX_DEPTH - 3),
        "]".repeat(MAX_DEPTH - 3)
    );
    assert_eq!(outcome.0, Kind::Refused);
    assert!(outcome.1.contains(&written), "{}", outcome.1);
}

#[test]
fn the_floors_check_reads_each_floor_item_once_and_groups_those_of_a_class() {
    let grouped = |record: &Object| {
        let (_, ctx, ids) = inputs(row("the base record"));
        CLASSES_READ.set(0);
        ITEMS_GROUPED.set(0);
        let (report, _reasons) = check_items(record, &ctx, &ids).expect("the record passes");
        let floors = members(report.get("floors").expect("the report holds its floors"));
        let held = |floor: &str| items(floors.get(floor).expect("the floor holds its items")).len();
        let classed = items(record.get("items").expect("the record holds items"))
            .iter()
            .map(members)
            .filter(|item| {
                matches!(item.get("class"), Some(Value::String(_)))
                    && among(field(item, "floor"), &["safety", "retention"])
            })
            .count();
        (
            held("safety") + held("retention"),
            classed,
            CLASSES_READ.get(),
            ITEMS_GROUPED.get(),
        )
    };
    let (record, _, _) = inputs(row("the base record"));
    assert_eq!(grouped(&record), (61, 61, 61, 61));
    let mut unclassed = Value::Object(record);
    let step = json::parse(r#"[["set", ["items", 0, "floor"], "safety"]]"#).expect("a step");
    apply(&mut unclassed, &step);
    assert_eq!(grouped(members(&unclassed)), (62, 61, 62, 61));
}

#[test]
fn the_class_table_is_searched_once_for_each_item_of_a_class() {
    let (record, ctx, ids) = inputs(row("the base record"));
    let classed = items(record.get("items").expect("the record holds items"))
        .iter()
        .filter(|item| matches!(members(item).get("class"), Some(Value::String(_))))
        .count();
    assert_eq!(classed, 83);
    TABLE_SEARCHES.set(0);
    let _report = check_items(&record, &ctx, &ids).expect("the base record passes");
    assert_eq!(TABLE_SEARCHES.get(), 83);
}

fn owed(named: &str, source: &str) -> Value {
    hand(&format!(
        r#"{{
            "name": "host-loss-safety cites its own cell with {named}",
            "function": "check_items",
            "control": "the base record",
            "record": [["set", ["items", 31, "source"], "{source}"]],
            "expected": {{"refusal": "malformed readiness record: item host-loss-safety is a safety floor item of acceptance class host-loss, so it cites acceptance:host-loss/safety or is an open gap, and cites {source}"}}
        }}"#
    ))
}

fn beside_the_owed_citation() -> [Value; 2] {
    [
        owed(
            "bytes behind the floor",
            "acceptance:host-loss/safety-extra",
        ),
        owed("the floor cut short", "acceptance:host-loss/safe"),
    ]
}

/// The citation a delegated floor item owes ends at its floor. A citation that holds further bytes
/// behind the floor, or a part of the floor, is another citation, so the rule of the owed citation
/// refuses it ahead of the rule that reads the cited column.
#[test]
fn an_owed_citation_with_bytes_more_or_fewer_at_its_floor_is_another_citation() {
    for other in &beside_the_owed_citation() {
        assert!(one_input_apart(other, row("the base record")));
        let refusal = beside_its_control(other);
        assert_eq!(refusal.kind(), Kind::Refused, "{}", name(other));
        assert_eq!(rule_of(&refusal), 947, "{}", name(other));
    }
}

#[test]
fn a_delegated_floor_item_writes_the_citation_it_owes_where_it_cites_another() {
    let (record, ctx, ids) = inputs(row("the base record"));
    CITATIONS_WRITTEN.set(0);
    let _report = check_items(&record, &ctx, &ids).expect("the base record passes");
    assert_eq!(CITATIONS_WRITTEN.get(), 0);
    let [longer, shorter] = beside_the_owed_citation();
    for cites_another in [
        row("host-loss-safety cites a catalog record"),
        &longer,
        &shorter,
    ] {
        CITATIONS_WRITTEN.set(0);
        let refusal =
            checked(cites_another).expect_err("the item cites another source than its own cell");
        assert_eq!(rule_of(&refusal), 947, "{}", name(cites_another));
        assert_eq!(CITATIONS_WRITTEN.get(), 1, "{}", name(cites_another));
    }
}

fn sought(text: &[u8], needle: &[u8]) -> (bool, u64, usize) {
    BYTES_COMPARED.set(0);
    let (found, asked) = crate::heap::asked(|| runs_in(text, needle));
    (found, BYTES_COMPARED.get(), asked)
}

fn most(text: usize, needle: usize) -> u64 {
    (2 * text + 5 * needle) as u64
}

/// The test bounds the pairs compared in each search by `most`. For `ends`, the cut stands before
/// `b`: in the text of `a` alone, the mismatch at the cut advances the start one byte. For `starts`,
/// the cut stands after `b`: in the text of `a` alone, the part behind the cut matches before `b`
/// differs, and the start advances past the longer part; in `broken_twice`, `b` ends a match of
/// `run.len() - 2` bytes behind the cut and the start advances past `b`. For `run`, the cut stands
/// at offset zero: `b` ends the match and the start advances past `b`, after `run.len() - 1`
/// matching bytes in `behind_a_break` and `broken_twice` and after 1,024 in `behind_a_mid_break`.
/// For `periodic`, the cut stands after `abb`, which repeats one period later: at each start of
/// `near_misses` where `aabb` matches behind the cut, the part ahead differs and the start advances
/// by the period.
#[test]
fn a_search_compares_a_bounded_total_of_bytes_and_asks_for_no_memory() {
    let (run, text) = (vec![b'a'; 2048], vec![b'a'; 4096]);
    let ends = [run.as_slice(), b"b"].concat();
    let starts = [b"b".as_slice(), &run].concat();
    let short = &run[1..];
    let text_and_b = [text.as_slice(), b"b"].concat();
    let b_and_text = [b"b".as_slice(), &text].concat();
    let broken_twice = [short, b"b", short, b"b"].concat();
    let behind_a_break = [short, b"b", &run].concat();
    let behind_a_mid_break = [&run[..1024], b"b", &run].concat();
    let (periodic, near_misses) = (b"abbaabb".to_vec(), b"aabbb".repeat(1638));
    let searches = [
        (&ends, &text, false),
        (&ends, &text_and_b, true),
        (&starts, &text, false),
        (&starts, &b_and_text, true),
        (&starts, &broken_twice, false),
        (&run, &text, true),
        (&run, &broken_twice, false),
        (&run, &behind_a_break, true),
        (&run, &behind_a_mid_break, true),
        (&periodic, &near_misses, false),
    ];
    for (at, (needle, text, held)) in searches.into_iter().enumerate() {
        let (found, compared, asked) = sought(text, needle);
        assert_eq!(found, held, "search {at}");
        assert!(
            compared > 0 && compared <= most(text.len(), needle.len()),
            "search {at}: {compared}"
        );
        assert_eq!(asked, 0, "search {at}");
    }
}

fn check_item_under_a_text_of_classes(classes: &str, class: &str) -> (Result<(), Refusal>, u64) {
    let (record, ctx, ids) = inputs(row("the base record"));
    let mut record = Value::Object(record);
    let steps = json::parse(&format!(
        r#"[["set", ["classes"], "{classes}"], ["set", ["items", 75, "class"], "{class}"]]"#
    ))
    .expect("the steps are JSON");
    apply(&mut record, &steps);
    let record = members(&record);
    let item = members(&items(record.get("items").expect("the record holds items"))[75]);
    BYTES_COMPARED.set(0);
    let outcome = check_item(item, record, &ctx, &ids);
    (outcome, BYTES_COMPARED.get())
}

#[test]
fn a_class_is_sought_in_a_text_of_classes_within_the_search_bound() {
    let (classes, class) = ("a".repeat(4096), format!("{}b", "a".repeat(2048)));
    let (absent, compared) = check_item_under_a_text_of_classes(&classes, &class);
    assert_eq!(
        rule_of(&absent.expect_err("the text holds no such run")),
        996
    );
    assert!(compared > 0 && compared <= most(4096, 2049), "{compared}");
    let (held, compared) = check_item_under_a_text_of_classes(&format!("{classes}b"), &class);
    assert_eq!(held.expect_err("a text has no rows").kind(), Kind::Fault);
    assert!(compared > 0 && compared <= most(4097, 2049), "{compared}");
}

fn words(letters: &[u8], longest: usize) -> Vec<Vec<u8>> {
    let mut words = vec![Vec::new()];
    let mut from = 0;
    for _ in 0..longest {
        let until = words.len();
        for at in from..until {
            for byte in letters {
                let mut word = words[at].clone();
                word.push(*byte);
                words.push(word);
            }
        }
        from = until;
    }
    words
}

#[test]
fn a_run_is_found_in_every_short_text_where_a_window_of_the_text_equals_it() {
    for (letters, longest, sought_longest, pairs) in [
        (b"ab".as_slice(), 10, 8, 2047 * 511),
        (b"abc", 6, 5, 1093 * 364),
    ] {
        let (texts, needles) = (words(letters, longest), words(letters, sought_longest));
        assert_eq!(texts.len() * needles.len(), pairs);
        for text in &texts {
            for needle in &needles {
                let windowed =
                    needle.is_empty() || text.windows(needle.len()).any(|window| window == needle);
                let (found, compared, asked) = sought(text, needle);
                assert_eq!(found, windowed, "{needle:?} in {text:?}");
                assert!(
                    compared <= most(text.len(), needle.len()),
                    "{needle:?} in {text:?}"
                );
                assert_eq!(asked, 0);
            }
        }
    }
}

#[test]
fn a_text_with_a_lone_surrogate_is_sought_by_its_bytes() {
    let text = |codes: &[u32]| Text::from_code_points(codes.iter().copied()).expect("code points");
    let container = Value::String(text(&[0x61, 0xD83D, 0xD800]));
    let what = || Text::from("the container");
    for (member, held) in [
        (text(&[0xD800]), true),
        (text(&[0xD83D, 0xD800]), true),
        (text(&[0xD801]), false),
        (text(&[0xD83D, 0xD801]), false),
    ] {
        let found = holds(&container, member.as_bytes(), what).expect("a text is a container");
        assert_eq!(found, held, "{member:?}");
    }
}

#[test]
fn a_fault_names_the_member_it_read_and_what_it_found() {
    for (named, sentence) in [
        (
            "census-full a number",
            "class row census-full is no object but int",
        ),
        (
            "power-loss a number",
            "class row power-loss is no object but int",
        ),
        (
            "power-loss without its delegate",
            "class row power-loss holds no delegated",
        ),
        (
            "census-full without its exclusions",
            "class row census-full holds no excluded",
        ),
        (
            "host-loss of the acceptance record without cold",
            "acceptance class host-loss holds no cold",
        ),
        (
            "host-loss of the acceptance record without evidence",
            "acceptance class host-loss holds no evidence",
        ),
        (
            "host-loss of the acceptance record a list",
            "acceptance class host-loss is no object but list",
        ),
        (
            "host-loss evidence of the acceptance record a list",
            "the evidence of acceptance class host-loss is no object but list",
        ),
        (
            "route-monotonic cites a record without a job",
            "catalog record client-route-high-water holds no job",
        ),
        (
            "route-monotonic cites a record that is a list",
            "catalog record client-route-high-water is no object but list",
        ),
        (
            "the record's classes a list of their names",
            "the readiness record's classes is no object but list",
        ),
        (
            "census-full excluding a number",
            "the exclusions of class row census-full is no object, array or text but int",
        ),
        (
            "power-loss excluding a number",
            "the exclusions of class row power-loss are int, which has no members",
        ),
        (
            "census-full excluding a list of a list",
            "an exclusion of class row census-full is an array or an object, which no set holds",
        ),
    ] {
        let fault = called(row(named)).expect_err("the row faults");
        assert_eq!(fault.kind(), Kind::Fault, "{named}");
        assert_eq!(fault.sentence().to_string(), sentence, "{named}");
    }
}

/// Set construction requires hashable exclusions, so an array or object member triggers a fault
/// even after a number or unrecognized kind. With only a number after all recognized kinds, the
/// exclusions differ from the kinds, and rule 1041 refuses the empty safety floor of `power-loss`.
#[test]
fn an_array_or_an_object_behind_a_stray_exclusion_is_a_fault() {
    let number = row("power-loss excludes a list of every kind and a number");
    let refusal = checked(number).expect_err("the exclusions are not the kinds");
    assert_eq!(rule_of(&refusal), 1041);
    for (named, members) in [
        ("a number and an empty list", "5, []"),
        ("a number and an object", "5, {}"),
        ("the kind canary and an empty list", r#""canary", []"#),
    ] {
        let behind = hand(&format!(
            r#"{{
                "name": "power-loss excludes a list of every kind, {named}",
                "function": "check_items",
                "control": "power-loss excludes a list of every kind in another order",
                "record": [["set", ["classes", "power-loss", "excluded"],
                    ["review", "rehearsal", "staging", "store", "hardware", "simulation", "model", {members}]]],
                "expected": {{"fault": "TypeError"}}
            }}"#
        ));
        assert!(one_input_apart(&behind, number), "{named}");
        let fault = beside_its_control(&behind);
        assert_eq!(fault.kind(), Kind::Fault, "{named}");
        assert_eq!(
            fault.sentence().to_string(),
            "an exclusion of class row power-loss is an array or an object, which no set holds",
            "{named}"
        );
    }
}

fn over(row: &Value, ids: &str) -> Value {
    let mut row = row.clone();
    let Value::Object(members) = &mut row else {
        panic!("a row is an object");
    };
    members.insert("runbook_ids", hand(ids));
    row
}

#[test]
fn the_bare_word_runbook_cites_the_empty_id_where_the_ids_hold_it_alone() {
    let passing =
        row("runbook-coverage cites the bare word runbook over runbook ids with an empty id");
    let refusing = row("runbook-coverage cites the bare word runbook");
    assert_eq!(member(passing, "record"), member(refusing, "record"));
    let alone = over(passing, r#"[""]"#);
    let (record, _, ids) = inputs(&alone);
    assert_eq!(ids, BTreeSet::from([Text::from("")]));
    let cited = items(record.get("items").expect("the record holds items"))
        .iter()
        .map(members)
        .find(|item| among(field(item, "id"), &["runbook-coverage"]))
        .expect("the record holds runbook-coverage");
    assert!(among(field(cited, "source"), &["runbook"]));
    let _passed = checked(&alone).expect("the ids hold the empty id");
    let none = over(refusing, "[]");
    assert!(inputs(&none).2.is_empty());
    let refusal = checked(&none).expect_err("the ids hold no id");
    assert_eq!(rule_of(&refusal), 971);
}

fn end_contract(named: &str, source: &str, table: &str, expected: &str) -> Value {
    hand(&format!(
        r#"{{
            "name": "end-contract cites {named}",
            "function": "check_items",
            "control": "the base record",
            "record": [["set", ["items", 14, "source"], "{source}"], {table}],
            "expected": {expected}
        }}"#
    ))
}

/// `end-contract` has a null class and is the first item whose source reads the class table. Citing
/// an unknown gate, `end-contract` reads `classes` before rule 952. A missing `classes` key returns
/// a `Kind::Fault`; a list returns a `Kind::Fault` that names `list`. With the base record's
/// `classes`, rule 952 rejects the gate. Rule 938 rejects a blank `source` before the check reads
/// `classes`, even when the key is absent.
#[test]
fn a_cited_gate_reads_the_class_table_ahead_of_the_gates_rule() {
    let (base, _, _) = inputs(row("the base record"));
    let listed = items(base.get("items").expect("the record holds items"));
    for item in listed[..14].iter().map(members) {
        let source = field(item, "source");
        assert!(
            matches!(field(item, "class"), Value::Null)
                && (matches!(source, Value::Null) || among(source, &["review"])),
            "{:?} has a null class and a null or review source",
            field(item, "id")
        );
    }
    let target = members(&listed[14]);
    assert!(among(field(target, "id"), &["end-contract"]));
    assert!(matches!(field(target, "class"), Value::Null));
    let absent = r#"["drop", ["classes"]]"#;
    let whole = row("end-contract cites no gate");
    let refusal = checked(whole).expect_err("the item cites no gate");
    assert_eq!(rule_of(&refusal), 952);
    let reached = end_contract(
        "a blank source in a record without classes",
        "",
        absent,
        r#"{"refusal": "malformed readiness record: item end-contract source is neither null nor a text"}"#,
    );
    let refusal = beside_its_control(&reached);
    assert_eq!(rule_of(&refusal), 938);
    for (named, table, raised, sentence) in [
        (
            "no gate in a record without classes",
            absent,
            "KeyError",
            "the readiness record holds no classes",
        ),
        (
            "no gate in a record whose classes are a list",
            r#"["set", ["classes"], []]"#,
            "AttributeError",
            "the readiness record's classes is no object but list",
        ),
    ] {
        let unread = end_contract(
            named,
            "gate:no-gate",
            table,
            &format!(r#"{{"fault": "{raised}"}}"#),
        );
        assert!(one_input_apart(&unread, whole), "{named}");
        assert_eq!(
            one_input_apart(&unread, &reached),
            table == absent,
            "{named}"
        );
        let fault = beside_its_control(&unread);
        assert_eq!(fault.kind(), Kind::Fault, "{named}");
        assert_eq!(fault.sentence().to_string(), sentence, "{named}");
    }
}

/// Items 24 and 25 of the base record are `runbook-coverage` and `operator-procedures`, of the kind
/// `rehearsal`, and item 105 is a rehearsal item of another id. A rule that admits the source by
/// the item's kind alone passes the third row.
#[test]
fn the_runbooks_source_is_taken_by_the_two_runbook_items_alone() {
    let cited = |item: usize, source: &str| {
        called(&hand(&format!(
            r#"{{"name": "item {item} cites {source}", "function": "check_items",
                "record": [["set", ["items", {item}, "source"], "{source}"]]}}"#
        )))
    };
    for item in [24, 25] {
        assert!(cited(item, "runbooks").is_ok(), "item {item}");
    }
    let sentence = |refused: Result<Value, Refusal>| {
        let refusal = refused.expect_err("the source is refused");
        assert_eq!(refusal.kind(), crate::hit_gate::Kind::Refused);
        refusal.sentence().to_string()
    };
    assert_eq!(
        sentence(cited(105, "runbooks")),
        "malformed readiness record: item unknown-write-tabletop cites runbooks: the source grades \
         a rehearsal item of ['runbook-coverage', 'operator-procedures'] over the index entries its \
         criterion names"
    );
    assert_eq!(
        sentence(cited(24, "runbooks:RB-hold-device")),
        "malformed readiness record: item runbook-coverage cites 'runbooks:RB-hold-device', which \
         names no source this record grades"
    );
}
