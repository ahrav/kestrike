use super::*;
use crate::hit_gate::Kind;
use crate::json;
use crate::measurement_frame::edits_support::{apply, name, string};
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
        ("class_cells", 207),
        ("date_of", 9),
        ("day_number", 70),
        ("lift_contradictions", 143),
        ("register", 167),
        ("valid_until", 175),
        ("verdict", 125),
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

/// `replayed` returns the six arguments that `row` replays as one object: `record`, `items`, `ev`,
/// `exceptions`, `revision` and `today`, where a judgment on no day holds null.
fn replayed(row: &Value) -> Value {
    let found = arguments(row);
    let mut all = Object::new();
    all.insert("record", Value::Object(found.record));
    all.insert("items", Value::Object(found.items));
    all.insert("ev", Value::Object(found.ev));
    all.insert("exceptions", Value::Array(found.exceptions));
    all.insert("revision", Value::String(found.revision));
    all.insert("today", found.today.map_or(Value::Null, Value::String));
    Value::Object(all)
}

/// `steps_from_control` requires the arguments that `row` replays to equal, as JSON text, the
/// arguments its control replays with `steps` applied. Each step's path opens with the name of the
/// argument it edits.
fn steps_from_control(row: &Value, steps: &str) {
    let mut wanted = replayed(control_of(row));
    let steps = json::parse_unique(steps).unwrap_or_else(|why| panic!("{steps}: {why:?}"));
    apply(&mut wanted, &steps);
    assert_eq!(
        json::text(&replayed(row)),
        json::text(&wanted),
        "{}",
        name(row)
    );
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
            "an exception of an expiry off the calendar before the judging day",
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
        (
            "an exception of an item the items lack that expired the day before",
            "rejected: it names no item",
        ),
        (
            "an exception of a floor item that expired the day before",
            "rejected: the item is a floor, which no exception covers",
        ),
        (
            "an exception of a resolved item that expired the day before",
            "rejected: the item is resolved",
        ),
        (
            "an exception judged on no day of an approver other than the risk authority",
            "rejected: the inputs name no date to check its expiry by",
        ),
        (
            "an exception judged on no day whose approver owns the risk",
            "rejected: the inputs name no date to check its expiry by",
        ),
        (
            "an exception judged on no day whose approver is the launch authority",
            "rejected: the inputs name no date to check its expiry by",
        ),
    ] {
        let found = row_named(&format!("register: {label}"));
        assert_eq!(states(found), [Text::from(state)], "{label}");
        assert_ne!(states(control_of(found)), [Text::from(state)], "{label}");
    }
    for (label, steps) in [
        (
            "an exception of an expiry off the calendar before the judging day",
            r#"[["set",["exceptions",0,"expiry"],"2026-02-30"]]"#,
        ),
        (
            "an exception of an item the items lack that expired the day before",
            r#"[["set",["exceptions",0,"item"],"no-such-item"]]"#,
        ),
        (
            "an exception of a floor item that expired the day before",
            r#"[["set",["exceptions",0,"item"],"end-contract"],["set",["items","support-model","grade"],"VERIFIED"],["set",["items","end-contract","grade"],"FAILED"]]"#,
        ),
        (
            "an exception of a resolved item that expired the day before",
            r#"[["set",["exceptions",0,"item"],"recovery-budgets"]]"#,
        ),
        (
            "an exception judged on no day of an approver other than the risk authority",
            r#"[["set",["today"],null]]"#,
        ),
        (
            "an exception judged on no day whose approver owns the risk",
            r#"[["set",["today"],null]]"#,
        ),
        (
            "an exception judged on no day whose approver is the launch authority",
            r#"[["set",["today"],null]]"#,
        ),
    ] {
        steps_from_control(row_named(&format!("register: {label}")), steps);
    }
    let expired = arguments(row_named(
        "register: an exception that expired the day before",
    ));
    let today = expired.today.expect("the row is judged on a day");
    for expiry in ["2026-02-30", "2026-11-20"].map(Text::from) {
        assert!(expiry < today, "{expiry} sorts before {today}");
    }
    let entry = members(&expired.exceptions[0]);
    assert_eq!(
        entry.get("expiry"),
        Some(&Value::String(Text::from("2026-11-20")))
    );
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
            "the real-path gate lifted over another unresolved item of the source hit-gate",
            "real-path",
            "gate real-path is lifted while its items ['support-model'] are unresolved",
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

fn cell_member(cells: &Value, class: &str, kind: &str, key: &str) -> Option<Value> {
    let cell = members(members(cells).get(class)?).get(kind)?;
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
        (
            "a citation's first item failing",
            "census-full",
            "staging",
            "grade",
            text("FAILED"),
        ),
        (
            "two graded citations, the first failing",
            "census-full",
            "staging",
            "grade",
            text("FAILED"),
        ),
        (
            "a failing citation ahead of one that grades nothing",
            "census-full",
            "staging",
            "ungraded",
            list(&["gameday:GD-99"]),
        ),
        (
            "a failing citation ahead of one whose item is marked unjudged",
            "census-full",
            "staging",
            "unjudged",
            list(&["support-model"]),
        ),
        (
            "a citation's first item failing ahead of one marked unjudged",
            "census-full",
            "staging",
            "unjudged",
            list(&["census-full-staging"]),
        ),
        (
            "a lone acceptance kind over a failing column",
            "host-loss",
            "model",
            "grade",
            text("FAILED"),
        ),
        (
            "the acceptance record citing no column under a kind",
            "host-loss",
            "model",
            "ungraded",
            list(&["acceptance:host-loss"]),
        ),
        (
            "a citation that holds acceptance: past its start",
            "host-loss",
            "model",
            "ungraded",
            list(&["x-acceptance:host-loss"]),
        ),
        (
            "an item of a source longer than the citation",
            "census-full",
            "staging",
            "ungraded",
            list(&["gameday:GD-9"]),
        ),
    ];
    for (label, class, kind, key, expected) in forms {
        let found = row_named(&format!("class_cells: {label}"));
        let (mut cells, mut others) = (value(found), value(control_of(found)));
        let (held, control) = (
            cell_member(&cells, class, kind, key),
            cell_member(&others, class, kind, key),
        );
        assert_eq!(held, Some(expected), "{label}");
        assert_ne!(held, control, "{label}");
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

fn staging_cell(label: &str) -> String {
    let cells = value(row_named(&format!("class_cells: {label}")));
    let cell = members(&cells)
        .get("census-full")
        .and_then(|row| members(row).get("staging"))
        .expect("the cells hold the staging cell of census-full");
    json::text(cell)
}

#[test]
fn a_cell_holds_ungraded_ahead_of_unjudged() {
    let label = "a citation's item marked unjudged beside a citation that grades nothing";
    assert_eq!(
        staging_cell(label),
        r#"{"grade":"MISSING","citations":["gameday:GD-9","gameday:GD-99"],"ungraded":["gameday:GD-99"],"unjudged":["census-full-staging"]}"#
    );
}

/// A `FAILED` grade, the worst one, leaves the rest of a cell to be read. The cell records the
/// `ungraded` and `unjudged` entries behind the failing grade, and a fault behind it is the
/// call's outcome.
#[test]
fn a_failing_grade_keeps_the_marks_and_the_faults_behind_it() {
    for (label, cell, steps) in [
        (
            "a failing citation ahead of one that grades nothing",
            r#"{"grade":"FAILED","citations":["gameday:GD-9","gameday:GD-99"],"ungraded":["gameday:GD-99"]}"#,
            r#"[["set",["record","classes","census-full","evidence","staging"],["gameday:GD-9","gameday:GD-99"]]]"#,
        ),
        (
            "a failing citation ahead of one whose item is marked unjudged",
            r#"{"grade":"FAILED","citations":["gameday:GD-9","gameday:GD-8"],"unjudged":["support-model"]}"#,
            r#"[["set",["items","support-model","unjudged"],true]]"#,
        ),
        (
            "a citation's first item failing ahead of one marked unjudged",
            r#"{"grade":"FAILED","citations":["gameday:GD-9"],"unjudged":["census-full-staging"]}"#,
            r#"[["set",["items","census-full-staging","unjudged"],true]]"#,
        ),
        (
            "two graded citations, the first failing",
            r#"{"grade":"FAILED","citations":["gameday:GD-9","gameday:GD-8"]}"#,
            r#"[["set",["items","census-full-staging","grade"],"FAILED"]]"#,
        ),
    ] {
        assert_eq!(staging_cell(label), cell, "{label}");
        steps_from_control(row_named(&format!("class_cells: {label}")), steps);
    }
    for (failing, behind, steps, sentence) in [
        (
            "a citation's item failing",
            "the fault of a failing citation ahead of an acceptance citation of a class the acceptance record lacks",
            r#"[["set",["record","classes","census-full","evidence","staging"],["gameday:GD-9","acceptance:x"]]]"#,
            Some("the acceptance record's classes holds no member 'census-full'"),
        ),
        (
            "a lone acceptance kind over a failing column",
            "the fault of a lone acceptance kind over a failing column ahead of one the receipt lacks",
            r#"[["drop",["ev","acceptance","receipt","classes","host-loss","columns","retention"]]]"#,
            None,
        ),
        (
            "a citation's first item failing",
            "the fault of a citation's first item failing ahead of one without grade",
            r#"[["drop",["items","census-full-staging","grade"]]]"#,
            Some("an item holds no member 'grade'"),
        ),
        (
            "a citation's first item failing",
            "the fault of a citation's first item failing ahead of one of a grade outside the order",
            r#"[["set",["items","census-full-staging","grade"],"PASSED"]]"#,
            Some("the grade 'PASSED' stands outside ORDER"),
        ),
        (
            "two graded citations, the first failing",
            "the fault of a failing citation ahead of one whose item's grade stands outside the order",
            r#"[["set",["items","support-model","grade"],"PASSED"]]"#,
            Some("the grade 'PASSED' stands outside ORDER"),
        ),
    ] {
        let (failing, behind) = (
            row_named(&format!("class_cells: {failing}")),
            row_named(&format!("class_cells: {behind}")),
        );
        assert_eq!(name(control_of(behind)), name(failing));
        steps_from_control(behind, steps);
        assert!(outcome(failing).get("value").is_some(), "{}", name(failing));
        let fault = outcome(behind).get("fault").cloned();
        match sentence {
            Some(sentence) => assert_eq!(
                fault,
                Some(Value::String(Text::from(sentence))),
                "{}",
                name(behind)
            ),
            None => assert!(fault.is_some(), "{}", name(behind)),
        }
    }
}

fn truth(value: Option<&Value>) -> bool {
    matches!(value, Some(Value::Bool(true)))
}

#[test]
fn the_real_path_gate_selects_the_exact_source_alone() {
    let lifted = |label: &str| row_named(&format!("lift_contradictions: {label}"));
    let exact = lifted("the real-path gate lifted over an unresolved hit-gate item");
    assert_eq!(
        json::text(&value(exact)),
        r#"{"real-path":"gate real-path is lifted while its items ['hit-latency'] are unresolved"}"#
    );
    let record = Value::Object(arguments(exact).record);
    let gate = members(
        members(&record)
            .get("gates")
            .expect("the record holds gates"),
    )
    .get("real-path")
    .expect("the gates hold real-path");
    assert!(truth(members(gate).get("lifted")), "{gate:?}");
    for (label, source) in [
        ("under a longer source", "hit-gate-x"),
        (
            "under a source that holds hit-gate past its start",
            "x-hit-gate",
        ),
        ("under the source in capitals", "HIT-GATE"),
        ("under the source with a space behind it", "hit-gate "),
    ] {
        let row = lifted(&format!(
            "the real-path gate lifted over the hit-gate item unresolved {label}"
        ));
        assert_eq!(name(control_of(row)), name(exact), "{label}");
        steps_from_control(
            row,
            &format!(r#"[["set",["items","hit-latency","source"],"{source}"]]"#),
        );
        assert!(members(&value(row)).is_empty(), "{label}");
    }
    let other =
        lifted("the real-path gate lifted over another unresolved item of the source hit-gate");
    steps_from_control(
        other,
        r#"[["set",["items","support-model","source"],"hit-gate"]]"#,
    );
    assert_eq!(
        json::text(&value(other)),
        r#"{"real-path":"gate real-path is lifted while its items ['support-model'] are unresolved"}"#
    );
}

#[test]
fn the_least_accepted_expiry_stands_wherever_it_is_written() {
    let (early, middle, late) = ("2026-12-01", "2026-12-15", "2027-01-01");
    for (label, written, least) in [
        (
            "two accepted expiries, the earlier written last",
            &[late, middle][..],
            middle,
        ),
        (
            "two accepted expiries, the earlier written first",
            &[middle, late][..],
            middle,
        ),
        (
            "three accepted expiries, the earliest written between the others",
            &[late, early, middle][..],
            early,
        ),
        (
            "three accepted expiries, the earliest written last",
            &[late, middle, early][..],
            early,
        ),
        (
            "three accepted expiries, the earliest written first",
            &[early, middle, late][..],
            early,
        ),
    ] {
        let row = row_named(&format!("valid_until: {label}"));
        let replayed = arguments(row);
        let read = |key: &str| -> Vec<Text> {
            replayed
                .exceptions
                .iter()
                .map(|entry| {
                    string(members(entry).get(key).expect("an entry holds the key")).clone()
                })
                .collect()
        };
        let texts =
            |found: &[&str]| -> Vec<Text> { found.iter().map(|one| Text::from(*one)).collect() };
        assert_eq!(read("expiry"), texts(written), "{label}");
        assert_eq!(
            read("state"),
            texts(&vec!["accepted"; written.len()]),
            "{label}"
        );
        assert_eq!(
            valid_until(&replayed.items, &[]).ok(),
            Some(None),
            "{label}"
        );
        assert_eq!(value(row), Value::String(Text::from(least)), "{label}");
    }
}

/// When two items share an id, a `floor` value of `"activation"` on either item makes that id a
/// floor in either order of the items. A record with empty `items` gives an empty set of floors.
#[test]
fn a_floor_is_an_id_that_any_record_item_holds_as_a_floor() {
    let floor = "rejected: the item is a floor, which no exception covers";
    let activation = Some(Value::String(Text::from("activation")));
    for (label, floors, state) in [
        (
            "an exception of a floor item whose id a later record item of no floor repeats",
            Some([activation.clone(), Some(Value::Null)]),
            floor,
        ),
        (
            "an exception of an item whose id a later floor item of the record repeats",
            Some([Some(Value::Null), activation.clone()]),
            floor,
        ),
        (
            "an exception of an item whose id two record items of no floor hold",
            Some([Some(Value::Null), Some(Value::Null)]),
            "accepted",
        ),
        (
            "an exception of an item whose floor the record clears",
            None,
            "accepted",
        ),
        ("record items of an empty object", None, "accepted"),
        ("record items of an empty text", None, "accepted"),
    ] {
        let found = row_named(&format!("register: {label}"));
        assert_eq!(states(found), [Text::from(state)], "{label}");
        let Some(floors) = floors else {
            continue;
        };
        let record = arguments(found).record;
        let held: Vec<Option<Value>> = items(record.get("items").expect("the record holds items"))
            .iter()
            .map(members)
            .filter(|item| item.get("id") == Some(&Value::String(Text::from("end-contract"))))
            .map(|item| item.get("floor").cloned())
            .collect();
        assert_eq!(held, floors, "{label}");
    }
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

fn faults_read(faults: &[(&str, &str)]) {
    for (named, sentence) in faults {
        assert_eq!(fault_of(named), Text::from(*sentence), "{named}");
    }
}

#[test]
fn a_fault_names_the_holder_that_lacks_the_member() {
    faults_read(&[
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
            "class_cells: the fault of a failing citation ahead of an acceptance citation of a class the acceptance record lacks",
            "the acceptance record's classes holds no member 'census-full'",
        ),
        (
            "register: the fault of a record item without floor and no exception",
            "a record item holds no member 'floor'",
        ),
        (
            "register: the fault of an authority without risk and no exception",
            "the record's authority holds no member 'risk'",
        ),
        (
            "register: the fault of an authority without launch and no exception",
            "the record's authority holds no member 'launch'",
        ),
        (
            "register: the fault of a floor item of the record without id and no exception",
            "a record item holds no member 'id'",
        ),
    ]);
}

#[test]
fn a_fault_names_the_holder_that_is_no_object() {
    faults_read(&[
        (
            "lift_contradictions: the fault of an item of a number",
            "an item is no object, so its member 'source' is unread",
        ),
        (
            "lift_contradictions: the fault of gates of a list",
            "the record's gates is no object, so its member 'gamedays' is unread",
        ),
        (
            "lift_contradictions: the fault of a gate of a number",
            "a gate is no object, so its member 'lifted' is unread",
        ),
        (
            "lift_contradictions: the fault of an acceptance identity of a number",
            "the acceptance evidence's identity is no object, so its member 'accepted' is unread",
        ),
        (
            "register: the fault of a record item of a number and no exception",
            "a record item is no object, so its member 'floor' is unread",
        ),
        (
            "register: the fault of record items of an object",
            "a record item is no object, so its member 'floor' is unread",
        ),
        (
            "register: the fault of record items of a text",
            "a record item is no object, so its member 'floor' is unread",
        ),
        (
            "register: the fault of an exception of an item of a number",
            "an item is no object, so its member 'grade' is unread",
        ),
        (
            "verdict: the fault of an item of a number",
            "an item is no object, so its member 'grade' is unread",
        ),
        (
            "valid_until: the fault of an exception of a number",
            "an exception is no object, so its member 'state' is unread",
        ),
        (
            "class_cells: the fault of an item of a number",
            "an item is no object, so its member 'source' is unread",
        ),
        (
            "class_cells: the fault of a class row of a number",
            "a class row is no object, so its member 'excluded' is unread",
        ),
        (
            "class_cells: the fault of an excluded kind of a number",
            "an exclusion is no object, so its member 'reason' is unread",
        ),
        (
            "class_cells: the fault of an acceptance record of a number",
            "the acceptance record is no object, so its member 'classes' is unread",
        ),
        (
            "class_cells: the fault of an acceptance record's classes of a number",
            "the acceptance record's classes is no object, so its member 'host-loss' is unread",
        ),
        (
            "class_cells: the fault of an acceptance record's class of a number",
            "an acceptance record's class is no object, so its member 'evidence' is unread",
        ),
        (
            "class_cells: the fault of an acceptance record's evidence of a number",
            "an acceptance record's evidence is no object, so its member 'model' is unread",
        ),
        (
            "class_cells: the fault of a lone delegated class over a receipt of a number",
            "the acceptance receipt is no object, so its member 'classes' is unread",
        ),
        (
            "class_cells: the fault of a lone delegated class over a receipt's classes of a number",
            "the acceptance receipt's classes is no object, so its member 'host-loss' is unread",
        ),
        (
            "class_cells: the fault of a lone delegated class over a receipt's class of a number",
            "an acceptance receipt's class is no object, so its member 'verdict' is unread",
        ),
    ]);
}

#[test]
fn a_fault_names_the_values_that_are_not_iterated() {
    faults_read(&[
        (
            "class_cells: the fault of a kind's citations of a number",
            "a class row's citations are a number, a boolean or null, so they are not iterated",
        ),
        (
            "class_cells: the fault of acceptance columns of a number",
            "an acceptance record's columns are a number, a boolean or null, so they are not iterated",
        ),
        (
            "class_cells: the fault of acceptance columns of a number under a receipt of another revision",
            "an acceptance record's columns are a number, a boolean or null, so they are not iterated",
        ),
        (
            "register: the fault of record items of a number",
            "the record's items are a number, a boolean or null, so they are not iterated",
        ),
    ]);
}

#[test]
fn a_fault_names_the_excluded_kinds_that_are_no_object() {
    faults_read(&[
        (
            "class_cells: the fault of excluded kinds of a number",
            "a class row's excluded kinds are no container",
        ),
        (
            "class_cells: the fault of a kind excluded by a list that holds it",
            "the excluded kind 'staging' is read from a list or a text",
        ),
    ]);
}

#[test]
fn a_fault_names_the_id_or_the_date_of_another_kind() {
    faults_read(&[
        (
            "register: the fault of a record item of a list id on a floor and no exception",
            "a floor item's id is a list or an object",
        ),
        (
            "valid_until: the fault of an identity date off the calendar",
            "an evidence date is no calendar date",
        ),
    ]);
}

fn recorded_fault(named: &str) -> Text {
    let recorded = expected(row_named(named));
    string(recorded.get("fault").expect("the row records a fault")).clone()
}

/// The script raises another class at the later read of each pair, so the class it records for
/// the row that breaks both reads names the earlier one. The library's sentence names the same
/// read.
#[test]
fn the_fault_of_an_earlier_read_stands_ahead_of_a_later_one() {
    faults_read(&[
        (
            "lift_contradictions: a record without gates ahead of an item of a number source",
            "a true item source is no text",
        ),
        (
            "register: the fault of a record without items and of an authority of a list",
            "the record holds no member 'items'",
        ),
        (
            "register: the fault of a record item without floor in a record of an authority of a list",
            "a record item holds no member 'floor'",
        ),
        (
            "register: the fault of record items of a number in a record without authority",
            "the record's items are a number, a boolean or null, so they are not iterated",
        ),
        (
            "register: the fault of a record item of a number in a record without authority",
            "a record item is no object, so its member 'floor' is unread",
        ),
        (
            "valid_until: the fault of an identity date off the calendar under an age past the calendar",
            "an evidence date is no calendar date",
        ),
        (
            "valid_until: the fault of an identity date off the calendar under an age of a text",
            "an evidence date is no calendar date",
        ),
    ]);
    let listed = r#"["set",["record","authority"],["risk","launch"]]"#;
    let off_calendar = r#"[["set",["items","one-item","identity","date"],"2026-02-30"]]"#;
    for (both, steps, earlier, later_alone, later) in [
        (
            "register: the fault of a record without items and of an authority of a list",
            format!(r#"[["drop",["record","items"]],{listed}]"#),
            "KeyError",
            "register: the fault of an authority of a list",
            "TypeError",
        ),
        (
            "register: the fault of a record item without floor in a record of an authority of a list",
            format!(r#"[["drop",["record","items",0,"floor"]],{listed}]"#),
            "KeyError",
            "register: the fault of an authority of a list",
            "TypeError",
        ),
        (
            "register: the fault of record items of a number in a record without authority",
            r#"[["set",["record","items"],5],["drop",["record","authority"]]]"#.to_owned(),
            "TypeError",
            "register: the fault of a record without authority",
            "KeyError",
        ),
        (
            "register: the fault of a record item of a number in a record without authority",
            r#"[["set",["record","items",0],5],["drop",["record","authority"]]]"#.to_owned(),
            "TypeError",
            "register: the fault of a record without authority",
            "KeyError",
        ),
        (
            "valid_until: the fault of an identity date off the calendar under an age of a text",
            off_calendar.to_owned(),
            "ValueError",
            "valid_until: the fault of an age of a text",
            "TypeError",
        ),
    ] {
        steps_from_control(row_named(both), &steps);
        assert_eq!(recorded_fault(both), Text::from(earlier), "{both}");
        assert_eq!(recorded_fault(later_alone), Text::from(later), "{both}");
    }
    let past = "valid_until: the fault of an identity date off the calendar under an age past the calendar";
    steps_from_control(row_named(past), off_calendar);
    assert_eq!(
        value(control_of(row_named(past))),
        Value::String(Text::from("9999-12-31"))
    );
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
    let one = |key: &str, value: Value| {
        let mut outcome = Object::new();
        outcome.insert(key, value);
        outcome
    };
    let stepped = recorded_outcome(&shaped(vec![("steps", steps.clone())])).expect("steps alone");
    assert_eq!(stepped.len(), 1);
    assert_eq!(
        cell_member(
            stepped.get("value").expect("steps give a value"),
            "census-full",
            "staging",
            "grade"
        ),
        Some(Value::String(Text::from("FAILED")))
    );
    for class in ["KeyError", "TypeError"] {
        let fault = Value::String(Text::from(class));
        assert_eq!(
            recorded_outcome(&shaped(vec![("fault", fault.clone())])),
            Ok(one("fault", fault))
        );
    }
    for held in [Value::Null, Value::String(Text::from("2026-12-01"))] {
        assert_eq!(
            recorded_outcome(&shaped(vec![("value", held.clone())])),
            Ok(one("value", held))
        );
    }
    let fault = Value::String(Text::from("KeyError"));
    let named = "class_cells: a citation's item failing: ";
    for (refused, rule) in [
        (
            vec![("fault", Value::Null)],
            "a recorded fault is a nonempty text, not ",
        ),
        (
            vec![("fault", Value::String(Text::from("")))],
            "a recorded fault is a nonempty text, not ",
        ),
        (
            vec![("steps", steps.clone()), ("value", Value::Null)],
            "the member steps of a recorded outcome stands alone, not in ",
        ),
        (
            vec![("steps", steps.clone()), ("fault", fault.clone())],
            "the member steps of a recorded outcome stands alone, not in ",
        ),
        (
            vec![("fault", fault.clone()), ("value", Value::Null)],
            "the member fault of a recorded outcome stands alone, not in ",
        ),
        (
            vec![("value", Value::Null), ("other", Value::Null)],
            "the member value of a recorded outcome stands alone, not in ",
        ),
        (
            vec![("value", Value::Null), ("steps", steps.clone())],
            "the member steps of a recorded outcome stands alone, not in ",
        ),
        (
            vec![("value", Value::Null), ("fault", fault.clone())],
            "the member fault of a recorded outcome stands alone, not in ",
        ),
        (
            vec![("fault", fault.clone()), ("steps", Value::Null)],
            "the member steps of a recorded outcome stands alone, not in ",
        ),
        (
            vec![("steps", Value::Null)],
            "recorded steps are an array, not ",
        ),
        (
            vec![],
            "the recorded outcome holds one of value, fault or steps, not ",
        ),
        (
            vec![("other", Value::Null)],
            "the recorded outcome holds one of value, fault or steps, not ",
        ),
        (
            vec![("other", Value::Null), ("more", Value::Null)],
            "the recorded outcome holds one of value, fault or steps, not ",
        ),
    ] {
        let why = recorded_outcome(&shaped(refused)).expect_err("another shape");
        assert!(why.starts_with(&format!("{named}{rule}")), "{why}");
    }
    let mut register = members(row_named("register: an accepted exception")).clone();
    let mut outcome = Object::new();
    outcome.insert("steps", steps);
    register.insert("expected", Value::Object(outcome));
    assert_eq!(
        recorded_outcome(&Value::Object(register)),
        Err(
            "register: an accepted exception: recorded steps stand in a row of class_cells, not of register"
                .to_owned()
        )
    );
}

#[test]
fn a_row_without_a_recorded_outcome_is_refused_by_its_name() {
    use crate::readiness::verdict_support::recorded_outcome;
    let row = members(row_named("register: an accepted exception")).without("expected");
    assert_eq!(
        recorded_outcome(&Value::Object(row)),
        Err(
            "register: an accepted exception: the row records no outcome under expected".to_owned()
        )
    );
}

#[test]
fn a_recorded_outcome_that_is_no_object_is_refused_by_its_name() {
    use crate::readiness::verdict_support::recorded_outcome;
    let base = members(row_named("register: an accepted exception"));
    for (other, shown) in [
        (Value::Null, "null"),
        (Value::String(Text::from("accepted")), "\"accepted\""),
        (Value::Array(vec![Value::Null]), "[null]"),
    ] {
        let mut row = base.clone();
        row.insert("expected", other);
        assert_eq!(
            recorded_outcome(&Value::Object(row)),
            Err(format!(
                "register: an accepted exception: the recorded outcome is an object, not {shown}"
            ))
        );
    }
}

/// A receipt of another revision gives its stop grade ahead of every read of the receipt: the
/// class verdict, the receipt's classes, the receipt and the identity's `accepted` are absent in
/// these rows, and the same arguments under the bound receipt fault.
#[test]
fn a_stopped_receipt_stands_ahead_of_the_reads_behind_it() {
    let text = |found: &str| Some(Value::String(Text::from(found)));
    let stale = r#"[["set",["revision"],"dddddddddddddddddddddddddddddddddddddddd"]]"#;
    let reason = "the evidence names revision cccccccccccccccccccccccccccccccccccccccc, not dddddddddddddddddddddddddddddddddddddddd";
    for label in [
        "a receipt's class without verdict",
        "a lone delegated class over an acceptance without its receipt",
        "a lone delegated class over a receipt without classes",
    ] {
        let row = row_named(&format!(
            "class_cells: {label} under a receipt of another revision"
        ));
        let control = control_of(row);
        assert_eq!(name(control), format!("class_cells: the fault of {label}"));
        steps_from_control(row, stale);
        assert!(outcome(control).get("fault").is_some(), "{label}");
        let cells = value(row);
        let verdict = |key: &str| cell_member(&cells, "host-loss", "acceptance_verdict", key);
        assert_eq!(verdict("grade"), text("STALE"), "{label}");
        assert_eq!(verdict("reason"), text(reason), "{label}");
    }
    let lifted = row_named(
        "lift_contradictions: an identity without accepted under a receipt of another revision",
    );
    steps_from_control(lifted, stale);
    assert!(outcome(control_of(lifted)).get("fault").is_some());
    assert_eq!(
        json::text(&value(lifted)),
        r#"{"acceptance":"gate acceptance is lifted while no acceptance receipt bound to the revision is accepted"}"#
    );
    let columns = row_named(
        "class_cells: the fault of acceptance columns of a number under a receipt of another revision",
    );
    steps_from_control(
        columns,
        r#"[["set",["ev","acceptance_record","classes","host-loss","evidence","model"],5]]"#,
    );
    assert_eq!(
        cell_member(&value(control_of(columns)), "host-loss", "model", "grade"),
        text("STALE")
    );
    let excluded = "a kind's citations of a number under an excluded kind";
    steps_from_control(
        row_named(&format!("class_cells: {excluded}")),
        r#"[["set",["record","classes","census-full","excluded","staging"],{"reason":"no staging run"}]]"#,
    );
    assert_eq!(
        staging_cell(excluded),
        r#"{"grade":"EXCLUDED","reason":"no staging run"}"#
    );
}

#[test]
fn each_selection_compares_its_whole_text() {
    for (label, steps) in [
        (
            "the gamedays gate lifted over the game-day item unresolved under a source that holds gameday: past its start",
            r#"[["set",["items","census-full-staging","source"],"x-gameday:GD-9"]]"#,
        ),
        (
            "the runbooks gate lifted over an unresolved item of a source that holds runbook: past its start",
            r#"[["set",["items","support-model","source"],"x-runbook:RB-hold-device"]]"#,
        ),
        (
            "the monitors gate lifted over an unresolved item of a domain that starts with observability",
            r#"[["set",["items","alarm-basis","domain"],"observability-x"]]"#,
        ),
        (
            "the monitors gate lifted over an unresolved item of a floor that starts with safety-alarms",
            r#"[["set",["items","safety-alarm-routing-staging","floor"],"safety-alarms-x"]]"#,
        ),
    ] {
        let row = row_named(&format!("lift_contradictions: {label}"));
        steps_from_control(row, steps);
        assert!(members(&value(row)).is_empty(), "{label}");
        assert_eq!(members(&value(control_of(row))).len(), 1, "{label}");
    }
    let renamed = row_named(
        "lift_contradictions: the runbooks gate lifted over an unresolved item whose id starts with operator-procedures",
    );
    let (found, control) = (arguments(renamed), arguments(control_of(renamed)));
    assert_eq!(found.record, control.record);
    assert_eq!(found.items.len(), control.items.len());
    assert_eq!(found.items.get("operator-procedures"), None);
    assert_eq!(
        found.items.get("operator-procedures-x"),
        control.items.get("operator-procedures")
    );
    assert!(members(&value(renamed)).is_empty());
    assert_eq!(
        json::text(&value(control_of(renamed))),
        r#"{"runbooks":"gate runbooks is lifted while its items ['operator-procedures'] are unresolved"}"#
    );
    for (label, steps) in [
        (
            "a citation that holds acceptance: past its start",
            r#"[["set",["record","classes","host-loss","evidence","model"],["x-acceptance:host-loss"]]]"#,
        ),
        (
            "an item of a source longer than the citation",
            r#"[["set",["items","census-full-staging","source"],"gameday:GD-90"]]"#,
        ),
    ] {
        steps_from_control(row_named(&format!("class_cells: {label}")), steps);
    }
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
