#![cfg(target_os = "linux")]
//! Cases that hold the committed GenMC declaration, `verification/genmc/expected.json`, to the kernel
//! package it names, the RC11 litmus tests, the obligation catalog and the production sources of the
//! checkout this executable was built from. The checkout is read-only to every case; a case that checks
//! an edited source writes the edit into a scratch checkout of its own.

mod text;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::text::{Text, newlines};

pub(crate) const DECLARATION: &str = "verification/genmc/expected.json";

pub(crate) static ROOT: LazyLock<PathBuf> = LazyLock::new(|| {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout's top resolves")
});

pub(crate) static EXPECTED: LazyLock<Value> = LazyLock::new(|| parsed(DECLARATION));

/// `read_repo` decodes the file at `path` under the checkout as UTF-8 and reads `\r\n` and a lone `\r`
/// as `\n`.
pub(crate) fn read_repo(path: &str) -> String {
    fs::read_to_string(ROOT.join(path))
        .map(newlines)
        .unwrap_or_else(|error| panic!("{path}: {error}"))
}

pub(crate) fn parsed(path: &str) -> Value {
    json::parse(&read_repo(path)).unwrap_or_else(|error| panic!("{path}: {error}"))
}

pub(crate) fn object(value: &Value) -> &Object {
    match value {
        Value::Object(object) => object,
        other => panic!("an object, not {other:?}"),
    }
}

pub(crate) fn member<'v>(value: &'v Value, key: &str) -> &'v Value {
    object(value)
        .get(key)
        .unwrap_or_else(|| panic!("no member {key} in {value:?}"))
}

pub(crate) fn has(value: &Value, key: &str) -> bool {
    object(value).get(key).is_some()
}

pub(crate) fn array(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("an array, not {other:?}"),
    }
}

pub(crate) fn string(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("a text of UTF-8"),
        other => panic!("a string, not {other:?}"),
    }
}

pub(crate) fn text(value: &str) -> Value {
    Value::String(Text::from(value))
}

pub(crate) fn texts(values: &[&str]) -> Value {
    Value::Array(values.iter().map(|value| text(value)).collect())
}

pub(crate) fn members(value: &Value) -> Vec<(&str, &Value)> {
    object(value)
        .iter()
        .map(|(key, value)| (key.to_str().expect("a key of UTF-8"), value))
        .collect()
}

pub(crate) fn package() -> &'static str {
    string(member(&EXPECTED, "package"))
}

pub(crate) fn entries() -> Vec<(&'static str, &'static Value)> {
    array(member(&EXPECTED, "bindings"))
        .iter()
        .map(|entry| (string(member(entry, "id")), entry))
        .collect()
}

pub(crate) fn entry(id: &str) -> &'static Value {
    entries()
        .into_iter()
        .find_map(|(name, entry)| (name == id).then_some(entry))
        .unwrap_or_else(|| panic!("no binding entry {id}"))
}
