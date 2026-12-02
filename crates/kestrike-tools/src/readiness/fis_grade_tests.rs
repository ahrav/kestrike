use std::collections::BTreeSet;
use std::sync::LazyLock;

use super::*;
use crate::hit_gate::Kind;
use crate::json;
use crate::measurement_frame::COMMIT;
use crate::measurement_frame::edits_support::{apply, name, string};
use crate::measurement_frame::test_support::{items, members};
use crate::readiness::inputs_support::{self, evidence};
use crate::readiness::record_support::{CONTEXT, CONTEXT_FILE};

const ROWS: &str = include_str!("fis_grade_recorded.json");

const INPUTS_FILE: &str = "inputs_recorded.json";

static DOCUMENT: LazyLock<Object> = LazyLock::new(|| {
    admitted(ROWS, CONTEXT, inputs_support::ROWS).unwrap_or_else(|why| panic!("{why}"))
});

fn text_of<'a>(head: &'a Object, key: &str) -> Option<&'a str> {
    match head.get(key) {
        Some(Value::String(found)) => found.to_str(),
        _ => None,
    }
}

fn hexadecimal(head: &Object, key: &str) -> bool {
    matches!(head.get(key), Some(Value::String(found)) if COMMIT.fullmatch(found))
}

fn parsed(text: &str, what: &str) -> Result<Object, String> {
    match json::parse_unique(text) {
        Ok(Value::Object(document)) => Ok(document),
        other => Err(format!("{what} is a JSON object, not {other:?}")),
    }
}

fn head_of(document: &Object) -> Result<&Object, String> {
    match document.get("recorded") {
        Some(Value::Object(head)) => Ok(head),
        other => Err(format!(
            "the document holds an object recorded, not {other:?}"
        )),
    }
}

/// `admitted` returns the rows document when `rows.recorded` names [`CONTEXT_FILE`] with the
/// SHA-256 of `context` and the commit `context.recorded` names, and [`INPUTS_FILE`] with the
/// SHA-256 of `inputs` and the commit `inputs.recorded` names; when `rows.recorded.commit`,
/// `rows.recorded.script` and `rows.recorded.test` equal the corresponding `inputs.recorded`
/// fields and, with `rows.recorded.context_commit`, fully match `COMMIT`; and when
/// `rows.recorded` holds nonempty strings for `python`, `command` and `program`.
fn admitted(rows: &str, context: &str, inputs: &str) -> Result<Object, String> {
    let document = parsed(rows, "the rows file")?;
    let head = head_of(&document)?;
    let inputs_document = parsed(inputs, "the inputs file's rows")?;
    let inputs_head = head_of(&inputs_document)?;
    let context_document = parsed(context, "the context")?;
    let context_commit = head_of(&context_document)?.get("commit").cloned();
    let context_digest = python::hexdigest(context.as_bytes());
    let inputs_digest = python::hexdigest(inputs.as_bytes());
    for (key, expected) in [
        ("context", Some(CONTEXT_FILE)),
        ("context_sha256", Some(context_digest.as_str())),
        ("inputs", Some(INPUTS_FILE)),
        ("inputs_sha256", Some(inputs_digest.as_str())),
        ("inputs_commit", text_of(inputs_head, "commit")),
        ("commit", text_of(inputs_head, "commit")),
        ("script", text_of(inputs_head, "script")),
        ("test", text_of(inputs_head, "test")),
    ] {
        if expected.is_none() || text_of(head, key) != expected {
            return Err(format!(
                "the rows file names another {key}: {:?}",
                head.get(key)
            ));
        }
    }
    for key in ["commit", "script", "test", "context_commit"] {
        if !hexadecimal(head, key) {
            return Err(format!("the rows file names no {key}: {:?}", head.get(key)));
        }
    }
    if head.get("context_commit") != context_commit.as_ref() {
        return Err(format!(
            "the rows file names another context_commit: {:?}",
            head.get("context_commit")
        ));
    }
    for key in ["python", "command", "program"] {
        if !text_of(head, key).is_some_and(|found| !found.is_empty()) {
            return Err(format!("the rows file holds no {key}"));
        }
    }
    Ok(document)
}

fn head() -> &'static Object {
    members(
        DOCUMENT
            .get("recorded")
            .expect("the rows file holds recorded"),
    )
}

fn rows() -> &'static [Value] {
    items(DOCUMENT.get("rows").expect("the rows file holds rows"))
}

fn field<'a>(row: &'a Value, key: &str) -> &'a Value {
    members(row)
        .get(key)
        .unwrap_or_else(|| panic!("{} holds {key}", name(row)))
}

/// `episode` returns the fault-injection entry `fis-pause` of the inputs file's recorded evidence
/// with `steps` applied.
fn episode(steps: &Value) -> Value {
    let fis = members(evidence().get("fis").expect("the evidence holds fis"));
    let mut episode = fis
        .get("fis-pause")
        .expect("the evidence holds fis-pause")
        .clone();
    apply(&mut episode, steps);
    episode
}

fn section(steps: &Value) -> Value {
    let mut section = field(&episode(&Value::Array(Vec::new())), "episode").clone();
    apply(&mut section, steps);
    section
}

fn outcome(row: &Value) -> Result<Value, Refusal> {
    let texts = |found: Vec<Text>| Value::Array(found.into_iter().map(Value::String).collect());
    match string(field(row, "function")).to_str() {
        Some("fis_grade") => {
            let ev = match field(row, "ev") {
                Value::Null => None,
                steps => Some(episode(steps)),
            };
            fis_grade(ev.as_ref(), string(field(row, "revision"))).map(Value::Object)
        }
        Some("held_doubts") => {
            let ev = episode(field(row, "ev"));
            let section = match members(row).get("section") {
                Some(steps) => section(steps),
                None => field(&ev, "episode").clone(),
            };
            held_doubts(&section, &ev).map(texts)
        }
        Some("witnessed") => {
            witnessed(&section(field(row, "section")), items(field(row, "events"))).map(Value::Bool)
        }
        Some("lane_events") => lane_events(&section(field(row, "section"))).map(Value::Array),
        Some("failed_injection") => {
            failed_injection(&section(field(row, "section"))).map(Value::Bool)
        }
        other => panic!("{}: no function {other:?}", name(row)),
    }
}

/// `assert_row` holds the library to the row's recorded value, or to a fault where the script
/// raised; for a `KeyError` that names a text key, the fault's sentence names that key.
fn assert_row(row: &Value) {
    let found = outcome(row);
    let expected = members(field(row, "expected"));
    let named = name(row);
    match (expected.get("value"), expected.get("fault")) {
        (Some(value), None) => assert_eq!(
            found.as_ref().ok().map(json::line),
            Some(json::line(value)),
            "{named}: {found:?}"
        ),
        (None, Some(Value::String(class))) if !class.is_empty() => match &found {
            Err(refusal) => {
                assert_eq!(refusal.kind(), Kind::Fault, "{named}: {refusal}");
                if let Some(key) = expected.get("key") {
                    let held = Text::from(" holds no ");
                    let sentence = refusal.sentence();
                    assert!(
                        sentence.ends_with(&text!(held, string(key))),
                        "{named}: {sentence}"
                    );
                }
            }
            Ok(value) => panic!("{named}: passed with {value:?}, not a fault"),
        },
        _ => panic!("{named} records a value or a fault by its class's name"),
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

fn grade_of(row: &Value) -> &Text {
    string(field(value_of(row), "grade"))
}

fn value_of(row: &Value) -> &Value {
    members(field(row, "expected"))
        .get("value")
        .unwrap_or_else(|| panic!("{} records a value", name(row)))
}

fn row_named(named: &str) -> &'static Value {
    rows()
        .iter()
        .find(|row| name(row) == named)
        .unwrap_or_else(|| panic!("the rows hold {named}"))
}

#[test]
fn the_rows_name_their_recorded_inputs_and_interpreter() {
    assert_eq!(
        head().get("python"),
        Some(&Value::String(Text::from("3.9.25")))
    );
    assert!(admitted(ROWS, CONTEXT, inputs_support::ROWS).is_ok());
    let other = format!("{} ", inputs_support::ROWS);
    let refused = admitted(ROWS, CONTEXT, &other).expect_err("another inputs file's bytes");
    assert!(refused.contains("inputs_sha256"), "{refused}");
    let other = format!("{CONTEXT} ");
    let refused = admitted(ROWS, &other, inputs_support::ROWS).expect_err("another context");
    assert!(refused.contains("context_sha256"), "{refused}");
    let commit = text_of(head(), "commit").expect("the head names its commit");
    let moved = ROWS.replacen(
        &format!("\"commit\": \"{commit}\""),
        &format!("\"commit\": \"{}\"", "f".repeat(40)),
        1,
    );
    assert_ne!(moved, ROWS);
    let refused = admitted(&moved, CONTEXT, inputs_support::ROWS).expect_err("another commit");
    assert!(refused.contains("another commit"), "{refused}");
}

/// When the test changes or removes a checked member of the rows' head, `admitted` returns an
/// error naming that member.
#[test]
fn each_member_of_the_rows_head_is_checked() {
    let keys = [
        "context",
        "context_sha256",
        "inputs",
        "inputs_sha256",
        "inputs_commit",
        "commit",
        "script",
        "test",
        "context_commit",
        "python",
        "command",
        "program",
    ];
    for key in keys {
        let other = if matches!(key, "python" | "command" | "program") {
            String::new()
        } else {
            "f".repeat(40)
        };
        for removed in [false, true] {
            let mut document = DOCUMENT.clone();
            let mut head = head().clone();
            if removed {
                head.remove(key);
            } else {
                head.insert(key, Value::String(Text::from(other.as_str())));
            }
            document.insert("recorded", Value::Object(head));
            let rows = json::line(&Value::Object(document));
            let refused = admitted(&rows, CONTEXT, inputs_support::ROWS)
                .expect_err("a head with another member");
            assert!(
                refused.contains(&format!("another {key}:"))
                    || refused.contains(&format!("no {key}")),
                "{key} removed {removed}: {refused}"
            );
        }
    }
}

#[test]
fn the_rows_hold_each_function_s_recorded_count() {
    let counts = [
        ("fis_grade", 197),
        ("held_doubts", 75),
        ("witnessed", 55),
        ("lane_events", 24),
        ("failed_injection", 12),
    ];
    for (function, count) in counts {
        let found = rows()
            .iter()
            .filter(|row| string(field(row, "function")) == &Text::from(function))
            .count();
        assert_eq!(found, count, "{function}");
    }
    assert_eq!(
        counts.iter().map(|(_, count)| count).sum::<usize>(),
        rows().len()
    );
}

#[test]
fn every_row_gives_the_script_s_outcome() {
    for row in rows() {
        assert_row(row);
    }
}

/// A row and its control call one function and record different outcomes, and every row has a
/// control or is one.
#[test]
fn each_row_differs_from_its_control() {
    let mut controls = BTreeSet::new();
    for each in rows() {
        let Some(control) = members(each).get("control") else {
            continue;
        };
        let control = row_named(string(control).to_str().expect("a row name"));
        assert_eq!(
            field(each, "function"),
            field(control, "function"),
            "{}",
            name(each)
        );
        assert_ne!(
            json::line(field(each, "expected")),
            json::line(field(control, "expected")),
            "{} and its control {}",
            name(each),
            name(control)
        );
        controls.insert(name(control));
    }
    for each in rows() {
        assert!(
            members(each).get("control").is_some() || controls.contains(&name(each)),
            "{} has a control or is one",
            name(each)
        );
    }
}

#[test]
fn the_passing_episode_verifies() {
    let row = row_named("the passing episode");
    assert_eq!(field(row, "ev"), &Value::Array(Vec::new()));
    assert_row(row);
    let grade = members(value_of(row));
    assert_eq!(
        grade.get("grade"),
        Some(&Value::String(Text::from("VERIFIED")))
    );
    assert_eq!(
        grade.get("reason"),
        Some(&Value::String(Text::from("the episode reads HELD")))
    );
}

/// The case's 26 windows through the adapter: two witnessed windows verify and 24 withhold the
/// grade.
#[test]
fn a_held_episode_verifies_only_under_the_fault_window_its_lane_receipt_witnesses() {
    let found = of_case(
        "test_a_held_episode_verifies_only_under_the_fault_window_its_lane_receipt_witnesses",
    );
    assert_eq!(found.len(), 26);
    let verified = found
        .iter()
        .filter(|row| *grade_of(row) == "VERIFIED")
        .count();
    let withheld = found
        .iter()
        .filter(|row| *grade_of(row) == "UNVERIFIED")
        .count();
    assert_eq!((verified, withheld), (2, 24));
    for row in found {
        assert_row(row);
    }
}

/// `grades` returns the recorded grade of each row of `case`, in the rows' order, once each row
/// gives the script's outcome.
fn grades(case: &str) -> Vec<String> {
    of_case(case)
        .into_iter()
        .map(|row| {
            assert_row(row);
            grade_of(row).to_string()
        })
        .collect()
}

#[test]
fn each_evidence_verdict_maps_to_its_grade_on_an_episode() {
    let found = grades("test_each_evidence_verdict_maps_to_its_grade");
    let expected = [
        "UNVERIFIED",
        "STALE",
        "FAILED",
        "UNVERIFIED",
        "STALE",
        "STALE",
        "MISSING",
        "FAILED",
        "VERIFIED",
        "UNVERIFIED",
        "UNVERIFIED",
        "UNVERIFIED",
        "UNVERIFIED",
        "UNVERIFIED",
        "UNVERIFIED",
        "UNVERIFIED",
        "UNVERIFIED",
        "UNVERIFIED",
        "UNVERIFIED",
        "UNVERIFIED",
        "STALE",
        "STALE",
        "FAILED",
        "UNVERIFIED",
        "UNVERIFIED",
        "UNVERIFIED",
    ];
    assert_eq!(found, expected);
}

/// A failed injection or an invalid episode grades `MISSING` through the judge with a lane
/// receipt and without one, and through the adapter without one.
#[test]
fn a_failed_injection_grades_missing_with_and_without_a_lane() {
    for case in [
        "test_a_failed_injection_with_a_green_service_grades_missing",
        "test_a_null_lane_passes_the_inputs_check_only_for_a_failed_injection",
        "test_a_fault_injection_episode_binds_to_its_lane_receipt",
    ] {
        assert_eq!(grades(case), ["MISSING"], "{case}");
    }
    let without = of_case("test_a_null_lane_passes_the_inputs_check_only_for_a_failed_injection");
    let ev = episode(field(without[0], "ev"));
    assert_eq!(field(&ev, "lane"), &Value::Bool(false));
    let green = of_case("test_a_failed_injection_with_a_green_service_grades_missing");
    assert!(python::truthy(field(
        &episode(field(green[0], "ev")),
        "lane"
    )));
}

#[test]
fn a_disproven_episode_states_its_first_failure() {
    let found = of_case("test_each_grade_states_the_reason_its_evidence_gives");
    assert_eq!(found.len(), 1);
    assert_row(found[0]);
    let grade = members(value_of(found[0]));
    assert_eq!(
        grade.get("reason"),
        Some(&Value::String(Text::from(
            "the episode reads DISPROVEN: a takeover command was issued"
        )))
    );
}

/// Through the adapter a bound held episode verifies, another revision reads `STALE`, each of five
/// broken bindings withholds the grade, and another manifest file or action reads `STALE`.
#[test]
fn a_held_episode_bound_to_its_lane_receipt_verifies_through_the_adapter() {
    let found =
        grades("test_a_held_episode_bound_to_its_lane_receipt_verifies_through_the_adapter");
    let expected = [
        "VERIFIED",
        "STALE",
        "UNVERIFIED",
        "UNVERIFIED",
        "UNVERIFIED",
        "UNVERIFIED",
        "UNVERIFIED",
        "STALE",
        "STALE",
    ];
    assert_eq!(found, expected);
}
