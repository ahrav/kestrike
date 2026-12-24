//! `failover/report/status_rows.json` holds one row for each row of `failover/report/alarms.json` that reads the
//! reconciler status, and the reconciler guide's table lists those rows by the field `status.json` prints.
//!
//! ROWS-AGREE: a key row and the catalog row of its `id` agree on the field, the condition, the filters, the
//! window, the route and the runbook, and the key row's `file` is the file the runbook index gives that runbook.
//!
//! TABLE-AGREES: each table line of the guide's section "From a printed field to the alarm row" is the rendering
//! of its key row, in the byte order of the printed fields.

use serde_json::{Value, json};

use super::catalog;

const KEY: &str = include_str!("../status_rows.json");
const INDEX: &str = include_str!("../../../../../../docs/runbooks/failover/index.json");
const GUIDE: &str = include_str!("../../../../../../docs/agents/reconciler.md");

/// A guard filter on one of these flags holds every status it matches.
const HOLDS: [&str; 3] = [
    "zones.flags.warm-up",
    "zones.flags.zone-host",
    "zones.flags.operator",
];
const MEMBERS: [&str; 17] = [
    "id",
    "severity",
    "reads",
    "fires_when",
    "where",
    "held_while",
    "kept_through",
    "records",
    "window_us",
    "again",
    "one_document",
    "earlier_ticks",
    "names",
    "route",
    "runbook",
    "file",
    "first_act",
];
const SECTION: &str = "### From a printed field to the alarm row\n";
const HEADER: &str = "| Printed field | Fires when | In a row | Not while | Still counts beside | Only while | Row | \
                      One document shows | Document names | First act |";

fn parsed(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn list(value: &Value) -> &[Value] {
    value.as_array().unwrap()
}

fn status_rows() -> Vec<Value> {
    let catalog = catalog();
    let rows = list(&catalog["rows"]).iter();
    rows.filter(|row| row["source"] == "status")
        .cloned()
        .collect()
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

fn shown(filters: &Value, keep: impl Fn(&str) -> bool) -> Value {
    let kept = list(filters).iter().filter_map(|filter| {
        let field = filter["field"].as_str().unwrap();
        assert_eq!(list(&filter["in"]).len(), 1, "{field} takes one value");
        keep(field).then(|| json!({ "field": printed(field), "is": filter["in"][0] }))
    });
    kept.collect()
}

fn fires_when(condition: &Value) -> String {
    match condition["op"].as_str().unwrap() {
        "positive" => "> 0".to_owned(),
        "in" => format!("is one of {}", condition["values"]),
        "ratio" if condition.get("at_least").is_some() => {
            format!("used / limit >= {}", condition["at_least"])
        }
        "ratio" => format!("used / limit > {}", condition["above"]),
        "delta" => format!("rises by at least {}", condition["at_least"]),
        "absent" => "no new status arrives".to_owned(),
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

fn filters_shown(filters: &Value) -> String {
    let shown: Vec<String> = list(filters)
        .iter()
        .map(|filter| format!("`{}` {}", filter["field"].as_str().unwrap(), filter["is"]))
        .collect();
    match shown.is_empty() {
        true => "-".to_owned(),
        false => shown.join("; "),
    }
}

fn in_a_row(row: &Value) -> String {
    match (row["records"].as_u64(), row["again"].as_u64()) {
        (None, _) => "-".to_owned(),
        (Some(records), Some(again)) if again > 1 => {
            format!("{records}; again after {again} clear")
        }
        (Some(records), _) => records.to_string(),
    }
}

fn document_shows(row: &Value) -> String {
    let records = row["records"].as_u64();
    let seconds = row["window_us"].as_u64().map(|us| us / 1_000_000);
    let earlier = row["earlier_ticks"].as_str();
    match (row["one_document"].as_str().unwrap(), records, seconds) {
        ("yes", ..) => "the firing".to_owned(),
        ("run", Some(records), _) => {
            let more = records - 1;
            let needs = format!(
                "the condition on this tick. The row needs {records} in a row: read {more} more documents one tick \
                 apart"
            );
            match earlier {
                Some(earlier) => format!("{needs}, or read the earlier ticks from {earlier}"),
                None => needs,
            }
        }
        ("rise", _, seconds) => {
            let summed = seconds.map_or(String::new(), |s| format!(", summed over {s} s"));
            format!(
                "the count since the run began. The row fires on a rise between two statuses of one run that the \
                 evaluator accepted{summed}; at `tick` 1 the count is the rise where the evaluator accepted that \
                 status, and the first status it accepts at a later `tick` shows no rise"
            )
        }
        ("clock", _, Some(seconds)) => format!(
            "its own age: `observed_at_us` against the reader's clock. The row fires after {seconds} s with no new \
             status on the evaluator's clock"
        ),
        ("tick", Some(records), _) => format!(
            "the firing, where `tick` reads {records} or more beside the flag: within one run the flag does not \
             come back. Earlier ticks: {}",
            earlier.unwrap()
        ),
        other => panic!("no rendering of {other:?}"),
    }
}

fn line(row: &Value) -> String {
    let text = |member: &str| row[member].as_str().unwrap();
    let cells = [
        format!("`{}`", text("reads")),
        text("fires_when").to_owned(),
        in_a_row(row),
        filters_shown(&row["held_while"]),
        filters_shown(&row["kept_through"]),
        filters_shown(&row["where"]),
        format!("`{}` ({})", text("id"), text("severity")),
        document_shows(row),
        text("names").to_owned(),
        text("first_act").to_owned(),
    ];
    let escaped = cells.iter().map(|cell| cell.replace('|', "\\|"));
    escaped.fold("|".to_owned(), |line, cell| format!("{line} {cell} |"))
}

#[test]
fn the_key_holds_each_status_row_of_the_catalog_once_in_catalog_order() {
    let ids = |rows: &[Value]| -> Vec<String> {
        let ids = rows
            .iter()
            .map(|row| row["id"].as_str().unwrap().to_owned());
        ids.collect()
    };
    let key = parsed(KEY);
    assert_eq!(ids(list(&key)), ids(&status_rows()));
    for row in list(&key) {
        let members: Vec<&str> = row
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        let mut expected = MEMBERS;
        expected.sort_unstable();
        assert_eq!(members, expected, "{}", row["id"]);
    }
}

#[test]
fn each_key_row_states_what_its_catalog_row_reads() {
    let key = parsed(KEY);
    for (stated, row) in list(&key).iter().zip(status_rows()) {
        let id = &row["id"];
        let hold = |field: &str| HOLDS.contains(&field);
        let expected = [
            ("severity", row["severity"].clone()),
            ("reads", json!(printed(row["signal"].as_str().unwrap()))),
            ("fires_when", json!(fires_when(&row["condition"]))),
            ("where", shown(&row["where"], |_| true)),
            ("held_while", shown(&row["guard"], hold)),
            ("kept_through", shown(&row["guard"], |field| !hold(field))),
            ("records", row["window"]["reports"].clone()),
            ("window_us", row["window"]["us"].clone()),
            ("again", row["again"]["reports"].clone()),
            ("one_document", json!(one_document(&row))),
            ("route", row["route"].clone()),
            ("runbook", row["runbook"].clone()),
        ];
        for (member, value) in expected {
            assert_eq!(stated[member], value, "{id}: {member}");
        }
    }
}

#[test]
fn each_key_row_names_its_runbook_s_file_its_subject_and_its_first_act() {
    let index = parsed(INDEX);
    for row in list(&parsed(KEY)) {
        let id = &row["id"];
        let entries = list(&index["entries"]).iter();
        let files: Vec<&Value> = entries
            .filter(|entry| entry["id"] == row["runbook"])
            .map(|entry| &entry["file"])
            .collect();
        assert_eq!(
            files,
            [&row["file"]],
            "{id}: one index entry gives the file"
        );
        let file = std::path::Path::new(row["file"].as_str().unwrap());
        let stem = file.file_stem().unwrap().to_str().unwrap();
        let first_act = row["first_act"].as_str().unwrap();
        assert!(first_act.contains(stem), "{id}: {first_act} names {stem}");
        assert!(!row["names"].as_str().unwrap().is_empty(), "{id}: names");
        let earlier = &row["earlier_ticks"];
        assert!(
            earlier.is_null() || earlier.as_str().is_some_and(|text| !text.is_empty()),
            "{id}: earlier_ticks"
        );
    }
}

#[test]
fn the_guide_s_table_is_the_key_rendered_in_the_order_of_the_printed_fields() {
    let mut rows = list(&parsed(KEY)).to_vec();
    rows.sort_by(|a, b| a["reads"].as_str().cmp(&b["reads"].as_str()));
    let rendered: Vec<String> = rows.iter().map(line).collect();
    assert_eq!(
        GUIDE.matches(SECTION).count(),
        1,
        "one section of the guide"
    );
    let (_, behind) = GUIDE.split_once(SECTION).unwrap();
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
        "the guide's table differs from the key, which renders:\n{}",
        rendered.join("\n")
    );
}
