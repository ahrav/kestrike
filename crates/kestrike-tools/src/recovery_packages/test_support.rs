//! The example helpers read `scripts/recovery-package-lines.json` from the repository at runtime.

use std::sync::LazyLock;

use super::measure::{Line, Lines};
use super::{Injection, WITNESS};
use crate::hit_gate::test_support::top;
use crate::json::{self, Value};
use crate::text::Text;

pub(crate) const LINES: &str = "scripts/recovery-package-lines.json";

pub(crate) fn lines_file() -> Vec<u8> {
    let path = top().join(LINES);
    std::fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

static EXAMPLE: LazyLock<Value> = LazyLock::new(|| {
    let data = lines_file();
    json::parse(std::str::from_utf8(&data).expect("the lines file is UTF-8"))
        .expect("the lines file is JSON")
});

/// `detail` strips the required `{name} ` prefix from the example line.
pub(crate) fn detail(name: &str) -> String {
    let Value::Object(example) = &*EXAMPLE else {
        panic!("the lines file is an object");
    };
    let Some(Value::String(line)) = example.get(name) else {
        panic!("the lines file holds the line {name}");
    };
    let line = line.to_str().expect("an example line is UTF-8");
    line.strip_prefix(&format!("{name} "))
        .unwrap_or_else(|| panic!("the line {name} starts with its name"))
        .to_owned()
}

pub(crate) fn retained(run: &str) -> String {
    let detail = detail("retained");
    let legs = "authority fixture coverage harness";
    assert!(detail.contains(legs), "the retained line names its legs");
    let detail = detail
        .strip_suffix(" episode e")
        .expect("the retained line ends with its episode")
        .replace(legs, "authority restart coverage fenced");
    format!("{detail} episode {run}")
}

/// The checkpoint the persisted line captures.
pub(crate) fn captured() -> String {
    let persisted = detail("persisted");
    let (captured, _) = persisted
        .split_once(" installed")
        .expect("the persisted line holds its installed count");
    captured.to_owned()
}

pub(crate) fn example(injection: Injection, name: &str, run: &str) -> String {
    match name {
        "retained" => retained(run),
        "injection" => detail(injection.label()),
        name if WITNESS.contains(&name) => detail(name),
        other => panic!("{other} names no line of a repeat"),
    }
}

/// The example lines of `injection` in the order a case prints them: the injection's line, then the
/// persisted, the retained and the residual line.
pub(crate) fn lines(injection: Injection, run: &str) -> Lines {
    let line = |name: &str, position: usize| Line {
        detail: Text::from(example(injection, name, run)),
        position,
    };
    Lines {
        injection: line("injection", 0),
        persisted: line("persisted", 1),
        retained: line("retained", 2),
        residual: line("residual", 3),
    }
}
