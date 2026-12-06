//! Each row of `verdict_recorded.json` holds a function, its arguments and the outcome the recorded
//! command read from the script: a `result`, or the class of the exception it `raised`, which the
//! library gives as a fault. A row's `name` starts with its `function` and a `/`; a row whose name
//! and function disagree is malformed. `alike` marks a row whose outcome equals that of the row its
//! `control` names. `kept` marks a row whose recorded outcome is a defect of the script that the
//! library returns as well. `stated` marks a row where the library's outcome differs from the
//! script's.

use std::sync::LazyLock;

use crate::acceptance::{
    LaneEntry, combine, comparison_read, decided, demoted, lane_verdict, package_verdict,
};
use crate::hit_gate::{Kind, Refusal};
use crate::json::{self, Object, Value};
use crate::text::Text;

static DOCUMENT: LazyLock<Value> = LazyLock::new(|| {
    json::parse_unique(include_str!("verdict_recorded.json"))
        .expect("the recorded document is JSON")
});

fn string_of(value: Option<&Value>) -> Option<&str> {
    match value {
        Some(Value::String(text)) => text.to_str(),
        _ => None,
    }
}

fn recorded_rows(document: &Value) -> Result<&[Value], String> {
    let Value::Object(document) = document else {
        return Err("the document is no object".into());
    };
    let Some((first, Value::Object(recorded))) = document.iter().next() else {
        return Err("the document opens with no object".into());
    };
    if *first != "recorded" {
        return Err(format!("the document opens with {first}, not recorded"));
    }
    let commit = string_of(recorded.get("commit"));
    if !commit.is_some_and(|commit| {
        commit.len() == 40
            && commit
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    }) {
        return Err("the recorded commit is no 40 hexadecimal digits".into());
    }
    for key in ["python", "command"] {
        if string_of(recorded.get(key)).is_none_or(str::is_empty) {
            return Err(format!("the recorded {key} is no text"));
        }
    }
    match document.get("rows") {
        Some(Value::Array(rows)) => Ok(rows),
        _ => Err("the document holds no rows".into()),
    }
}

fn rows() -> &'static [Value] {
    recorded_rows(&DOCUMENT).expect("the recorded document names its recording")
}

fn field<'a>(value: &'a Value, key: &str) -> &'a Value {
    match value {
        Value::Object(object) => object
            .get(key)
            .unwrap_or_else(|| panic!("{key} is absent from {value:?}")),
        other => panic!("{other:?} is no object"),
    }
}

fn name(row: &Value) -> &str {
    text(field(row, "name"))
        .to_str()
        .expect("a row's name is UTF-8")
}

fn text(value: &Value) -> &Text {
    match value {
        Value::String(text) => text,
        other => panic!("{other:?} is no text"),
    }
}

fn list(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("{other:?} is no array"),
    }
}

fn object(value: &Value) -> &Object {
    match value {
        Value::Object(object) => object,
        other => panic!("{other:?} is no object"),
    }
}

fn lanes(value: &Value) -> Vec<LaneEntry> {
    list(value)
        .iter()
        .map(|lane| LaneEntry {
            job: text(field(lane, "job")).clone(),
            module: match field(lane, "module") {
                Value::Null => None,
                module => Some(text(module).clone()),
            },
            entry: field(lane, "entry").clone(),
        })
        .collect()
}

fn pair(verdict: Value, reasons: Vec<Value>) -> Value {
    Value::Array(vec![verdict, Value::Array(reasons)])
}

fn function(row: &Value) -> Result<&str, String> {
    let function = text(field(row, "function"))
        .to_str()
        .ok_or("a row's function is UTF-8")?;
    match name(row).split_once('/') {
        Some((prefix, _)) if prefix == function => Ok(function),
        _ => Err(format!("the row {} is no row of {function}", name(row))),
    }
}

fn read(row: &Value) -> Result<Value, Refusal> {
    let arguments = field(row, "arguments");
    let argument = |key: &str| field(arguments, key);
    let entry = || object(arguments).get("entry");
    match function(row).unwrap_or_else(|malformed| panic!("{malformed}")) {
        "combine" => Ok(Value::String(Text::from(combine(list(argument(
            "verdicts",
        )))))),
        "demoted" => Ok(demoted(argument("verdict"), list(argument("reasons")))),
        "decided" => {
            let (verdict, reasons) = decided(
                argument("verdict"),
                list(argument("binding")),
                list(argument("reasons")),
            );
            Ok(pair(verdict, reasons))
        }
        "lane_verdict" => lane_verdict(
            text(argument("record_id")),
            &lanes(argument("lanes")),
            object(argument("catalog")),
        )
        .map(|(verdict, reasons, identity)| {
            Value::Array(vec![verdict, Value::Array(reasons), identity])
        }),
        "package_verdict" => package_verdict(
            entry(),
            text(argument("item")),
            text(argument("revision")),
            text(argument("package")),
            text(argument("class")),
        )
        .map(|(verdict, reasons)| pair(verdict, reasons)),
        "comparison_read" => {
            let extra: Vec<Text> = list(argument("extra")).iter().map(text).cloned().collect();
            comparison_read(
                entry(),
                text(argument("revision")),
                text(argument("frame_class")),
                text(argument("key")),
                matches!(argument("rows"), Value::Bool(true)),
                &extra,
            )
            .map(|(verdict, reasons)| pair(verdict, reasons))
        }
        other => panic!("no function for the row {other:?}"),
    }
}

fn outcome(row: &Value) -> Result<Value, Kind> {
    read(row).map_err(|refusal| refusal.kind())
}

fn recorded(row: &Value) -> Result<&Value, &Text> {
    match (object(row).get("result"), object(row).get("raised")) {
        (Some(result), None) => Ok(result),
        (None, Some(raised)) => Err(text(raised)),
        _ => panic!("the row {} holds one of result and raised", name(row)),
    }
}

fn flag(row: &Value, key: &str) -> bool {
    matches!(object(row).get(key), Some(Value::Bool(true)))
}

fn row_named(wanted: &str) -> &'static Value {
    rows()
        .iter()
        .find(|row| name(row) == wanted)
        .unwrap_or_else(|| panic!("no row is named {wanted}"))
}

/// `nested` checks each object for `key` before searching its children. It searches children depth
/// first in iteration order and returns the first match.
fn nested<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    match value {
        Value::Object(object) => object
            .get(key)
            .or_else(|| object.iter().find_map(|(_, member)| nested(member, key))),
        Value::Array(items) => items.iter().find_map(|item| nested(item, key)),
        _ => None,
    }
}

/// The count of places where `left` and `right` differ: a leaf that is not [`identical`], a
/// member that one object holds and the other lacks, or a changed order of the members both objects
/// hold. When each object has exactly one unshared member, `differences` counts the pair once if
/// their positions match and their values are [`identical`].
fn differences(left: &Value, right: &Value) -> usize {
    match (left, right) {
        (Value::Object(left), Value::Object(right)) => {
            let only = |one: &'_ Object, other: &Object| -> Vec<(usize, Value)> {
                one.iter()
                    .enumerate()
                    .filter(|(_, (key, _))| other.get_text(key).is_none())
                    .map(|(at, (_, value))| (at, value.clone()))
                    .collect()
            };
            let order = |one: &'_ Object, other: &Object| -> Vec<Text> {
                one.iter()
                    .filter(|(key, _)| other.get_text(key).is_some())
                    .map(|(key, _)| key.clone())
                    .collect()
            };
            let (left_only, right_only) = (only(left, right), only(right, left));
            let shared: usize = left
                .iter()
                .filter_map(|(key, value)| {
                    right.get_text(key).map(|other| differences(value, other))
                })
                .sum();
            let reordered = usize::from(order(left, right) != order(right, left));
            let renamed = matches!(
                (left_only.as_slice(), right_only.as_slice()),
                ([(at, one)], [(other_at, other)]) if at == other_at && identical(one, other)
            );
            shared
                + reordered
                + if renamed {
                    1
                } else {
                    left_only.len() + right_only.len()
                }
        }
        (Value::Array(left), Value::Array(right)) if left.len() == right.len() => left
            .iter()
            .zip(right)
            .map(|(one, other)| differences(one, other))
            .sum(),
        _ => usize::from(!identical(left, right)),
    }
}

fn identical(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Float(left), Value::Float(right)) => {
            left.to_bits() == right.to_bits() || (left.is_nan() && right.is_nan())
        }
        (Value::Array(left), Value::Array(right)) => {
            left.len() == right.len() && left.iter().zip(right).all(|(l, r)| identical(l, r))
        }
        (Value::Object(left), Value::Object(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right.iter())
                    .all(|((lk, lv), (rk, rv))| lk == rk && identical(lv, rv))
        }
        _ => left == right,
    }
}

fn same_outcome<T: PartialEq>(left: &Result<&Value, T>, right: &Result<&Value, T>) -> bool {
    match (left, right) {
        (Ok(left), Ok(right)) => identical(left, right),
        (Err(left), Err(right)) => left == right,
        _ => false,
    }
}

#[test]
fn each_row_gives_the_recorded_outcome_and_a_fault_where_the_script_raised() {
    let mut wrong = Vec::new();
    for row in rows()
        .iter()
        .filter(|row| object(row).get("stated").is_none())
    {
        let found = outcome(row);
        let agrees = match (&found, recorded(row)) {
            (Ok(value), Ok(result)) => identical(value, result),
            (Err(kind), Err(_)) => *kind == Kind::Fault,
            _ => false,
        };
        if !agrees {
            wrong.push(format!(
                "{}: {found:?}, recorded {:?}",
                name(row),
                recorded(row)
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    let names: std::collections::BTreeSet<&str> = rows().iter().map(name).collect();
    assert_eq!((rows().len(), names.len()), (322, 322), "rows and names");
}

#[test]
fn each_stated_row_gives_an_outcome_of_its_own_beside_the_scripts() {
    let stated: Vec<&Value> = rows()
        .iter()
        .filter(|row| object(row).get("stated").is_some())
        .collect();
    assert_eq!(
        stated.iter().map(|row| name(row)).collect::<Vec<_>>(),
        [
            "lane_verdict/blocked-nan",
            "lane_verdict/blocked-nan-alone",
            "lane_verdict/blocked-unassigned",
        ]
    );
    let (unassigned, nan) = stated.split_last().expect("three stated rows");
    let found = outcome(unassigned).expect("the library returns a result");
    let script = recorded(unassigned).expect("a result");
    let mut expected = list(script).to_vec();
    expected[1] = Value::Array(vec![Value::String(Text::from(
        "withheld at ['\u{378}', '\\u2028']",
    ))]);
    assert!(identical(&found, &Value::Array(expected)), "{found:?}");
    assert!(!identical(&found, script));
    for (row, written) in nan
        .iter()
        .zip(["withheld at [nan, 1, 2.5]", "withheld at [nan]"])
    {
        let reasons = list(&list(recorded(row).expect("the script returns a result"))[1]);
        assert_eq!(reasons, [Value::String(Text::from(written))]);
        assert_eq!(outcome(row), Err(Kind::Fault), "{}", name(row));
    }
}

#[test]
fn each_row_differs_from_its_control_at_one_place_and_in_outcome_unless_alike() {
    let mut wrong = Vec::new();
    for row in rows() {
        let Some(control) = object(row).get("control") else {
            assert!(
                recorded(row).is_ok(),
                "the faulting row {} names a control",
                name(row)
            );
            continue;
        };
        let control = row_named(text(control).to_str().expect("a name is UTF-8"));
        assert_eq!(function(row), function(control), "{}", name(row));
        let count = differences(field(row, "arguments"), field(control, "arguments"));
        let (found, other) = (outcome(row), outcome(control));
        let alike = same_outcome(&found.as_ref(), &other.as_ref());
        let recorded_alike = same_outcome(&recorded(row), &recorded(control));
        if count != 1 || alike != flag(row, "alike") || recorded_alike != flag(row, "alike") {
            wrong.push(format!(
                "{} against {}: {count} differences, alike {alike}, recorded alike {recorded_alike}",
                name(row),
                name(control)
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_document_without_its_commit_release_or_command_first_is_refused() {
    assert!(recorded_rows(&DOCUMENT).is_ok());
    let edited = |edit: &dyn Fn(&mut Object)| {
        let mut document = DOCUMENT.clone();
        let Value::Object(top) = &mut document else {
            panic!("the document is an object");
        };
        let Some(Value::Object(recorded)) = top.get_mut("recorded") else {
            panic!("the document holds its recording");
        };
        edit(recorded);
        recorded_rows(&document).map(<[Value]>::len)
    };
    for key in ["commit", "python", "command"] {
        assert!(
            edited(&|recorded| drop(recorded.remove(key))).is_err(),
            "{key}"
        );
        let empty = |recorded: &mut Object| recorded.insert(key, Value::String(Text::new()));
        assert!(edited(&empty).is_err(), "{key}");
    }
    let upper = |recorded: &mut Object| {
        let commit = string_of(recorded.get("commit"))
            .expect("a commit")
            .to_uppercase();
        recorded.insert("commit", Value::String(Text::from(commit)));
    };
    assert!(edited(&upper).is_err());
    assert_eq!(edited(&|_| ()), Ok(rows().len()));
    let Value::Object(top) = &*DOCUMENT else {
        panic!("the document is an object");
    };
    let mut reordered = Object::new();
    for key in ["rows", "recorded"] {
        reordered.insert(key, top.get(key).expect("a member").clone());
    }
    assert!(recorded_rows(&Value::Object(reordered)).is_err());
}

#[test]
fn a_row_whose_name_and_function_disagree_is_malformed() {
    let row = row_named("package_verdict/absent-package");
    assert_eq!(function(row), Ok("package_verdict"));
    let mut edited = row.clone();
    let Value::Object(members) = &mut edited else {
        panic!("a row is an object");
    };
    members.insert("function", Value::String(Text::from("comparison_read")));
    assert!(function(&edited).is_err());
    let panic = std::panic::catch_unwind(|| read(&edited)).expect_err("the replay refuses the row");
    assert_eq!(
        panic.downcast_ref::<String>().map(String::as_str),
        Some("the row package_verdict/absent-package is no row of comparison_read")
    );
    for row in rows() {
        assert!(function(row).is_ok(), "{}", name(row));
    }
}

#[test]
fn differences_count_a_signed_zero_and_a_reordering_as_places_of_their_own() {
    let parse = |source: &str| json::parse_unique(source).expect("JSON");
    let zero = parse(r#"{"a": 0.0, "b": 1}"#);
    assert_eq!(differences(&zero, &parse(r#"{"a": -0.0, "b": 1}"#)), 1);
    assert_eq!(differences(&zero, &parse(r#"{"a": -0.0, "b": 2}"#)), 2);
    assert_eq!(differences(&zero, &parse(r#"{"b": 1, "a": 0.0}"#)), 1);
    assert_eq!(differences(&zero, &parse(r#"{"b": 2, "a": 0.0}"#)), 2);
    assert_eq!(differences(&zero, &parse(r#"{"c": 0.0, "b": 1}"#)), 1);
    assert_eq!(differences(&zero, &parse(r#"{"b": 1, "c": 0.0}"#)), 2);
    assert_eq!(differences(&zero, &parse(r#"{"a": 0, "b": 1}"#)), 1);
    assert_eq!(differences(&zero, &parse(r#"{"b": 1}"#)), 1);
    assert_eq!(differences(&zero, &parse(r#"{"c": -0.0, "b": 1}"#)), 2);
    assert_eq!(differences(&parse("[1]"), &parse("[1, 2, 3]")), 1);
}

#[test]
fn a_fault_names_the_member_and_its_holder() {
    for (row, sentence) in [
        (
            "package_verdict/absent-package",
            "the package entry holds no package",
        ),
        (
            "package_verdict/verdicts-array",
            "the verdicts of the package entry is no object: ['safety']",
        ),
        (
            "lane_verdict/refusals-number",
            "the refusals of the lane entry cannot be iterated: 1",
        ),
        (
            "package_verdict/open-item-number",
            "the package's open and reasons joins a value that is no text: 1",
        ),
        (
            "comparison_read/entry-array",
            "the comparison entry is no object: ['missing']",
        ),
        (
            "lane_verdict/obligations-number",
            "the lane's obligations cannot hold an id: 1",
        ),
        (
            "lane_verdict/blocked-array-holding",
            "the lane's blocked is no object: ['r1']",
        ),
        (
            "lane_verdict/blocked-number",
            "the lane's blocked cannot hold an id: 1",
        ),
        (
            "lane_verdict/blocked-value-array",
            "the record's blocked holds an unhashable value: ['w']",
        ),
        (
            "comparison_read/absent-withheld",
            "the receipt's ranking holds no withheld",
        ),
        (
            "comparison_read/reason-array",
            "the comparison's reasons hold an unhashable value: ['x']",
        ),
        (
            "lane_verdict/blocked-text-array-object",
            "the record's blocked holds an unhashable value: ['x']",
        ),
        (
            "comparison_read/reasons-text-array-object",
            "the comparison's reasons hold an unhashable value: ['y']",
        ),
        (
            "lane_verdict/blocked-numbers-then-text",
            "the record's blocked holds 1 and w without an order",
        ),
        (
            "comparison_read/receipt-array",
            "the receipt of the comparison entry is no object: ['columns']",
        ),
        (
            "comparison_read/hardware-array",
            "the hardware of the receipt's columns is no object: ['label']",
        ),
        (
            "comparison_read/ranking-array",
            "the ranking of the comparison receipt is no object: ['withheld']",
        ),
        (
            "lane_verdict/blocked-text-holding",
            "the lane's blocked is no object: xr1",
        ),
        (
            "lane_verdict/blocked-bool",
            "the lane's blocked cannot hold an id: False",
        ),
        (
            "lane_verdict/blocked-is-null",
            "the lane's blocked cannot hold an id: None",
        ),
    ] {
        let refusal = read(row_named(row)).expect_err(row);
        assert_eq!(refusal.kind(), Kind::Fault, "{row}");
        assert_eq!(refusal.sentence().to_str(), Some(sentence), "{row}");
    }
}

#[test]
fn the_rows_hold_each_listed_case_and_each_kept_behavior() {
    for wanted in [
        "combine/pass-unrun",
        "combine/unrun-unrun",
        "combine/pass-pass",
        "combine/empty",
        "combine/one-fail",
        "combine/no-text",
        "demoted/pass",
        "demoted/pass-reason",
        "demoted/fail",
        "demoted/fail-reason",
        "decided/pass",
        "decided/pass-reason",
        "decided/pass-binding",
        "decided/pass-both",
        "decided/fail",
        "decided/fail-reason",
        "decided/fail-binding",
        "decided/fail-both",
        "lane_verdict/no-lane",
        "lane_verdict/missing",
        "lane_verdict/blocked",
        "lane_verdict/not-in-obligations",
        "lane_verdict/refused",
        "lane_verdict/pass",
        "lane_verdict/module-not-found",
        "lane_verdict/unrun-without-module",
        "lane_verdict/refused-other",
        "lane_verdict/blocked-numbers",
        "lane_verdict/last-stands",
        "package_verdict/no-entry",
        "package_verdict/missing",
        "package_verdict/other-package",
        "package_verdict/other-class",
        "package_verdict/other-revision",
        "package_verdict/both-bindings",
        "package_verdict/fail",
        "package_verdict/uncredited-open",
        "package_verdict/uncredited-reasons",
        "package_verdict/fail-uncredited",
        "package_verdict/pass-uncredited",
        "package_verdict/credited-other-text",
        "comparison_read/no-entry",
        "comparison_read/missing",
        "comparison_read/no-columns",
        "comparison_read/row",
        "comparison_read/outcome",
        "comparison_read/reason",
        "comparison_read/withheld",
        "comparison_read/extra",
        "comparison_read/other-revision",
        "comparison_read/patched",
        "comparison_read/label",
        "comparison_read/revision-patch-label",
        "comparison_read/reason-and-withheld-once",
        "comparison_read/extra-behind-both",
    ] {
        row_named(wanted);
    }
    let blocked = recorded(row_named("lane_verdict/blocked-numbers")).expect("a result");
    assert_eq!(
        list(&list(blocked)[1]),
        [Value::String(Text::from("withheld at [1, 2.5]"))]
    );
    let kept: Vec<&Value> = rows()
        .iter()
        .filter(|row| object(row).get("kept").is_some())
        .collect();
    let inputs = [
        r#"lane_verdict/obligations-object obligations {"r1": 1}"#,
        r#"lane_verdict/obligations-text obligations "xr1y""#,
        r#"lane_verdict/refused-number-record record 1"#,
        r#"lane_verdict/refusals-empty-object refusals {}"#,
        r#"lane_verdict/refusals-empty-text refusals """#,
        r#"lane_verdict/blocked-array blocked ["r9"]"#,
        r#"lane_verdict/blocked-text blocked "xr9""#,
        r#"package_verdict/credited-text credited "no""#,
        r#"package_verdict/open-text open "ba""#,
        r#"package_verdict/open-object open {"k2": 1, "k1": 2}"#,
        r#"package_verdict/uncredited-reasons-text reasons "yx""#,
        r#"comparison_read/no-columns-text-reasons reasons "yx""#,
        r#"comparison_read/reasons-object reasons {"k2": 1, "k1": 2}"#,
        r#"comparison_read/withheld-as-text withheld "ba""#,
        r#"comparison_read/withheld-as-object withheld {"k2": 1, "k1": 2}"#,
        r#"comparison_read/reasons-as-text reasons "yx""#,
        r#"lane_verdict/blocked-array-of-three blocked ["r9", "r0", "r8"]"#,
        r#"lane_verdict/blocked-array-unsorted blocked ["r9", "r8", "r7", "r0"]"#,
    ];
    assert_eq!(kept.len(), inputs.len());
    for (row, line) in kept.iter().zip(inputs) {
        let mut parts = line.splitn(3, ' ');
        let (wanted, key) = (parts.next().expect("a name"), parts.next().expect("a key"));
        let input = json::parse_unique(parts.next().expect("a value")).expect("JSON");
        assert_eq!(name(row), wanted);
        let held = nested(field(row, "arguments"), key);
        assert_eq!(held, Some(&input), "{wanted}");
    }
    for row in [
        "lane_verdict/absent-id",
        "lane_verdict/absent-job",
        "lane_verdict/job-array",
        "lane_verdict/job-object",
        "lane_verdict/module-array",
        "lane_verdict/module-object",
        "lane_verdict/entry-array",
        "package_verdict/entry-array",
        "comparison_read/entry-array",
        "comparison_read/receipt-array",
        "lane_verdict/refusal-text",
        "lane_verdict/absent-receipt",
        "lane_verdict/absent-judge",
        "lane_verdict/absent-obligations",
        "lane_verdict/absent-refusals",
        "lane_verdict/refusal-without-code",
        "lane_verdict/refusal-without-reason",
        "package_verdict/absent-package",
        "package_verdict/absent-class",
        "package_verdict/absent-revision",
        "package_verdict/absent-verdicts",
        "package_verdict/absent-item",
        "package_verdict/absent-credited",
        "package_verdict/absent-open",
        "package_verdict/absent-reasons",
        "comparison_read/absent-receipt",
        "comparison_read/no-columns-absent-verdict",
        "comparison_read/no-columns-absent-reasons",
        "comparison_read/absent-hardware",
        "comparison_read/absent-label",
        "comparison_read/absent-revision",
        "comparison_read/absent-patch",
        "comparison_read/absent-reasons",
        "comparison_read/absent-ranking",
        "comparison_read/absent-withheld",
        "comparison_read/absent-rows",
        "comparison_read/absent-outcomes",
        "comparison_read/absent-class",
        "comparison_read/absent-key",
        "lane_verdict/blocked-number",
        "lane_verdict/blocked-bool",
        "lane_verdict/blocked-is-null",
        "lane_verdict/obligations-number",
        "lane_verdict/obligations-bool",
        "lane_verdict/obligations-null",
        "lane_verdict/blocked-array-holding",
        "lane_verdict/blocked-text-holding",
        "lane_verdict/blocked-at-array",
        "lane_verdict/blocked-at-text",
        "lane_verdict/blocked-at-number",
        "lane_verdict/blocked-at-null",
        "lane_verdict/blocked-value-array",
        "lane_verdict/blocked-value-object",
        "lane_verdict/blocked-text-and-number",
        "lane_verdict/blocked-nan",
        "lane_verdict/refusals-number",
        "package_verdict/open-number",
        "package_verdict/reasons-bool",
        "comparison_read/reasons-number",
        "comparison_read/no-columns-number-reasons",
        "package_verdict/raw-number",
        "package_verdict/open-item-number",
        "comparison_read/no-columns-reason-number",
        "comparison_read/reason-array",
        "comparison_read/withheld-object",
    ] {
        assert_eq!(outcome(row_named(row)), Err(Kind::Fault), "{row}");
    }
}
