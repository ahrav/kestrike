use std::borrow::Cow;
use std::collections::BTreeMap;

use super::*;
use crate::hit_gate::Kind;
use crate::json;
use crate::measurement_frame::edits_support::{apply, name, string};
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
            check_inputs(&inputs, &record, &ctx, &ids, &ids).map(|()| Value::Null)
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

/// `as_written` returns the row's recorded outcome in the library's writing: a row marked
/// `unassigned` holds, in its refusal's sentence or its grade's reason, the script's `repr` escape
/// `\u0378` of a code point that Unicode 13.0 leaves unassigned, where the library's `repr` writes
/// the code point itself.
fn as_written(row: &Value) -> Cow<'_, Value> {
    let expected = field(row, "expected");
    if !unassigned(row) {
        return Cow::Borrowed(expected);
    }
    let mut outcome = members(expected).clone();
    match (outcome.get("refusal"), outcome.get("value")) {
        (Some(sentence), None) => {
            let sentence = written(string(sentence));
            outcome.insert("refusal", Value::String(sentence));
        }
        (None, Some(grade)) => {
            let mut grade = members(grade).clone();
            let reason = written(string(grade.get("reason").expect("a grade's reason")));
            grade.insert("reason", Value::String(reason));
            outcome.insert("value", Value::Object(grade));
        }
        _ => panic!("{}: a marked row records a sentence or a grade", name(row)),
    }
    Cow::Owned(Value::Object(outcome))
}

fn unassigned(row: &Value) -> bool {
    matches!(members(row).get("unassigned"), Some(Value::Bool(true)))
}

/// `written` reads each `repr` escape `\u0378` of `escaped` as the code point U+0378. A backslash
/// that escapes a backslash consumes the code point behind it, so the escaped text `\\u0378`
/// stays as it is.
fn written(escaped: &Text) -> Text {
    let escape: Vec<u32> = "u0378".chars().map(u32::from).collect();
    let codes: Vec<u32> = escaped.code_points().collect();
    let mut kept = Vec::with_capacity(codes.len());
    let mut at = 0;
    while at < codes.len() {
        if codes[at] == u32::from('\\') {
            if codes[at + 1..].starts_with(&escape) {
                kept.push(0x378);
                at += 1 + escape.len();
                continue;
            }
            kept.extend(codes.get(at..at + 2).unwrap_or(&codes[at..]));
            at += 2;
            continue;
        }
        kept.push(codes[at]);
        at += 1;
    }
    Text::from_code_points(kept).expect("the code points of a text")
}

fn assert_row(row: &Value) {
    let found = outcome(row);
    let written = as_written(row);
    let expected = members(&written);
    let named = name(row);
    let sentence = members(row)
        .get("library")
        .or_else(|| expected.get("refusal"));
    match (expected.get("value"), sentence, expected.get("fault")) {
        (Some(value), None, None) => {
            assert_eq!(
                found.as_ref().ok().map(json::line),
                Some(json::line(value)),
                "{named}: {found:?}"
            );
            if let (Ok(Value::Object(found)), Value::Object(value)) = (&found, value)
                && let Some(Value::String(reason)) = value.get("reason")
            {
                assert_eq!(
                    found.get("reason"),
                    Some(&Value::String(reason.clone())),
                    "{named}: the reason's code points"
                );
            }
        }
        (None, Some(sentence), None) => match &found {
            Err(refusal) => {
                assert_eq!(refusal.kind(), Kind::Refused, "{named}: {refusal}");
                assert_eq!(refusal.sentence(), string(sentence), "{named}");
            }
            Ok(value) => panic!("{named}: passed with {value:?}, not {sentence:?}"),
        },
        (None, None, Some(Value::String(class))) if !class.is_empty() => match &found {
            Err(refusal) => assert_eq!(refusal.kind(), Kind::Fault, "{named}: {refusal}"),
            Ok(value) => panic!("{named}: passed with {value:?}, not a fault"),
        },
        _ => panic!("{named} records one outcome, a fault by its class's name"),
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
    let dropped = ROWS.replacen(
        "\"context_commit\": \"fb5eb21674ef48188a8ad726825696081420d71c\", ",
        "",
        1,
    );
    assert_ne!(dropped, ROWS);
    let refused = admitted(&dropped, CONTEXT).expect_err("no context commit");
    assert!(refused.contains("context_commit"), "{refused}");
    let blob = string(head().get("test").expect("the head names its test blob"));
    let held = format!("\"test\": \"{}\"", blob.to_str().expect("a blob name"));
    let other = ROWS.replacen(&held, "\"test\": \"not a blob\"", 1);
    assert_ne!(other, ROWS);
    let refused = admitted(&other, CONTEXT).expect_err("a test blob of another form");
    assert!(refused.contains("no test"), "{refused}");
}

#[test]
fn the_rows_hold_each_function_s_recorded_count() {
    let counts = [
        ("check_inputs", 267),
        ("graded", 2),
        ("unusable", 22),
        ("bound", 32),
        ("acceptance_stop", 8),
        ("acceptance_cell", 67),
        ("dated_source", 20),
        ("worst", 8),
    ];
    assert_counts(rows(), &counts);
}

/// `assert_counts` holds each function to its count of `rows`, and the counts to the rows whole.
fn assert_counts(rows: &[Value], counts: &[(&str, usize)]) {
    for (function, count) in counts {
        let found = rows
            .iter()
            .filter(|row| string(field(row, "function")) == &Text::from(*function))
            .count();
        assert_eq!(found, *count, "{function}");
    }
    assert_eq!(
        counts.iter().map(|(_, count)| count).sum::<usize>(),
        rows.len()
    );
}

/// The script escapes U+0378, which Unicode 13.0 leaves unassigned, where the library writes it as
/// it is; each such row's U+0377 control matches the script's sentence byte for byte.
#[test]
fn an_unassigned_code_point_is_written_as_it_is() {
    let marked: Vec<_> = rows().iter().filter(|row| unassigned(row)).collect();
    assert_eq!(marked.len(), 5);
    for row in marked {
        let expected = field(row, "expected");
        assert_ne!(
            json::line(&as_written(row)),
            json::line(expected),
            "{}",
            name(row)
        );
        assert_row(row);
        let control = row_named(string(field(row, "control")));
        assert!(!unassigned(control));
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

const BOUNDARY: &str = include_str!("inputs_boundary_recorded.json");

/// `boundary_document` admits `text` as a rows file recorded over the passing arrangement of
/// `inputs_recorded.json` and returns its document. The head names that file with the SHA-256 of
/// its bytes and holds its commit, script, self-test, context and interpreter. Each row's name
/// stands once across both files. Each row holds the steps of its function, and its control is a
/// row of either file with another outcome. A `library` or `unassigned` field causes admission to
/// fail regardless of its value. The error names the first check that fails.
fn boundary_document(text: &str) -> Result<Object, String> {
    use crate::readiness::inputs_support::{ROWS, admitted};
    use crate::readiness::record_support::CONTEXT;
    use crate::readiness::verdict_support;
    admitted(text, CONTEXT)?;
    let document = verdict_support::admitted(text, ROWS, CONTEXT)?;
    let boundary = items(document.get("rows").ok_or("the boundary file holds rows")?);
    let mut named = BTreeMap::new();
    for each in boundary.iter().chain(rows()) {
        if named.insert(string(field(each, "name")), each).is_some() {
            return Err(format!("{} stands twice", name(each)));
        }
    }
    for each in boundary {
        let row = members(each);
        if row.get("library").is_some() || row.get("unassigned").is_some() {
            return Err(format!("{} holds a mark", name(each)));
        }
        let stepped = match string(field(each, "function")).to_str() {
            Some("check_inputs") => matches!(row.get("inputs"), Some(Value::Array(_))),
            Some("acceptance_cell") => {
                row.get("accepted").is_some()
                    && matches!(row.get("arguments"), Some(Value::Array(found)) if found.len() == 4)
            }
            _ => false,
        };
        if !stepped {
            return Err(format!("{} holds no steps of its function", name(each)));
        }
        let control = match row.get("control") {
            Some(Value::String(control)) => named.get(control),
            _ => None,
        };
        let Some(control) = control else {
            return Err(format!("{} names no row as its control", name(each)));
        };
        if json::line(field(each, "expected")) == json::line(field(control, "expected")) {
            return Err(format!(
                "{} and its control {} record one outcome",
                name(each),
                name(control)
            ));
        }
    }
    drop(named);
    Ok(document)
}

/// `boundary_document` rejects a copy of the file whose first row carries a mark, holds its steps
/// under another key, names a control that no row has, reuses a row name from
/// `inputs_recorded.json`, or records its control's outcome.
#[test]
fn every_boundary_row_gives_the_script_s_outcome() {
    let document = boundary_document(BOUNDARY).unwrap_or_else(|why| panic!("{why}"));
    let boundary = items(document.get("rows").expect("the boundary rows"));
    assert_counts(boundary, &[("check_inputs", 134), ("acceptance_cell", 25)]);
    for each in boundary {
        assert_row(each);
    }
    let first = "{\"name\": \"member: ids 1 and the text 1, items 1.0 and the text 1\", ";
    let function = "\"function\": \"check_inputs\", ";
    let control = "\"control\": \"member: id 1, items 1.0 and the text 1\", ";
    let steps = format!("{function}{control}\"inputs\": ");
    let copies = [
        (
            function,
            format!("{function}\"library\": \"x\", "),
            "holds a mark",
        ),
        (
            function,
            format!("{function}\"unassigned\": false, "),
            "holds a mark",
        ),
        (
            &*steps,
            format!("{function}{control}\"steps\": "),
            "holds no steps",
        ),
        (
            control,
            "\"control\": \"no row\", ".to_owned(),
            "names no row",
        ),
        (
            first,
            "{\"name\": \"the passing inputs\", ".to_owned(),
            "stands twice",
        ),
    ];
    for (from, changed, said) in copies {
        let copy = BOUNDARY.replacen(from, &changed, 1);
        assert_ne!(copy, BOUNDARY, "{said}");
        let found = boundary_document(&copy).expect_err(said);
        assert!(found.contains(said), "{found}");
    }
    let twin = boundary
        .iter()
        .find(|each| name(each) == "member: id 1, items 1.0 and the text 1")
        .expect("the first row's control");
    let admitted = "\"expected\": {\"value\": null}}";
    let refused = format!("\"expected\": {}}}", json::line(field(twin, "expected")));
    let copy = BOUNDARY.replacen(admitted, &refused, 1);
    assert!(BOUNDARY.find(first) < BOUNDARY.find(admitted));
    let found = boundary_document(&copy).expect_err("one outcome");
    assert!(found.contains("record one outcome"), "{found}");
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
        let control = row_named(string(control));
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
                    members(field(row_named(string(control)), "expected")).get("value")
                        == Some(&passes)
                })
        });
        let alone = alone
            .unwrap_or_else(|| panic!("a row refuses with {opening} beside a passing control"));
        assert_row(alone);
        assert_row(row_named(string(field(alone, "control"))));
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

/// The test requires `trace-replay` in `acceptance.unrun` for the recorded context only; each
/// member whose passing steps are not empty differs from the recorded context while the others
/// equal it; each member's `json.dumps` text has the SHA-256 the recorder took of the script's
/// passing context; and `passing_context` keeps its `root` argument in `passing.root`.
#[test]
fn the_passing_context_holds_every_passing_step() {
    use crate::hit_gate::test_support::top;
    use crate::readiness::inputs_support::{passing_context, passing_digests, passing_steps};
    use crate::readiness::record_support::context;
    let root = top().join("crates");
    let (passing, recorded) = (passing_context(&root), context(top()));
    assert_eq!(passing.root, root);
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
    let digests = passing_digests();
    let shown = shown(&passing);
    assert_eq!(digests.len(), shown.len());
    for (name, member) in shown.iter() {
        assert_eq!(
            digests.get_text(name),
            Some(&Value::String(Text::from(python::hexdigest(
                json::line(member).as_bytes()
            )))),
            "{name}"
        );
    }
}

/// `shown` returns the six members of `ctx` in the recorder's representation: each pinned file as
/// its text or null, and the cited index's two sets as arrays in code point order.
fn shown(ctx: &Context) -> Object {
    let listed =
        |texts: &BTreeSet<Text>| Value::Array(texts.iter().cloned().map(Value::String).collect());
    let mut files = Object::new();
    for (key, data) in &ctx.files {
        let data = data.as_ref().map_or(Value::Null, |data| {
            Value::String(Text::from(
                String::from_utf8(data.clone()).expect("a pinned file is UTF-8"),
            ))
        });
        files.insert(*key, data);
    }
    let mut cited = Object::new();
    cited.insert("sources", listed(&ctx.acceptance_cited.sources));
    cited.insert("cited", listed(&ctx.acceptance_cited.ids));
    let mut shown = Object::new();
    shown.insert("files", Value::Object(files));
    shown.insert("acceptance", ctx.acceptance.clone());
    shown.insert("acceptance_cited", Value::Object(cited));
    shown.insert("catalog", Value::Object(ctx.catalog.clone()));
    shown.insert("fis", ctx.fis.clone());
    shown.insert("gamedays", ctx.gamedays.clone().unwrap_or(Value::Null));
    shown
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

const DAY: &str = ", where it takes a day as YYYY-MM-DD";

const GRADE: &str = ", where it takes one of VERIFIED, FAILED, STALE, MISSING and UNVERIFIED";

/// Each row: the edits that `apply` makes to the passing inputs, and the place `misplaced` names.
const PLACES: [(&str, &str); 32] = [
    (
        r#"[["drop", ["revision"]]]"#,
        "the key 'revision' is absent",
    ),
    (
        r#"[["set", ["notes"], "x"]]"#,
        "the key 'notes' is none of them",
    ),
    (
        r#"[["set", [], [1]]]"#,
        "the top level holds a list, where it takes an object",
    ),
    (
        r#"[["set", ["revision"], "CCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCC"]]"#,
        "revision holds 'CCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCC', where it takes 40 digits of \
         0-9 and a-f",
    ),
    (
        r#"[["set", ["date"], "18-12-2026"]]"#,
        "date holds '18-12-2026', where it takes a day as YYYY-MM-DD",
    ),
    (
        r#"[["set", ["date"], 20261218]]"#,
        "date holds a number, where it takes a day as YYYY-MM-DD",
    ),
    (
        r#"[["set", ["hit_gate"], ""]]"#,
        "hit_gate holds '', where it takes a file's path",
    ),
    (
        r#"[["set", ["lanes"], {}]]"#,
        "lanes holds an object, where it takes a list",
    ),
    (
        r#"[["set", ["lanes", 0, "job"], ""]]"#,
        "lanes[0].job holds '', where it takes a job's name",
    ),
    (
        r#"[["drop", ["lanes", 0, "module"]]]"#,
        "lanes[0] lacks the key 'module'",
    ),
    (
        r#"[["push", ["lanes"], {"job": "workspace", "module": null, "evidence": "lane-2"}]]"#,
        "lanes[1] repeats the job and module of an entry above it",
    ),
    (
        r#"[["set", ["fis"], []]]"#,
        "fis holds a list, where it takes an object",
    ),
    (
        r#"[["set", ["fis", "no-profile"], {"episode": "e", "lane": null}]]"#,
        "fis['no-profile'] names no profile of the fault-injection manifest",
    ),
    (
        r#"[["set", ["fis", "fis-pause", "lane"], 3]]"#,
        "fis['fis-pause'].lane holds a number, where it takes null or a lane receipt's path",
    ),
    (
        r#"[["set", ["gamedays", 0, "id"], "GD-15"]]"#,
        "gamedays[0].id holds 'GD-15', where it takes one of GD-1 to GD-14",
    ),
    (
        r#"[["drop", ["gamedays", 2, "package_sha256"]]]"#,
        "gamedays[2] lacks the key 'package_sha256'",
    ),
    (
        r#"[["set", ["gamedays", 1, "seal_sha256"], "dd"]]"#,
        "gamedays[1].seal_sha256 holds 'dd', where it takes 64 digits of 0-9 and a-f",
    ),
    (
        r#"[["set", ["gamedays", 0, "evidence"], null]]"#,
        "gamedays[0] holds the key 'evidence', which it does not take",
    ),
    (
        r#"[["set", ["gamedays", 3, "id"], "GD-1"]]"#,
        "gamedays[3].id repeats 'GD-1' of an entry above it",
    ),
    (
        r#"[["set", ["runbooks"], {"RB-activate": "rec"}]]"#,
        "runbooks['RB-activate'] names no entry of the runbook index",
    ),
    (
        r#"[["set", ["runbooks"], {"RB-hold-device": 7}]]"#,
        "runbooks['RB-hold-device'] holds a number, where it takes a rehearsal record's path",
    ),
    (
        r#"[["set", ["reviews"], null]]"#,
        "reviews holds null, where it takes a list",
    ),
    (
        r#"[["drop", ["reviews", 0, "reviewer"]]]"#,
        "reviews[0] lacks the key 'reviewer'",
    ),
    (
        r#"[["drop", ["reviews", 0, "reviewer"]], ["set", ["reviews", 0, "reviwer"], "r"]]"#,
        "reviews[0] lacks the key 'reviewer'",
    ),
    (
        r#"[["set", ["reviews", 1, "note"], "x"]]"#,
        "reviews[1] holds the key 'note', which it does not take",
    ),
    (
        r#"[["set", ["reviews", 0, "item"], "host-share"]]"#,
        "reviews[0].item holds 'host-share', where it takes the id of an item whose source is \
         review",
    ),
    (
        r#"[["set", ["reviews", 0, "grade"], "PASS"]]"#,
        "reviews[0].grade holds 'PASS'",
    ),
    (
        r#"[["set", ["reviews", 0, "reason"], " "]]"#,
        "reviews[0].reason holds ' ', where it takes a reason",
    ),
    (
        r#"[["set", ["reviews", 1, "item"], "support-model"]]"#,
        "reviews[1].item repeats the item of a review above it",
    ),
    (
        r#"[["set", ["reviews", 1, "item"], "support-model"],
            ["set", ["reviews", 2, "grade"], "pass"]]"#,
        "reviews[2].grade holds 'pass'",
    ),
    (
        r#"[["set", ["exceptions"], {}]]"#,
        "exceptions holds an object, where it takes a list",
    ),
    (
        r#"[["set", ["exceptions"], [{"item": "a"}, {"reason": "r"}]]]"#,
        "exceptions[1] lacks the key 'item'",
    ),
];

fn place_of(inputs: &Value) -> Option<String> {
    let (_, record, ctx, ids) = arranged(row("the passing inputs"));
    let found = misplaced(inputs, &record, &ctx, &ids, &ids).expect("the rules give no fault");
    let refused = check_inputs(inputs, &record, &ctx, &ids, &ids).is_err();
    assert_eq!(found.is_some(), refused, "a place stands behind a refusal");
    found.map(|found| found.place().to_string())
}

fn edited(steps: &str) -> Value {
    let (mut inputs, ..) = arranged(row("the passing inputs"));
    apply(
        &mut inputs,
        &json::parse(steps).expect("the steps are JSON"),
    );
    inputs
}

#[test]
fn a_place_names_the_member_at_fault_with_what_it_holds_and_what_it_takes() {
    assert_eq!(place_of(&edited("[]")), None);
    for (steps, place) in PLACES {
        let place = match place.strip_suffix("holds 'PASS'") {
            Some(path) => format!("{path}holds 'PASS'{GRADE}"),
            None => match place.strip_suffix("holds 'pass'") {
                Some(path) => format!("{path}holds 'pass'{GRADE}"),
                None => place.to_owned(),
            },
        };
        assert_eq!(place_of(&edited(steps)), Some(place), "{steps}");
    }
}

#[test]
fn a_place_cuts_a_quoted_text_at_its_bound() {
    let long = "x".repeat(SHOWN + 36);
    let place = place_of(&edited(&format!(r#"[["set", ["date"], "{long}"]]"#)));
    let kept = "x".repeat(SHOWN - 1);
    assert_eq!(place, Some(format!("date holds '{kept}...{DAY}")));
    let fits = "x".repeat(SHOWN - 2);
    let place = place_of(&edited(&format!(r#"[["set", ["date"], "{fits}"]]"#)));
    assert_eq!(place, Some(format!("date holds '{fits}'{DAY}")));
    let fed = place_of(&edited(r#"[["set", ["notes\nnotes"], 1]]"#));
    assert_eq!(
        fed,
        Some(r"the key 'notes\nnotes' is none of them".to_owned())
    );
}

/// The opening of each rule's sentence, with the openings a place of that rule can have.
const RULE_PLACES: [(&str, &[&str]); 11] = [
    ("keys within ", &["the top level holds ", "the key "]),
    ("no 40-hex revision", &["revision holds "]),
    ("date is no ", &["date holds "]),
    (
        "acceptance and hit_gate ",
        &["acceptance holds ", "hit_gate holds "],
    ),
    ("lanes are no ", &["lanes holds ", "lanes["]),
    ("fis maps ", &["fis holds ", "fis["]),
    ("gamedays are no ", &["gamedays holds ", "gamedays["]),
    ("runbooks map ", &["runbooks holds ", "runbooks["]),
    ("runbooks name ", &["runbooks["]),
    ("reviews are no ", &["reviews holds ", "reviews["]),
    ("exceptions are no ", &["exceptions holds ", "exceptions["]),
];

#[test]
fn every_refused_row_has_one_line_of_place_under_its_rule_and_no_other_row_has_a_place() {
    let mut placed = 0;
    let checked = rows()
        .iter()
        .filter(|row| *string(field(row, "function")) == "check_inputs");
    for row in checked {
        let named = name(row);
        let (inputs, record, ctx, ids) = arranged(row);
        let found = misplaced(&inputs, &record, &ctx, &ids, &ids);
        match check_inputs(&inputs, &record, &ctx, &ids, &ids) {
            Ok(()) => assert!(matches!(found, Ok(None)), "{named}: {found:?}"),
            Err(refusal) if refusal.kind() == Kind::Fault => {
                assert_eq!(found.err(), Some(refusal), "{named}");
            }
            Err(refusal) => {
                let found = found.expect("a refused row gives no fault");
                let place = found
                    .expect("a refused row has a place")
                    .place()
                    .to_string();
                let sentence = refusal.sentence().to_string();
                let rule = sentence
                    .strip_prefix("malformed inputs file: ")
                    .unwrap_or_else(|| panic!("{named}: {sentence}"));
                let (_, openings) = RULE_PLACES
                    .iter()
                    .find(|(opening, _)| rule.starts_with(opening))
                    .unwrap_or_else(|| panic!("{named}: {rule}"));
                assert!(
                    openings.iter().any(|opening| place.starts_with(opening)),
                    "{named}: {place}"
                );
                assert!(!place.contains('\n'), "{named}: {place}");
                assert!(place.chars().count() <= 4 * SHOWN, "{named}: {place}");
                placed += 1;
            }
        }
    }
    assert_eq!(placed, 185);
}

/// The inputs supply a record for `RB-hold-device`, an index id. With that id outside the ids that
/// record a rehearsal, the refusal and its place name it; a rule that reads the index ids alone
/// passes the inputs.
#[test]
fn a_record_supplied_for_an_entry_that_records_no_rehearsal_is_refused_by_name() {
    let (_, record, ctx, ids) = arranged(row("the passing inputs"));
    let inputs = edited(r#"[["set", ["runbooks"], {"RB-hold-device": "rec"}]]"#);
    assert_eq!(check_inputs(&inputs, &record, &ctx, &ids, &ids), Ok(()));
    let none = BTreeSet::new();
    let refusal = check_inputs(&inputs, &record, &ctx, &ids, &none).expect_err("refused");
    assert_eq!(
        (refusal.kind(), refusal.sentence().to_string().as_str()),
        (
            Kind::Refused,
            "malformed inputs file: runbooks name rehearsal records for ['RB-hold-device'], whose \
             index entries record no rehearsal"
        )
    );
    let found = misplaced(&inputs, &record, &ctx, &ids, &none).expect("no fault");
    assert_eq!(
        found.map(|found| found.place().to_string()).as_deref(),
        Some("runbooks['RB-hold-device'] names an entry whose rehearsal is null")
    );
}
