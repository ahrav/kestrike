//! Each row of `verdict_recorded.json` holds a function, its arguments and the outcome the recorded
//! command read from the script: a `result`, or the class of the exception it `raised`, which the
//! library gives as a fault. `alike` marks a row whose outcome equals that of the row its `control`
//! names. `stated` marks a row where the library's outcome differs from the script's.

use std::sync::LazyLock;

use super::{LaneEntry, combine, comparison_read, decided, demoted, lane_verdict, package_verdict};
use crate::hit_gate::{Kind, Refusal};
use crate::json::{self, Object, Value};
use crate::python::same;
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

fn outcome(row: &Value) -> Result<Value, Kind> {
    let arguments = field(row, "arguments");
    let argument = |key: &str| field(arguments, key);
    let entry = || object(arguments).get("entry");
    let refused = |refusal: Refusal| refusal.kind();
    match name(row).split('/').next() {
        Some("combine") => Ok(Value::String(Text::from(combine(list(argument(
            "verdicts",
        )))))),
        Some("demoted") => Ok(demoted(argument("verdict"), list(argument("reasons")))),
        Some("decided") => {
            let (verdict, reasons) = decided(
                argument("verdict"),
                list(argument("binding")),
                list(argument("reasons")),
            );
            Ok(pair(verdict, reasons))
        }
        Some("lane_verdict") => lane_verdict(
            text(argument("record_id")),
            &lanes(argument("lanes")),
            object(argument("catalog")),
        )
        .map(|(verdict, reasons, identity)| {
            Value::Array(vec![verdict, Value::Array(reasons), identity])
        })
        .map_err(refused),
        Some("package_verdict") => package_verdict(
            entry(),
            text(argument("item")),
            text(argument("revision")),
            text(argument("package")),
            text(argument("class")),
        )
        .map(|(verdict, reasons)| pair(verdict, reasons))
        .map_err(refused),
        Some("comparison_read") => {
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
            .map_err(refused)
        }
        other => panic!("no function for the row {other:?}"),
    }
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

fn differences(left: &Value, right: &Value) -> usize {
    match (left, right) {
        (Value::Object(left), Value::Object(right)) => {
            let only = |one: &'_ Object, other: &Object| -> Vec<Value> {
                one.iter()
                    .filter(|(key, _)| other.get_text(key).is_none())
                    .map(|(_, value)| value.clone())
                    .collect()
            };
            let (left_only, right_only) = (only(left, right), only(right, left));
            let shared: usize = left
                .iter()
                .filter_map(|(key, value)| {
                    right.get_text(key).map(|other| differences(value, other))
                })
                .sum();
            let renamed = matches!((left_only.as_slice(), right_only.as_slice()), ([one], [other]) if one == other);
            shared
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
        _ => usize::from(
            std::mem::discriminant(left) != std::mem::discriminant(right) || !same(left, right),
        ),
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
    assert!(rows().len() > 200, "{} rows", rows().len());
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
    let reason = Value::String(Text::from("withheld at ['\u{378}', '\\u2028']"));
    assert_eq!(list(&list(&found)[1]), [reason]);
    assert!(!identical(&found, recorded(unassigned).expect("a result")));
    for row in nan {
        let reasons = list(&list(recorded(row).expect("the script returns a result"))[1]);
        assert!(
            text(&reasons[0])
                .to_str()
                .is_some_and(|reason| reason.contains("nan")),
            "{reasons:?}"
        );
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
fn the_rows_hold_each_listed_case_and_the_three_kept_behaviors() {
    for wanted in [
        "combine/pass-unrun",
        "combine/unrun-unrun",
        "combine/pass-pass",
        "combine/empty",
        "combine/one-fail",
        "combine/no-text",
        "decided/pass-both",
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
        "package_verdict/other-revision",
        "package_verdict/both-bindings",
        "package_verdict/fail-uncredited",
        "package_verdict/pass-uncredited",
        "package_verdict/credited-other-text",
        "comparison_read/no-entry",
        "comparison_read/missing",
        "comparison_read/no-columns",
        "comparison_read/row",
        "comparison_read/outcome",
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
    let kept: Vec<&str> = rows()
        .iter()
        .filter(|row| object(row).get("kept").is_some())
        .map(name)
        .collect();
    assert_eq!(
        kept,
        [
            "lane_verdict/obligations-text",
            "lane_verdict/refusals-empty-object",
            "lane_verdict/refusals-empty-text",
            "package_verdict/open-text",
        ]
    );
    for function in ["lane_verdict", "package_verdict", "comparison_read"] {
        let faults = rows()
            .iter()
            .filter(|row| name(row).starts_with(function) && recorded(row).is_err())
            .count();
        assert!(faults > 15, "{function}: {faults} faulting rows");
    }
}
