//! The ledger, evidence and receipt readers share these value accessors.

use crate::json::{Integer, Object, Text, Value};

static NULL: Value = Value::Null;

pub fn member<'a>(value: &'a Value, key: &str) -> &'a Value {
    object(value).map_or(&NULL, |object| held(object, key))
}

pub fn held<'a>(object: &'a Object, key: &str) -> &'a Value {
    object.get(key).unwrap_or(&NULL)
}

pub fn object(value: &Value) -> Option<&Object> {
    match value {
        Value::Object(object) => Some(object),
        _ => None,
    }
}

pub fn string(value: &Value) -> Option<&Text> {
    match value {
        Value::String(text) => Some(text),
        _ => None,
    }
}

pub fn whole(value: &Value) -> Option<&Integer> {
    match value {
        Value::Integer(integer) => Some(integer),
        _ => None,
    }
}

pub fn cut(text: &Text, most: usize) -> Text {
    Text::from_code_points(text.code_points().take(most)).expect("the code points of a text")
}
