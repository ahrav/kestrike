use crate::json::{self, Object, Value};

/// 2026-11-20T22:58:00Z.
pub(super) fn fixed() -> i64 {
    1_795_215_480
}

pub(super) fn object(source: &str) -> Object {
    let Value::Object(object) = json::parse(source).expect("JSON") else {
        panic!("an object");
    };
    object
}
