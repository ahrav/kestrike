//! Each event's admitted input comes from its recorded row.

use std::ffi::OsString;
use std::sync::LazyLock;

use super::run;
use crate::json::{self, Object, Value};

pub(super) static DOCUMENT: LazyLock<Value> =
    LazyLock::new(|| json::parse(include_str!("gate_recorded.json")).unwrap());

pub(super) fn object(value: &Value) -> &Object {
    let Value::Object(obj) = value else {
        panic!("expected object")
    };
    obj
}

pub(super) fn field<'a>(v: &'a Value, key: &str) -> &'a Value {
    object(v)
        .get(key)
        .unwrap_or_else(|| panic!("missing {key}"))
}

pub(super) fn ascii_or_utf8(value: &Value) -> &str {
    let Value::String(s) = value else {
        panic!("expected string")
    };
    s.to_str().unwrap()
}

pub(super) fn items(v: &Value) -> &[Value] {
    let Value::Array(a) = v else {
        panic!("expected array")
    };
    a
}

pub(super) fn event_jobs(event: &str) -> Object {
    let row = items(field(&DOCUMENT, "rows"))
        .iter()
        .find(|r| ascii_or_utf8(field(r, "name")) == event)
        .unwrap();
    let Value::Object(jobs) = json::parse(ascii_or_utf8(field(row, "results"))).unwrap() else {
        panic!("expected jobs")
    };
    jobs
}

pub(super) fn execute(args: &[&str], results: Option<&[u8]>) -> (u8, String, String) {
    let args = args.iter().map(OsString::from).collect::<Vec<_>>();
    let (mut out, mut err) = (vec![], vec![]);
    let code = run(&args, results, &mut out, &mut err);
    (
        code,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

pub(super) static SHAPES: LazyLock<Value> =
    LazyLock::new(|| json::parse(include_str!("shapes_recorded.json")).unwrap());

pub(super) fn recorded_rows(function: &str) -> Vec<&'static Value> {
    items(field(&SHAPES, "rows"))
        .iter()
        .filter(|row| ascii_or_utf8(field(row, "fn")) == function)
        .collect()
}

pub(super) fn args(row: &Value) -> &[Value] {
    items(field(row, "args"))
}

pub(super) fn case(row: &Value) -> &str {
    ascii_or_utf8(field(row, "case"))
}
