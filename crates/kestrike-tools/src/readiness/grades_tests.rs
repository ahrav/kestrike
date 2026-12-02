use std::sync::LazyLock;

use super::*;
use crate::acceptance::context_support;
use crate::hit_gate::Kind;
use crate::hit_gate::test_support::top;
use crate::json::{self, Value};
use crate::measurement_frame::edits_support::{apply, name, string};
use crate::measurement_frame::test_support::{items, members};
use crate::readiness::inputs_support::{self, arranged, evidence, passing_context};
use crate::readiness::record_support::CONTEXT;
use crate::readiness::{Context, confirmation, verdict_support};

const ROWS: &str = include_str!("grades_recorded.json");

fn admitted(rows: &str, context: &str, inputs: &str) -> Result<Object, String> {
    let document = verdict_support::admitted(rows, inputs, context)?;
    if !matches!(document.get("document"), Some(Value::Object(_))) {
        return Err("the rows file holds no object document".to_owned());
    }
    Ok(document)
}

static DOCUMENT: LazyLock<Object> = LazyLock::new(|| {
    admitted(ROWS, CONTEXT, inputs_support::ROWS).unwrap_or_else(|why| panic!("{why}"))
});

static PASSING: LazyLock<Context> = LazyLock::new(|| passing_context(&top()));

fn rows() -> &'static [Value] {
    items(DOCUMENT.get("rows").expect("the rows file holds rows"))
}

fn field<'a>(row: &'a Value, key: &str) -> &'a Value {
    members(row)
        .get(key)
        .unwrap_or_else(|| panic!("{} holds {key}", name(row)))
}

/// `arrangement` is the row's own members over the shared arrangement it names by its place.
fn arrangement(row: &Value) -> Object {
    let Value::Integer(at) = field(row, "arrangement") else {
        panic!("{} names its arrangement by a number", name(row));
    };
    let at: usize = at.to_string().parse().expect("a place in the arrangements");
    let mut joined =
        members(&items(DOCUMENT.get("arrangements").expect("arrangements"))[at]).clone();
    for (key, value) in members(row).iter() {
        joined.insert(key.clone(), value.clone());
    }
    joined
}

fn stepped(mut base: Value, steps: Option<&Value>) -> Value {
    if let Some(steps) = steps {
        apply(&mut base, steps);
    }
    base
}

fn owned(value: Value) -> Object {
    match value {
        Value::Object(object) => object,
        other => panic!("an object, not {other:?}"),
    }
}

/// `committed` is the passing context with the row's catalog and game-day catalog steps applied,
/// and the recorded document with the row's document steps applied.
fn committed(row: &Object) -> Committed {
    let mut context = PASSING.clone();
    let steps = row.get("context").map(members);
    let step = |name: &str| steps.and_then(|steps| steps.get(name));
    context.catalog = owned(stepped(Value::Object(context.catalog), step("catalog")));
    let gamedays = stepped(context.gamedays.unwrap_or(Value::Null), step("gamedays"));
    context.gamedays = (gamedays != Value::Null).then_some(gamedays);
    let document = DOCUMENT
        .get("document")
        .expect("the rows file holds document");
    Committed {
        context,
        acceptance_gates: Vec::new(),
        document: stepped(document.clone(), row.get("document")),
        hit_gate_open: Vec::new(),
        quint_blocked: Value::Null,
        end_cases: Vec::new(),
        acceptance_ctx: context_support::context(),
        log: Value::Null,
    }
}

fn neither(_: &Value, _: &Value) -> Result<(Option<Object>, Option<Text>), Refusal> {
    Ok((None, None))
}

/// `table` is the confirming table the row names: `confirmation` for the rerun's package, and the
/// stand-in judge (`neither`) that returns `Ok((None, None))` for each package it confirms.
fn table(row: &Object) -> Vec<(&'static str, Confirm)> {
    let Some(pairs) = row.get("confirms") else {
        return Vec::new();
    };
    items(pairs)
        .iter()
        .map(|pair| {
            let pair = items(pair);
            let package = GAMEDAYS
                .iter()
                .find(|id| *string(&pair[0]) == **id)
                .unwrap_or_else(|| panic!("no package is named {:?}", pair[0]));
            let confirm: Confirm = match string(&pair[1]).to_str() {
                Some("confirmation") => confirmation,
                Some("neither") => neither,
                other => panic!("no confirming function is named {other:?}"),
            };
            (*package, confirm)
        })
        .collect()
}

fn ev_of(row: &Object) -> Object {
    owned(stepped(Value::Object(evidence().clone()), row.get("ev")))
}

fn hit_of(row: &Object) -> Option<Value> {
    match row.get("hit").expect("a campaign row holds hit") {
        Value::Null => None,
        steps => Some(stepped(
            evidence()
                .get("hit_gate")
                .expect("the evidence holds hit_gate")
                .clone(),
            Some(steps),
        )),
    }
}

fn entries_of(row: &Object) -> Vec<Value> {
    match row.get("entries") {
        Some(Value::Array(entries)) => entries.clone(),
        _ => Vec::new(),
    }
}

/// `run` calls the row's function over its arguments and gives its value as JSON holds it.
fn run(row: &Object) -> Result<Value, Refusal> {
    let member = |key: &str| {
        row.get(key)
            .unwrap_or_else(|| panic!("the row holds {key}"))
    };
    let function = string(member("function")).to_string();
    if matches!(function.as_str(), "hit_grade" | "hit_stop" | "handoff_of") {
        let hit = hit_of(row);
        let revision = string(member("revision"));
        return match function.as_str() {
            "hit_grade" => hit_grade(hit.as_ref(), revision, member("publish")).map(Value::Object),
            "hit_stop" => {
                hit_stop(hit.as_ref(), revision).map(|stop| stop.map_or(Value::Null, Value::Object))
            }
            _ => handoff_of(hit.as_ref(), revision).map(|handoff| handoff.unwrap_or(Value::Null)),
        };
    }
    let ev = ev_of(row);
    let entries = entries_of(row);
    if function == "runbook_grade" {
        return runbook_grade(string(member("name_argument")), &entries, &ev).map(Value::Object);
    }
    let (inputs, record, _, _) = arranged(&Value::Object(row.clone()));
    let id = string(member("item"));
    let item = items(record.get("items").expect("the record holds items"))
        .iter()
        .find(|item| members(item).get("id") == Some(&Value::String(id.clone())))
        .map(members)
        .unwrap_or_else(|| panic!("the record holds the item {id}"));
    let mut changed = item.clone();
    if let Some(Value::Object(changes)) = row.get("item_changes") {
        for (key, value) in changes.iter() {
            changed.insert(key.clone(), value.clone());
        }
    }
    let item = &changed;
    let ctx = committed(row);
    let confirms = table(row);
    match function.as_str() {
        "grade_item" => grade_item(
            item,
            &record,
            &ctx,
            &ev,
            members(&inputs),
            &entries,
            &confirms,
        ),
        "source_grade" => {
            let revision = string(member("revision"));
            source_grade(item, &record, &ctx, &ev, revision, &entries, &confirms)
        }
        other => panic!("no function is named {other}"),
    }
    .map(Value::Object)
}

fn shown(outcome: &Result<Value, Refusal>) -> String {
    match outcome {
        Ok(value) => json::text(value),
        Err(refusal) => format!("{:?} {}", refusal.kind(), refusal.sentence()),
    }
}

/// `agrees` holds where the library's outcome is the recorded value in the same JSON bytes, the
/// recorded refusal's kind and sentence, or a fault where the script raised another class than its
/// refusal; a fault's sentence is the library's own, and it ends with the member's name, bare or
/// quoted, where the script's `KeyError` names a text key.
fn agrees(outcome: &Result<Value, Refusal>, expected: &Object) -> bool {
    match (outcome, expected.get("value"), expected.get("refusal")) {
        (Ok(value), Some(recorded), _) => json::text(value) == json::text(recorded),
        (Err(refusal), None, Some(Value::String(sentence))) => {
            refusal.kind() == Kind::Refused && refusal.sentence() == sentence
        }
        (Err(refusal), None, None) => {
            expected.get("fault").is_some()
                && refusal.kind() == Kind::Fault
                && match expected.get("key") {
                    Some(Value::String(key)) => {
                        let sentence = refusal.sentence().to_string();
                        sentence.ends_with(&format!(" {key}"))
                            || sentence.ends_with(&format!(" {}", key.repr()))
                    }
                    _ => true,
                }
        }
        _ => false,
    }
}

/// `written` is the row's recorded outcome in the library's writing: a row marked `unassigned`
/// holds the escape `\u0378` that Python 3.9's `repr` writes for a code point Unicode 13.0 leaves
/// unassigned, where the library's `repr` writes the code point itself.
fn written(row: &Value) -> Object {
    let mut expected = members(field(row, "expected")).clone();
    if !matches!(members(row).get("unassigned"), Some(Value::Bool(true))) {
        return expected;
    }
    let unescaped = |text: &Text| {
        text.replace(
            &Text::from("\\u0378"),
            &Text::from_code_points([0x378]).expect("a code point"),
        )
    };
    if let Some(Value::String(sentence)) = expected.get("refusal") {
        let sentence = unescaped(sentence);
        expected.insert("refusal", Value::String(sentence));
        return expected;
    }
    let mut grade = members(expected.get("value").expect("a marked row records a grade")).clone();
    let reason = unescaped(string(grade.get("reason").expect("a grade's reason")));
    grade.insert("reason", Value::String(reason));
    expected.insert("value", Value::Object(grade));
    expected
}

fn holds(row: &Value) {
    let outcome = run(&arrangement(row));
    let expected = written(row);
    assert!(
        agrees(&outcome, &expected),
        "{}: the library gives {}, the script {}",
        name(row),
        shown(&outcome),
        json::text(field(row, "expected"))
    );
}

fn of_case(case: &str) -> Vec<&'static Value> {
    rows()
        .iter()
        .filter(|row| {
            members(row)
                .get("case")
                .is_some_and(|named| *string(named) == case)
        })
        .collect()
}

fn carried(case: &str, count: usize) {
    let found = of_case(case);
    assert_eq!(found.len(), count, "{case}");
    found.into_iter().for_each(holds);
}

#[test]
fn the_rows_admit_only_the_context_and_the_inputs_rows_they_were_recorded_over() {
    assert!(admitted(ROWS, CONTEXT, inputs_support::ROWS).is_ok());
    let other_inputs = inputs_support::ROWS.replacen("\"rows\"", "\"rows\" ", 1);
    let why = admitted(ROWS, CONTEXT, &other_inputs).expect_err("other inputs rows");
    assert!(why.contains("inputs_sha256"), "{why}");
    let other_context = CONTEXT.replacen("\"context\"", "\"context\" ", 1);
    let why = admitted(ROWS, &other_context, inputs_support::ROWS).expect_err("another context");
    assert!(why.contains("context_sha256"), "{why}");
    let head = members(DOCUMENT.get("recorded").expect("a head"));
    for key in [
        "inputs",
        "inputs_sha256",
        "inputs_commit",
        "commit",
        "script",
        "test",
        "context",
        "context_sha256",
        "context_commit",
        "python",
    ] {
        let found = string(head.get(key).expect("a head member")).to_string();
        let mut other = found.clone();
        let first = if other.starts_with('0') { "1" } else { "0" };
        other.replace_range(..1, first);
        let named = format!("\"{key}\": \"{found}\"");
        assert!(ROWS.starts_with('{') && ROWS.contains(&named), "{key}");
        let changed = ROWS.replacen(&named, &format!("\"{key}\": \"{other}\""), 1);
        let why = admitted(&changed, CONTEXT, inputs_support::ROWS).expect_err(key);
        assert!(
            why.starts_with(&format!("the rows file names another {key}:")),
            "{key}: {why}"
        );
    }
    let undocumented = ROWS.replacen("\"document\":", "\"documents\":", 1);
    let why = admitted(&undocumented, CONTEXT, inputs_support::ROWS).expect_err("no document");
    assert!(why.contains("document"), "{why}");
}

#[test]
fn every_row_gives_the_script_s_outcome() {
    assert_eq!(rows().len(), 1006);
    rows().iter().for_each(holds);
}

/// `agrees` takes a recorded value by its JSON bytes, so `-0.0` and `0.0` differ, and a recorded
/// `KeyError` of a text key only from a fault whose sentence ends with the key, bare or in single
/// quotes.
#[test]
fn the_oracle_tells_a_zero_s_sign_and_a_fault_s_member() {
    let recorded = |value: Value| {
        let mut expected = Object::new();
        expected.insert("value", value);
        expected
    };
    assert!(agrees(
        &Ok(Value::Float(-0.0)),
        &recorded(Value::Float(-0.0))
    ));
    assert!(!agrees(
        &Ok(Value::Float(0.0)),
        &recorded(Value::Float(-0.0))
    ));
    let mut missing = Object::new();
    missing.insert("fault", Value::String(Text::from("KeyError")));
    missing.insert("key", Value::String(Text::from("reason")));
    let named = |sentence: &str| Err(Refusal::fault(Text::from(sentence)));
    assert!(agrees(&named("the handoff holds no reason"), &missing));
    assert!(agrees(&named("no package report names 'reason'"), &missing));
    assert!(!agrees(&named("the handoff holds no obligation"), &missing));
    assert!(!agrees(&named("the handoff holds no reasons"), &missing));
}

/// Python 3.9's `repr` escapes U+0378, which Unicode 13.0 leaves unassigned, inside a list that a
/// reason or a refusal writes, and the library writes the code point itself; each U+0377 control
/// gives the recorded outcome byte for byte.
#[test]
fn an_unassigned_code_point_in_a_sentence_is_written_as_it_is() {
    let marked: Vec<_> = rows()
        .iter()
        .filter(|row| matches!(members(row).get("unassigned"), Some(Value::Bool(true))))
        .collect();
    assert_eq!(marked.len(), 2);
    for row in marked {
        assert_ne!(
            &written(row),
            members(field(row, "expected")),
            "{}",
            name(row)
        );
        holds(row);
        let control = named_text(string(field(row, "control")));
        assert_eq!(&written(control), members(field(control, "expected")));
        holds(control);
    }
}

fn differing(row: &Object, other: &Object) -> Vec<Text> {
    let kept = [
        "name",
        "case",
        "line",
        "function",
        "control",
        "expected",
        "unassigned",
        "arrangement",
    ];
    let mut keys: Vec<&Text> = row.iter().chain(other.iter()).map(|(key, _)| key).collect();
    keys.sort();
    keys.dedup();
    keys.into_iter()
        .filter(|key| !kept.iter().any(|name| **key == *name))
        .filter(|key| row.get_text(key).map(json::text) != other.get_text(key).map(json::text))
        .cloned()
        .collect()
}

/// Each row that names a control gives another outcome than its control, calls the same function,
/// and differs from it in one argument by JSON bytes, which count the confirming table and the
/// order of an object's members.
#[test]
fn each_row_gives_another_outcome_than_its_control() {
    let mut controlled = 0;
    for row in rows() {
        let Some(control) = members(row).get("control") else {
            continue;
        };
        let control = named_text(string(control));
        assert_eq!(
            field(row, "function"),
            field(control, "function"),
            "{}",
            name(row)
        );
        let (own, other) = (run(&arrangement(row)), run(&arrangement(control)));
        assert_ne!(shown(&own), shown(&other), "{}", name(row));
        let recorded = |row: &Value| json::text(field(row, "expected"));
        assert_ne!(recorded(row), recorded(control), "{}", name(row));
        let faults = |row: &Value| members(field(row, "expected")).get("fault").is_some();
        assert!(
            !(faults(row) && faults(control)),
            "{}: a row and its control both fault",
            name(row)
        );
        let differing = differing(&arrangement(row), &arrangement(control));
        assert_eq!(differing.len(), 1, "{}: {differing:?}", name(row));
        controlled += 1;
    }
    assert_eq!(controlled, 187);
}

#[test]
fn an_unjudged_run_record_ages_and_doubts_before_it_reads_unjudged() {
    carried(
        "an_unjudged_run_record_ages_and_doubts_before_it_reads_unjudged",
        2,
    );
}

#[test]
fn a_runbook_item_whose_paging_runbook_lacks_a_live_rung_grades_unverified() {
    carried(
        "a_runbook_item_whose_paging_runbook_lacks_a_live_rung_grades_unverified",
        2,
    );
}

#[test]
fn a_runbook_edited_after_verification_grades_its_item_stale() {
    carried(
        "a_runbook_edited_after_verification_grades_its_item_stale",
        15,
    );
}

#[test]
fn lane_receipts_of_another_revision_grade_stale() {
    carried("lane_receipts_of_another_revision_grade_stale", 2);
}

#[test]
fn an_unaccepted_acceptance_receipt_reads_its_verdict_and_keeps_the_acceptance_gate_open() {
    carried(
        "an_unaccepted_acceptance_receipt_reads_its_verdict_and_keeps_the_acceptance_gate_open",
        2,
    );
}

#[test]
fn evidence_older_than_its_age_grades_stale() {
    carried("evidence_older_than_its_age_grades_stale", 2);
}

#[test]
fn with_every_age_null_dated_evidence_binds_by_revision_and_digest_alone() {
    carried(
        "with_every_age_null_dated_evidence_binds_by_revision_and_digest_alone",
        480,
    );
}

#[test]
fn each_evidence_verdict_maps_to_its_grade() {
    carried("each_evidence_verdict_maps_to_its_grade", 58);
}

#[test]
fn each_grade_states_the_reason_its_evidence_gives() {
    carried("each_grade_states_the_reason_its_evidence_gives", 30);
}

#[test]
fn a_grade_read_from_a_run_record_carries_the_run_record_mark() {
    carried(
        "a_grade_read_from_a_run_record_carries_the_run_record_mark",
        58,
    );
}

#[test]
fn a_reviewer_entry_of_another_revision_grades_stale() {
    carried("a_reviewer_entry_of_another_revision_grades_stale", 4);
}

#[test]
fn dated_evidence_ages_at_its_limit_and_undated_or_future_evidence_is_unverified() {
    carried(
        "dated_evidence_ages_at_its_limit_and_undated_or_future_evidence_is_unverified",
        12,
    );
}

#[test]
fn a_refused_lane_keeps_the_digest_of_the_bytes_its_items_read() {
    carried(
        "a_refused_lane_keeps_the_digest_of_the_bytes_its_items_read",
        1,
    );
}

#[test]
fn a_record_of_a_lane_with_a_module_reads_that_lane() {
    carried("a_record_of_a_lane_with_a_module_reads_that_lane", 2);
}

#[test]
fn the_grades_other_cases_read_give_the_script_s_outcome() {
    for (case, count) in [
        (
            "no_evidence_grades_every_applicable_item_missing_and_reads_not_ready",
            118,
        ),
        (
            "every_item_passing_with_gates_open_is_not_ready_and_names_them",
            15,
        ),
        (
            "a_lifted_gamedays_gate_needs_a_judge_for_each_package_that_grades_an_applicable_item",
            2,
        ),
        (
            "a_lifted_runbooks_gate_with_operator_procedures_ungraded_is_contradicted",
            1,
        ),
        (
            "a_lifted_runbooks_gate_with_a_runbook_item_unresolved_is_contradicted",
            2,
        ),
        ("an_exception_covers_an_item_of_no_floor", 5),
        ("a_lifted_real_path_gate_and_its_hit_gate_must_agree", 1),
        (
            "a_run_record_judged_without_a_catalog_lists_its_objectives_refused",
            1,
        ),
        (
            "a_refused_receipt_grades_unverified_and_a_malformed_inputs_file_is_refused",
            1,
        ),
        (
            "a_lane_receipt_of_another_revision_is_hashed_and_not_credited",
            1,
        ),
        (
            "a_lane_receipt_of_the_revision_is_credited_by_the_acceptance_lane_runner_and_keeps_its_revision",
            1,
        ),
        (
            "the_real_acceptance_and_hit_gate_judges_grade_a_bare_input",
            1,
        ),
    ] {
        carried(case, count);
    }
}

fn named(wanted: &str) -> &'static Value {
    named_text(&Text::from(wanted))
}

fn named_text(wanted: &Text) -> &'static Value {
    rows()
        .iter()
        .find(|row| string(field(row, "name")) == wanted)
        .unwrap_or_else(|| panic!("no row is named {wanted}"))
}

fn with_steps(base: &str, key: &str, steps: Value) -> Object {
    let mut row = arrangement(named(base));
    let mut all = match row.get(key) {
        Some(Value::Array(found)) => found.clone(),
        _ => Vec::new(),
    };
    all.extend(items(&steps).iter().cloned());
    row.insert(key, Value::Array(all));
    row
}

fn steps(text: &str) -> Value {
    json::parse_unique(text).expect("steps of JSON")
}

fn is_fault(outcome: &Result<Value, Refusal>) -> bool {
    matches!(outcome, Err(refusal) if refusal.kind() == Kind::Fault)
}

#[test]
fn a_lane_off_its_shape_is_a_fault_of_the_record_branch() {
    let passing = run(&arrangement(named("a credited lane record")));
    let grade = field(passing.as_ref().expect("a grade"), "grade");
    assert_eq!(grade, &Value::String(Text::from("VERIFIED")));
    for edit in [
        r#"[["push", ["lanes"], ["workspace"]]]"#,
        r#"[["set", ["lanes", 0, "job"], 5]]"#,
        r#"[["set", ["lanes", 0, "module"], 5]]"#,
        r#"[["drop", ["lanes", 0, "lane"]]]"#,
        r#"[["set", ["lanes"], {}]]"#,
        r#"[["drop", ["lanes", 0, "job"]]]"#,
        r#"[["drop", ["lanes", 0, "module"]]]"#,
    ] {
        let outcome = run(&with_steps("a credited lane record", "ev", steps(edit)));
        assert!(is_fault(&outcome), "{edit}: {}", shown(&outcome));
    }
}

/// The library faults on three inputs that its callees take as texts: an inputs `revision`, an
/// acceptance item's `kind` and a game-day item's `id` that are no texts. The same arrangements
/// with texts grade.
#[test]
fn a_revision_a_kind_or_a_game_day_id_of_another_kind_is_a_fault() {
    let changed = [
        (
            "an applicable review",
            "inputs",
            steps(r#"[["set", ["revision"], 5]]"#),
        ),
        (
            "a passing acceptance cell",
            "item_changes",
            steps(r#"{"kind": 5}"#),
        ),
        ("a game-day run", "item_changes", steps(r#"{"id": 5}"#)),
    ];
    for (base, key, change) in changed {
        let control = run(&arrangement(named(base)));
        assert!(control.is_ok(), "{base}: {}", shown(&control));
        let mut row = arrangement(named(base));
        if key == "inputs" {
            row = with_steps(base, key, change);
        } else {
            row.insert(key, change);
        }
        let outcome = run(&row);
        assert!(is_fault(&outcome), "{base}: {}", shown(&outcome));
    }
}
