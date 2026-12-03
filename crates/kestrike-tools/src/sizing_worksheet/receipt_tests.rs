//! The tests hold `check_values`, `receipt_shape`, `receipt_problem` and `calibration_problem` to the
//! rows of `receipt_recorded.json`. Its first member names the commit, the interpreter's release, the
//! machine, the C library, the frame judge's digest, the files the recorder held to that commit, what it
//! read unchecked, the SHA-256 of the recorder's program and the command that ran it with the program as
//! `$RECORDER`. Each row specifies edits to the recorded inputs and records the script's outcome. A
//! failing row names a control row that differs from it in one member and has another outcome. Where a
//! row includes `library`, that field records the library's differing outcome.

use std::fs;
use std::sync::LazyLock;

use super::{calibration_problem, check_values, receipt_problem, receipt_shape};
use crate::hit_gate::{DIGEST, Kind, Refusal};
use crate::json::{self, Object, Value};
use crate::measurement_frame::test_support::Opens;
use crate::measurement_frame::{COMMIT, RecordKind, load};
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
        "unchecked",
        "recorder_sha256",
        "command",
    ] {
        match recorded.get(field) {
            Some(Value::String(value)) if !value.is_empty() => {}
            _ => return Err(field.to_owned()),
        }
    }
    if !COMMIT.fullmatch(text(member(recorded, "commit"))) {
        return Err("commit".to_owned());
    }
    for field in ["frame_judge_sha256", "recorder_sha256"] {
        if !DIGEST.fullmatch(text(member(recorded, field))) {
            return Err(field.to_owned());
        }
    }
    let texts = |field: &str, count: Option<usize>| match recorded.get(field) {
        Some(Value::Array(items))
            if !items.is_empty()
                && count.is_none_or(|count| items.len() == count)
                && items
                    .iter()
                    .all(|item| matches!(item, Value::String(item) if !item.is_empty())) =>
        {
            Ok(())
        }
        _ => Err(field.to_owned()),
    };
    texts("checked", None)?;
    texts("libc", Some(2))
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
            assert!(
                *verb == "set" && op.len() == 3,
                "an edit of the whole document is a set of one value, not {op:?}"
            );
            document = op[2].clone();
            continue;
        };
        let mut node = &mut document;
        for step in steps {
            node = child(node, step);
        }
        match (verb.to_string().as_str(), node) {
            ("set", Value::Object(object)) => {
                let key = key_of(object, last);
                object.insert(key, op[2].clone());
            }
            ("delete", Value::Object(object)) => {
                let key = key_of(object, last);
                object.remove(key.to_str().expect("a key of scalar values"));
            }
            ("set", Value::Array(items)) if index(last) == items.len() => items.push(op[2].clone()),
            ("set", Value::Array(items)) => items[index(last)] = op[2].clone(),
            ("delete", Value::Array(items)) => {
                items.remove(index(last));
            }
            (verb, other) => panic!("a set or a delete in a container, not {verb} in {other:?}"),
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
    outcome(key, Value::String(refusal.sentence().clone()))
}

fn outcome(key: &str, value: Value) -> Value {
    let mut outcome = Object::new();
    outcome.insert(key, value);
    Value::Object(outcome)
}

fn base(key: &str) -> &'static Value {
    member(&RECORDED, key)
}

fn record_edits<'a>(row: &'a Object, kind: &str) -> Option<&'a Value> {
    edit(row, "records").and_then(|records| object(records).get(kind))
}

/// `arrangement` joins the inputs a row's function reads into one value, so two rows compare member
/// by member: the reference, the receipt's bytes or its encoding, document and nested member, each
/// record as its decoded document, and the two digests the caller passes, the judge's as the SHA-256
/// of the row's `judge` text.
fn arrangement(row: &Object) -> Value {
    let function = text(member(row, "function")).to_string();
    let read: &[&str] = match function.as_str() {
        "check_values" => &["inputs", "values"],
        "receipt_problem" => &[
            "reference",
            "receipt",
            "encoding",
            "bytes",
            "nested",
            "records",
            "judge",
            "manifest",
        ],
        "calibration_problem" => &["receipt", "statistics"],
        "receipt_shape" => &["receipt"],
        other => panic!("a recorded function, not {other}"),
    };
    for (part, _) in object(member(row, "edit")).iter() {
        assert!(
            read.iter().any(|known| *part == *known),
            "{function} reads no edit part {part:?}"
        );
    }
    let mut parts = Object::new();
    match function.as_str() {
        "check_values" => {
            parts.insert("inputs", edited(base("inputs"), edit(row, "inputs")));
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
                    edit(row, "nested").cloned().unwrap_or(Value::Null),
                ]),
            };
            parts.insert("receipt", receipt);
            if let Some(edits) = edit(row, "records") {
                for (kind, _) in object(edits).iter() {
                    assert!(
                        KINDS.iter().any(|known| *kind == *known),
                        "a record kind, not {kind:?}"
                    );
                }
            }
            let mut records = Object::new();
            for kind in KINDS {
                records.insert(kind, edited(&record(kind), record_edits(row, kind)));
            }
            parts.insert("records", Value::Object(records));
            let judge = match edit(row, "judge") {
                None => Value::String(recorded("frame_judge_sha256").clone()),
                Some(judge) => string(&hexdigest(text(judge).to_string().as_bytes())),
            };
            parts.insert("judge", judge);
            let manifest = edit(row, "manifest").unwrap_or_else(|| base("manifest_sha256"));
            parts.insert("manifest", manifest.clone());
        }
        "calibration_problem" => {
            parts.insert("receipt", edited(base("receipt"), edit(row, "receipt")));
            parts.insert(
                "statistics",
                edited(&record("statistics"), edit(row, "statistics")),
            );
        }
        _ => {
            parts.insert("receipt", edited(base("receipt"), edit(row, "receipt")));
        }
    }
    Value::Object(parts)
}

/// `differences` counts the places where `one` and `other` differ: a member of one object that the
/// other lacks, or a pair of values other than two objects or two lists of one length whose JSON texts
/// differ. One member that each object alone holds, with the same value under its two names, is one
/// place: a rename.
fn differences(one: &Value, other: &Value) -> usize {
    match (one, other) {
        (Value::Object(one), Value::Object(other)) => {
            let within: usize = one
                .iter()
                .filter_map(|(key, value)| {
                    other.get_text(key).map(|found| differences(value, found))
                })
                .sum();
            let alone = |from: &Object, to: &Object| -> Vec<String> {
                from.iter()
                    .filter(|(key, _)| to.get_text(key).is_none())
                    .map(|(_, value)| json::text(value))
                    .collect()
            };
            let (removed, added) = (alone(one, other), alone(other, one));
            within
                + match (removed.as_slice(), added.as_slice()) {
                    ([removed], [added]) if removed == added => 1,
                    _ => removed.len() + added.len(),
                }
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

/// `receipt_bytes` returns a row's raw bytes, or the JSON line of its document in its encoding. A
/// `nested` part writes one more member at the end of the document's object: its `member` name over
/// its count of `arrays`, each inside the one before it.
fn receipt_bytes(receipt: &Value) -> Vec<u8> {
    let (encoding, document, nested) = match receipt {
        Value::String(bytes) => return unhex(bytes),
        Value::Array(parts) => (text(&parts[0]).to_string(), &parts[1], &parts[2]),
        other => panic!("a receipt's bytes or encoding, document and nesting, not {other:?}"),
    };
    let mut line = json::line(document);
    if let Value::Object(nested) = nested {
        let arrays = index(member(nested, "arrays"));
        assert_eq!(line.pop(), Some('}'), "a nested member ends an object");
        line += &format!(
            ", {}: {}{}}}",
            json::line(member(nested, "member")),
            "[".repeat(arrays),
            "]".repeat(arrays)
        );
    }
    line.push('\n');
    match encoding.as_str() {
        "utf-8" => line.into_bytes(),
        "utf-16" => utf16(&line),
        other => panic!("a recorded encoding, not {other}"),
    }
}

/// `thread_read` returns the `rchar` count of `/proc/thread-self/io`, the bytes that this thread's
/// read calls have returned, and the length of the record it read, which the next count includes.
fn thread_read() -> (u64, u64) {
    let record = fs::read_to_string("/proc/thread-self/io")
        .expect("this case needs /proc/thread-self/io (CONFIG_TASK_IO_ACCOUNTING)");
    let count = record
        .lines()
        .find_map(|line| line.strip_prefix("rchar: "))
        .and_then(|count| count.parse().ok())
        .expect("the thread's io record holds rchar");
    (count, record.len() as u64)
}

/// `run_receipt_problem` writes the record files and the receipt of `parts` into a fresh scratch
/// directory and returns the outcome of `receipt_problem` on them under the two digests. It asserts
/// that each loaded record's digest equals the script's `records_sha256` entry where the row edits
/// that record and the base receipt's pin otherwise, and that the SHA-256 of the receipt's bytes
/// equals the script's `bytes_sha256`. While `receipt_problem` runs it watches the directory's opens
/// and counts the bytes this thread reads: the receipt opens at most once, exactly once where a
/// receipt returns, and the thread reads the receipt's length for each open and no other byte.
fn run_receipt_problem(
    row: &Object,
    parts: &Object,
    frame_judge_sha256: &Text,
    manifest_sha256: &Text,
) -> Value {
    let case = member(row, "case");
    let script = object(member(row, "script"));
    let scratch = Scratch::new("sizing-receipt");
    let records = scratch.0.join("records");
    fs::create_dir(&records).expect("the records directory is made");
    for (kind, document) in object(member(parts, "records")).iter() {
        let written = match record_edits(row, &kind.to_string()) {
            None => text(member(
                object(member(&RECORDED, "records")),
                &kind.to_string(),
            ))
            .to_string(),
            Some(_) => json::line(document) + "\n",
        };
        fs::write(records.join(format!("{kind}.json")), written).expect("a record is written");
    }
    let (held, _) = load(&records).expect("the recorded records load");
    let pins = object(member(object(base("receipt")), "records"));
    for kind in RecordKind::ALL {
        let recorded = match record_edits(row, kind.name()) {
            None => member(object(member(pins, kind.name())), "sha256"),
            Some(_) => member(object(member(script, "records_sha256")), kind.name()),
        };
        assert_eq!(
            held.get(kind).sha256(),
            text(recorded).to_string(),
            "{case:?} loads the {} record the recorder wrote",
            kind.name()
        );
    }
    let data = receipt_bytes(member(parts, "receipt"));
    let sha256 = Text::from(hexdigest(&data).as_str());
    assert_eq!(
        sha256,
        *text(member(script, "bytes_sha256")),
        "{case:?} writes the bytes the recorder wrote"
    );
    fs::write(scratch.0.join("receipt.json"), &data).expect("the receipt is written");
    let directory = Text::from_os(scratch.0.as_os_str());
    assert!(
        directory.to_str().is_some() && directory.repr() == format!("'{directory}'"),
        "the scratch path {directory} is UTF-8 that is quoted as written; run under a TMPDIR without \
         quotes, escapes or bytes that are no UTF-8"
    );
    let reference = placed(member(parts, "reference"), &directory, &sha256);
    let mut opens = Opens::of(&scratch.0);
    let (before, record) = thread_read();
    let result = receipt_problem(&reference, &held, frame_judge_sha256, manifest_sha256);
    let read = thread_read().0 - before - record;
    let receipt_opens = opens
        .opened()
        .iter()
        .filter(|name| *name == "receipt.json")
        .count();
    assert!(receipt_opens <= 1, "{case:?} opens the receipt once");
    assert_eq!(
        read,
        (receipt_opens * data.len()) as u64,
        "{case:?} reads the receipt's bytes once for each open"
    );
    match result {
        Ok(Ok(receipt)) => {
            assert_eq!(receipt_opens, 1, "{case:?} reads the receipt it returns");
            outcome(
                "receipt",
                string(&hexdigest(json::text(&Value::Object(receipt)).as_bytes())),
            )
        }
        Ok(Err(problem)) => outcome(
            "problem",
            Value::String(problem.replace(&directory, &Text::from("{dir}"))),
        ),
        Err(refusal) => refused(&refusal),
    }
}

fn run(row: &Object) -> Value {
    let parts = arrangement(row);
    let parts = object(&parts);
    let receipt = || object(member(parts, "receipt"));
    match text(member(row, "function")).to_string().as_str() {
        "check_values" => {
            let inputs = object(member(parts, "inputs"));
            match check_values(inputs, member(parts, "values")) {
                Ok(()) => outcome("passed", Value::Bool(true)),
                Err(refusal) => refused(&refusal),
            }
        }
        "receipt_problem" => run_receipt_problem(
            row,
            parts,
            text(member(parts, "judge")),
            text(member(parts, "manifest")),
        ),
        "calibration_problem" => {
            match calibration_problem(receipt(), member(parts, "statistics")) {
                Ok(problem) => outcome("problem", problem.map_or(Value::Null, Value::String)),
                Err(refusal) => refused(&refusal),
            }
        }
        "receipt_shape" => outcome("shape", Value::Bool(receipt_shape(receipt()))),
        other => panic!("a recorded function, not {other}"),
    }
}

fn script_outcome(row: &Object) -> Object {
    let mut script = object(member(row, "script")).clone();
    script.remove("bytes_sha256");
    script.remove("records_sha256");
    script
}

fn expected(row: &Object) -> Value {
    if let Some(library) = row.get("library") {
        let mut library = object(library).clone();
        library.remove("difference");
        return Value::Object(library);
    }
    let script = script_outcome(row);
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
/// `machine`, `frame_judge_sha256`, `checked`, `unchecked`, `recorder_sha256`, `command` and `libc`,
/// with 40 hex digits for `commit`, 64 for each digest, at least one nonempty string for `checked`
/// and two nonempty strings for `libc`.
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
        "checked",
        "unchecked",
        "recorder_sha256",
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
        ("recorder_sha256", string("52dd814c")),
        ("checked", Value::Array(Vec::new())),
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
/// the row's `script` outcome without its `bytes_sha256` and `records_sha256`.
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

enum Shown {
    Row,
    Raised(&'static str),
    Refused,
    Sentence,
    Ending(&'static str),
}

impl Shown {
    fn by(&self, script: &Object) -> bool {
        let sentence = match script.get("problem") {
            Some(Value::String(sentence)) => Some(sentence.to_string()),
            _ => None,
        };
        match self {
            Self::Row => true,
            Self::Raised(class) => {
                matches!(script.get("raised"), Some(Value::String(raised)) if *raised == *class)
            }
            Self::Refused => matches!(script.get("refused"), Some(Value::String(_))),
            Self::Sentence => sentence.is_some(),
            Self::Ending(words) => sentence.is_some_and(|sentence| sentence.ends_with(words)),
        }
    }
}

/// Each listed `line` labels a row whose control passes, so a single member reaches each refusal,
/// sentence, fault and failing part of the shape that the line labels. A line listed in `outcomes`
/// needs one such row for each outcome listed there.
#[test]
fn each_line_of_each_function_fires_beside_a_passing_control() {
    use Shown::{Ending, Raised, Refused, Row, Sentence};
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
    let outcomes: [(&str, u32, Shown); 11] = [
        ("check_values", 477, Refused),
        ("check_values", 477, Raised("AttributeError")),
        ("receipt_problem", 512, Raised("OSError")),
        ("receipt_problem", 512, Sentence),
        ("receipt_problem", 521, Raised("KeyError")),
        ("receipt_problem", 521, Raised("TypeError")),
        ("calibration_problem", 546, Raised("KeyError")),
        ("calibration_problem", 546, Raised("TypeError")),
        (
            "calibration_problem",
            554,
            Ending(" lacks a positive start or end value with a non-negative uncertainty"),
        ),
        (
            "calibration_problem",
            554,
            Ending("'s start uncertainty reaches zero, so its drift is unbounded"),
        ),
        (
            "calibration_problem",
            554,
            Ending("'s drift is no finite number"),
        ),
    ];
    let all = rows();
    let covered = |function: &str, line: u32, shown: &Shown| {
        all.iter().any(|row| {
            *text(member(row, "function")) == function
                && row.get("line").is_some_and(|at| index(at) == line as usize)
                && shown.by(&script_outcome(row))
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
            assert!(covered(function, *line, &Row), "{function} line {line}");
        }
    }
    for (at, (function, line, shown)) in outcomes.iter().enumerate() {
        assert!(
            covered(function, *line, shown),
            "{function} line {line}, outcome {at} of the list"
        );
    }
}

/// The code points among the rows' term names that Unicode 13.0 leaves unassigned.
const UNASSIGNED: [char; 1] = ['\u{378}'];

/// `escaped` rewrites a code point of [`UNASSIGNED`] in `sentence` as its lowercase `\u` escape where
/// `script` holds that escape and not the code point.
fn escaped(sentence: &Text, script: &Text) -> String {
    let script = script.to_string();
    sentence
        .to_string()
        .chars()
        .map(|point| {
            let escape = format!("\\u{:04x}", u32::from(point));
            if UNASSIGNED.contains(&point) && !script.contains(point) && script.contains(&escape) {
                escape
            } else {
                point.to_string()
            }
        })
        .collect()
}

/// U+200B is assigned in Unicode 13.0 and both `repr` forms escape it, so a sentence that holds it
/// as written stays apart from a script sentence that holds its escape. U+0378 beside it is
/// rewritten in both arms.
#[test]
fn a_repr_difference_rewrites_an_unassigned_code_point_alone() {
    let script = Text::from("['\\u0378', '\\u200b']");
    let kept = Text::from("['\u{378}', '\\u200b']");
    let written = Text::from("['\u{378}', '\u{200b}']");
    assert_eq!(Text::from("\u{200b}").repr(), "'\\u200b'");
    assert_eq!(escaped(&kept, &script), script.to_string());
    assert_ne!(escaped(&written, &script), script.to_string());
    assert_eq!(escaped(&written, &script), "['\\u0378', '\u{200b}']");
}

/// A row's `library` outcome differs from its `script` outcome and holds `fault` exactly where the
/// script raises.
#[test]
fn each_library_outcome_is_a_difference_from_the_script() {
    for row in rows() {
        let Some(library) = row.get("library") else {
            continue;
        };
        let library = object(library);
        let script = script_outcome(row);
        let case = member(row, "case");
        assert_ne!(expected(row), Value::Object(script.clone()), "{case:?}");
        assert_eq!(
            library.get("fault").is_some(),
            script.get("raised").is_some(),
            "{case:?}"
        );
        let marker = text(member(library, "difference")).to_string();
        assert_eq!(
            marker == "fault",
            library.get("fault").is_some(),
            "{case:?}"
        );
        let cut = match marker.as_str() {
            "fault" => continue,
            "depth" => {
                assert!(library.get("receipt").is_some(), "{case:?}");
                let sentence = text(member(&script, "problem")).to_string();
                assert!(
                    sentence.starts_with(
                        "comparison receipt is not JSON: maximum recursion depth exceeded"
                    ),
                    "{case:?}"
                );
                continue;
            }
            "parse" => " is not JSON: ",
            "read" => " is unreadable: ",
            "repr" => {
                let script = text(member(&script, "problem"));
                assert_eq!(
                    escaped(text(member(library, "problem")), script),
                    script.to_string(),
                    "{case:?}"
                );
                continue;
            }
            other => panic!("{case:?} names a stated difference, not {other}"),
        };
        let head = |sentence: &Text| {
            let sentence = sentence.to_string();
            let at = sentence.find(cut)?;
            Some(sentence[..at + cut.len()].to_owned())
        };
        let library_sentence = text(member(library, "problem"));
        let held = head(library_sentence);
        assert!(held.is_some(), "{case:?} holds {cut:?}");
        match script.get("problem") {
            Some(Value::String(sentence)) => {
                assert_eq!(head(sentence), held, "{case:?} differs behind {cut:?}");
            }
            _ => {
                assert_eq!(marker, "parse", "{case:?} names the script's sentence");
                let parts = arrangement(row);
                let bytes = receipt_bytes(member(object(&parts), "receipt"));
                assert!(
                    std::str::from_utf8(&bytes).is_err(),
                    "{case:?} reads bytes that are no UTF-8"
                );
            }
        }
    }
}

/// `receipt_problem` compares the receipt's `judge_sha256` and `manifest_sha256` with the digests its
/// caller passes. The committed receipt passes under the recorded pair and gives the recorded sentence
/// of another judge or manifest where either argument alone is another digest. A receipt that holds
/// another judge's or another manifest's digest returns the script's receipt under that digest and
/// gives the same sentence under the recorded pair.
#[test]
fn the_caller_s_digests_decide_the_judge_and_manifest_test() {
    let all = rows();
    let find = |case: &str| {
        *all.iter()
            .find(|row| *text(member(row, "case")) == case)
            .unwrap_or_else(|| panic!("a row {case}"))
    };
    let run_under = |row: &Object, judge: &Text, manifest: &Text| {
        let parts = arrangement(row);
        run_receipt_problem(row, object(&parts), judge, manifest)
    };
    let committed = find("the committed receipt");
    let other = expected(find("a judge digest of another judge"));
    let (judge, manifest) = (
        recorded("frame_judge_sha256"),
        text(base("manifest_sha256")),
    );
    let zeros = Text::from("0".repeat(64).as_str());
    assert_eq!(run_under(committed, judge, manifest), expected(committed));
    assert_eq!(run_under(committed, &zeros, manifest), other);
    assert_eq!(run_under(committed, judge, &zeros), other);
    for (own, under) in [
        (
            "another judge's receipt under that judge",
            "the committed receipt under another judge",
        ),
        (
            "another manifest's receipt under that manifest",
            "the committed receipt under another manifest",
        ),
    ] {
        let (own, under) = (find(own), find(under));
        let returned = run(own);
        assert!(object(&returned).get("receipt").is_some(), "{returned:?}");
        assert_eq!(returned, expected(own));
        assert_ne!(returned, expected(committed));
        assert_eq!(run_under(own, judge, manifest), other);
        assert_eq!(run(under), other);
        assert_eq!(expected(under), other);
    }
}
