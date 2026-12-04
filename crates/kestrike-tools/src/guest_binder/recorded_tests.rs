//! Each row of `console_recorded.json` holds an input and the values the recorder read for it; the cases
//! compute the same values here and compare them.

use std::sync::LazyLock;

use super::{
    console_entries, console_exit, console_lines, console_ready, console_reports,
    console_summary, exit_code, kind, namespace_gaps, namespace_ids, ordered, overflowed,
    passing_summary, summary_line,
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
        "5c02c5d4b72ad899e1430b7a065bdbb9ec5c22b42de44ec4fbad9304ebb868a3"
    );
}

#[test]
fn the_document_holds_a_console_of_each_mode_of_the_fake_qemu() {
    let consoles = rows("consoles");
    let fakes: Vec<&Value> = consoles
        .iter()
        .map(|row| field(row, "name"))
        .filter(|name| matches!(name, Value::String(text) if text_str(text).starts_with("fake ")))
        .collect();
    assert_eq!(
        fakes.len(),
        28,
        "26 modes, one of them with three exit codes"
    );
    assert_eq!(consoles.len(), 110);
    assert_eq!(rows("reports").len(), 29);
    assert_eq!(rows("inventories").len(), 37);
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
            assert!(value == *field(&row, key), "{key} of {name:?}: {value:?}");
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

#[test]
fn every_recorded_qemu_entry_gives_the_recorded_witnesses_or_a_fault_where_the_load_raised() {
    for row in rows("inventories") {
        let name = field(&row, "name");
        match (inventory(&row), row.get("raised")) {
            (Err(_), Some(_)) => {}
            (Ok(ids), None) => {
                let witnesses = Value::Array(
                    ids.iter()
                        .map(|id| {
                            let mut witness = Text::from("namespace ");
                            witness.push_text(id);
                            witness.push_str(" passed");
                            Value::String(witness)
                        })
                        .collect(),
                );
                assert_eq!(witnesses, *field(&row, "reports"), "{name:?}");
                assert_eq!(
                    listed(&namespace_gaps(&["released"], &ids)),
                    *field(&row, "gaps"),
                    "{name:?}"
                );
            }
            (found, raised) => panic!("{name:?}: {found:?} where the load raised {raised:?}"),
        }
    }
}
