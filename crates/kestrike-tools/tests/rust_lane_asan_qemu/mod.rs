#![cfg(target_os = "linux")]

mod asan;
mod fixture;
mod preflight;
mod qemu;

pub(crate) use fixture::install_unsanitized;

use std::path::Path;
use std::time::Duration;

use kestrike_tools::json::{self, Value};
use regex::Regex;

use crate::pre_push_checks::push::top;
use crate::rust_lane::{LIMIT, Lane};
use crate::rust_lane_hosts::new_file;
use crate::rust_lane_workflows::workflow::{WORKFLOW, read, workflow_jobs};

const SCRIPT: &str = "scripts/rust-lane.sh";
const INVENTORY: &str = "scripts/test-inventory.json";
const PORTABLE: &str = "x86_64-unknown-linux-gnu-x86-64-v2";
const BUILT: &str = "aarch64-unknown-linux-gnu-neoverse-v2";
const GENERATED: &str = "crates/spdk-sys/src/generated";
const TARGET: &str = "x86_64-unknown-linux-gnu";
const TWO_MINUTES: Duration = Duration::from_secs(120);

fn parsed(text: &str) -> Value {
    json::parse_unique(text).unwrap_or_else(|error| panic!("invalid JSON {text:?}: {error:?}"))
}

fn member<'a>(value: &'a Value, name: &str) -> &'a Value {
    let Value::Object(fields) = value else {
        panic!("expected an object: {value:?}")
    };
    fields
        .get(name)
        .unwrap_or_else(|| panic!("missing {name}: {value:?}"))
}

fn as_str(value: &Value) -> &str {
    let Value::String(text) = value else {
        panic!("expected a string: {value:?}")
    };
    text.to_str().expect("a UTF-8 string")
}

fn string<'a>(value: &'a Value, name: &str) -> &'a str {
    as_str(member(value, name))
}

fn array(value: &Value) -> &[Value] {
    let Value::Array(items) = value else {
        panic!("expected an array: {value:?}")
    };
    items
}

fn strings(value: &Value) -> Vec<&str> {
    array(value).iter().map(as_str).collect()
}

fn number(value: &Value, name: &str) -> usize {
    let Value::Integer(value) = member(value, name) else {
        panic!("expected an integer: {name}")
    };
    value.to_string().parse().expect("a nonnegative count")
}

fn file(path: impl AsRef<Path>) -> String {
    let path = path.as_ref();
    std::fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

#[track_caller]
fn contains(text: &str, part: &str) {
    assert!(text.contains(part), "missing {part:?} from:\n{text}");
}

fn minutes(script: &str, lane: &str, step: &str) -> u64 {
    let pattern = format!("(?m)^{lane}_{step}_MINUTES=([0-9]+)$");
    let captures: Vec<_> = Regex::new(&pattern)
        .unwrap()
        .captures_iter(script)
        .collect();
    assert_eq!(captures.len(), 1, "expected one {lane}_{step}_MINUTES");
    captures[0][1].parse().unwrap()
}

fn listing(sections: &[(&str, &[&str])]) -> String {
    use std::fmt::Write;
    let mut text = String::new();
    for (header, cases) in sections {
        writeln!(text, "{header}").unwrap();
        for case in *cases {
            writeln!(text, "{case}: test").unwrap();
        }
        writeln!(text, "\n{} tests, 0 benchmarks", cases.len()).unwrap();
    }
    text
}

fn ignored<'a>(registry: &'a Value, target: &str, configs: &[&str]) -> Vec<&'a str> {
    let mut cases: Vec<_> = array(member(registry, "rows"))
        .iter()
        .filter(|row| string(row, "target") == target && configs.contains(&string(row, "cfg")))
        .map(|row| string(row, "id"))
        .collect();
    cases.sort_unstable();
    cases
}
