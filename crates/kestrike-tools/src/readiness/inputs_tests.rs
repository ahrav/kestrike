use super::*;
use crate::hit_gate::Kind;
use crate::json;
use crate::measurement_frame::edits_support::{name, string};
use crate::measurement_frame::test_support::{items, members};
use crate::readiness::inputs_support::{accepted, arranged, evidence, head, rows, vocabulary};

fn row(named: &str) -> &'static Value {
    rows()
        .iter()
        .find(|row| name(row) == named)
        .unwrap_or_else(|| panic!("the rows hold {named}"))
}

fn of_case(case: &str) -> Vec<&'static Value> {
    let found: Vec<_> = rows()
        .iter()
        .filter(
            |row| matches!(members(row).get("case"), Some(Value::String(named)) if *named == case),
        )
        .collect();
    assert!(!found.is_empty(), "the rows hold the case {case}");
    found
}

fn field<'a>(row: &'a Value, key: &str) -> &'a Value {
    members(row)
        .get(key)
        .unwrap_or_else(|| panic!("{} holds {key}", name(row)))
}

fn arguments(row: &Value) -> &[Value] {
    items(field(row, "arguments"))
}

fn optional(value: &Value) -> Option<&Value> {
    (!matches!(value, Value::Null)).then_some(value)
}

fn object_or_null(found: Option<Object>) -> Value {
    found.map_or(Value::Null, Value::Object)
}

/// `outcome` returns the library's successful result as a `Value` (`Value::Null` for
/// `check_inputs`) and propagates any `Refusal` unchanged.
fn outcome(row: &Value) -> Result<Value, Refusal> {
    let argument = |at: usize| &arguments(row)[at];
    match string(field(row, "function")).to_str() {
        Some("check_inputs") => {
            let (inputs, record, ctx, ids) = arranged(row);
            check_inputs(&inputs, &record, &ctx, &ids).map(|()| Value::Null)
        }
        Some("graded") => Ok(Value::Object(graded(
            string(argument(0)).to_str().expect("a grade"),
            string(argument(1)).clone(),
            argument(2).clone(),
        ))),
        Some("unusable") => {
            unusable(optional(argument(0)), string(argument(1)).clone()).map(object_or_null)
        }
        Some("bound") => {
            bound(argument(0), string(argument(1)), optional(argument(2))).map(object_or_null)
        }
        Some("acceptance_stop") => {
            acceptance_stop(accepted(row).as_ref(), string(argument(0))).map(object_or_null)
        }
        Some("acceptance_cell") => acceptance_cell(
            accepted(row).as_ref(),
            string(argument(0)),
            string(argument(1)),
            string(argument(2)),
            string(argument(3)),
        )
        .map(Value::Object),
        Some("dated_source") => dated_source(argument(0)).map(Value::Bool),
        Some("worst") => {
            let grades: Vec<Text> = items(argument(0)).iter().map(string).cloned().collect();
            worst(&grades).map(Value::String)
        }
        other => panic!("{}: no function {other:?}", name(row)),
    }
}

/// The sentence the library gives for a refused row: the row's `library` sentence where the
/// script's sentence writes a set in an order of its own, else the script's sentence.
fn expected_sentence(row: &Value) -> Option<&Text> {
    let expected = members(field(row, "expected"));
    expected.get("refusal")?;
    Some(string(
        members(row)
            .get("library")
            .or_else(|| expected.get("refusal"))
            .expect("a refused row records its sentence"),
    ))
}

/// The expected value as the library writes it: a row marked `unassigned` holds the script's
/// `repr` escape `\u0378` of a code point that Unicode 13.0 leaves unassigned, where the library's
/// `repr` writes the code point itself.
fn as_written(row: &Value, expected: &Value) -> Value {
    if !matches!(members(row).get("unassigned"), Some(Value::Bool(true))) {
        return expected.clone();
    }
    match expected {
        Value::String(text) => Value::String(text.replace(
            &Text::from("\\u0378"),
            &Text::from_code_points([0x378]).expect("a code point"),
        )),
        Value::Array(items) => {
            Value::Array(items.iter().map(|item| as_written(row, item)).collect())
        }
        Value::Object(object) => {
            let mut written = Object::new();
            for (key, member) in object.iter() {
                written.insert(key.clone(), as_written(row, member));
            }
            Value::Object(written)
        }
        other => other.clone(),
    }
}

fn assert_row(row: &Value) {
    let found = outcome(row);
    let expected = members(field(row, "expected"));
    let named = name(row);
    let sentence = expected_sentence(row).map(|sentence| {
        match as_written(row, &Value::String(sentence.clone())) {
            Value::String(sentence) => sentence,
            _ => unreachable!("as_written keeps a text a text"),
        }
    });
    match (expected.get("value"), sentence, expected.get("fault")) {
        (Some(value), None, None) => {
            assert_eq!(
                found.as_ref().ok(),
                Some(&as_written(row, value)),
                "{named}: {found:?}"
            )
        }
        (None, Some(sentence), None) => match &found {
            Err(refusal) => {
                assert_eq!(refusal.kind(), Kind::Refused, "{named}: {refusal}");
                assert_eq!(refusal.sentence(), &sentence, "{named}");
            }
            Ok(value) => panic!("{named}: passed with {value:?}, not {sentence}"),
        },
        (None, None, Some(_)) => match &found {
            Err(refusal) => assert_eq!(refusal.kind(), Kind::Fault, "{named}: {refusal}"),
            Ok(value) => panic!("{named}: passed with {value:?}, not a fault"),
        },
        _ => panic!("{named} records one outcome"),
    }
}

fn assert_case(case: &str, count: usize) {
    let found = of_case(case);
    assert_eq!(found.len(), count, "{case}");
    for row in found {
        assert_row(row);
    }
}

#[test]
fn the_rows_name_their_interpreter() {
    assert_eq!(
        head().get("python"),
        Some(&Value::String(Text::from("3.9.25")))
    );
}

#[test]
fn the_rows_file_names_another_context_as_refused() {
    use crate::readiness::inputs_support::{ROWS, admitted};
    use crate::readiness::record_support::CONTEXT;
    assert!(admitted(ROWS, CONTEXT).is_ok());
    let other = format!("{CONTEXT} ");
    let refused = admitted(ROWS, &other).expect_err("another context's bytes");
    assert!(refused.contains("context_sha256"), "{refused}");
    let commit = format!("\"context_commit\": \"{}\"", "f".repeat(40));
    let named = ROWS.replacen(
        "\"context_commit\": \"fb5eb21674ef48188a8ad726825696081420d71c\"",
        &commit,
        1,
    );
    assert_ne!(named, ROWS);
    let refused = admitted(&named, CONTEXT).expect_err("another context commit");
    assert!(refused.contains("context_commit"), "{refused}");
}

#[test]
fn the_rows_hold_each_function_s_recorded_count() {
    let counts = [
        ("check_inputs", 260),
        ("graded", 2),
        ("unusable", 21),
        ("bound", 28),
        ("acceptance_stop", 7),
        ("acceptance_cell", 61),
        ("dated_source", 20),
        ("worst", 8),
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

/// The script escapes U+0378, which Unicode 13.0 leaves unassigned, where the library writes it as
/// it is; each such row's U+0377 control matches the script's sentence byte for byte.
#[test]
fn an_unassigned_code_point_is_written_as_it_is() {
    let marked: Vec<_> = rows()
        .iter()
        .filter(|row| matches!(members(row).get("unassigned"), Some(Value::Bool(true))))
        .collect();
    assert_eq!(marked.len(), 3);
    for row in marked {
        let expected = field(row, "expected");
        assert_ne!(&as_written(row, expected), expected, "{}", name(row));
        assert_row(row);
        let control = row_named(string(field(row, "control")));
        assert!(!matches!(
            members(control).get("unassigned"),
            Some(Value::Bool(true))
        ));
        assert_row(control);
    }
}

fn row_named(named: &Text) -> &'static Value {
    row(named.to_str().expect("a row name"))
}

#[test]
fn every_row_gives_the_script_s_outcome() {
    for row in rows() {
        assert_row(row);
    }
}

/// Each row with a control records another outcome than its control, and every row has a control
/// or is one.
#[test]
fn each_row_differs_from_its_control() {
    let mut controls = BTreeSet::new();
    for each in rows() {
        let Some(control) = members(each).get("control") else {
            continue;
        };
        let control = row(string(control).to_str().expect("a row name"));
        assert_ne!(
            field(each, "expected"),
            field(control, "expected"),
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
fn an_inputs_file_off_its_shape_is_refused() {
    assert_case("an_inputs_file_off_its_shape_is_refused", 43);
    for row in of_case("an_inputs_file_off_its_shape_is_refused") {
        assert!(
            expected_sentence(row).is_some_and(
                |sentence| sentence.starts_with(&Text::from("malformed inputs file: "))
            ),
            "{}",
            name(row)
        );
    }
}

#[test]
fn an_inputs_file_may_name_every_input_every_profile_and_lanes_that_differ_in_job_or_module() {
    assert_case(
        "an_inputs_file_may_name_every_input_every_profile_and_lanes_that_differ_in_job_or_module",
        1,
    );
    let (inputs, _, ctx, _) = arranged(row(
        "every input, every profile and lanes that differ in job or module",
    ));
    let inputs = members(&inputs);
    assert_eq!(inputs.len(), INPUT_KEYS.len());
    let profiles = members(members(&ctx.fis).get("profiles").expect("profiles"));
    assert!(profiles.len() > 1);
    assert_eq!(
        members(inputs.get("fis").expect("fis")).len(),
        profiles.len()
    );
}

#[test]
fn a_refused_receipt_grades_unverified_and_a_malformed_inputs_file_is_refused() {
    assert_case(
        "a_refused_receipt_grades_unverified_and_a_malformed_inputs_file_is_refused",
        2,
    );
}

#[test]
fn a_reviewer_cannot_grade_not_applicable() {
    assert_case("a_reviewer_cannot_grade_not_applicable", 1);
}

#[test]
fn the_gd2_entry_names_its_seal_and_evidence_and_no_other_entry_does() {
    assert_case(
        "the_gd2_entry_names_its_seal_and_evidence_and_no_other_entry_does",
        6,
    );
}

#[test]
fn a_null_lane_passes_the_inputs_check_only_for_a_failed_injection() {
    assert_case(
        "a_null_lane_passes_the_inputs_check_only_for_a_failed_injection",
        1,
    );
}

#[test]
fn a_runbook_edited_after_verification_grades_its_item_stale() {
    assert_case(
        "a_runbook_edited_after_verification_grades_its_item_stale",
        4,
    );
    assert_row(row("the rehearsed runbook named"));
}

const SENTENCES: [&str; 10] = [
    "keys within ",
    "no 40-hex revision",
    "date is no YYYY-MM-DD",
    "acceptance and hit_gate name files",
    "lanes are no distinct ",
    "fis maps ",
    "gamedays are no distinct ",
    "runbooks map ",
    "reviews are no distinct ",
    "exceptions are no list ",
];

#[test]
fn each_sentence_of_check_inputs_fires_alone_beside_a_passing_control() {
    let passes = Value::Null;
    for opening in SENTENCES {
        let opening = Text::from(format!("malformed inputs file: {opening}"));
        let alone = rows().iter().find(|each| {
            expected_sentence(each).is_some_and(|sentence| sentence.starts_with(&opening))
                && members(each).get("control").is_some_and(|control| {
                    members(field(
                        row(string(control).to_str().expect("a name")),
                        "expected",
                    ))
                    .get("value")
                        == Some(&passes)
                })
        });
        let alone = alone
            .unwrap_or_else(|| panic!("a row refuses with {opening} beside a passing control"));
        assert_row(alone);
        assert_row(row(string(field(alone, "control"))
            .to_str()
            .expect("a name")));
    }
}

#[test]
fn each_of_the_ten_keys_is_read_absent_null_and_of_another_kind() {
    for key in INPUT_KEYS {
        for form in ["absent", "null", "of another kind"] {
            assert_row(row(&format!("{key} {form}")));
        }
    }
}

/// The library lists the keys of `INPUT_KEYS` in code point order where the script writes the set
/// in an order of its own: both sentences hold the same keys.
#[test]
fn the_keys_sentence_lists_the_keys_in_code_point_order() {
    let mut listed = 0;
    for each in rows() {
        let Some(library) = members(each).get("library") else {
            continue;
        };
        let script = string(
            members(field(each, "expected"))
                .get("refusal")
                .expect("a refusal"),
        );
        let keys = |sentence: &Text| {
            let sentence = sentence.to_str().expect("a sentence").to_owned();
            let set = sentence
                .strip_prefix("malformed inputs file: keys within {")
                .and_then(|set| set.strip_suffix('}'))
                .expect("a set of keys")
                .to_owned();
            set.split(", ").map(str::to_owned).collect::<Vec<_>>()
        };
        let (mut script_keys, library_keys) = (keys(script), keys(string(library)));
        let named: Vec<_> = INPUT_KEYS
            .iter()
            .map(|key| Text::from(*key).repr())
            .collect();
        assert_eq!(library_keys, named, "{}", name(each));
        script_keys.sort();
        assert_eq!(script_keys, named, "{}", name(each));
        listed += 1;
    }
    assert!(listed >= 10, "{listed} rows write the keys");
    assert!(INPUT_KEYS.is_sorted());
}

#[test]
fn null_evidence_reads_as_absent_evidence() {
    let absent = Text::from("absent");
    assert_eq!(
        unusable(Some(&Value::Null), absent.clone()),
        unusable(None, absent)
    );
    let revision = Text::from("c".repeat(40));
    assert_eq!(
        acceptance_stop(Some(&Value::Null), &revision),
        acceptance_stop(None, &revision)
    );
    assert!(matches!(acceptance_stop(None, &revision), Ok(Some(_))));
}

/// The test requires `trace-replay` in `acceptance.unrun` for the recorded context only, and each
/// member whose passing steps are not empty differs from the recorded context while the others
/// equal it.
#[test]
fn the_passing_context_holds_every_passing_step() {
    use crate::hit_gate::test_support::top;
    use crate::readiness::inputs_support::{passing_context, passing_steps};
    use crate::readiness::record_support::context;
    let (passing, recorded) = (passing_context(), context(top()));
    let unrun = |ctx: &Context| {
        members(members(&ctx.acceptance).get("unrun").expect("unrun"))
            .get("trace-replay")
            .is_some()
    };
    assert!(!unrun(&passing));
    assert!(unrun(&recorded));
    let steps = passing_steps();
    assert_eq!(steps.len(), 6);
    for (name, steps) in steps.iter() {
        let stepped = !items(steps).is_empty();
        let same = match name.to_str().expect("a member name") {
            "files" => passing.files == recorded.files,
            "acceptance" => passing.acceptance == recorded.acceptance,
            "acceptance_cited" => {
                passing.acceptance_cited.sources == recorded.acceptance_cited.sources
                    && passing.acceptance_cited.ids == recorded.acceptance_cited.ids
            }
            "catalog" => passing.catalog == recorded.catalog,
            "fis" => passing.fis == recorded.fis,
            "gamedays" => passing.gamedays == recorded.gamedays,
            other => panic!("no member {other}"),
        };
        assert_eq!(same, !stepped, "{name}");
    }
}

#[test]
fn the_passing_index_holds_the_recorded_runbook_ids() {
    let (_, _, ctx, ids) = arranged(row("the passing inputs"));
    let (_, index) = ctx
        .files
        .iter()
        .find(|(key, _)| *key == "runbooks_sha256")
        .expect("the runbook index's pin");
    let index = json::parse_unique(
        std::str::from_utf8(index.as_deref().expect("an index")).expect("UTF-8"),
    )
    .expect("the index is JSON");
    let held: BTreeSet<Text> = items(members(&index).get("entries").expect("entries"))
        .iter()
        .map(|entry| string(members(entry).get("id").expect("an id")).clone())
        .collect();
    assert_eq!(held, ids);
}

#[test]
fn the_evidence_holds_each_lane_of_the_passing_inputs_in_order() {
    let (inputs, ..) = arranged(row("the passing inputs"));
    let lanes = items(evidence().get("lanes").expect("lanes"));
    let named = items(members(&inputs).get("lanes").expect("lanes"));
    assert_eq!(lanes.len(), named.len());
    for (lane, input) in lanes.iter().zip(named) {
        for key in ["job", "module"] {
            assert_eq!(members(lane).get(key), members(input).get(key));
        }
    }
}

fn texts(value: &Value) -> Vec<&str> {
    items(value)
        .iter()
        .map(|item| string(item).to_str().expect("a text"))
        .collect()
}

fn pairs(value: &Value) -> Vec<(&str, &str)> {
    members(value)
        .iter()
        .map(|(key, grade)| {
            (
                key.to_str().expect("a key"),
                string(grade).to_str().expect("a grade"),
            )
        })
        .collect()
}

#[test]
fn the_vocabulary_holds_the_script_s_values() {
    let held = |name: &str| {
        vocabulary()
            .get(name)
            .unwrap_or_else(|| panic!("the vocabulary holds {name}"))
    };
    assert_eq!(texts(held("INPUT_KEYS")), INPUT_KEYS);
    assert_eq!(texts(held("GAMEDAY_INPUT_KEYS")), GAMEDAY_INPUT_KEYS);
    assert_eq!(texts(held("RERUN_KEYS")), RERUN_KEYS);
    assert_eq!(texts(held("GRADES")), GRADES);
    assert_eq!(texts(held("REVIEW_GRADES")), REVIEW_GRADES);
    assert_eq!(texts(held("ORDER")), ORDER);
    assert_eq!(texts(held("RESOLVED")), RESOLVED);
    assert_eq!(pairs(held("CELL_GRADES")), CELL_GRADES);
    assert_eq!(pairs(held("HIT_GRADES")), HIT_GRADES);
    assert_eq!(texts(held("REVIEW_KEYS")), REVIEW_KEYS);
    assert_eq!(texts(held("EXCEPTION_KEYS")), EXCEPTION_KEYS);
    assert_eq!(texts(held("DATED")), DATED);
    assert_eq!(texts(held("FIS_DOUBTS")), FIS_DOUBTS);
    assert_eq!(string(held("PRESERVATION")), &PRESERVATION);
    assert_eq!(string(held("REAL_PATH")), &REAL_PATH);
    assert_eq!(string(held("RERUN")), &crate::gameday::PACKAGE);
    let verdicts: Vec<(bool, &str, &str)> = items(held("VERDICT_GRADES"))
        .iter()
        .map(|entry| {
            let entry = items(entry);
            let Value::Bool(causal) = entry[0] else {
                panic!("a causal flag");
            };
            (
                causal,
                string(&entry[1]).to_str().expect("a verdict"),
                string(&entry[2]).to_str().expect("a grade"),
            )
        })
        .collect();
    assert_eq!(verdicts, VERDICT_GRADES);
}
