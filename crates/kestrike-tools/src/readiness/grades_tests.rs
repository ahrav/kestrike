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

/// `argued` returns the row's inputs, its record, and the item the row names by `item` as the record
/// holds it with the row's `item_steps` applied; the record keeps the item as it stands.
fn argued(row: &Object) -> (Value, Object, Object) {
    let (inputs, record, _, _) = arranged(&Value::Object(row.clone()));
    let id = string(row.get("item").expect("the row holds item"));
    let found = items(record.get("items").expect("the record holds items"))
        .iter()
        .find(|item| members(item).get("id") == Some(&Value::String(id.clone())))
        .unwrap_or_else(|| panic!("the record holds the item {id}"));
    let item = owned(stepped(found.clone(), row.get("item_steps")));
    (inputs, record, item)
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
    let (inputs, record, item) = argued(row);
    let item = &item;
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
    assert_eq!(rows().len(), 1255);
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
    assert_eq!(marked.len(), 3);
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

fn effective(row: &Object) -> Vec<(String, String)> {
    let kept = [
        "name",
        "case",
        "line",
        "function",
        "control",
        "expected",
        "unassigned",
        "arrangement",
        "item",
        "item_steps",
        "record",
        "context",
        "document",
    ];
    let shown = |key: &str| row.get(key).map_or_else(String::new, json::text);
    let mut found: Vec<(String, String)> = row
        .iter()
        .filter(|(key, _)| !kept.iter().any(|name| *key == *name))
        .map(|(key, value)| (key.to_string(), json::text(value)))
        .collect();
    found.push((
        "ctx".to_owned(),
        format!("{} {}", shown("context"), shown("document")),
    ));
    if row.get("item").is_some() {
        let (_, record, item) = argued(row);
        found.push(("record".to_owned(), json::text(&Value::Object(record))));
        found.push(("item".to_owned(), json::text(&Value::Object(item))));
    }
    found
}

fn differing(row: &Object, other: &Object) -> Vec<String> {
    let (mine, theirs) = (effective(row), effective(other));
    let mut names: Vec<&String> = mine.iter().chain(&theirs).map(|(name, _)| name).collect();
    names.sort();
    names.dedup();
    let value = |found: &[(String, String)], name: &String| {
        found
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.clone())
    };
    names
        .into_iter()
        .filter(|name| value(&mine, name) != value(&theirs, name))
        .cloned()
        .collect()
}

/// Each row that names a control gives another outcome than its control, calls the same function,
/// and differs from it in one argument the function takes, by JSON bytes, which count the confirming
/// table and the order of an object's members.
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
    assert_eq!(controlled, 254);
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
        240,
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

fn faults_with(outcome: &Result<Value, Refusal>, sentence: &str) -> bool {
    matches!(outcome, Err(refusal) if refusal.kind() == Kind::Fault && *refusal.sentence() == sentence)
}

#[test]
fn a_lane_off_its_shape_is_a_fault_of_the_record_branch() {
    let passing = run(&arrangement(named("a credited lane record")));
    let grade = field(passing.as_ref().expect("a grade"), "grade");
    assert_eq!(grade, &Value::String(Text::from("VERIFIED")));
    for (edit, sentence) in [
        (
            r#"[["push", ["lanes"], ["workspace"]]]"#,
            "a lane of the evidence is no object",
        ),
        (
            r#"[["set", ["lanes", 0, "job"], 5]]"#,
            "a lane of the evidence names a job that is no text",
        ),
        (
            r#"[["set", ["lanes", 0, "module"], 5]]"#,
            "a lane of the evidence names a module that is no text",
        ),
        (
            r#"[["drop", ["lanes", 0, "lane"]]]"#,
            "a lane of the evidence holds no lane",
        ),
        (
            r#"[["set", ["lanes"], {}]]"#,
            "the evidence's lanes are no array",
        ),
        (
            r#"[["drop", ["lanes", 0, "job"]]]"#,
            "a lane of the evidence holds no job",
        ),
        (
            r#"[["drop", ["lanes", 0, "module"]]]"#,
            "a lane of the evidence holds no module",
        ),
    ] {
        let outcome = run(&with_steps("a credited lane record", "ev", steps(edit)));
        assert!(
            faults_with(&outcome, sentence),
            "{edit}: {}",
            shown(&outcome)
        );
    }
}

#[test]
fn a_revision_a_kind_or_a_game_day_id_of_another_kind_is_a_fault() {
    let changed = [
        (
            "an applicable review",
            "inputs",
            r#"[["set", ["revision"], 5]]"#,
            "the inputs' revision is no text",
        ),
        (
            "a passing acceptance cell",
            "item_steps",
            r#"[["set", ["kind"], 5]]"#,
            "an item's kind is no text",
        ),
        (
            "a game-day run",
            "item_steps",
            r#"[["set", ["id"], 5]]"#,
            "a game-day item's id is no text",
        ),
    ];
    for (base, key, change, sentence) in changed {
        let control = run(&arrangement(named(base)));
        assert!(control.is_ok(), "{base}: {}", shown(&control));
        let outcome = run(&with_steps(base, key, steps(change)));
        assert!(
            faults_with(&outcome, sentence),
            "{base}: {}",
            shown(&outcome)
        );
    }
}

#[test]
fn an_explicit_null_handoff_is_told_from_an_absent_one() {
    let base = "the handoff of a campaign without one";
    let revision = Text::from("c".repeat(40).as_str());
    let absent = hit_of(&arrangement(named(base)));
    assert_eq!(
        handoff_of(absent.as_ref(), &revision).expect("a bound receipt"),
        None
    );
    let null = hit_of(&with_steps(
        base,
        "hit",
        steps(r#"[["set", ["receipt", "handoff"], null]]"#),
    ));
    assert_eq!(
        handoff_of(null.as_ref(), &revision).expect("a bound receipt"),
        Some(Value::Null)
    );
}

/// The record, its `items` array and the item each take one level, so a `gap_owner` of
/// `MAX_DEPTH - 3` nested arrays puts the record at [`json::MAX_DEPTH`] levels.
#[test]
fn a_gap_owner_nested_at_the_reader_s_bound_is_written_whole() {
    let levels = json::MAX_DEPTH - 3;
    let owner = |levels: usize| format!("{}{}", "[".repeat(levels), "]".repeat(levels));
    let row = arrangement(named("a null source"));
    let (_, record, item) = argued(&row);
    let place = items(record.get("items").expect("items"))
        .iter()
        .position(|found| members(found).get("id") == item.get("id"))
        .expect("the item's place");
    let nested = |levels: usize| {
        let mut record = Value::Object(record.clone());
        let path = format!(
            r#"[["set", ["items", {place}, "source"], null], ["set", ["items", {place}, "gap_owner"], {}]]"#,
            owner(levels)
        );
        apply(&mut record, &steps(&path));
        record
    };
    assert!(json::parse(&json::dump(&nested(levels + 1))).is_err());
    let record = nested(levels);
    assert!(json::parse(&json::dump(&record)).is_ok());
    let grade = std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(move || {
            let record = owned(record);
            let item = members(&items(record.get("items").expect("items"))[place]).clone();
            let ctx = committed(&row);
            source_grade(
                &item,
                &record,
                &ctx,
                &ev_of(&row),
                string(row.get("revision").expect("a revision")),
                &entries_of(&row),
                &table(&row),
            )
        })
        .expect("the thread starts")
        .join()
        .expect("the grade returns")
        .expect("a grade");
    let reason = format!("no source grades it yet; {} owns the gap", owner(levels));
    assert_eq!(
        grade.get("reason"),
        Some(&Value::String(Text::from(reason.as_str())))
    );
}

/// Moving the `item_steps` of the row `a null source` into record steps on the same item leaves
/// its outcome as it is and makes [`differing`] name both `item` and `record`.
#[test]
fn a_record_step_on_the_item_counts_as_two_arguments() {
    let control = arrangement(named("a review entry graded VERIFIED"));
    let row = arrangement(named("a null source"));
    assert_eq!(differing(&row, &control), ["item"]);
    let (_, record, item) = argued(&row);
    let place = items(record.get("items").expect("items"))
        .iter()
        .position(|found| members(found).get("id") == item.get("id"))
        .expect("the item's place");
    let mut moved = row.clone();
    let Some(Value::Array(own)) = moved.remove("item_steps") else {
        panic!("the row holds item_steps");
    };
    let mut record_steps = items(row.get("record").expect("record steps")).to_vec();
    for step in own {
        let mut step = items(&step).to_vec();
        let mut path = vec![
            Value::String(Text::from("items")),
            Value::Integer(Integer::from(place as u64)),
        ];
        path.extend(items(&step[1]).iter().cloned());
        step[1] = Value::Array(path);
        record_steps.push(Value::Array(step));
    }
    moved.insert("record", Value::Array(record_steps));
    assert_eq!(shown(&run(&moved)), shown(&run(&row)));
    assert_eq!(differing(&moved, &control), ["item", "record"]);
}

/// `coverage_graded` grades `runbook-coverage` under the source `runbooks` with [`grade_item`]:
/// over the alarm catalog of `rows`, each `<alarm>:<runbook>`, or no catalog for `None`; over
/// the entries `RB-a`, rehearsed on 2026-11-20, and `RB-b`, on 2026-11-10, both `VERIFIED` with
/// their records supplied, and the `DRAFT` entry `RB-draft`, in the order of `entries`, each with
/// an `alarms` list of its own that names no row of the catalog; with the item's `max_age_days`
/// `age` and the inputs' `date` `today`, each a JSON value.
fn coverage_graded(rows: Option<&str>, entries: &str, age: &str, today: &str) -> Object {
    coverage_supplied(rows, entries, age, today, &["a", "b"])
}

fn coverage_supplied(
    rows: Option<&str>,
    entries: &str,
    age: &str,
    today: &str,
    records: &[&str],
) -> Object {
    let digest = |letter: &str| letter.repeat(64);
    let records: Vec<String> = records
        .iter()
        .map(|letter| {
            format!(
                r#""RB-{letter}": {{"record_sha256": "{}"}}"#,
                digest(letter)
            )
        })
        .collect();
    let supplied = format!(
        r#"[["set", ["runbook_status"], {{"RB-a": "VERIFIED", "RB-b": "VERIFIED", "RB-draft": "DRAFT"}}],
            ["set", ["runbooks"], {{{}}}]]"#,
        records.join(", ")
    );
    let mut row = with_steps("a verified runbook", "ev", steps(&supplied));
    row.insert("item", Value::String(Text::from("runbook-coverage")));
    let sourced = format!(r#"[["set", ["source"], "runbooks"], ["set", ["max_age_days"], {age}]]"#);
    row.insert("item_steps", steps(&sourced));
    let (mut inputs, record, item) = argued(&row);
    apply(
        &mut inputs,
        &steps(&format!(r#"[["set", ["date"], {today}]]"#)),
    );
    let entries: Vec<String> = entries
        .split(' ')
        .map(|id| match id {
            "RB-draft" => r#"{"id": "RB-draft", "rehearsal": null, "limitations": [],
                "alarms": ["t"]}"#
                .to_owned(),
            id => format!(
                r#"{{"id": "{id}", "limitations": [], "alarms": ["t"],
                    "rehearsal": {{"record_sha256": "{}", "date": "2026-11-{}"}}}}"#,
                digest(&id[3..]),
                if id == "RB-a" { 20 } else { 10 }
            ),
        })
        .collect();
    let entries = steps(&format!("[{}]", entries.join(", ")));
    let mut ctx = committed(&row);
    let catalog = rows.map(|rows| {
        let rows: Vec<String> = rows
            .split(' ')
            .filter_map(|row| row.split_once(':'))
            .map(|(alarm, runbook)| {
                format!(r#"{{"id": "{alarm}", "severity": "ticket", "runbook": "{runbook}"}}"#)
            })
            .collect();
        format!(r#"{{"rows": [{}]}}"#, rows.join(", ")).into_bytes()
    });
    let pinned = ctx
        .context
        .files
        .iter_mut()
        .find(|(key, _)| *key == "alarms_sha256");
    pinned.expect("the context holds the catalog's pin").1 = catalog;
    let inputs = members(&inputs);
    grade_item(
        &item,
        &record,
        &ctx,
        &ev_of(&row),
        inputs,
        items(&entries),
        &[],
    )
    .expect("the item is graded")
}

/// A row of [`coverage_holds`]: the catalog's rows, the entries in index order, the item's age,
/// the judging day, and the grade, the reason and the receipt's last day they give.
type Coverage<'a> = (
    Option<&'a str>,
    &'a str,
    &'a str,
    &'a str,
    &'a str,
    &'a str,
    Option<&'a str>,
);

/// `coverage_holds` grades each row with [`coverage_graded`] and holds its grade, its reason and
/// the day [`valid_until`](crate::readiness::valid_until) gives a receipt of that one item.
fn coverage_holds(rows: &[Coverage<'_>]) {
    for (catalog, entries, age, today, grade, reason, until) in rows {
        let row = format!("{catalog:?} over {entries} at {age} on {today}");
        let mut graded = coverage_graded(*catalog, entries, age, today);
        let text = |text: &str| Value::String(Text::from(text));
        assert_eq!(graded.get("grade"), Some(&text(grade)), "{row}");
        assert_eq!(graded.get("reason"), Some(&text(reason)), "{row}");
        graded.insert("source", text("runbooks"));
        graded.insert("max_age_days", steps(age));
        let mut receipt = Object::new();
        receipt.insert("runbook-coverage", Value::Object(graded));
        let valid = crate::readiness::valid_until(&receipt, &[]).expect("a bound");
        assert_eq!(valid, until.map(Text::from), "{row}");
    }
}

const DAY: &str = r#""2026-12-01""#;
const V: &str = "VERIFIED";
const U: &str = "UNVERIFIED";
const M: &str = "MISSING";
const N: &str = "null";

/// Each row: the catalog's rows, the entries in index order, the item's age, the judging day, and
/// the grade (`V`, `U` and `M` for its three words), the reason and the receipt's last day, each
/// worked by hand from the rules of `runbook_grade`. A grader that reads the index alone verifies
/// the rows of an absent catalog and of the alarm `t3`, whose runbook has no entry, and one that
/// reads every entry gives the first row the draft entry's grade. The row of `t3` beside a row
/// of the draft entry names both: a grader that stops at the absent runbook names it alone.
#[test]
fn the_runbooks_source_grades_coverage_over_the_runbooks_the_catalog_s_rows_name() {
    let (a, draft) = ("runbook RB-a is VERIFIED", "runbook RB-draft is DRAFT");
    let none = "alarm t3 names runbook RB-none, which has no index entry";
    let both =
        "alarm t3 names runbook RB-none, which has no index entry; also unresolved: RB-draft";
    let absent = "the alarm catalog is absent, so no row names a runbook for item runbook-coverage";
    let empty = "the alarm catalog holds no row, so item runbook-coverage names no runbook";
    let (ad, da) = ("RB-a RB-draft", "RB-draft RB-a");
    coverage_holds(&[
        (Some("t1:RB-a"), ad, N, DAY, V, a, None),
        (Some("t1:RB-a t2:RB-draft"), ad, N, DAY, U, draft, None),
        (Some("t2:RB-draft t1:RB-a"), da, N, DAY, U, draft, None),
        (Some("t1:RB-a t3:RB-none"), "RB-a", N, DAY, M, none, None),
        (
            Some("t2:RB-draft t3:RB-none t1:RB-a"),
            ad,
            N,
            DAY,
            M,
            both,
            None,
        ),
        (None, "RB-a", N, DAY, M, absent, None),
        (Some(""), "RB-a", N, DAY, M, empty, None),
    ]);
}

/// `RB-a` is 11 days old on the judging day and `RB-b` 21. A grader that ages the first entry
/// alone, or the entry it shows, verifies the two rows of 15 days where `RB-b` stands second, and
/// one that bounds the receipt by the entry it shows gives 2026-12-20 where `RB-a` stands first.
/// Each aged reason names its runbook, and the row of three names the draft entry behind the
/// stale one it shows; a grader that takes the first unresolved entry shows the draft there.
/// The row of `t9`, whose runbook has no entry, names the entry past its age behind that row: a
/// grader that reads the unaged grades there names the absent runbook alone.
#[test]
fn the_runbooks_source_ages_each_entry_and_bounds_the_receipt_by_the_oldest_rehearsal() {
    let (a, b) = ("runbook RB-a is VERIFIED", "runbook RB-b is VERIFIED");
    let (both, one) = (Some("t1:RB-a t2:RB-b"), Some("t1:RB-a"));
    let (ab, ba, last) = ("RB-a RB-b", "RB-b RB-a", Some("2026-12-10"));
    let expired = "runbook RB-b: the evidence of 2026-11-10 is older than 15 days";
    let undated = "runbook RB-a: the inputs or the evidence name no date to age it by";
    let ahead = "runbook RB-a: the evidence is dated 2026-11-20, after the judging day 2026-11-15";
    let three = Some("t1:RB-a t2:RB-b t3:RB-draft");
    let gone = "alarm t9 names runbook RB-none, which has no index entry; also unresolved: RB-b";
    let two = "runbook RB-b: the evidence of 2026-11-10 is older than 15 days; also unresolved: \
               RB-draft";
    coverage_holds(&[
        (both, ab, "15", DAY, "STALE", expired, None),
        (both, ba, "15", DAY, "STALE", expired, None),
        (three, "RB-draft RB-b RB-a", "15", DAY, "STALE", two, None),
        (
            Some("t1:RB-a t2:RB-b t9:RB-none"),
            ab,
            "15",
            DAY,
            M,
            gone,
            None,
        ),
        (both, ab, "30", DAY, V, a, last),
        (both, ba, "30", DAY, V, b, last),
        (one, "RB-a", "30", N, U, undated, None),
        (one, "RB-a", "30", r#""2026-11-15""#, U, ahead, None),
    ]);
}

#[test]
fn the_runbooks_source_reads_missing_where_one_of_two_rehearsal_records_is_supplied() {
    let catalog = Some("t1:RB-a t2:RB-b");
    for (records, absent) in [(["a"], "RB-b"), (["b"], "RB-a")] {
        for entries in ["RB-a RB-b", "RB-b RB-a"] {
            let graded = coverage_supplied(catalog, entries, N, DAY, &records);
            let text = |text: String| Value::String(Text::from(text));
            let row = format!("{records:?} over {entries}");
            assert_eq!(graded.get("grade"), Some(&text(M.to_owned())), "{row}");
            let reason = format!("no rehearsal record for runbook {absent}");
            assert_eq!(graded.get("reason"), Some(&text(reason)), "{row}");
            assert_eq!(graded.get("oldest_rehearsal"), None, "{row}");
        }
    }
}

#[test]
fn the_runbooks_source_names_every_row_and_every_runbook_that_keeps_coverage_down() {
    let behind = "runbook RB-b: the evidence of 2026-11-10 is older than 5 days; also unresolved: \
                  RB-draft, RB-a";
    let rows = "alarm t8 names runbook RB-x, which has no index entry; alarm t9 names runbook \
                RB-none, which has no index entry; also unresolved: RB-b, RB-draft";
    coverage_holds(&[
        (
            Some("t1:RB-a t2:RB-b t3:RB-draft"),
            "RB-draft RB-b RB-a",
            "5",
            DAY,
            "STALE",
            behind,
            None,
        ),
        (
            Some("t1:RB-a t8:RB-x t2:RB-b t9:RB-none t3:RB-draft"),
            "RB-a RB-b RB-draft",
            "15",
            DAY,
            M,
            rows,
            None,
        ),
    ]);
}

#[test]
fn the_runbooks_source_ages_an_old_entry_beside_one_dated_after_the_judging_day() {
    let old =
        "runbook RB-b: the evidence of 2026-11-10 is older than 3 days; also unresolved: RB-a";
    let (both, day) = (Some("t1:RB-a t2:RB-b"), r#""2026-11-15""#);
    coverage_holds(&[
        (both, "RB-a RB-b", "3", day, "STALE", old, None),
        (both, "RB-b RB-a", "3", day, "STALE", old, None),
    ]);
}

/// `source_grade` holds no judging day and reads no age: over an item with no `max_age_days` it
/// gives the unaged grade, where a reader of the member faults.
#[test]
fn the_runbooks_source_is_graded_unaged_over_an_item_without_an_age() {
    let mut row = arrangement(named("a verified runbook"));
    let text = |text: &str| Value::String(Text::from(text));
    row.insert("item", text("runbook-coverage"));
    let sourced = r#"[["set", ["source"], "runbooks"], ["drop", ["max_age_days"]]]"#;
    row.insert("item_steps", steps(sourced));
    let (_, record, item) = argued(&row);
    assert!(item.get("max_age_days").is_none());
    let mut ctx = committed(&row);
    let catalog = br#"{"rows": [{"id": "t1", "severity": "ticket", "runbook": "RB-hold-device"}]}"#;
    let pinned = ctx
        .context
        .files
        .iter_mut()
        .find(|(key, _)| *key == "alarms_sha256");
    pinned.expect("the context holds the catalog's pin").1 = Some(catalog.to_vec());
    let revision = Text::from("c".repeat(40));
    let (ev, entries) = (ev_of(&row), entries_of(&row));
    let graded = source_grade(&item, &record, &ctx, &ev, &revision, &entries, &[]);
    let graded = graded.expect("the source grades the item");
    assert_eq!(graded.get("grade"), Some(&text("VERIFIED")));
    assert_eq!(graded.get("oldest_rehearsal"), Some(&text("2026-11-20")));
}
