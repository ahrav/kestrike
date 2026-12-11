use super::{Code, Verdict, parse};
use crate::json::{Object, Value};

pub(crate) fn value(document: &str) -> Value {
    parse(document.as_bytes()).expect("the case's document parses")
}

pub(crate) fn object(document: &str) -> Object {
    match value(document) {
        Value::Object(object) => object,
        other => panic!("{other:?} is no object"),
    }
}

/// Tests use `told` to check the verdict code and compare the full detail text.
pub(crate) fn told(verdict: &Verdict) -> (Code, String) {
    (verdict.code(), verdict.detail().to_string())
}
