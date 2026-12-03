use super::*;
use crate::hit_gate::Kind;
use crate::json;
use crate::measurement_frame::edits_support::{name, string};
use crate::measurement_frame::test_support::{items, members};
use crate::readiness::STANDING;
use crate::readiness::verdict_support::{
    ROWS, admitted, arguments, expected, function, january_firsts, judgments, passing_evidence,
    passing_items, passing_record, rows, vocabulary,
};

fn value_of<T>(found: Result<T, Refusal>, into: impl FnOnce(T) -> Value) -> Object {
    let mut outcome = Object::new();
    match found {
        Ok(value) => outcome.insert("value", into(value)),
        Err(refusal) if refusal.kind() == Kind::Fault => {
            outcome.insert("fault", Value::String(refusal.sentence().clone()));
        }
        Err(refusal) => outcome.insert("refusal", Value::String(refusal.sentence().clone())),
    }
    outcome
}

fn text_or_null(found: Option<Text>) -> Value {
    found.map_or(Value::Null, Value::String)
}

fn integer(value: &Value) -> i64 {
    match value {
        Value::Integer(integer) => integer.to_string().parse().expect("a day of 64 bits"),
        other => panic!("a day number is an integer, not {other:?}"),
    }
}

/// `outcome` stores the library result under `value`, a fault sentence under `fault`, or any other
/// refusal sentence under `refusal`.
fn outcome(row: &Value) -> Object {
    let argument = || {
        members(row)
            .get("argument")
            .expect("a calendar row names its argument")
    };
    match function(row) {
        "day_number" => value_of(Ok(day_number(string(argument()))), |day| {
            day.map_or(Value::Null, |day| {
                let day = u64::try_from(day).expect("a day number is positive");
                Value::Integer(json::Integer::from(day))
            })
        }),
        "date_of" => value_of(Ok(date_of(integer(argument()))), text_or_null),
        named => {
            let a = arguments(row);
            match named {
                "class_cells" => value_of(
                    class_cells(&a.record, &a.items, &a.ev, &a.revision),
                    Value::Object,
                ),
                "register" => value_of(
                    register(&a.exceptions, &a.record, &a.items, a.today.as_ref()),
                    Value::Array,
                ),
                "verdict" => value_of(verdict(&a.record, &a.items, &a.exceptions), |(v, why)| {
                    let why = why.into_iter().map(Value::String).collect();
                    Value::Array(vec![Value::String(Text::from(v)), Value::Array(why)])
                }),
                "lift_contradictions" => value_of(
                    lift_contradictions(&a.record, &a.items, &a.ev, &a.revision),
                    Value::Object,
                ),
                "valid_until" => value_of(valid_until(&a.items, &a.exceptions), text_or_null),
                other => panic!("{}: no function {other}", name(row)),
            }
        }
    }
}

/// With `library` absent, `agrees` returns `Ok(())` when the values have identical JSON text or
/// both sides report faults. With `library` present, `agrees` requires `library` to be the text
/// `fault`, a script value and a library fault.
fn agrees(row: &Value) -> Result<(), String> {
    let (found, expected) = (outcome(row), expected(row));
    let differs = match members(row).get("library") {
        None => false,
        Some(Value::String(marker)) if *marker == "fault" => true,
        Some(other) => return Err(format!("{}: library is {other:?}", name(row))),
    };
    let agreed = match (expected.get("value"), expected.get("fault")) {
        (Some(_), None) if differs => found.get("fault").is_some(),
        (Some(value), None) => found.get("value").map(json::text) == Some(json::text(value)),
        (None, Some(_)) => !differs && found.get("fault").is_some(),
        _ => false,
    };
    if agreed {
        Ok(())
    } else {
        Err(format!(
            "{}: the library gives {}, the script {}",
            name(row),
            json::text(&Value::Object(found)),
            json::text(&Value::Object(expected))
        ))
    }
}

fn of_case(case: &str) -> Vec<&'static Value> {
    rows()
        .iter()
        .filter(
            |row| matches!(members(row).get("case"), Some(Value::String(named)) if *named == case),
        )
        .collect()
}

/// `carried` requires every row in `case` to match the script by JSON text or fault status and
/// requires the rows to name exactly five distinct functions.
fn carried(case: &str) {
    let found = of_case(case);
    assert!(!found.is_empty(), "the rows hold the case {case}");
    let reached: std::collections::BTreeSet<&str> = found.iter().map(|row| function(row)).collect();
    assert_eq!(reached.len(), 5, "{case} reaches {reached:?}");
    for row in found {
        agrees(row).unwrap_or_else(|why| panic!("{why}"));
    }
}

#[test]
fn a_lifted_gate_whose_items_are_unresolved_is_contradicted() {
    carried("test_a_lifted_gate_whose_items_are_unresolved_is_contradicted");
}

#[test]
fn a_lifted_gamedays_gate_needs_a_judge_for_each_package_that_grades_an_applicable_item() {
    carried(
        "test_a_lifted_gamedays_gate_needs_a_judge_for_each_package_that_grades_an_applicable_item",
    );
}

#[test]
fn a_lifted_runbooks_gate_with_operator_procedures_ungraded_is_contradicted() {
    carried("test_a_lifted_runbooks_gate_with_operator_procedures_ungraded_is_contradicted");
}

#[test]
fn a_lifted_runbooks_gate_with_a_runbook_item_unresolved_is_contradicted() {
    carried("test_a_lifted_runbooks_gate_with_a_runbook_item_unresolved_is_contradicted");
}

#[test]
fn a_floor_item_admits_no_exception() {
    carried("test_a_floor_item_admits_no_exception");
}

#[test]
fn an_exception_covers_an_item_of_no_floor() {
    carried("test_an_exception_covers_an_item_of_no_floor");
}

#[test]
fn an_incomplete_exception_counts_as_none_and_a_complete_one_reads_ready_with_exceptions() {
    carried(
        "test_an_incomplete_exception_counts_as_none_and_a_complete_one_reads_ready_with_exceptions",
    );
}

#[test]
fn a_null_launch_authority_reads_not_ready_and_names_the_authority_gate() {
    carried("test_a_null_launch_authority_reads_not_ready_and_names_the_authority_gate");
}

#[test]
fn the_exception_register_rejects_each_flaw() {
    carried("test_the_exception_register_rejects_each_flaw");
}

#[test]
fn a_lifted_monitors_gate_with_unresolved_items_is_contradicted() {
    carried("test_a_lifted_monitors_gate_with_unresolved_items_is_contradicted");
}

#[test]
fn a_lifted_acceptance_gate_needs_an_accepted_receipt() {
    carried("test_a_lifted_acceptance_gate_needs_an_accepted_receipt");
}

#[test]
fn class_cells_read_their_own_items_and_the_acceptance_binding() {
    carried("test_class_cells_read_their_own_items_and_the_acceptance_binding");
}

#[test]
fn a_class_cell_reads_a_not_applicable_item_as_worse_than_a_verified_one() {
    carried("test_a_class_cell_reads_a_not_applicable_item_as_worse_than_a_verified_one");
}

#[test]
fn a_failure_class_no_row_names_keeps_the_verdict_not_ready() {
    carried("test_a_failure_class_no_row_names_keeps_the_verdict_not_ready");
}

#[test]
fn a_lifted_real_path_gate_and_its_hit_gate_must_agree() {
    carried("test_a_lifted_real_path_gate_and_its_hit_gate_must_agree");
}

#[test]
fn a_non_finite_exception_field_is_listed_empty_and_the_receipt_renders() {
    carried("test_a_non_finite_exception_field_is_listed_empty_and_the_receipt_renders");
}

#[test]
fn an_exception_approver_is_the_risk_authority_apart_from_the_owner_and_the_launch_authority() {
    carried(
        "test_an_exception_approver_is_the_risk_authority_apart_from_the_owner_and_the_launch_authority",
    );
}

#[test]
fn a_rejected_exception_keeps_only_its_declared_fields() {
    carried("test_a_rejected_exception_keeps_only_its_declared_fields");
}

#[test]
fn an_age_past_the_calendar_bounds_valid_until_at_the_last_date() {
    carried("test_an_age_past_the_calendar_bounds_valid_until_at_the_last_date");
}

#[test]
fn class_cells_take_the_worst_citation_and_name_what_grades_nothing() {
    carried("test_class_cells_take_the_worst_citation_and_name_what_grades_nothing");
}

#[test]
fn every_row_gives_the_script_s_outcome() {
    let failed: Vec<String> = rows().iter().filter_map(|row| agrees(row).err()).collect();
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// Rows with `lines` must match the script's outcome, and every line of `listed` stands under some
/// row.
#[test]
fn the_lines_of_other_cases_give_the_script_s_outcome() {
    let mut lines = Vec::new();
    for row in rows() {
        if let Some(found) = members(row).get("lines") {
            agrees(row).unwrap_or_else(|why| panic!("{why}"));
            lines.extend(items(found).iter().map(integer));
        }
    }
    lines.sort_unstable();
    lines.dedup();
    let listed = [
        9637, 9640, 9647, 9679, 9680, 9681, 9868, 9965, 9993, 10001, 10002, 10092, 10356, 10357,
        10368, 10375, 10465, 10467, 11836,
    ];
    assert_eq!(lines, listed);
}

#[test]
fn the_rows_hold_each_function_s_recorded_count() {
    let mut counts = std::collections::BTreeMap::new();
    for row in rows() {
        *counts.entry(function(row)).or_insert(0) += 1;
    }
    let recorded = [
        ("class_cells", 178),
        ("date_of", 9),
        ("day_number", 70),
        ("lift_contradictions", 129),
        ("register", 142),
        ("valid_until", 170),
        ("verdict", 124),
    ];
    assert_eq!(counts.into_iter().collect::<Vec<_>>(), recorded);
    assert_eq!(judgments().len(), 78);
}

fn row_named(named: &str) -> &'static Value {
    rows()
        .iter()
        .find(|row| name(row) == named)
        .unwrap_or_else(|| panic!("the rows hold {named}"))
}

/// When a new row names a control, the control's recorded and library outcomes must both differ
/// from the row's own; a new row that names no control is the control of another.
#[test]
fn each_new_row_differs_from_its_control() {
    let new: Vec<&Value> = rows()
        .iter()
        .filter(|row| members(row).get("judgment").is_none())
        .collect();
    let mut controls = std::collections::BTreeSet::new();
    for found in &new {
        if members(found).get("control").is_none() {
            continue;
        }
        let control = control_of(found);
        controls.insert(name(control));
        assert_ne!(expected(found), expected(control), "{}", name(found));
        assert_ne!(outcome(found), outcome(control), "{}", name(found));
    }
    for found in new {
        let named = members(found).get("control").is_some() || controls.contains(&name(found));
        assert!(named, "{} has no control and is none", name(found));
    }
}

fn value(row: &Value) -> Value {
    outcome(row)
        .get("value")
        .cloned()
        .unwrap_or_else(|| panic!("{} gives a value", name(row)))
}

fn control_of(row: &Value) -> &'static Value {
    row_named(
        &string(
            members(row)
                .get("control")
                .expect("the row names a control"),
        )
        .to_string(),
    )
}

fn states(row: &Value) -> Vec<Text> {
    items(&value(row))
        .iter()
        .map(|entry| string(members(entry).get("state").expect("an entry holds a state")).clone())
        .collect()
}

#[test]
fn each_state_of_register_fires_alone_beside_its_control() {
    for (label, state) in [
        (
            "an exception incomplete",
            "rejected: incomplete, it lacks ['reason']",
        ),
        (
            "an exception of a key outside the exception keys",
            "rejected: it holds keys ['extra'] outside ['approver', 'compensating_control', 'expiry', 'item', 'reason', 'risk_owner']",
        ),
        (
            "an exception of an expiry off the calendar",
            "rejected: its expiry is no YYYY-MM-DD",
        ),
        (
            "an exception of an item the items lack",
            "rejected: it names no item",
        ),
        (
            "an exception of a floor item",
            "rejected: the item is a floor, which no exception covers",
        ),
        (
            "an exception of a resolved item",
            "rejected: the item is resolved",
        ),
        (
            "an exception judged on no day",
            "rejected: the inputs name no date to check its expiry by",
        ),
        (
            "an exception that expired the day before",
            "rejected: it expired on 2026-11-20",
        ),
        (
            "an exception of an approver other than the risk authority",
            "rejected: its approver is not the risk authority",
        ),
        (
            "an exception whose approver owns the risk",
            "rejected: its approver approves its own risk",
        ),
        (
            "an exception whose approver is the launch authority",
            "rejected: its approver is the launch authority, who may not be the only accepter of the risk",
        ),
        ("an accepted exception", "accepted"),
    ] {
        let found = row_named(&format!("register: {label}"));
        assert_eq!(states(found), [Text::from(state)], "{label}");
        assert_ne!(states(control_of(found)), [Text::from(state)], "{label}");
    }
}

fn reasons(row: &Value) -> (Value, Value) {
    match value(row) {
        Value::Array(pair) => (pair[0].clone(), pair[1].clone()),
        other => panic!("a verdict is a pair, not {other:?}"),
    }
}

#[test]
fn each_reason_of_verdict_fires_alone_beside_its_control() {
    for (label, recommended, reason) in [
        (
            "a floor item unresolved",
            "NOT READY",
            Some("floor items ['end-contract'] are unresolved"),
        ),
        (
            "an item of no floor unresolved",
            "NOT READY",
            Some("items ['support-model'] are unresolved and no accepted exception covers them"),
        ),
        (
            "a null launch authority",
            "NOT READY",
            Some("the authority gate is open: role launch is null"),
        ),
        (
            "a failure class no row names",
            "NOT READY",
            Some("failure class power-surge has no class row: no row yet"),
        ),
        (
            "an accepted exception covering the open item",
            "READY WITH EXPLICIT EXCEPTIONS",
            Some("accepted exceptions cover ['support-model']"),
        ),
        ("every item resolved", "READY", None),
    ] {
        let found = row_named(&format!("verdict: {label}"));
        let reasons_of = |reason: Option<&str>| {
            Value::Array(
                reason
                    .map(|why| Value::String(Text::from(why)))
                    .into_iter()
                    .collect(),
            )
        };
        let expected = (Value::String(Text::from(recommended)), reasons_of(reason));
        assert_eq!(reasons(found), expected, "{label}");
        assert_ne!(reasons(control_of(found)), expected, "{label}");
    }
}

#[test]
fn each_sentence_of_lift_contradictions_fires_alone_beside_its_control() {
    for (label, gate, sentence) in [
        (
            "the gamedays gate lifted over an unresolved game-day item",
            "gamedays",
            "gate gamedays is lifted while its items ['census-full-staging'] are unresolved",
        ),
        (
            "the monitors gate lifted over an unresolved observability item",
            "monitors",
            "gate monitors is lifted while its items ['alarm-basis'] are unresolved",
        ),
        (
            "the runbooks gate lifted over operator-procedures unresolved",
            "runbooks",
            "gate runbooks is lifted while its items ['operator-procedures'] are unresolved",
        ),
        (
            "the real-path gate lifted over an unresolved hit-gate item",
            "real-path",
            "gate real-path is lifted while its items ['hit-latency'] are unresolved",
        ),
        (
            "the acceptance gate lifted with no acceptance evidence",
            "acceptance",
            "gate acceptance is lifted while no acceptance receipt bound to the revision is accepted",
        ),
    ] {
        let found = row_named(&format!("lift_contradictions: {label}"));
        let mut expected = Object::new();
        expected.insert(gate, Value::String(Text::from(sentence)));
        assert_eq!(value(found), Value::Object(expected), "{label}");
        assert!(members(&value(control_of(found))).is_empty(), "{label}");
    }
}

fn cell_member(row: &Value, class: &str, kind: &str, key: &str) -> Option<Value> {
    let cells = value(row);
    let cell = members(members(&cells).get(class)?).get(kind)?;
    members(cell).get(key).cloned()
}

#[test]
fn each_form_of_a_cell_fires_beside_its_control() {
    let text = |found: &str| Value::String(Text::from(found));
    let list = |found: &[&str]| Value::Array(found.iter().map(|one| text(one)).collect());
    let forms = [
        (
            "a kind newly excluded",
            "census-full",
            "staging",
            "grade",
            text("EXCLUDED"),
        ),
        (
            "a citation's item failing",
            "census-full",
            "staging",
            "grade",
            text("FAILED"),
        ),
        (
            "a citation's item not applicable",
            "census-full",
            "staging",
            "grade",
            text("NOT APPLICABLE"),
        ),
        (
            "a citation that grades nothing alone",
            "census-full",
            "staging",
            "ungraded",
            list(&["gameday:GD-99"]),
        ),
        (
            "a citation's item marked unjudged",
            "census-full",
            "staging",
            "unjudged",
            list(&["census-full-staging"]),
        ),
        (
            "a kind without citations given one",
            "census-full",
            "model",
            "ungraded",
            list(&["gameday:GD-9"]),
        ),
        (
            "an acceptance cell failing",
            "host-loss",
            "model",
            "grade",
            text("FAILED"),
        ),
        (
            "a row delegated to acceptance with no acceptance evidence",
            "census-full",
            "acceptance_verdict",
            "reason",
            text("no acceptance inputs"),
        ),
        (
            "a lone acceptance kind with no acceptance evidence",
            "host-loss",
            "model",
            "grade",
            text("MISSING"),
        ),
        (
            "a citation's item marked unjudged beside a citation that grades nothing",
            "census-full",
            "staging",
            "ungraded",
            list(&["gameday:GD-99"]),
        ),
        (
            "an acceptance class failing",
            "host-loss",
            "acceptance_verdict",
            "reason",
            text("the acceptance class reads fail"),
        ),
        (
            "an acceptance class of an unknown verdict",
            "host-loss",
            "acceptance_verdict",
            "grade",
            text("UNVERIFIED"),
        ),
        (
            "an acceptance class unrun",
            "host-loss",
            "acceptance_verdict",
            "grade",
            text("MISSING"),
        ),
        (
            "two graded citations, the second failing",
            "census-full",
            "staging",
            "grade",
            text("FAILED"),
        ),
        (
            "two citations, each of an item marked unjudged, the second by 1",
            "census-full",
            "staging",
            "unjudged",
            list(&["census-full-staging", "support-model"]),
        ),
        (
            "a lone acceptance kind over a cited column demoted by a structural reason",
            "host-loss",
            "model",
            "grade",
            text("UNVERIFIED"),
        ),
    ];
    for (label, class, kind, key, expected) in forms {
        let found = row_named(&format!("class_cells: {label}"));
        let (held, control) = (
            cell_member(found, class, kind, key),
            cell_member(control_of(found), class, kind, key),
        );
        assert_eq!(held, Some(expected), "{label}");
        assert_ne!(held, control, "{label}");
        let (mut cells, mut others) = (value(found), value(control_of(found)));
        for cells in [&mut cells, &mut others] {
            let Value::Object(cells) = cells else {
                panic!("{label}: the cells are an object");
            };
            let Some(Value::Object(row)) = cells.get_mut(class) else {
                panic!("{label}: the cells hold {class}");
            };
            row.remove(kind);
        }
        assert_eq!(
            cells, others,
            "{label}: one cell differs from the control's"
        );
    }
}

#[test]
fn a_cell_holds_ungraded_ahead_of_unjudged() {
    let label = "a citation's item marked unjudged beside a citation that grades nothing";
    let cells = value(row_named(&format!("class_cells: {label}")));
    let cell = members(&cells)
        .get("census-full")
        .and_then(|row| members(row).get("staging"))
        .expect("the cells hold the staging cell of census-full");
    assert_eq!(
        json::text(cell),
        r#"{"grade":"MISSING","citations":["gameday:GD-9","gameday:GD-99"],"ungraded":["gameday:GD-99"],"unjudged":["census-full-staging"]}"#
    );
}

#[test]
fn the_rows_marked_library_are_the_stated_differences() {
    let marked: Vec<String> = rows()
        .iter()
        .filter(|row| members(row).get("library").is_some())
        .map(|row| name(row).to_string())
        .collect();
    let stated = [
        "valid_until: a sole accepted expiry of a number",
        "valid_until: accepted expiries of two numbers",
        "class_cells: an acceptance column of a number over a list of columns",
        "valid_until: a sole accepted expiry of a list",
        "valid_until: a sole accepted expiry of an object",
        "valid_until: a sole accepted expiry of true",
        "valid_until: accepted expiries of two lists",
    ];
    assert_eq!(marked, stated);
    let mut unmarked = Value::Object(members(row_named(stated[0])).clone());
    for other in [Value::Null, Value::String(Text::from("value"))] {
        let Value::Object(row) = &mut unmarked else {
            panic!("a row is an object");
        };
        row.insert("library", other);
        assert!(agrees(&unmarked).is_err());
    }
}

fn fault_of(named: &str) -> Text {
    let found = outcome(row_named(named));
    string(found.get("fault").expect("the row gives a fault")).clone()
}

#[test]
fn a_fault_names_the_holder_that_lacks_the_member() {
    let faults = [
        (
            "class_cells: the fault of a record without classes",
            "the record holds no member 'classes'",
        ),
        (
            "class_cells: the fault of an acceptance record without classes",
            "the acceptance record holds no member 'classes'",
        ),
        (
            "class_cells: the fault of a lone delegated class over a receipt without classes",
            "the acceptance receipt holds no member 'classes'",
        ),
        (
            "lift_contradictions: the fault of an item of a number",
            "an item is no object, so its member 'source' is unread",
        ),
        (
            "lift_contradictions: a record without gates ahead of an item of a number source",
            "a true item source is no text",
        ),
        (
            "class_cells: the fault of a kind's citations of a number",
            "a class row's citations are a number, a boolean or null, so they are not iterated",
        ),
        (
            "class_cells: the fault of acceptance columns of a number",
            "an acceptance record's columns are a number, a boolean or null, so they are not iterated",
        ),
        (
            "register: the fault of record items of a number",
            "the record's items are a number, a boolean or null, so they are not iterated",
        ),
        (
            "class_cells: the fault of excluded kinds of a number",
            "a class row's excluded kinds are no container",
        ),
        (
            "class_cells: the fault of a kind excluded by a list that holds it",
            "the excluded kind 'staging' is read from a list or a text",
        ),
    ];
    for (named, sentence) in faults {
        assert_eq!(fault_of(named), Text::from(sentence), "{named}");
    }
}

#[test]
fn a_recorded_outcome_of_another_shape_is_refused() {
    use crate::readiness::verdict_support::recorded_outcome;
    let base = members(row_named("class_cells: a citation's item failing")).clone();
    let steps = members(base.get("expected").expect("the row records its outcome"))
        .get("steps")
        .expect("the row records steps")
        .clone();
    let shaped = |pairs: Vec<(&str, Value)>| {
        let mut outcome = Object::new();
        for (key, value) in pairs {
            outcome.insert(key, value);
        }
        let mut row = base.clone();
        row.insert("expected", Value::Object(outcome));
        Value::Object(row)
    };
    let fault = Value::String(Text::from("KeyError"));
    assert!(recorded_outcome(&shaped(vec![("steps", steps.clone())])).is_ok());
    assert!(recorded_outcome(&shaped(vec![("fault", fault.clone())])).is_ok());
    for refused in [
        vec![("fault", Value::Null)],
        vec![("fault", Value::String(Text::from("")))],
        vec![("steps", steps.clone()), ("value", Value::Null)],
        vec![("steps", steps.clone()), ("fault", fault.clone())],
        vec![("steps", Value::Null)],
        vec![],
    ] {
        let why = recorded_outcome(&shaped(refused)).expect_err("another shape");
        assert!(
            why.starts_with("class_cells: a citation's item failing:"),
            "{why}"
        );
    }
    let mut register = members(row_named("register: an accepted exception")).clone();
    let mut outcome = Object::new();
    outcome.insert("steps", steps);
    register.insert("expected", Value::Object(outcome));
    assert!(recorded_outcome(&Value::Object(register)).is_err());
}

fn vocabulary_names(key: &str) -> Vec<Text> {
    let found = vocabulary().get(key).expect("the vocabulary holds the key");
    items(found).iter().map(string).cloned().collect()
}

#[test]
fn the_tables_hold_the_script_s_values() {
    let names =
        |found: &[&str]| -> Vec<Text> { found.iter().map(|name| Text::from(*name)).collect() };
    let lifted: Vec<&str> = LIFT_EVIDENCE.iter().map(|(gate, _)| *gate).collect();
    assert_eq!(vocabulary_names("LIFT_EVIDENCE"), names(&lifted));
    assert_eq!(vocabulary_names("KINDS"), names(&KINDS));
    assert_eq!(vocabulary_names("EXCEPTION_KEYS"), names(&EXCEPTION_KEYS));
}

#[test]
fn the_gamedays_gate_needs_an_owning_judge_in_its_standing_reason_and_its_lift() {
    use crate::readiness::record_support::record;
    let words = "each package that grades an applicable item has";
    let standing = STANDING
        .iter()
        .find(|(gate, _)| *gate == "gamedays")
        .map(|(_, reason)| *reason)
        .expect("the gamedays gate has a standing reason");
    let recorded = members(
        vocabulary()
            .get("STANDING")
            .expect("the vocabulary holds STANDING"),
    );
    assert_eq!(
        recorded.get("gamedays"),
        Some(&Value::String(Text::from(standing)))
    );
    assert!(standing.contains(words));
    let record = Value::Object(record());
    let gate = members(members(&record).get("gates").expect("gates")).get("gamedays");
    let lifts = string(
        members(gate.expect("the gamedays gate"))
            .get("lifts_when")
            .expect("lifts_when"),
    );
    assert!(lifts.contains(&Text::from(words)), "{lifts}");
}

#[test]
fn the_passing_judgment_takes_the_passing_arguments() {
    let passing = members(
        judgments()
            .iter()
            .find(|judgment| name(judgment).starts_with("test_every_item_passing_with_gates_open"))
            .expect("the rows hold the passing judgment"),
    );
    for key in ["record", "items", "ev", "exceptions"] {
        assert_eq!(passing.get(key), Some(&Value::Array(Vec::new())), "{key}");
    }
    assert!(passing_record().get("classes").is_some());
    assert!(passing_items().len() > 100);
    assert!(passing_evidence().get("acceptance_record").is_some());
}

#[test]
fn day_number_numbers_the_texts_dated_admits_and_no_other() {
    let mut last = None;
    for year in 1..=9999 {
        for month in 0..=13 {
            for day in 0..=32 {
                let date = Text::from(format!("{year:04}-{month:02}-{day:02}"));
                let number = day_number(&date);
                assert_eq!(
                    number.is_some(),
                    dated(&Value::String(date.clone())),
                    "{date}"
                );
                if let Some(number) = number {
                    if let Some(last) = last {
                        assert_eq!(number, last + 1, "{date}");
                    }
                    last = Some(number);
                }
            }
        }
    }
}

#[test]
fn the_first_day_of_each_year_has_the_interpreter_s_number() {
    let firsts = january_firsts();
    assert_eq!(firsts.len(), 9999);
    for (year, first) in (1..).zip(firsts) {
        let date = Text::from(format!("{year:04}-01-01"));
        assert_eq!(day_number(&date), Some(integer(first)), "{date}");
    }
}

#[test]
fn every_day_number_writes_back_the_date_it_numbers() {
    for day in 1..=3_652_059 {
        let date = date_of(day).unwrap_or_else(|| panic!("day {day} has a date"));
        assert_eq!(day_number(&date), Some(day), "{date}");
    }
    assert_eq!(date_of(0), None);
    assert_eq!(date_of(3_652_060), None);
}

#[test]
fn the_rows_file_refuses_another_inputs_file_or_context() {
    use crate::readiness::inputs_support::ROWS as INPUTS;
    use crate::readiness::record_support::CONTEXT;
    assert!(admitted(ROWS, INPUTS, CONTEXT).is_ok());
    let other_inputs = format!("{INPUTS} ");
    let refused = admitted(ROWS, &other_inputs, CONTEXT).expect_err("other inputs");
    assert!(refused.contains(" inputs_sha256:"), "{refused}");
    let other_context = format!("{CONTEXT} ");
    assert!(admitted(ROWS, INPUTS, &other_context).is_err());
    let digest = |text: &str| crate::python::hexdigest(text.as_bytes());
    let rebound = ROWS.replacen(&digest(CONTEXT), &digest(&other_context), 1);
    assert_ne!(rebound, ROWS);
    let refused = admitted(&rebound, INPUTS, CONTEXT).expect_err("the rows' context digest");
    assert!(refused.contains(" context_sha256:"), "{refused}");
    let refused = admitted(&rebound, INPUTS, &other_context).expect_err("the inputs' context");
    assert!(
        refused.contains("the inputs file's rows are refused"),
        "{refused}"
    );
    for (key, member, other) in [
        ("commit", "\"commit\": \"4", "\"commit\": \"5"),
        ("script", "\"script\": \"a", "\"script\": \"b"),
        ("test", "\"test\": \"7", "\"test\": \"8"),
        ("inputs", "\"inputs\": \"i", "\"inputs\": \"j"),
        ("context", "\"context\": \"c", "\"context\": \"d"),
        (
            "inputs_commit",
            "\"inputs_commit\": \"4",
            "\"inputs_commit\": \"5",
        ),
        (
            "context_commit",
            "\"context_commit\": \"f",
            "\"context_commit\": \"e",
        ),
        ("python", "\"python\": \"3.9.25\"", "\"python\": \"\""),
        ("python", "\"python\": \"3.9.25\"", "\"python\": \"3.9.24\""),
        (
            "command",
            "\"command\": \"python3",
            "\"command\": 5, \"was\": \"python3",
        ),
        (
            "program",
            "\"program\": \"import",
            "\"program\": \"\", \"was\": \"import",
        ),
    ] {
        let rows = ROWS.replacen(member, other, 1);
        assert_ne!(rows, ROWS, "{member}");
        let refused = admitted(&rows, INPUTS, CONTEXT).expect_err(member);
        assert!(
            refused.ends_with(key) || refused.contains(&format!(" {key}:")),
            "{refused}"
        );
    }
}
