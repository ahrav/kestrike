use std::sync::LazyLock;

use super::check_identity;
use crate::genmc::refusal::Error;
use crate::json::{self, Integer, Object, Value};
use crate::text::Text;

pub(in crate::verus) static RECORDED: LazyLock<Object> =
    LazyLock::new(|| {
        match json::parse_unique(include_str!("identity_recorded.json"))
            .expect("the recorded document is JSON")
        {
            Value::Object(document) => document,
            other => panic!("the recorded document is an object, not {other:?}"),
        }
    });

pub(in crate::verus) fn items(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("an array, not {other:?}"),
    }
}

pub(in crate::verus) fn members(value: &Value) -> &Object {
    match value {
        Value::Object(members) => members,
        other => panic!("an object, not {other:?}"),
    }
}

pub(in crate::verus) fn at<'a>(object: &'a Object, key: &str) -> &'a Value {
    object
        .get(key)
        .unwrap_or_else(|| panic!("the object holds {key}"))
}

pub(in crate::verus) fn utf8(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("a recorded text is UTF-8"),
        other => panic!("a string, not {other:?}"),
    }
}

pub(in crate::verus) fn head() -> &'static Object {
    members(at(&RECORDED, "recorded"))
}

pub(in crate::verus) fn rows() -> impl Iterator<Item = &'static Object> {
    items(at(&RECORDED, "rows")).iter().map(members)
}

fn checks() -> impl Iterator<Item = &'static Object> {
    items(at(&RECORDED, "checks")).iter().map(members)
}

pub(in crate::verus) fn named(
    rows: impl Iterator<Item = &'static Object>,
    name: &str,
) -> &'static Object {
    rows.into_iter()
        .find(|row| utf8(at(row, "name")) == name)
        .unwrap_or_else(|| panic!("the document records {name}"))
}

pub(in crate::verus) fn text(text: &str) -> Value {
    Value::String(Text::from(text))
}

fn judged(row: &Object) -> Value {
    let mut result = Object::new();
    match check_identity(at(row, "expected"), at(row, "record")) {
        Ok(()) => result.insert("admitted", Value::Bool(true)),
        Err(Error::Refusal(refusal)) => {
            result.insert("refused", text(&refusal.to_string()));
            result.insert(
                "code",
                Value::Integer(Integer::from(u64::from(refusal.code().exit()))),
            );
        }
        Err(error) => panic!("{}: {error}", utf8(at(row, "name"))),
    }
    Value::Object(result)
}

fn recorded_judgment(row: &Object) -> Value {
    let mut result = Object::new();
    for key in ["admitted", "refused", "code"] {
        if let Some(value) = row.get(key) {
            result.insert(key, value.clone());
        }
    }
    Value::Object(result)
}

fn check(names: &[&str]) {
    for name in names {
        let row = named(checks(), name);
        assert_eq!(
            json::line(&judged(row)),
            json::line(&recorded_judgment(row)),
            "{name}"
        );
    }
}

const ON_THE_PIN: [&str; 5] = [
    "record-declared",
    "drift-install",
    "install-no-object",
    "install-absent",
    "install-without-sha256",
];

const MEMBERS: [&str; 18] = [
    "drift-version",
    "drift-commit",
    "drift-toolchain",
    "platform-drift",
    "pin-equal-by-number",
    "pin-equal-to-a-boolean",
    "pin-a-number-and-its-text",
    "toolchain-repr",
    "drift-z3",
    "two-drifts-version-and-z3",
    "two-drifts-commit-and-toolchain",
    "two-drifts-toolchain-and-platform",
    "two-drifts-platform-and-z3",
    "two-drifts-z3-and-an-empty-path",
    "z3-a-number",
    "z3-null",
    "z3-without-the-space",
    "z3-a-longer-release",
];

const NO_OBJECT: [&str; 3] = [
    "record-a-list",
    "record-null",
    "verus-a-text-and-a-record-null",
];

const VERIFIER_PATH: [&str; 7] = [
    "binary-path-a-number",
    "binary-path-empty",
    "binary-no-path",
    "binary-null",
    "binary-path-bare",
    "binary-path-relative",
    "two-drifts-a-relative-path-and-the-solver-path",
];

const SOLVER_PATH: [&str; 7] = [
    "drift-solver-path-elsewhere",
    "drift-solver-path-null",
    "solver-path-at-the-root",
    "solver-path-under-two-slashes",
    "solver-path-under-many-slashes",
    "solver-path-spelled-twice",
    "solver-path-a-number",
];

#[test]
fn check_identity_refuses_an_install_off_the_pin() {
    check(&ON_THE_PIN);
}

#[test]
fn check_identity_refuses_each_member_that_differs_from_its_pin() {
    check(&MEMBERS);
}

/// `verus-a-text-and-a-record-null` pairs a declared `verus` that is no object with a record that is
/// none, so the record's refusal holds only while its check runs ahead of the first pin's read.
#[test]
fn check_identity_refuses_a_record_that_is_no_object_ahead_of_its_pins() {
    check(&NO_OBJECT);
}

#[test]
fn check_identity_refuses_a_record_that_names_no_absolute_verifier_path() {
    check(&VERIFIER_PATH);
}

#[test]
fn check_identity_refuses_a_solver_path_beside_no_verifier() {
    check(&SOLVER_PATH);
}

#[test]
fn each_recorded_check_has_its_rule() {
    let mut ruled: Vec<&str> = [
        &ON_THE_PIN[..],
        &MEMBERS,
        &NO_OBJECT,
        &VERIFIER_PATH,
        &SOLVER_PATH,
    ]
    .concat();
    let mut recorded: Vec<&str> = checks().map(|row| utf8(at(row, "name"))).collect();
    assert_eq!(recorded.len(), 40, "the checks are the reviewed set");
    ruled.sort_unstable();
    recorded.sort_unstable();
    assert_eq!(ruled, recorded);
}
