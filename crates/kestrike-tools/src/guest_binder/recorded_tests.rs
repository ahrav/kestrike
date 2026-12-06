//! Each row of `console_recorded.json` holds an input and the values the recorder read for it; the cases
//! compute the same values here and compare them.

use std::sync::LazyLock;

use super::{
    console_entries, console_exit, console_lines, console_ready, console_reports, console_summary,
    exit_code, kind, namespace_gaps, namespace_ids, ordered, overflowed, passing_summary,
    summary_line,
};
use crate::json::{self, Object, Value};
use crate::text::Text;

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("console_recorded.json")).expect("the document is JSON") {
        Value::Object(document) => document,
        other => panic!("the document is an object, not {other:?}"),
    }
});

/// A text held as `{"packed": segments}` is its segments joined, `[c, n]` standing for `n` of `c`.
fn unpacked(value: &Value) -> Value {
    match value {
        Value::Object(object) => match object.get("packed") {
            Some(Value::Array(segments)) if object.len() == 1 => {
                Value::String(Text::from(segments.iter().map(segment).collect::<String>()))
            }
            _ => {
                let mut members = Object::new();
                for (key, member) in object.iter() {
                    members.insert(key.clone(), unpacked(member));
                }
                Value::Object(members)
            }
        },
        Value::Array(items) => Value::Array(items.iter().map(unpacked).collect()),
        other => other.clone(),
    }
}

fn segment(value: &Value) -> String {
    match value {
        Value::String(text) => text_str(text).to_owned(),
        Value::Array(run) => match run.as_slice() {
            [Value::String(character), Value::Integer(count)] => text_str(character)
                .repeat(count.to_string().parse().expect("a run's count is a usize")),
            _ => panic!("a run is a character and a count: {run:?}"),
        },
        other => panic!("a segment is a text or a run, not {other:?}"),
    }
}

fn text_str(text: &Text) -> &str {
    text.to_str()
        .expect("a console's text holds no lone surrogate")
}

fn rows(member: &str) -> Vec<Object> {
    let Some(Value::Array(rows)) = RECORDED.get(member) else {
        panic!("the document holds the array {member}");
    };
    rows.iter()
        .map(|row| match unpacked(row) {
            Value::Object(row) => row,
            other => panic!("a row is an object, not {other:?}"),
        })
        .collect()
}

fn field<'a>(row: &'a Object, key: &str) -> &'a Value {
    row.get(key)
        .unwrap_or_else(|| panic!("the row {:?} holds {key}", row.get("name")))
}

fn strings(value: &Value) -> Vec<&str> {
    match value {
        Value::Array(items) => items
            .iter()
            .map(|item| match item {
                Value::String(text) => text_str(text),
                other => panic!("an item is a text, not {other:?}"),
            })
            .collect(),
        other => panic!("a list of texts, not {other:?}"),
    }
}

fn listed<S: AsRef<str>>(texts: &[S]) -> Value {
    Value::Array(
        texts
            .iter()
            .map(|text| Value::String(Text::from(text.as_ref())))
            .collect(),
    )
}

fn optional(text: Option<&str>) -> Value {
    text.map_or(Value::Null, |text| Value::String(Text::from(text)))
}

fn integer(code: Option<i32>) -> Value {
    code.map_or(Value::Null, |code| {
        json::parse(&code.to_string()).expect("an i32's digits are JSON")
    })
}

fn inventory(row: &Object) -> Result<Vec<Text>, super::Fault> {
    let Value::String(text) = field(row, "inventory") else {
        panic!("an inventory row holds its text");
    };
    match json::parse(text_str(text)).expect("an inventory is JSON") {
        Value::Object(inventory) => namespace_ids(inventory.get("qemu")),
        other => panic!("an inventory is an object, not {other:?}"),
    }
}

fn committed_ids() -> Vec<Text> {
    let row = rows("inventories")
        .into_iter()
        .find(|row| *field(row, "name") == Value::String(Text::from("the committed entry")))
        .expect("the document holds the committed entry");
    let ids = inventory(&row).expect("the committed entry gives ids");
    assert_eq!(ids.len(), 8);
    ids
}

#[test]
fn the_document_names_what_it_recorded_the_commit_the_interpreter_and_the_recorder() {
    let (first, _) = RECORDED.iter().next().expect("the document has a member");
    assert_eq!(*first, "recorded");
    let Some(Value::Object(recorded)) = RECORDED.get("recorded") else {
        panic!("the document's first member is an object");
    };
    let text = |key: &str| match recorded.get(key) {
        Some(Value::String(text)) => text_str(text),
        other => panic!("{key} is a text, not {other:?}"),
    };
    assert_eq!(
        text("of"),
        "the console readers of scripts/guest-binder.py and the namespace witnesses its load builds \
         from scripts/test-inventory.json"
    );
    assert_eq!(text("commit"), "dce2c7822fa48e9941999c8201aa0371cbcfecdd");
    assert_eq!((text("python"), text("unicode")), ("3.9.25", "13.0.0"));
    assert_eq!(
        text("command"),
        "python3 -I -B recorder.py dce2c7822fa48e9941999c8201aa0371cbcfecdd console_recorded.json"
    );
    assert_eq!(
        text("recorder_sha256"),
        "527caf3b97dd08c18db8fd2cf1859c40f58bb68cadcf603772ea837ba28a5d8f"
    );
}

#[test]
fn the_document_holds_a_console_of_each_mode_of_the_fake_qemu() {
    let consoles = rows("consoles");
    let fakes: Vec<&str> = consoles
        .iter()
        .filter_map(|row| match field(row, "name") {
            Value::String(name) => text_str(name).strip_prefix("fake "),
            other => panic!("a row's name is a text, not {other:?}"),
        })
        .collect();
    assert_eq!(
        fakes,
        [
            "pass",
            "stubborn",
            "silent",
            "closed",
            "flood",
            "stall",
            "crash",
            "unrefused",
            "unbound",
            "unclaimed",
            "unreleased",
            "namespace-tools",
            "namespace-missing",
            "namespace-substituted",
            "namespace-failed",
            "namespace-timeout",
            "namespace-duplicate",
            "namespace-overflow-duplicate",
            "namespace-overflow-unexpected",
            "zero",
            "malformed-exit ''",
            "malformed-exit '--1'",
            "malformed-exit '99999999'",
            "double-exit",
            "guest-exit",
            "late-flood",
            "linger",
            "qemu-exit",
        ]
    );
    assert_eq!(consoles.len(), 110);
    assert_eq!(rows("reports").len(), 29);
    assert_eq!(rows("inventories").len(), 37);
}

#[test]
fn the_constants_are_the_recorded_ones() {
    let Some(Value::Object(constants)) = RECORDED.get("constants") else {
        panic!("the document holds its constants");
    };
    let number = |value: usize| json::parse(&value.to_string()).expect("a count is JSON");
    assert_eq!(
        constants.get("PREFIX"),
        Some(&optional(Some(super::PREFIX)))
    );
    assert_eq!(
        constants.get("PASSING"),
        Some(&optional(Some(super::PASSING)))
    );
    assert_eq!(
        constants.get("REPORT_BOUND"),
        Some(&number(super::REPORT_BOUND))
    );
    assert_eq!(
        constants.get("CONSOLE_BYTES"),
        Some(&number(super::CONSOLE_BYTES))
    );
    assert_eq!(
        constants.get("LINE_CHARS"),
        Some(&number(super::LINE_CHARS))
    );
    assert_eq!(constants.get("REPORTS"), Some(&listed(&super::REPORTS)));
    assert_eq!(
        constants.get("EXIT_CODE"),
        Some(&optional(Some("-?[0-9]{1,3}")))
    );
    assert_eq!(super::EXIT_CODE.as_str(), r"\A-?[0-9]{1,3}\z");
}

#[test]
fn every_recorded_console_reads_as_the_recorder_read_it() {
    let ids = committed_ids();
    for row in rows("consoles") {
        let name = field(&row, "name");
        let lines = match row.get("text") {
            Some(Value::String(text)) => console_lines(text_str(text)),
            Some(other) => panic!("the text of {name:?} is a text, not {other:?}"),
            None => strings(field(&row, "lines")),
        };
        let expect = |key: &str, value: Value| {
            assert_eq!(value, *field(&row, key), "{key} of {name:?}");
        };
        expect("lines", listed(&lines));
        let entries = console_entries(&lines);
        let named =
            |pairs: Vec<[&str; 2]>| Value::Array(pairs.iter().map(|pair| listed(pair)).collect());
        expect(
            "entries",
            named(
                entries
                    .iter()
                    .map(|&(found, report)| [found.as_str(), report])
                    .collect(),
            ),
        );
        expect(
            "kinds",
            named(
                entries
                    .iter()
                    .map(|&(_, report)| [kind(report, false).as_str(), kind(report, true).as_str()])
                    .collect(),
            ),
        );
        let codes: Vec<&str> = entries
            .iter()
            .map(|&(_, report)| exit_code(report))
            .collect();
        expect("exit_codes", listed(&codes));
        expect(
            "summary_lines",
            Value::Array(
                lines
                    .iter()
                    .map(|line| Value::Bool(summary_line(line)))
                    .collect(),
            ),
        );
        let reports = console_reports(&lines);
        expect("reports", listed(&reports));
        expect("ready", optional(console_ready(&lines)));
        expect("exit", integer(console_exit(&lines)));
        let summary = console_summary(&lines);
        expect("summary", listed(&summary));
        expect("passing", Value::Bool(passing_summary(&summary)));
        expect("overflowed", Value::Bool(overflowed(&lines)));
        let kept = &reports[..reports.len().min(super::REPORT_BOUND)];
        expect("ordered", Value::Bool(ordered(kept)));
        expect("gaps", listed(&namespace_gaps(kept, &ids)));
        let all: Vec<&str> = entries.iter().map(|&(_, report)| report).collect();
        expect("entry_gaps", listed(&namespace_gaps(&all, &ids)));
    }
}

#[test]
fn every_recorded_report_list_is_judged_as_the_recorder_judged_it() {
    let ids = committed_ids();
    for row in rows("reports") {
        let name = field(&row, "name");
        let reports = strings(field(&row, "reports"));
        assert_eq!(
            Value::Bool(ordered(&reports)),
            *field(&row, "ordered"),
            "{name:?}"
        );
        assert_eq!(
            listed(&namespace_gaps(&reports, &ids)),
            *field(&row, "gaps"),
            "{name:?}"
        );
        assert_eq!(
            listed(&namespace_gaps(&reports, &[])),
            *field(&row, "gaps_without_ids"),
            "{name:?}"
        );
    }
}

/// The member and the kind each fault names, by the row's name; the load raised `KeyError` exactly
/// where the member is absent.
const FAULTS: [(&str, &str, &str); 20] = [
    ("absent", "qemu", "absent"),
    ("null", "qemu", "null"),
    ("an array", "qemu", "an array"),
    ("a text", "qemu", "a text"),
    ("a number", "qemu", "a number"),
    ("a boolean", "qemu", "a boolean"),
    (
        "an object without namespace_cases",
        "qemu.namespace_cases",
        "absent",
    ),
    ("namespace_cases null", "qemu.namespace_cases", "null"),
    (
        "namespace_cases a number",
        "qemu.namespace_cases",
        "a number",
    ),
    (
        "namespace_cases a float",
        "qemu.namespace_cases",
        "a number",
    ),
    (
        "namespace_cases a boolean",
        "qemu.namespace_cases",
        "a boolean",
    ),
    (
        "namespace_cases an object with a member",
        "qemu.namespace_cases",
        "an object",
    ),
    (
        "namespace_cases a text with an item",
        "qemu.namespace_cases",
        "a text",
    ),
    (
        "a case that is a number",
        "qemu.namespace_cases[0]",
        "a number",
    ),
    ("a case that is a text", "qemu.namespace_cases[0]", "a text"),
    ("a case that is null", "qemu.namespace_cases[0]", "null"),
    (
        "a case that is an array",
        "qemu.namespace_cases[0]",
        "an array",
    ),
    ("a case with no id", "qemu.namespace_cases[0].id", "absent"),
    (
        "a second case with no id",
        "qemu.namespace_cases[1].id",
        "absent",
    ),
    (
        "a second case that is a number",
        "qemu.namespace_cases[1]",
        "a number",
    ),
];

#[test]
fn every_recorded_qemu_entry_gives_the_recorded_witnesses_or_a_fault_where_the_load_raised() {
    let mut pending: Vec<&(&str, &str, &str)> = FAULTS.iter().collect();
    for row in rows("inventories") {
        let Value::String(name) = field(&row, "name") else {
            panic!("a row's name is a text");
        };
        let name = text_str(name);
        match (inventory(&row), row.get("raised")) {
            (Err(fault), Some(Value::String(raised))) => {
                let at = pending
                    .iter()
                    .position(|(row, _, _)| *row == name)
                    .unwrap_or_else(|| panic!("{name:?} names a fault not yet checked"));
                let &(_, member, found) = pending.swap_remove(at);
                assert_eq!((fault.member(), fault.found()), (member, found), "{name:?}");
                let class = if found == "absent" {
                    "KeyError"
                } else {
                    "TypeError"
                };
                assert_eq!(text_str(raised), class, "{name:?}");
            }
            (Ok(ids), None) => {
                let witnesses: Vec<Text> = ids.iter().map(super::witnesses::witness).collect();
                let expected = Value::Array(witnesses.iter().cloned().map(Value::String).collect());
                assert_eq!(expected, *field(&row, "reports"), "{name:?}");
                assert_eq!(
                    listed(&namespace_gaps(&["released"], &ids)),
                    *field(&row, "gaps"),
                    "{name:?}"
                );
                let Some(witnesses) = witnesses
                    .iter()
                    .map(Text::to_str)
                    .collect::<Option<Vec<&str>>>()
                else {
                    assert_eq!(
                        name, "an id with a lone surrogate",
                        "a console report holds no lone surrogate"
                    );
                    continue;
                };
                let passing: Vec<&str> = ["released", "namespace tools ready"]
                    .into_iter()
                    .chain(witnesses.iter().copied())
                    .collect();
                assert_eq!(
                    listed(&namespace_gaps(&passing, &ids)),
                    *field(&row, "passing_gaps"),
                    "{name:?}"
                );
                let behind: Vec<&str> = passing[1..].iter().copied().chain(["released"]).collect();
                assert_eq!(
                    listed(&namespace_gaps(&behind, &ids)),
                    *field(&row, "behind_gaps"),
                    "{name:?}"
                );
            }
            (found, raised) => panic!("{name:?}: {found:?} where the load raised {raised:?}"),
        }
    }
    assert!(pending.is_empty(), "no recorded row raised {pending:?}");
}
