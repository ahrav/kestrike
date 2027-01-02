//! The reconciler guide's table "From a printed field to the alarm row" lists each row of
//! `failover/report/alarms.json` that reads the reconciler status by the field `status.json` prints.
//!
//! NOTES-AGREE: `failover/report/status_rows.json` holds one notes row per status catalog row, keyed by `id`.
//!
//! TABLE-AGREES: each table line of the guide is the rendering of its catalog row and its notes, in the byte
//! order of the printed fields.

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::Value;

use super::{COMPLETENESS, catalog, keys_of};

const NOTES: &str = include_str!("../status_rows.json");
const MEMBERS: [&str; 4] = ["id", "earlier_ticks", "names", "first_act"];
/// A notes row states `"window_read": false` where the row's first act reads none of the window's other
/// statuses: its cell then states what the evaluator needs and orders no read.
const WINDOW_READ: &str = "window_read";
const SECTION: &str = "### From a printed field to the alarm row\n";
const HEADER: &str = "| Printed field | Fires when | In a row | Not while | Still counts beside | Only while | Row | \
                      One document shows | Document names | First act |";

fn list(value: &Value) -> &[Value] {
    value.as_array().unwrap()
}

fn notes() -> Vec<Value> {
    serde_json::from_str(NOTES).unwrap()
}

fn status_rows() -> Vec<Value> {
    let catalog = catalog();
    let rows = list(&catalog["rows"]).iter();
    rows.filter(|row| row["source"] == "status")
        .cloned()
        .collect()
}

fn repository_file(path: &str) -> String {
    let file = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path);
    std::fs::read_to_string(&file).unwrap_or_else(|error| panic!("{}: {error}", file.display()))
}

/// `status.json` prints the contract field `zones.flags.warm-up` at the jq path `.part.flags["warm-up"]`.
fn printed(field: &str) -> String {
    let members = field.strip_prefix("zones.").unwrap().split('.');
    members.fold(".part".to_owned(), |path, member| {
        match member.contains('-') {
            true => format!("{path}[\"{member}\"]"),
            false => format!("{path}.{member}"),
        }
    })
}

fn shown(filters: &Value, keep: impl Fn(&str) -> bool) -> String {
    let kept = list(filters).iter().filter_map(|filter| {
        let field = filter["field"].as_str().unwrap();
        assert_eq!(list(&filter["in"]).len(), 1, "{field} takes one value");
        keep(field).then(|| format!("`{}` {}", printed(field), filter["in"][0]))
    });
    let kept: Vec<String> = kept.collect();
    match kept.is_empty() {
        true => "-".to_owned(),
        false => kept.join("; "),
    }
}

fn fires_when(condition: &Value) -> String {
    match condition["op"].as_str().unwrap() {
        "positive" => "> 0".to_owned(),
        "above" => format!("> {}", condition["value"]),
        "in" => format!("is one of {}", condition["values"]),
        "ratio" if condition.get("at_least").is_some() => {
            format!("used / limit >= {}", condition["at_least"])
        }
        "ratio" => format!("used / limit > {}", condition["above"]),
        "delta" => format!("rises by at least {}", condition["at_least"]),
        "absent" => "no new status is accepted".to_owned(),
        other => panic!("no reading of the condition {other}"),
    }
}

fn one_document(row: &Value) -> &'static str {
    let op = row["condition"]["op"].as_str().unwrap();
    match (op, row["window"]["reports"].as_u64()) {
        ("absent", _) => "clock",
        ("delta", _) => "rise",
        (_, Some(1)) => "yes",
        _ if row["signal"] == "zones.flags.warm-up" => "tick",
        _ => "run",
    }
}

fn in_a_row(row: &Value) -> String {
    match (
        row["window"]["reports"].as_u64(),
        row["again"]["reports"].as_u64(),
    ) {
        (None, _) => "-".to_owned(),
        (Some(records), Some(again)) if again > 1 => {
            format!("{records}; again after {again} clear")
        }
        (Some(records), _) => records.to_string(),
    }
}

fn document_shows(row: &Value, notes: &Value) -> String {
    let earlier = notes["earlier_ticks"].as_str();
    let records = row["window"]["reports"].as_u64();
    let seconds = row["window"]["us"].as_u64().map(|us| us / 1_000_000);
    match (one_document(row), records, seconds) {
        ("yes", ..) if row["again"]["reports"] == 0 => {
            "the condition on this tick: the evaluator fires the row at one accepted status that meets it, where no \
             firing stands, and again at each later one whose count is above the last one read. One document shows no \
             rise"
                .to_owned()
        }
        ("yes", ..) => "the condition on this tick: the evaluator fires the row at one accepted status that meets \
                        it, where no firing stands"
            .to_owned(),
        ("run", Some(records), _) if notes[WINDOW_READ] == false => format!(
            "the condition on this tick. The row needs {records} accepted statuses in a row that meet it, and one \
             document shows one tick of them"
        ),
        ("run", Some(records), _) => {
            let more = records - 1;
            let needs = format!(
                "the condition on this tick. The row needs {records} accepted statuses in a row that meet it: read \
                 {more} more documents one tick apart"
            );
            match earlier {
                Some(earlier) => format!(
                    "{needs}, or read what the service printed on the earlier ticks from {earlier}"
                ),
                None => needs,
            }
        }
        ("rise", Some(_), _) => {
            "the count since the run began. One document shows no rise: see **rises by**".to_owned()
        }
        ("rise", None, Some(seconds)) => format!(
            "the count since the run began. One document shows no rise, and the row sums the rises of {seconds} \
             s: see **rises by**"
        ),
        ("clock", _, Some(seconds)) => format!(
            "its own age: `observed_at_us`, the service's wall clock at the tick's start, against the reader's \
             clock. The row needs one accepted status of the zone, and fires once more than {seconds} s pass \
             behind the last one on the evaluator's clock"
        ),
        ("tick", Some(records), _) => format!(
            "the condition on every tick of the run so far, since the flag does not come back within one run: \
             with `tick` at {records} or more the row has fired where the evaluator accepted {records} of those \
             statuses in a row, and at a lower `tick` it can have fired too, since the evaluator counts on across \
             runs that each end in warm-up. Earlier ticks: {}",
            earlier.unwrap()
        ),
        other => panic!("no rendering of {other:?}"),
    }
}

fn line(row: &Value, notes: &Value) -> String {
    let text = |value: &Value| value.as_str().unwrap().to_owned();
    let complete = |field: &str| COMPLETENESS.contains(&field);
    let cells = [
        format!("`{}`", printed(row["signal"].as_str().unwrap())),
        fires_when(&row["condition"]),
        in_a_row(row),
        shown(&row["guard"], |field| !complete(field)),
        shown(&row["guard"], complete),
        shown(&row["where"], |_| true),
        format!("`{}` ({})", text(&row["id"]), text(&row["severity"])),
        document_shows(row, notes),
        text(&notes["names"]),
        text(&notes["first_act"]),
    ];
    let escaped = cells.iter().map(|cell| cell.replace('|', "\\|"));
    escaped.fold("|".to_owned(), |line, cell| format!("{line} {cell} |"))
}

#[test]
fn the_notes_hold_each_status_row_of_the_catalog_once_in_catalog_order() {
    let ids = |rows: &[Value]| -> Vec<String> {
        let ids = rows
            .iter()
            .map(|row| row["id"].as_str().unwrap().to_owned());
        ids.collect()
    };
    let notes = notes();
    assert_eq!(ids(&notes), ids(&status_rows()));
    for (row, notes) in status_rows().iter().zip(&notes) {
        let id = &row["id"];
        let mut keys = keys_of(notes);
        let stated = keys.remove(WINDOW_READ);
        assert_eq!(keys, BTreeSet::from(MEMBERS), "{id}");
        assert!(
            !stated || (notes[WINDOW_READ] == false && one_document(row) == "run"),
            "{id}: {WINDOW_READ} stands on a row of a run alone, and reads false"
        );
        assert!(!notes["names"].as_str().unwrap().is_empty(), "{id}: names");
        let earlier = notes["earlier_ticks"].as_str();
        let rendered = matches!(one_document(row), "run" | "tick");
        assert!(
            earlier.is_some_and(|text| rendered && !text.is_empty())
                || notes["earlier_ticks"].is_null(),
            "{id}: earlier_ticks"
        );
    }
}

#[test]
fn each_first_act_names_the_file_the_index_gives_the_row_s_runbook() {
    let index: Value =
        serde_json::from_str(&repository_file("docs/runbooks/failover/index.json")).unwrap();
    for (row, notes) in status_rows().iter().zip(&notes()) {
        let id = &row["id"];
        let entries = list(&index["entries"]).iter();
        let files: Vec<&str> = entries
            .filter(|entry| entry["id"] == row["runbook"])
            .map(|entry| entry["file"].as_str().unwrap())
            .collect();
        let [file] = files[..] else {
            panic!(
                "{id}: {} index entries give the runbook's file",
                files.len()
            );
        };
        let stem = Path::new(file).file_stem().unwrap().to_str().unwrap();
        let first_act = notes["first_act"].as_str().unwrap();
        assert!(first_act.contains(stem), "{id}: {first_act} names {stem}");
    }
}

#[test]
fn the_guide_s_table_is_each_status_row_rendered_in_the_order_of_the_printed_fields() {
    let mut rows: Vec<(Value, Value)> = status_rows().into_iter().zip(notes()).collect();
    rows.sort_by(|(a, _), (b, _)| {
        a["signal"]
            .as_str()
            .map(printed)
            .cmp(&b["signal"].as_str().map(printed))
    });
    let rendered: Vec<String> = rows.iter().map(|(row, notes)| line(row, notes)).collect();
    let guide = repository_file("docs/agents/reconciler.md");
    assert_eq!(
        guide.matches(SECTION).count(),
        1,
        "one section of the guide"
    );
    let (_, behind) = guide.split_once(SECTION).unwrap();
    let section = behind.split("\n## ").next().unwrap();
    let table: Vec<&str> = section
        .lines()
        .filter(|line| line.starts_with('|'))
        .collect();
    let [header, rule, lines @ ..] = &table[..] else {
        panic!("the section holds no table");
    };
    assert_eq!(*header, HEADER);
    assert_eq!(
        *rule,
        "| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |"
    );
    assert!(
        lines
            .iter()
            .copied()
            .eq(rendered.iter().map(String::as_str)),
        "the guide's table differs from the catalog and the notes, which render:\n{}",
        rendered.join("\n")
    );
}
