//! The tests hold `check_values`, `receipt_shape`, `receipt_problem` and `calibration_problem` to the
//! rows of `receipt_recorded.json`, whose first member names the commit, the interpreter's release, the
//! machine, the C library, the frame judge's digest and the recording command. Each row specifies edits
//! to the recorded inputs and records the script's outcome. A row whose outcome is no pass names a
//! control row that differs from it in one member and has another outcome. Where a row includes
//! `library`, that field records the library's differing outcome.

use std::fs;
use std::sync::LazyLock;

use super::{calibration_problem, check_values, receipt_problem, receipt_shape};
use crate::hit_gate::{Kind, Refusal};
use crate::json::{self, Object, Value};
use crate::measurement_frame::{canonical, load};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::text::Text;

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse(include_str!("receipt_recorded.json")).expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

const KINDS: [&str; 4] = ["frame", "statistics", "policy", "revisions"];

fn member<'a>(object: &'a Object, key: &str) -> &'a Value {
    object
        .get(key)
        .unwrap_or_else(|| panic!("the object holds {key}"))
}

fn object(value: &Value) -> &Object {
    match value {
        Value::Object(object) => object,
        other => panic!("an object, not {other:?}"),
    }
}

fn text(value: &Value) -> &Text {
    match value {
        Value::String(text) => text,
        other => panic!("a text, not {other:?}"),
    }
}

fn string(value: &str) -> Value {
    Value::String(Text::from(value))
}

fn rows() -> Vec<&'static Object> {
    match member(&RECORDED, "rows") {
        Value::Array(rows) if !rows.is_empty() => rows.iter().map(object).collect(),
        other => panic!("the recorded document holds rows, not {other:?}"),
    }
}

fn recorded(key: &str) -> &'static Text {
    text(member(object(member(&RECORDED, "recorded")), key))
}

fn hex(field: &str, value: &Text, length: usize) -> Result<(), String> {
    let value = value.to_string();
    if value.len() == length
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    {
        Ok(())
    } else {
        Err(field.to_owned())
    }
}

fn provenance(document: &Object) -> Result<(), String> {
    let Some((key, Value::Object(recorded))) = document.iter().next() else {
        return Err("a first member that is an object".to_owned());
    };
    if *key != "recorded" {
        return Err("a first member named recorded".to_owned());
    }
    for field in [
        "commit",
        "python",
        "machine",
        "frame_judge_sha256",
        "command",
    ] {
        match recorded.get(field) {
            Some(Value::String(value)) if !value.is_empty() => {}
            _ => return Err(field.to_owned()),
        }
    }
    hex("commit", text(member(recorded, "commit")), 40)?;
    hex(
        "frame_judge_sha256",
        text(member(recorded, "frame_judge_sha256")),
        64,
    )?;
    match recorded.get("libc") {
        Some(Value::Array(release))
            if release.len() == 2
                && release
                    .iter()
                    .all(|part| matches!(part, Value::String(part) if !part.is_empty())) =>
        {
            Ok(())
        }
        _ => Err("libc".to_owned()),
    }
}

fn index(step: &Value) -> usize {
    match step {
        Value::Integer(at) => at.to_string().parse().expect("an index"),
        other => panic!("an index, not {other:?}"),
    }
}

fn key_of(object: &Object, step: &Value) -> Text {
    match step {
        Value::String(key) => key.clone(),
        position => object
            .iter()
            .nth(index(position))
            .map(|(key, _)| key.clone())
            .unwrap_or_else(|| panic!("a member at {position:?}")),
    }
}

fn child<'a>(node: &'a mut Value, step: &Value) -> &'a mut Value {
    match node {
        Value::Object(object) => {
            let key = key_of(object, step);
            object
                .get_mut(key.to_str().expect("a key of scalar values"))
                .unwrap_or_else(|| panic!("a member {key:?}"))
        }
        Value::Array(items) => &mut items[index(step)],
        other => panic!("a container, not {other:?}"),
    }
}

fn edited(base: &Value, ops: Option<&Value>) -> Value {
    let mut document = base.clone();
    let ops = match ops {
        None => return document,
        Some(Value::Array(ops)) => ops,
        Some(other) => panic!("a list of edits, not {other:?}"),
    };
    for op in ops {
        let Value::Array(op) = op else {
            panic!("an edit is a list, not {op:?}");
        };
        let (verb, Value::Array(path)) = (text(&op[0]), &op[1]) else {
            panic!("an edit names a path, not {op:?}");
        };
        let Some((last, steps)) = path.split_last() else {
            document = op[2].clone();
            continue;
        };
        let mut node = &mut document;
        for step in steps {
            node = child(node, step);
        }
        match (*verb == "set", node) {
            (true, Value::Object(object)) => {
                let key = key_of(object, last);
                object.insert(key, op[2].clone());
            }
            (false, Value::Object(object)) => {
                let key = key_of(object, last);
                object.remove(key.to_str().expect("a key of scalar values"));
            }
            (true, Value::Array(items)) if index(last) == items.len() => items.push(op[2].clone()),
            (true, Value::Array(items)) => items[index(last)] = op[2].clone(),
            (false, Value::Array(items)) => {
                items.remove(index(last));
            }
            (_, other) => panic!("a container, not {other:?}"),
        }
    }
    document
}

fn placed(value: &Value, directory: &Text, sha256: &Text) -> Value {
    match value {
        Value::String(text) => Value::String(
            text.replace(&Text::from("{dir}"), directory)
                .replace(&Text::from("{sha256}"), sha256),
        ),
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| placed(item, directory, sha256))
                .collect(),
        ),
        Value::Object(members) => {
            let mut placed_members = Object::new();
            for (key, member) in members.iter() {
                placed_members.insert(key.clone(), placed(member, directory, sha256));
            }
            Value::Object(placed_members)
        }
        other => other.clone(),
    }
}

fn edit<'a>(row: &'a Object, part: &str) -> Option<&'a Value> {
    object(member(row, "edit")).get(part)
}

fn record(kind: &str) -> Value {
    let records = object(member(&RECORDED, "records"));
    json::parse(&text(member(records, kind)).to_string()).expect("a recorded record is JSON")
}

fn refused(refusal: &Refusal) -> Value {
    let key = match refusal.kind() {
        Kind::Refused => "refused",
        Kind::Fault => "fault",
    };
    let mut outcome = Object::new();
    outcome.insert(key, Value::String(refusal.sentence().clone()));
    Value::Object(outcome)
}

fn outcome(key: &str, value: Value) -> Value {
    let mut outcome = Object::new();
    outcome.insert(key, value);
    Value::Object(outcome)
}

fn inputs() -> &'static Object {
    object(member(&RECORDED, "inputs"))
}

fn base(key: &str) -> &'static Value {
    member(&RECORDED, key)
}

/// `arrangement` joins the inputs a row's function reads into one value, so two rows compare member
/// by member.
fn arrangement(row: &Object) -> Value {
    let mut parts = Object::new();
    match text(member(row, "function")).to_string().as_str() {
        "check_values" => {
            let inputs = Value::Object(inputs().clone());
            parts.insert("inputs", edited(&inputs, edit(row, "inputs")));
            parts.insert("values", edited(base("values"), edit(row, "values")));
        }
        "receipt_problem" => {
            parts.insert(
                "reference",
                edited(base("reference"), edit(row, "reference")),
            );
            let receipt = match edit(row, "bytes") {
                Some(bytes) => bytes.clone(),
                None => Value::Array(vec![
                    edit(row, "encoding")
                        .cloned()
                        .unwrap_or_else(|| string("utf-8")),
                    edited(base("receipt"), edit(row, "receipt")),
                ]),
            };
            parts.insert("receipt", receipt);
            let mut records = Object::new();
            for kind in KINDS {
                let ops = edit(row, "records").and_then(|records| object(records).get(kind));
                records.insert(kind, edited(&record(kind), ops));
            }
            parts.insert("records", Value::Object(records));
        }
        "calibration_problem" => {
            parts.insert("receipt", edited(base("receipt"), edit(row, "receipt")));
            parts.insert(
                "statistics",
                edited(&record("statistics"), edit(row, "statistics")),
            );
        }
        "receipt_shape" => return edited(base("receipt"), edit(row, "receipt")),
        other => panic!("a recorded function, not {other}"),
    }
    Value::Object(parts)
}

/// `differences` counts the places where `one` and `other` differ: a member of one object that the
/// other lacks, or a pair of values other than two objects or two lists of one length whose JSON texts
/// differ.
fn differences(one: &Value, other: &Value) -> usize {
    match (one, other) {
        (Value::Object(one), Value::Object(other)) => {
            let within: usize = one
                .iter()
                .map(|(key, value)| {
                    other
                        .get_text(key)
                        .map_or(1, |found| differences(value, found))
                })
                .sum();
            within
                + other
                    .iter()
                    .filter(|(key, _)| one.get_text(key).is_none())
                    .count()
        }
        (Value::Array(one), Value::Array(other)) if one.len() == other.len() => one
            .iter()
            .zip(other)
            .map(|(one, other)| differences(one, other))
            .sum(),
        _ => usize::from(json::text(one) != json::text(other)),
    }
}

fn utf16(text: &str) -> Vec<u8> {
    let mut bytes = vec![0xff, 0xfe];
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

fn unhex(digits: &Text) -> Vec<u8> {
    let digits = digits.to_string();
    (0..digits.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&digits[at..at + 2], 16).expect("hexadecimal digits"))
        .collect()
}

fn receipt_bytes(row: &Object) -> Vec<u8> {
    if let Some(bytes) = edit(row, "bytes") {
        return unhex(text(bytes));
    }
    let line = json::line(&edited(base("receipt"), edit(row, "receipt"))) + "\n";
    match edit(row, "encoding").map(|encoding| text(encoding).to_string()) {
        None => line.into_bytes(),
        Some(encoding) if encoding == "utf-16" => utf16(&line),
        Some(other) => panic!("a recorded encoding, not {other}"),
    }
}

fn run_receipt_problem(row: &Object) -> Value {
    let scratch = Scratch::new("sizing-receipt");
    let records = scratch.0.join("records");
    fs::create_dir(&records).expect("the records directory is made");
    let edits = edit(row, "records").map(object);
    for kind in KINDS {
        let written = match edits.and_then(|edits| edits.get(kind)) {
            Some(ops) => json::line(&edited(&record(kind), Some(ops))) + "\n",
            None => text(member(object(member(&RECORDED, "records")), kind)).to_string(),
        };
        fs::write(records.join(format!("{kind}.json")), written).expect("a record is written");
    }
    let (held, _) = load(&records).expect("the recorded records load");
    let data = receipt_bytes(row);
    let sha256 = Text::from(hexdigest(&data).as_str());
    let script = object(member(row, "script"));
    assert_eq!(
        sha256,
        *text(member(script, "bytes_sha256")),
        "{:?} writes the bytes the script read",
        member(row, "case")
    );
    fs::write(scratch.0.join("receipt.json"), &data).expect("the receipt is written");
    let directory = Text::from(scratch.0.to_str().expect("a scratch path of scalar values"));
    let reference = placed(
        &edited(base("reference"), edit(row, "reference")),
        &directory,
        &sha256,
    );
    match receipt_problem(
        &reference,
        &held,
        recorded("frame_judge_sha256"),
        text(base("manifest_sha256")),
    ) {
        Ok(Ok(receipt)) => outcome("receipt", string(&canonical(&Value::Object(receipt)))),
        Ok(Err(problem)) => outcome(
            "problem",
            Value::String(problem.replace(&directory, &Text::from("{dir}"))),
        ),
        Err(refusal) => refused(&refusal),
    }
}

fn run(row: &Object) -> Value {
    let receipt = || match edited(base("receipt"), edit(row, "receipt")) {
        Value::Object(receipt) => receipt,
        other => panic!("a receipt that is an object, not {other:?}"),
    };
    match text(member(row, "function")).to_string().as_str() {
        "check_values" => {
            let Value::Object(inputs) =
                edited(&Value::Object(inputs().clone()), edit(row, "inputs"))
            else {
                panic!("inputs that are an object");
            };
            match check_values(&inputs, &edited(base("values"), edit(row, "values"))) {
                Ok(()) => outcome("passed", Value::Bool(true)),
                Err(refusal) => refused(&refusal),
            }
        }
        "receipt_problem" => run_receipt_problem(row),
        "calibration_problem" => {
            let statistics = edited(&record("statistics"), edit(row, "statistics"));
            match calibration_problem(&receipt(), &statistics) {
                Ok(problem) => outcome("problem", problem.map_or(Value::Null, Value::String)),
                Err(refusal) => refused(&refusal),
            }
        }
        "receipt_shape" => outcome("shape", Value::Bool(receipt_shape(&receipt()))),
        other => panic!("a recorded function, not {other}"),
    }
}

fn expected(row: &Object) -> Value {
    if let Some(library) = row.get("library") {
        return library.clone();
    }
    let mut script = object(member(row, "script")).clone();
    script.remove("bytes_sha256");
    assert!(
        script.get("raised").is_none(),
        "{:?} names the library's fault",
        member(row, "case")
    );
    Value::Object(script)
}

fn passes(outcome: &Value) -> bool {
    let outcome = object(outcome);
    [
        ("passed", Value::Bool(true)),
        ("problem", Value::Null),
        ("shape", Value::Bool(true)),
    ]
    .iter()
    .any(|(key, value)| outcome.get(key) == Some(value))
        || outcome.get("receipt").is_some()
}

/// `provenance` requires `recorded` as the document's first member, holding `commit`, `python`,
/// `machine`, `frame_judge_sha256`, `command` and `libc`, with 40 hex digits for `commit`, 64 for
/// `frame_judge_sha256` and two nonempty texts for `libc`.
#[test]
fn the_recorded_document_names_its_commit_interpreter_machine_judge_and_command() {
    assert_eq!(provenance(&RECORDED), Ok(()));
    assert_eq!(*recorded("python"), "3.9.25");
    let fields = object(member(&RECORDED, "recorded"));
    for field in [
        "commit",
        "python",
        "machine",
        "libc",
        "frame_judge_sha256",
        "command",
    ] {
        let mut kept = fields.clone();
        kept.remove(field);
        let mut stripped = Object::new();
        stripped.insert("recorded", Value::Object(kept));
        assert!(provenance(&stripped).is_err(), "a document without {field}");
    }
    for (field, value) in [
        ("commit", string("7dc62385")),
        ("frame_judge_sha256", string("a5b77960")),
        ("libc", Value::Array(vec![string("glibc"), string("")])),
    ] {
        let mut changed = fields.clone();
        changed.insert(field, value);
        let mut document = Object::new();
        document.insert("recorded", Value::Object(changed));
        assert!(
            provenance(&document).is_err(),
            "a document with a short {field}"
        );
    }
    let mut later = Object::new();
    later.insert("rows", Value::Array(Vec::new()));
    later.insert("recorded", Value::Object(fields.clone()));
    assert!(
        provenance(&later).is_err(),
        "a document whose first member is no record"
    );
    let receipt = object(base("receipt"));
    assert_eq!(
        text(member(receipt, "judge_sha256")),
        recorded("frame_judge_sha256")
    );
    assert_eq!(member(receipt, "manifest_sha256"), base("manifest_sha256"));
}

/// Each row's function returns the row's `library` outcome where the row holds one, and otherwise
/// the row's `script` outcome without its `bytes_sha256`.
#[test]
fn each_function_gives_each_row_its_recorded_outcome() {
    let wrong: Vec<String> = rows()
        .into_iter()
        .filter_map(|row| {
            let (got, want) = (run(row), expected(row));
            (got != want).then(|| format!("{:?}: {got:?} where {want:?}", member(row, "case")))
        })
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Each failing row names a control of the same function whose inputs differ from its own in one
/// member and whose outcome differs, so that member decides the row's outcome.
#[test]
fn each_row_that_fails_differs_from_its_control_in_one_member() {
    let all = rows();
    for row in &all {
        let case = member(row, "case");
        let Some(control) = row.get("control") else {
            assert!(passes(&expected(row)), "{case:?} names a control");
            continue;
        };
        let control = all
            .iter()
            .find(|other| {
                member(other, "function") == member(row, "function")
                    && member(other, "case") == control
            })
            .unwrap_or_else(|| panic!("{case:?} names the control row {control:?}"));
        assert_eq!(
            differences(&arrangement(row), &arrangement(control)),
            1,
            "{case:?} differs from {control:?} in one member"
        );
        assert_ne!(expected(row), expected(control), "{case:?} and its control");
    }
}

#[test]
fn each_line_of_each_function_fires_beside_a_passing_control() {
    let lines: [(&str, &[u32]); 4] = [
        ("check_values", &[475, 477, 479, 481]),
        (
            "receipt_problem",
            &[512, 518, 520, 521, 522, 525, 527, 529, 532],
        ),
        (
            "calibration_problem",
            &[540, 543, 545, 546, 548, 554, 556, 561, 562],
        ),
        (
            "receipt_shape",
            &[498, 499, 500, 501, 502, 504, 505, 506, 507],
        ),
    ];
    let all = rows();
    let alone = |function: &str, line: u32| {
        all.iter().any(|row| {
            *text(member(row, "function")) == function
                && row.get("line").is_some_and(|at| index(at) == line as usize)
                && row.get("control").is_some_and(|control| {
                    all.iter().any(|other| {
                        *text(member(other, "function")) == function
                            && member(other, "case") == control
                            && passes(&expected(other))
                    })
                })
        })
    };
    for (function, lines) in lines {
        for line in lines {
            assert!(alone(function, *line), "{function} line {line}");
        }
    }
}

/// A row's `library` outcome differs from its `script` outcome without `bytes_sha256`, and holds
/// `fault` exactly where the script raises.
#[test]
fn each_library_outcome_is_a_difference_from_the_script() {
    for row in rows() {
        let Some(library) = row.get("library") else {
            continue;
        };
        let mut script = object(member(row, "script")).clone();
        script.remove("bytes_sha256");
        let case = member(row, "case");
        assert_ne!(*library, Value::Object(script.clone()), "{case:?}");
        assert_eq!(
            object(library).get("fault").is_some(),
            script.get("raised").is_some(),
            "{case:?}"
        );
    }
}
