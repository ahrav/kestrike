use std::sync::LazyLock;

use super::*;
use crate::gameday::test_support::{
    Fixture, Plant, blocked_catalog, field, field_mut, gd2, int, planted, profiles, receipt,
    set_catalog, simulation, text as word, update,
};
use crate::hit_gate::Kind;
use crate::hit_gate::test_support::top;
use crate::json::{self, Value};
use crate::measurement_frame::edits_support::{apply, name, string};
use crate::measurement_frame::test_support::{items, members};
use crate::readiness::inputs_support::{self, evidence, passing_context};
use crate::readiness::record_support::{self, CONTEXT};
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

/// `admitted` returns the rows document that `inputs_support::admitted` admits over `context` when
/// its `recorded` member also names the inputs file's rows by name and by the SHA-256 of `inputs`,
/// and names the inputs rows' commit, script blob and test blob as its own.
fn admitted(rows: &str, context: &str, inputs: &str) -> Result<Object, String> {
    let document = inputs_support::admitted(rows, context)?;
    let head = members(
        document
            .get("recorded")
            .expect("an admitted document holds recorded"),
    );
    let inputs_document = object_of(inputs, "the inputs rows")?;
    let inputs_digest = python::hexdigest(inputs.as_bytes());
    let named = |key: &str, expected: Option<&Value>| match (head.get(key), expected) {
        (Some(found @ Value::String(_)), Some(expected)) if found == expected => Ok(()),
        (found, _) => Err(format!("the rows file names another {key}: {found:?}")),
    };
    let texts = |text: &str| Value::String(Text::from(text));
    named("inputs", Some(&texts(INPUTS_FILE)))?;
    named("inputs_sha256", Some(&texts(&inputs_digest)))?;
    named("inputs_commit", recorded_member(&inputs_document, "commit"))?;
    named("commit", recorded_member(&inputs_document, "commit"))?;
    named("script", recorded_member(&inputs_document, "script"))?;
    named("test", recorded_member(&inputs_document, "test"))?;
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

fn refusing_nothing(_: &Value, _: &Value) -> Confirmed {
    Ok((Some(Object::new()), None))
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
                    (None, Some(refusal)) if members(refusal).is_empty() => refusing_nothing,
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

/// For a `KeyError`, the library's fault sentence ends with ` holds no {key}` for a text key or
/// ` holds no first member` for any other key. For an `unhashable` `TypeError` it ends with the
/// suffix `which no set or key holds`, and for other `TypeError` and `AttributeError` details with
/// one of the five suffixes `kinds` lists. When `expected` omits both `key` and `detail`, `fault`
/// must match the entire refusal sentence.
fn fault_holds(row: &'static Value, expected: &Object, refusal: &Refusal) {
    assert_eq!(refusal.kind(), Kind::Fault, "{}", name(row));
    let sentence = refusal.sentence().to_string();
    let class = string(expected.get("fault").expect("a fault row names its class")).to_string();
    let unhashable = "which no set or key holds";
    match (class.as_str(), expected.get("key"), expected.get("detail")) {
        ("KeyError", Some(Value::String(key)), _) => {
            assert!(
                sentence.ends_with(&format!(" holds no {key}")),
                "{}: {sentence}",
                name(row)
            );
        }
        ("KeyError", Some(_), _) => {
            assert!(
                sentence.ends_with(" holds no first member"),
                "{}: {sentence}",
                name(row)
            );
        }
        ("TypeError", _, Some(Value::String(detail)))
            if detail.starts_with(&Text::from("unhashable")) =>
        {
            assert!(sentence.ends_with(unhashable), "{}: {sentence}", name(row));
        }
        ("TypeError" | "AttributeError", _, Some(_)) => {
            let kinds = [
                " is no object",
                " is true and no text",
                " holds no first member",
                " is read by the key missing",
                " holds no members",
            ];
            assert!(
                kinds.iter().any(|kind| sentence.ends_with(kind)),
                "{}: {sentence}",
                name(row)
            );
        }
        (_, None, None) => assert_eq!(sentence, class, "{}", name(row)),
        other => panic!("{}: a fault row of {other:?}", name(row)),
    }
}

fn holds(row: &'static Value) {
    let expected = expected(row);
    let found = outcome(row);
    match (expected.get("value"), expected.get("fault"), &found) {
        (Some(value), None, Ok(found)) => {
            assert_eq!(json::text(found), json::text(value), "{}", name(row));
        }
        (None, Some(_), Err(refusal)) => fault_holds(row, expected, refusal),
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
    let other = "0123456789abcdef0123456789abcdef01234567";
    for (key, value) in [
        ("inputs", "inputs_recorded.json"),
        ("inputs_commit", "474dc5570559d2a29fe01e3609c6d283f39ea316"),
        ("commit", "474dc5570559d2a29fe01e3609c6d283f39ea316"),
        ("script", "a9686c051b7a151b5ec3d2b864545f089ac57f5c"),
        ("test", "7248b7de7514ef5b3fc64c02702450e1aace8a30"),
    ] {
        let member = format!("\"{key}\": \"{value}\"");
        assert_eq!(ROWS.matches(&member).count(), 1, "{member}");
        let replaced = if key == "inputs" {
            "other_recorded.json"
        } else {
            other
        };
        let rows = ROWS.replacen(&member, &format!("\"{key}\": \"{replaced}\""), 1);
        assert!(
            admitted(&rows, CONTEXT, inputs_support::ROWS)
                .is_err_and(|why| why.starts_with(&format!("the rows file names another {key}:"))),
            "{key}"
        );
    }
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

/// Each row that carries no case of the self-test names a control, and the two give other outcomes,
/// so each row's outcome rests on the arguments in which the two differ.
#[test]
fn each_row_gives_another_outcome_than_its_control() {
    for row in rows() {
        let Some(control) = members(row).get("control") else {
            assert!(
                members(row).get("case").is_some(),
                "{} names a control",
                name(row)
            );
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
    }
}

#[test]
fn only_the_stated_differences_hold_a_library_outcome() {
    let differing: Vec<String> = (rows().iter())
        .filter(|row| members(row).get("library").is_some())
        .map(name)
        .collect();
    let stated = [
        "a rerun whose missing is a number on a failed run",
        "confirmation: a rerun's missing zero",
        "confirmation: a rerun's missing false",
        "confirmation: a rerun's missing an empty list",
        "confirmation: a rerun's missing an empty object",
        "confirmation: a rerun's missing a number",
        "confirmation: a rerun's missing a list",
        "confirmation: a rerun's missing true",
        "confirmation: a record of a further key U+0378",
        "an objective of a list of U+0378",
    ];
    assert_eq!(differing, stated);
    for row in rows()
        .iter()
        .filter(|row| members(row).get("library").is_some())
    {
        assert_ne!(
            field_of(row, "library"),
            field_of(row, "expected"),
            "{}",
            name(row)
        );
    }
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

fn carried(case: &str, count: usize) {
    let rows = of_case(case);
    assert_eq!(rows.len(), count, "{case}");
    rows.into_iter().for_each(holds);
}

#[test]
fn a_package_no_script_judges_reads_unjudged_on_its_producers_met_and_never_verified() {
    carried(
        "a_package_no_script_judges_reads_unjudged_on_its_producers_met_and_never_verified",
        61,
    );
}

#[test]
fn a_package_named_a_judge_that_the_grader_dispatches_no_confirmation_for_still_reads_unjudged() {
    carried(
        "a_package_named_a_judge_that_the_grader_dispatches_no_confirmation_for_still_reads_unjudged",
        2,
    );
}

#[test]
fn a_game_day_record_reads_verified_only_through_its_packages_confirming_call() {
    carried(
        "a_game_day_record_reads_verified_only_through_its_packages_confirming_call",
        6,
    );
}

#[test]
fn a_record_of_another_catalog_entry_or_revision_grades_stale() {
    carried(
        "a_record_of_another_catalog_entry_or_revision_grades_stale",
        4,
    );
}

#[test]
fn a_partial_rehearsal_grades_each_objective_on_its_own_result() {
    carried(
        "a_partial_rehearsal_grades_each_objective_on_its_own_result",
        4,
    );
}

#[test]
fn a_tabletop_record_offered_under_a_causal_package_is_refused() {
    carried(
        "a_tabletop_record_offered_under_a_causal_package_is_refused",
        2,
    );
}

#[test]
fn a_budget_change_stales_its_runs_and_a_blocked_package_earns_nothing() {
    carried(
        "a_budget_change_stales_its_runs_and_a_blocked_package_earns_nothing",
        8,
    );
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
    assert_eq!(case.len(), 126);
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
    assert_eq!(lined.len(), 25);
}

#[test]
fn a_lifted_gate_whose_items_are_unresolved_is_contradicted() {
    carried(
        "a_lifted_gate_whose_items_are_unresolved_is_contradicted",
        2,
    );
}

#[test]
fn an_unjudged_run_record_ages_and_doubts_before_it_reads_unjudged() {
    carried(
        "an_unjudged_run_record_ages_and_doubts_before_it_reads_unjudged",
        3,
    );
}

#[test]
fn a_failed_injection_with_a_green_service_grades_missing() {
    carried("a_failed_injection_with_a_green_service_grades_missing", 2);
}

#[test]
fn a_tabletop_result_offered_for_a_staging_item_is_refused() {
    carried("a_tabletop_result_offered_for_a_staging_item_is_refused", 4);
}

#[test]
fn all_gates_lifted_and_every_item_passing_reads_ready() {
    carried("all_gates_lifted_and_every_item_passing_reads_ready", 2);
}

#[test]
fn each_grade_states_the_reason_its_evidence_gives() {
    carried("each_grade_states_the_reason_its_evidence_gives", 6);
}

#[test]
fn a_refused_run_record_grades_unverified_and_the_receipt_is_written() {
    carried(
        "a_refused_run_record_grades_unverified_and_the_receipt_is_written",
        2,
    );
}

#[test]
fn objectives_off_their_shape_grade_unverified_and_list_no_refusal() {
    carried(
        "objectives_off_their_shape_grade_unverified_and_list_no_refusal",
        4,
    );
}

/// The package report entry of GD-2 that `check_gamedays` gives under `catalog`, the committed
/// fault-injection profiles and the recorded readiness record.
fn report(catalog: &Value) -> Object {
    let mut ctx = record_support::context(top());
    let mut packages = Object::new();
    let entry = (items(field(catalog, "entries")).iter())
        .find(|entry| *field(entry, "id") == word(PACKAGE))
        .expect("the catalog holds GD-2");
    packages.insert(PACKAGE, entry.clone());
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
    for (item, grade) in grades(catalog, &simulated, &simulated_package, None) {
        let reason = string(grade.get("reason").expect("a reason")).to_string();
        assert_eq!(
            *string(grade.get("grade").expect("a grade")),
            "MISSING",
            "{item}"
        );
        assert!(reason.ends_with("is refused"), "{item}: {reason}");
    }
    let (disproven, disproven_package) = rerun(catalog, &[&receipt(int(200), "reconciler", "s2")]);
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
/// the blocked package. The simulation record reads `MISSING` as refused, the record of a receipt
/// in its window `FAILED`, the record of a removed standby `MISSING`, the record of another
/// revision `UNVERIFIED` at its own revision and `STALE` at the held one, and the held record
/// against another filled package `UNVERIFIED`.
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
