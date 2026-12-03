use std::collections::BTreeSet;
use std::sync::LazyLock;

use super::*;
use crate::hit_gate::Kind;
use crate::json;
use crate::measurement_frame::edits_support::{apply, name, string};
use crate::measurement_frame::test_support::{items, members};
use crate::readiness::documents_support::{self, text_of};
use crate::readiness::inputs_support::{self, evidence};
use crate::readiness::record_support::CONTEXT;

const ROWS: &str = include_str!("fis_grade_recorded.json");

const INPUTS_FILE: &str = "inputs_recorded.json";

static DOCUMENT: LazyLock<Object> = LazyLock::new(|| {
    admitted(ROWS, CONTEXT, inputs_support::ROWS).unwrap_or_else(|why| panic!("{why}"))
});

fn head_of(document: &Object) -> Result<&Object, String> {
    match document.get("recorded") {
        Some(Value::Object(head)) => Ok(head),
        other => Err(format!(
            "the document holds an object recorded, not {other:?}"
        )),
    }
}

/// `admitted` returns the rows document when [`inputs_support::admitted`] admits it against
/// `context`, when `rows.recorded` names [`INPUTS_FILE`] with the SHA-256 of `inputs` and the
/// commit `inputs.recorded` names, when its `commit`, `script` and `test` equal those of
/// `inputs.recorded`, and when its `python`, `command` and `program` are UTF-8 texts.
fn admitted(rows: &str, context: &str, inputs: &str) -> Result<Object, String> {
    let document = inputs_support::admitted(rows, context)?;
    let head = head_of(&document)?;
    let inputs_document = documents_support::object(inputs)?;
    let inputs_head = head_of(&inputs_document)?;
    let inputs_digest = python::hexdigest(inputs.as_bytes());
    let inputs_text = |key: &str| text_of(inputs_head.get(key));
    for (key, expected) in [
        ("inputs", Some(INPUTS_FILE)),
        ("inputs_sha256", Some(inputs_digest.as_str())),
        ("inputs_commit", inputs_text("commit")),
        ("commit", inputs_text("commit")),
        ("script", inputs_text("script")),
        ("test", inputs_text("test")),
    ] {
        if expected.is_none() || text_of(head.get(key)) != expected {
            return Err(format!(
                "the rows file names another {key}: {:?}",
                head.get(key)
            ));
        }
    }
    for key in ["python", "command", "program"] {
        if text_of(head.get(key)).is_none() {
            return Err(format!("the rows file holds no {key} in UTF-8"));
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
    let recorded = written(row);
    let expected = members(&recorded);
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

/// `written` returns the row's recorded outcome in the library's writing: a row marked
/// `unassigned` holds in its reason the script's `repr` escape `\u0378` of a code point that
/// Unicode 13.0 leaves unassigned, where the library's `repr` writes the code point itself.
fn written(row: &Value) -> Value {
    let expected = field(row, "expected").clone();
    if !matches!(members(row).get("unassigned"), Some(Value::Bool(true))) {
        return expected;
    }
    let mut expected = members(&expected).clone();
    let mut grade = members(expected.get("value").expect("a marked row records a grade")).clone();
    let reason = string(grade.get("reason").expect("a grade's reason")).replace(
        &Text::from("\\u0378"),
        &Text::from_code_points([0x378]).expect("a code point"),
    );
    grade.insert("reason", Value::String(reason));
    expected.insert("value", Value::Object(grade));
    Value::Object(expected)
}

fn decided(row: &Value) -> String {
    match members(field(row, "expected")).get("value") {
        Some(Value::Object(grade)) => format!("{:?} {:?}", grade.get("grade"), grade.get("reason")),
        _ => json::line(field(row, "expected")),
    }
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
    let other = format!("{} ", inputs_support::ROWS);
    let refused = admitted(ROWS, CONTEXT, &other).expect_err("another inputs file's bytes");
    assert!(refused.contains("inputs_sha256"), "{refused}");
    let other = format!("{CONTEXT} ");
    let refused = admitted(ROWS, &other, inputs_support::ROWS).expect_err("another context");
    assert!(refused.contains("context_sha256"), "{refused}");
}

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
        let texts = matches!(key, "python" | "command" | "program");
        let other = if texts {
            Text::new()
        } else {
            Text::from("f".repeat(40).as_str())
        };
        let surrogate = Text::from_code_points([0xD800]).expect("a lone surrogate");
        let changes = if texts {
            vec![Some(other), None, Some(surrogate)]
        } else {
            vec![Some(other), None]
        };
        for change in changes {
            let mut document = DOCUMENT.clone();
            let mut head = head().clone();
            let removed = change.is_none();
            match change {
                Some(found) => head.insert(key, Value::String(found)),
                None => {
                    head.remove(key);
                }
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
        ("fis_grade", 217),
        ("held_doubts", 85),
        ("witnessed", 66),
        ("lane_events", 52),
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

/// A row and its control call one function and record different outcomes, a grade compared by its
/// grade and reason, and every row has a control or is one.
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
            decided(each),
            decided(control),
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

/// Of the case's 26 `fis_grade` rows, two grade `VERIFIED` and 24 `UNVERIFIED`. For each of its 26
/// `lane_events` rows, `lane_events` returns the recorded events from the row's lane section, and
/// they equal the `observed` events of the `fis_grade` row the row names under `graded`.
#[test]
fn a_held_episode_verifies_only_under_the_fault_window_its_lane_receipt_witnesses() {
    let case =
        "test_a_held_episode_verifies_only_under_the_fault_window_its_lane_receipt_witnesses";
    let of = |function: &str| -> Vec<&'static Value> {
        of_case(case)
            .into_iter()
            .filter(|row| string(field(row, "function")) == &Text::from(function))
            .collect()
    };
    let found = of("fis_grade");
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
    let events = of("lane_events");
    assert_eq!(events.len(), 26);
    for row in events {
        assert_row(row);
        let paired = row_named(string(field(row, "graded")).to_str().expect("a row name"));
        let ev = episode(field(paired, "ev"));
        assert_eq!(
            json::line(value_of(row)),
            json::line(field(&ev, "observed")),
            "{}",
            name(row)
        );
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

/// The three cases' `fis_grade` rows, recorded from the judge's calls with a lane receipt and
/// without one and from the adapter's call without one, each grade `MISSING`.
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

/// When the adapter calls `fis_grade`, the bound episode verifies, another revision reads
/// `STALE`, each of five broken bindings grades `UNVERIFIED`, and another manifest file or action
/// reads `STALE`.
#[test]
fn the_adapter_s_held_episode_grades_by_its_bindings() {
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

/// The script escapes U+0378, which Unicode 13.0 leaves unassigned, inside a list it writes into a
/// reason, where the library writes the code point as it is; the U+0377 control matches the
/// script's reason byte for byte.
#[test]
fn an_unassigned_code_point_in_a_reason_is_written_as_it_is() {
    let marked: Vec<_> = rows()
        .iter()
        .filter(|row| matches!(members(row).get("unassigned"), Some(Value::Bool(true))))
        .collect();
    assert_eq!(marked.len(), 1);
    let row = marked[0];
    assert_ne!(
        json::line(&written(row)),
        json::line(field(row, "expected"))
    );
    assert_row(row);
    let control = row_named(string(field(row, "control")).to_str().expect("a row name"));
    assert_eq!(
        json::line(&written(control)),
        json::line(field(control, "expected"))
    );
    assert_row(control);
}

fn parsed(text: &str) -> Value {
    json::parse(text).unwrap_or_else(|why| panic!("{text}: {why:?}"))
}

fn set(value: &mut Value, key: &str, member: Value) {
    let Value::Object(found) = value else {
        panic!("{key} is set on an object");
    };
    found.insert(key, member);
}

fn doubts_over(observed: Value) -> Result<Vec<Text>, Refusal> {
    let mut ev = episode(&Value::Array(Vec::new()));
    set(&mut ev, "observed", observed);
    held_doubts(field(&ev, "episode"), &ev)
}

#[test]
fn the_faults_of_observed_and_of_a_section_name_what_they_read() {
    let event = Text::from("an observed event is no object");
    for observed in [r#""t""#, r#"{"k": 1}"#, r#"["t"]"#] {
        let refusal = doubts_over(parsed(observed)).expect_err(observed);
        assert_eq!(refusal.kind(), Kind::Fault, "{observed}");
        assert_eq!(refusal.sentence(), &event, "{observed}");
    }
    let list = Text::from("the evidence's observed events are no list");
    for observed in ["5", "true", "null"] {
        let refusal = doubts_over(parsed(observed)).expect_err(observed);
        assert_eq!(refusal.sentence(), &list, "{observed}");
    }
    let unwitnessed =
        Text::from("names a fault window its lane receipt's observed events do not witness");
    for observed in [r#""""#, "{}"] {
        assert_eq!(
            doubts_over(parsed(observed)).expect(observed),
            std::slice::from_ref(&unwitnessed),
            "{observed}"
        );
    }
    let lane = lane_events(&Value::Null).expect_err("a lane section of null");
    assert_eq!(
        lane.sentence(),
        &Text::from("the lane receipt's section is no object")
    );
    let section = Text::from("the episode's section is no object");
    let ev = episode(&Value::Array(Vec::new()));
    let mut no_section = ev.clone();
    set(&mut no_section, "episode", Value::Null);
    for refusal in [
        failed_injection(&Value::Null).expect_err("failed_injection"),
        witnessed(&Value::Null, &[]).expect_err("witnessed"),
        held_doubts(&Value::Null, &ev).expect_err("held_doubts"),
        fis_grade(Some(&no_section), &Text::from("c".repeat(40).as_str())).expect_err("fis_grade"),
    ] {
        assert_eq!(refusal.sentence(), &section);
    }
}

fn nested(levels: usize, leaf: &str) -> Value {
    parsed(&format!(
        "{}{leaf}{}",
        "[".repeat(levels),
        "]".repeat(levels)
    ))
}

/// The evidence takes one level and its section a second, so a section member of
/// `MAX_DEPTH - 2` nested arrays stands at [`json::MAX_DEPTH`], the reader's bound.
#[test]
fn values_nested_at_the_reader_s_bound_are_compared_and_written() {
    let outcome = std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(|| {
            let levels = json::MAX_DEPTH - 2;
            let mut ev = episode(&Value::Array(Vec::new()));
            let held = |ev: &Value, inner: &str| {
                let mut ev = ev.clone();
                set(&mut ev, "profile_sha256", nested(levels, r#""a""#));
                let Value::Object(found) = &mut ev else {
                    panic!("the evidence is an object");
                };
                let section = found
                    .get_mut("episode")
                    .expect("the evidence holds episode");
                set(section, "profile_sha256", nested(levels, inner));
                ev
            };
            let equal = held(&ev, r#""a""#);
            assert!(json::parse(&json::dump(&equal)).is_ok());
            let mut past = equal.clone();
            let Value::Object(found) = &mut past else {
                panic!("the evidence is an object");
            };
            let section = found
                .get_mut("episode")
                .expect("the evidence holds episode");
            set(section, "profile_sha256", nested(levels + 1, r#""a""#));
            assert!(json::parse(&json::dump(&past)).is_err());
            let other = held(&ev, r#""b""#);
            let doubts = (
                held_doubts(field(&equal, "episode"), &equal).expect("equal digests"),
                held_doubts(field(&other, "episode"), &other).expect("other digests"),
            );
            let Value::Object(found) = &mut ev else {
                panic!("the evidence is an object");
            };
            let section = found
                .get_mut("episode")
                .expect("the evidence holds episode");
            set(section, "verdict", Value::String(Text::from("DISPROVEN")));
            set(section, "first_failure", nested(levels, ""));
            let grade = fis_grade(Some(&ev), &Text::from("c".repeat(40).as_str()))
                .expect("a disproven episode");
            (doubts, grade)
        })
        .expect("the thread starts")
        .join()
        .expect("the grade returns");
    let ((equal, other), grade) = outcome;
    assert_eq!(equal, Vec::<Text>::new());
    assert_eq!(
        other,
        [Text::from(
            "names no digest of the pinned fault-injection profile"
        )]
    );
    let levels = json::MAX_DEPTH - 2;
    let reason = format!(
        "the episode reads DISPROVEN: {}{}",
        "[".repeat(levels),
        "]".repeat(levels)
    );
    assert_eq!(
        grade.get("grade"),
        Some(&Value::String(Text::from("FAILED")))
    );
    assert_eq!(
        grade.get("reason"),
        Some(&Value::String(Text::from(reason.as_str())))
    );
}
