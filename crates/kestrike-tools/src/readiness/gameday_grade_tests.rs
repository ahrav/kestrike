use std::sync::LazyLock;

use super::*;
use crate::gameday::test_support::{
    Fixture, Plant, blocked_catalog, field, field_mut, gd2, planted, profiles, set_catalog,
    simulation, text as word, update,
};
use crate::hit_gate::Kind;
use crate::hit_gate::test_support::top;
use crate::json::{self, Value};
use crate::measurement_frame::COMMIT;
use crate::measurement_frame::edits_support::{apply, name, string};
use crate::measurement_frame::test_support::{items, members};
use crate::readiness::inputs_support::{self, evidence, passing_context};
use crate::readiness::record_support::{self, CONTEXT, CONTEXT_FILE};
use crate::readiness::{Context, check_gamedays};

const ROWS: &str = include_str!("gameday_grade_recorded.json");
const INPUTS_FILE: &str = "inputs_recorded.json";

fn object_of(text: &str, what: &str) -> Result<Object, String> {
    match json::parse_unique(text) {
        Ok(Value::Object(object)) => Ok(object),
        other => Err(format!("{what} is a JSON object, not {other:?}")),
    }
}

fn recorded_member<'a>(document: &'a Object, key: &str) -> Option<&'a Value> {
    match document.get("recorded") {
        Some(Value::Object(head)) => head.get(key),
        _ => None,
    }
}

/// `admitted` returns the rows document when its `recorded` member names [`CONTEXT_FILE`] and the
/// inputs file's rows by name and by the SHA-256 of `context` and `inputs`, names the commits both
/// record, the inputs rows' commit, script blob and test blob as its own, and holds nonempty
/// `python`, `command` and `program`. The first failed check names the document where it is no
/// object, or the member that fails.
fn admitted(rows: &str, context: &str, inputs: &str) -> Result<Object, String> {
    let document = object_of(rows, "the rows file")?;
    let Some(Value::Object(head)) = document.get("recorded") else {
        return Err("the rows file holds no object recorded".to_owned());
    };
    let context_document = object_of(context, "the context")?;
    let inputs_document = object_of(inputs, "the inputs rows")?;
    let context_digest = python::hexdigest(context.as_bytes());
    let inputs_digest = python::hexdigest(inputs.as_bytes());
    let named = |key: &str, expected: Option<&Value>| match (head.get(key), expected) {
        (Some(found @ Value::String(_)), Some(expected)) if found == expected => Ok(()),
        (found, _) => Err(format!("the rows file names another {key}: {found:?}")),
    };
    let texts = |text: &str| Value::String(Text::from(text));
    named("context", Some(&texts(CONTEXT_FILE)))?;
    named("context_sha256", Some(&texts(&context_digest)))?;
    named(
        "context_commit",
        recorded_member(&context_document, "commit"),
    )?;
    named("inputs", Some(&texts(INPUTS_FILE)))?;
    named("inputs_sha256", Some(&texts(&inputs_digest)))?;
    named("inputs_commit", recorded_member(&inputs_document, "commit"))?;
    named("commit", recorded_member(&inputs_document, "commit"))?;
    named("script", recorded_member(&inputs_document, "script"))?;
    named("test", recorded_member(&inputs_document, "test"))?;
    for key in ["commit", "script", "test", "context_commit"] {
        if !matches!(head.get(key), Some(Value::String(found)) if COMMIT.fullmatch(found)) {
            return Err(format!("the rows file names no {key}"));
        }
    }
    for key in ["python", "command", "program"] {
        if !matches!(head.get(key), Some(Value::String(found)) if !found.is_empty()) {
            return Err(format!("the rows file holds no {key}"));
        }
    }
    Ok(document)
}

static DOCUMENT: LazyLock<Object> = LazyLock::new(|| {
    admitted(ROWS, CONTEXT, inputs_support::ROWS).unwrap_or_else(|why| panic!("{why}"))
});

fn rows() -> &'static [Value] {
    items(DOCUMENT.get("rows").expect("the rows file holds rows"))
}

fn field_of<'a>(row: &'a Value, key: &str) -> &'a Value {
    members(row)
        .get(key)
        .unwrap_or_else(|| panic!("{} holds {key}", name(row)))
}

fn word_of<'a>(row: &'a Value, key: &str) -> &'a str {
    string(field_of(row, key))
        .to_str()
        .expect("a row's text is UTF-8")
}

static PASSING: LazyLock<Context> = LazyLock::new(|| passing_context(&top()));

fn base_entry(package: &str) -> Value {
    let catalog = PASSING
        .gamedays
        .as_ref()
        .expect("the passing context holds a catalog");
    items(field(catalog, "entries"))
        .iter()
        .find(|entry| *field(entry, "id") == word(package))
        .unwrap_or_else(|| panic!("the passing catalog holds {package}"))
        .clone()
}

fn base_of(section: &str, package: &str) -> Value {
    let section = members(
        evidence()
            .get(section)
            .expect("the evidence holds the section"),
    );
    section
        .get(package)
        .unwrap_or_else(|| panic!("the evidence holds {package}"))
        .clone()
}

fn stepped(mut base: Value, steps: &Value) -> Value {
    apply(&mut base, steps);
    base
}

fn owned(value: Value) -> Object {
    match value {
        Value::Object(object) => object,
        other => panic!("an object, not {other:?}"),
    }
}

type Confirmed = Result<(Option<Object>, Option<Text>), Refusal>;

fn neither(_: &Value, _: &Value) -> Confirmed {
    Ok((None, None))
}

const DOUBTING: &str = "the stand-in judge read no evidence";

fn doubting(_: &Value, _: &Value) -> Confirmed {
    Ok((None, Some(Text::from(DOUBTING))))
}

fn refusing(_: &Value, _: &Value) -> Confirmed {
    let refusal = graded(
        "MISSING",
        Text::from("the stand-in judge refuses the record"),
        Value::Null,
    );
    Ok((Some(refusal), None))
}

/// The table of confirming functions that `row` names: each stand-in's recorded doubt or refusal is
/// the one its function here gives.
fn table(row: &'static Value) -> Vec<(&'static str, Confirm)> {
    let given =
        |confirm: Confirm| confirm(&Value::Null, &Value::Null).expect("a stand-in confirms");
    (items(field_of(row, "confirms")).iter())
        .map(|pair| {
            let pair = items(pair);
            let package = string(&pair[0]).to_str().expect("a package id of UTF-8");
            let confirm: Confirm = match &pair[1] {
                Value::String(kind) if *kind == "confirmation" => confirmation,
                Value::String(kind) if *kind == "neither" => neither,
                Value::Object(kind) => match (kind.get("doubt"), kind.get("refusal")) {
                    (Some(doubt), None) => {
                        assert_eq!(Some(string(doubt).clone()), given(doubting).1);
                        doubting
                    }
                    (None, Some(refusal)) => {
                        assert_eq!(Some(members(refusal).clone()), given(refusing).0);
                        refusing
                    }
                    other => panic!("no stand-in gives {other:?}"),
                },
                other => panic!("no confirming function is named {other:?}"),
            };
            (package, confirm)
        })
        .collect()
}

fn outcome(row: &'static Value) -> Result<Value, Refusal> {
    match word_of(row, "function") {
        "gameday_grade" => {
            let package = word_of(row, "package");
            let ev = match field_of(row, "ev") {
                Value::Null => None,
                steps => Some(stepped(base_of("gamedays", package), steps)),
            };
            let entry = owned(stepped(base_entry(package), field_of(row, "entry")));
            let report = owned(stepped(
                base_of("packages", package),
                field_of(row, "report"),
            ));
            gameday_grade(
                string(field_of(row, "item")),
                &entry,
                ev.as_ref(),
                string(field_of(row, "revision")),
                &report,
                &table(row),
            )
            .map(Value::Object)
        }
        "confirmation" => {
            let ev = stepped(
                base_of("gamedays", word_of(row, "package")),
                field_of(row, "ev"),
            );
            confirmation(&ev, field_of(row, "identity")).map(|(refusal, doubt)| {
                Value::Array(vec![
                    refusal.map_or(Value::Null, Value::Object),
                    doubt.map_or(Value::Null, Value::String),
                ])
            })
        }
        "unjudged" => unjudged(
            members(field_of(row, "result")).clone(),
            members(field_of(row, "item")),
            &table(row),
        )
        .map(Value::Object),
        "independent" => independent(field_of(row, "run")).map(Value::Bool),
        other => panic!("no function is named {other}"),
    }
}

fn expected(row: &'static Value) -> &'static Object {
    members(
        members(row)
            .get("library")
            .unwrap_or_else(|| field_of(row, "expected")),
    )
}

fn shown(outcome: &Result<Value, Refusal>) -> String {
    match outcome {
        Ok(value) => json::text(value),
        Err(refusal) => format!("{:?} {}", refusal.kind(), refusal.sentence()),
    }
}

fn holds(row: &'static Value) {
    let expected = expected(row);
    let found = outcome(row);
    match (expected.get("value"), expected.get("fault"), &found) {
        (Some(value), None, Ok(found)) => {
            assert_eq!(json::text(found), json::text(value), "{}", name(row));
        }
        (None, Some(_), Err(refusal)) => {
            assert_eq!(refusal.kind(), Kind::Fault, "{}", name(row));
        }
        _ => panic!("{}: {} against {expected:?}", name(row), shown(&found)),
    }
}

fn of_function(function: &str) -> Vec<&'static Value> {
    let found: Vec<_> = (rows().iter())
        .filter(|row| word_of(row, "function") == function && members(row).get("case").is_none())
        .collect();
    assert!(!found.is_empty(), "the rows hold {function}");
    found
}

fn of_case(case: &str) -> Vec<&'static Value> {
    let found: Vec<_> = (rows().iter())
        .filter(
            |row| matches!(members(row).get("case"), Some(Value::String(named)) if *named == case),
        )
        .collect();
    assert!(!found.is_empty(), "the rows hold the case {case}");
    found
}

#[test]
fn the_rows_admit_only_the_context_and_the_inputs_rows_they_were_recorded_over() {
    assert!(admitted(ROWS, CONTEXT, inputs_support::ROWS).is_ok());
    let other_inputs = inputs_support::ROWS.replacen("\"rows\"", " \"rows\"", 1);
    assert!(
        admitted(ROWS, CONTEXT, &other_inputs)
            .is_err_and(|why| why.starts_with("the rows file names another inputs_sha256"))
    );
    let other_context = CONTEXT.replacen("\"context\"", " \"context\"", 1);
    assert!(
        admitted(ROWS, &other_context, inputs_support::ROWS)
            .is_err_and(|why| why.starts_with("the rows file names another context_sha256"))
    );
}

#[test]
fn the_rows_name_the_inputs_rows_script_and_commit() {
    let head = members(DOCUMENT.get("recorded").expect("the rows hold recorded"));
    for key in ["commit", "script", "test"] {
        assert_eq!(head.get(key), inputs_support::head().get(key), "{key}");
    }
    assert_eq!(
        head.get("inputs_commit"),
        inputs_support::head().get("commit")
    );
}

#[test]
fn each_row_of_gameday_grade_returns_the_recorded_grade() {
    of_function("gameday_grade").into_iter().for_each(holds);
}

#[test]
fn each_row_of_confirmation_returns_the_recorded_refusal_and_doubt() {
    of_function("confirmation").into_iter().for_each(holds);
}

#[test]
fn each_row_of_unjudged_returns_the_recorded_result() {
    of_function("unjudged").into_iter().for_each(holds);
}

#[test]
fn each_row_of_independent_returns_the_recorded_truth() {
    of_function("independent").into_iter().for_each(holds);
}

/// A row's control differs from it in one argument, so the row's outcome stands for the step that
/// argument reaches.
#[test]
fn each_row_gives_another_outcome_than_its_control() {
    let mut controlled = 0;
    for row in rows() {
        let Some(control) = members(row).get("control") else {
            continue;
        };
        let control = (rows().iter())
            .find(|other| *field_of(other, "name") == *control)
            .unwrap_or_else(|| panic!("{} names a control the rows hold", name(row)));
        assert_ne!(
            shown(&outcome(row)),
            shown(&outcome(control)),
            "{}",
            name(row)
        );
        controlled += 1;
    }
    assert!(controlled > 200, "{controlled} rows name a control");
}

#[test]
fn the_committed_table_confirms_the_rerun_s_package_alone() {
    assert_eq!(CONFIRMS.len(), 1);
    let (package, confirm) = CONFIRMS[0];
    assert_eq!(package, PACKAGE);
    assert!(std::ptr::fn_addr_eq(confirm, confirmation as Confirm));
    let committed = rows()
        .iter()
        .filter(|row| members(row).get("case").is_none())
        .find(|row| word_of(row, "name") == "GD-2 graded VERIFIED")
        .expect("the rows hold the base row");
    let listed = table(committed);
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].0, PACKAGE);
}

fn carried(case: &str) {
    of_case(case).into_iter().for_each(holds);
}

#[test]
fn a_package_no_script_judges_reads_unjudged_on_its_producers_met_and_never_verified() {
    carried("a_package_no_script_judges_reads_unjudged_on_its_producers_met_and_never_verified");
}

#[test]
fn a_package_named_a_judge_that_the_grader_dispatches_no_confirmation_for_still_reads_unjudged() {
    carried(
        "a_package_named_a_judge_that_the_grader_dispatches_no_confirmation_for_still_reads_unjudged",
    );
}

#[test]
fn a_game_day_record_reads_verified_only_through_its_packages_confirming_call() {
    carried("a_game_day_record_reads_verified_only_through_its_packages_confirming_call");
}

#[test]
fn a_record_of_another_catalog_entry_or_revision_grades_stale() {
    carried("a_record_of_another_catalog_entry_or_revision_grades_stale");
}

#[test]
fn a_partial_rehearsal_grades_each_objective_on_its_own_result() {
    carried("a_partial_rehearsal_grades_each_objective_on_its_own_result");
}

#[test]
fn a_tabletop_record_offered_under_a_causal_package_is_refused() {
    carried("a_tabletop_record_offered_under_a_causal_package_is_refused");
}

#[test]
fn a_budget_change_stales_its_runs_and_a_blocked_package_earns_nothing() {
    carried("a_budget_change_stales_its_runs_and_a_blocked_package_earns_nothing");
}

/// The case covers 42 distinct `row` values for `gameday_grade`; a row of the table graded twice
/// counts once.
#[test]
fn each_evidence_verdict_maps_to_its_grade() {
    let case = of_case("each_evidence_verdict_maps_to_its_grade");
    let graded: std::collections::BTreeSet<_> = (case.iter())
        .filter(|row| word_of(row, "function") == "gameday_grade")
        .map(|row| json::text(field_of(row, "row")))
        .collect();
    assert_eq!(graded.len(), 42);
    case.into_iter().for_each(holds);
}

#[test]
fn the_lines_of_cases_carried_whole_elsewhere_hold() {
    let lined: Vec<_> = (rows().iter())
        .filter(|row| members(row).get("lines").is_some())
        .collect();
    let cases: std::collections::BTreeSet<_> =
        lined.iter().map(|row| word_of(row, "case")).collect();
    assert_eq!(cases.len(), 8, "{cases:?}");
    lined.into_iter().for_each(holds);
}

/// The package report entry of GD-2 that `check_gamedays` gives under `catalog`, the committed
/// fault-injection profiles and the recorded readiness record.
fn report(catalog: &Value) -> Object {
    let mut ctx = record_support::context(top());
    let mut packages = Object::new();
    for entry in items(field(catalog, "entries")) {
        packages.insert(string(field(entry, "id")).clone(), entry.clone());
    }
    ctx.gamedays = Some(catalog.clone());
    ctx.fis = profiles();
    ctx.packages = Some(packages);
    let (judged, _) = check_gamedays(&record_support::record(), &ctx).expect("the catalog checks");
    members(judged.get(PACKAGE).expect("the report holds GD-2")).clone()
}

fn rerun(catalog: &Value, plants: &[Plant<'_>]) -> (Value, Vec<u8>) {
    let fixture: Fixture = planted(plants);
    let evidence = fixture.load().expect("the planted fixture loads");
    let record =
        crate::gameday::judge(&evidence, catalog, &profiles()).expect("the judge writes a record");
    let package = fixture.bytes()[&Text::from("package.json")].clone();
    (record, package)
}

/// Each GD-2 item's grade for `record` under `catalog`, bound to the package bytes `package` and to
/// `revision`, or to the revision those bytes name, with the record's own seal and a rerun's result
/// that holds the same record.
fn grades(
    catalog: &Value,
    record: &Value,
    package: &[u8],
    revision: Option<&str>,
) -> Vec<(Text, Object)> {
    let report = report(catalog);
    assert_eq!(
        field(record, "catalog_sha256"),
        field(&Value::Object(report.clone()), "digest")
    );
    let mut input = Object::new();
    input.insert("package_sha256", word(&python::hexdigest(package)));
    input.insert("catalog_sha256", field(record, "catalog_sha256").clone());
    input.insert(
        "seal_sha256",
        field(field(record, "seal"), "sha256").clone(),
    );
    let mut identity = Object::new();
    identity.insert("record_sha256", word("the rerun's record"));
    let mut again = Object::new();
    again.insert("record", record.clone());
    let mut ev = Object::new();
    ev.insert("record", record.clone());
    ev.insert("identity", Value::Object(identity));
    ev.insert("input", Value::Object(input));
    ev.insert("rerun", Value::Object(again));
    let ev = Value::Object(ev);
    let named = json::parse_unique(std::str::from_utf8(package).expect("the package is UTF-8"))
        .expect("the package parses");
    let revision = revision.map_or_else(|| string(field(&named, "revision")).clone(), Text::from);
    let mut catalog = catalog.clone();
    let entry = members(gd2(&mut catalog)).clone();
    (items(field(&Value::Object(entry.clone()), "items")).iter())
        .map(|item| {
            let item = string(item).clone();
            let grade = gameday_grade(&item, &entry, Some(&ev), &revision, &report, CONFIRMS)
                .expect("the record grades");
            (item, grade)
        })
        .collect()
}

fn grade_words(grades: &[(Text, Object)]) -> std::collections::BTreeSet<String> {
    (grades.iter())
        .map(|(_, grade)| string(grade.get("grade").expect("a grade")).to_string())
        .collect()
}

fn reads_the_held_record_by_the_package_state(catalog: &Value, blocked: bool) {
    let (held, package) = rerun(catalog, &[]);
    assert_eq!(
        python::truthy(report(catalog).get("blocked").expect("a report's blocked")),
        blocked
    );
    let graded = grades(catalog, &held, &package, None);
    let names: Vec<_> = graded.iter().map(|(item, _)| item.to_string()).collect();
    assert_eq!(
        names,
        [
            "host-loss-multi-shard-staging",
            "host-loss-multi-shard-staging-safety"
        ]
    );
    for (item, grade) in &graded {
        let reason = string(grade.get("reason").expect("a reason")).to_string();
        let expected = if blocked { "UNVERIFIED" } else { "VERIFIED" };
        assert_eq!(
            *string(grade.get("grade").expect("a grade")),
            expected,
            "{item}: {reason}"
        );
        assert_eq!(
            reason.contains("the committed package is blocked"),
            blocked,
            "{item}: {reason}"
        );
    }
    let (simulated, simulated_package) = rerun(catalog, &[&simulation]);
    assert_eq!(
        grade_words(&grades(catalog, &simulated, &simulated_package, None)),
        ["MISSING".to_owned()].into()
    );
    let receipt: Plant<'_> = &|fixture: &mut Fixture| {
        let row = crate::gameday::test_support::value(
            r#"{"time": 200, "shard": "s2", "principal": "reconciler"}"#,
        );
        fixture.rows("records/receipts.jsonl").push(row);
    };
    let (disproven, disproven_package) = rerun(catalog, &[receipt]);
    assert_eq!(
        grade_words(&grades(catalog, &disproven, &disproven_package, None)),
        ["FAILED".to_owned()].into()
    );
    let unstood: Plant<'_> = &|fixture: &mut Fixture| match field_mut(fixture.roles(), "standbys") {
        Value::Object(standbys) => {
            standbys.remove("h3").expect("the roles name a standby h3");
        }
        other => panic!("the standbys are an object, not {other:?}"),
    };
    let (failed, failed_package) = rerun(catalog, &[unstood]);
    assert_eq!(
        grade_words(&grades(catalog, &failed, &failed_package, None)),
        ["MISSING".to_owned()].into()
    );
    let other = "0000000000000000000000000000000000000002";
    let moved_to: Plant<'_> = &|fixture: &mut Fixture| {
        update(
            fixture.package(),
            &[("revision", word(other)), ("date", word("2026-12-01"))],
        );
    };
    let (moved, moved_package) = rerun(catalog, &[moved_to]);
    assert_eq!(
        (field(&moved, "revision"), field(&moved, "date")),
        (&word(other), &word("2026-12-01"))
    );
    let expected = if blocked { "UNVERIFIED" } else { "VERIFIED" };
    assert_eq!(
        grade_words(&grades(catalog, &moved, &moved_package, None)),
        [expected.to_owned()].into()
    );
    let at_held = string(field(&held, "revision")).to_string();
    assert_eq!(
        grade_words(&grades(catalog, &moved, &moved_package, Some(&at_held))),
        ["STALE".to_owned()].into()
    );
    let noted: Plant<'_> = &|fixture: &mut Fixture| {
        update(
            fixture.package(),
            &[("note", word("another synthetic fixture"))],
        );
    };
    let (_, noted_package) = rerun(catalog, &[noted]);
    for (item, grade) in grades(catalog, &held, &noted_package, None) {
        let reason = string(grade.get("reason").expect("a reason")).to_string();
        assert_eq!(
            *string(grade.get("grade").expect("a grade")),
            "UNVERIFIED",
            "{item}"
        );
        assert!(
            reason.contains("another filled package"),
            "{item}: {reason}"
        );
    }
}

/// Under the committed catalog with GD-2's two budgets null, the held record reads `UNVERIFIED` for
/// the blocked package, and its four changed records read `MISSING`, `FAILED`, `MISSING` and
/// `STALE` against the held revision.
#[test]
fn the_readiness_grader_reads_the_held_record_by_the_package_state_and_refuses_a_simulation_one() {
    reads_the_held_record_by_the_package_state(&blocked_catalog(), true);
}

/// With both budgets set, the prerequisites met and a runbook named, the package is unblocked and
/// the held record reads `VERIFIED`.
#[test]
fn the_readiness_grader_reads_the_held_record_under_a_set_catalog() {
    reads_the_held_record_by_the_package_state(&set_catalog(), false);
}
