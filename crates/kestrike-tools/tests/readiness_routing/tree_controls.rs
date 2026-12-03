use std::collections::{BTreeSet, HashMap};

use kestrike_tools::json::{self, Value};
use kestrike_tools::readiness::RUNBOOKS;
use kestrike_tools::text::Text;

use super::scans::{
    JOURNAL_LINE, WARM_UP_FLAG, equals, guides, journal_unread, member, still_counts, unheld,
    unrouted, word,
};
use super::tree::{
    ALARMS, JOURNAL, OVER_THE_INDEX, SEALED, STORE_RUNBOOK, ids, index_path, inputs,
    journal_judged, list, routing, sealed_judged, shared,
};
use crate::readiness_words::{document, hand};

fn guide(path: &str) -> bool {
    path.starts_with(&format!("{RUNBOOKS}RB-route-"))
}

fn tree() -> (Vec<Value>, Vec<Value>) {
    let (catalog, index) = inputs(&document).unwrap_or_else(|failure| panic!("{failure}"));
    let rows = list(&catalog, "rows", ALARMS).unwrap_or_else(|failure| panic!("{failure}"));
    let entries =
        list(&index, "entries", &index_path()).unwrap_or_else(|failure| panic!("{failure}"));
    (rows.to_vec(), entries.to_vec())
}

fn planted<'a>(from: &'a str, to: &'a str) -> impl Fn(&str) -> Result<String, String> + 'a {
    move |path| {
        let text = document(path)?;
        Ok(if guide(path) {
            text.replace(from, to)
        } else {
            text
        })
    }
}

fn alarms(found: Vec<(String, String)>) -> BTreeSet<String> {
    found.into_iter().map(|(alarm, _)| alarm).collect()
}

fn routed(rows: &[Value], entries: &[Value], holds: impl Fn(&Value) -> bool) -> BTreeSet<String> {
    let guides = guides(entries).unwrap_or_else(|refusal| panic!("{refusal}"));
    rows.iter()
        .filter(|row| {
            word(row, "runbook").is_ok_and(|slug| guides.contains_key(slug)) && holds(row)
        })
        .map(|row| {
            word(row, "id")
                .unwrap_or_else(|refusal| panic!("{refusal}"))
                .to_owned()
        })
        .collect()
}

#[test]
fn each_scan_finds_rows_of_the_tree_once_the_guides_lose_the_words_its_rule_reads() {
    let (rows, entries) = tree();
    let blank = |path: &str| {
        if guide(path) {
            Ok(String::new())
        } else {
            document(path)
        }
    };
    let found = unrouted(&rows, &entries, &blank).unwrap_or_else(|refusal| panic!("{refusal}"));
    assert!(
        found
            .iter()
            .all(|(_, why)| why.ends_with("holds 0 decision table lines for it"))
    );
    assert_eq!(alarms(found), routed(&rows, &entries, |_| true), "unrouted");
    let deviations = planted("- **Deviation:** ", "- **Deviations:** ");
    assert_eq!(
        alarms(
            still_counts(&rows, &entries, &deviations)
                .unwrap_or_else(|refusal| panic!("{refusal}"))
        ),
        routed(&rows, &entries, |row| {
            member(row, "condition")
                .is_ok_and(|condition| equals(condition, "op", "delta") == Ok(true))
        }),
        "still_counts"
    );
    let withdrew = planted(JOURNAL_LINE, "`ClientWithdrew`");
    let judged = journal_judged(&rows, &entries).unwrap_or_else(|refusal| panic!("{refusal}"));
    assert_eq!(
        alarms(
            journal_unread(&rows, &entries, &withdrew)
                .unwrap_or_else(|refusal| panic!("{refusal}"))
        ),
        judged,
        "journal_unread"
    );
    let routing = routing().unwrap_or_else(|refused| panic!("{refused}"));
    let asked =
        ids(hand(&routing, JOURNAL, "judged").unwrap_or_else(|refused| panic!("{refused}")))
            .unwrap_or_else(|refused| panic!("{refused}"));
    assert!(asked.is_subset(&judged));
    let still = planted("quiet", "still");
    assert_eq!(
        alarms(unheld(&rows, &entries, &still).unwrap_or_else(|refusal| panic!("{refusal}"))),
        routed(&rows, &entries, |row| match member(row, "guard") {
            Ok(Value::Array(guards)) =>
                guards
                    .iter()
                    .any(|guard| equals(guard, "field", WARM_UP_FLAG) == Ok(true)),
            _ => false,
        }),
        "unheld"
    );
    let gated = planted("`zones.gate.", "`zones.gated.");
    let judged =
        sealed_judged(&rows, &entries, &gated).unwrap_or_else(|refusal| panic!("{refusal}"));
    let unasked =
        ids(hand(&routing, SEALED, "unjudged").unwrap_or_else(|refused| panic!("{refused}")))
            .unwrap_or_else(|refused| panic!("{refused}"));
    assert!(
        unasked.is_subset(&judged),
        "{unasked:?} lies outside {judged:?}"
    );
}

#[test]
fn an_entry_of_another_kind_that_names_a_guide_s_file_is_shared() {
    let (_, mut entries) = tree();
    let guides: HashMap<String, String> = guides(&entries)
        .unwrap_or_else(|refusal| panic!("{refusal}"))
        .into_iter()
        .map(|(id, file)| (id.to_owned(), file.to_owned()))
        .collect();
    assert_eq!(shared(&entries, &guides), Ok(Vec::new()));
    let file = guides
        .values()
        .next()
        .expect("the index names a guide")
        .clone();
    let mut planted = json::Object::new();
    for (key, value) in [
        ("id", "RB-planted"),
        ("file", file.as_str()),
        ("kind", "procedure"),
    ] {
        planted.insert(key, Value::String(Text::from(value)));
    }
    entries.push(Value::Object(planted));
    assert_eq!(shared(&entries, &guides), Ok(vec!["RB-planted"]));
}

#[test]
fn a_case_over_the_tree_fails_and_names_the_path_it_cannot_read() {
    let index = index_path();
    let states = [
        (ALARMS, Err("no regular file")),
        (ALARMS, Err("no UTF-8")),
        (ALARMS, Ok("{")),
        (ALARMS, Ok(r#"{"rows": [], "rows": []}"#)),
        (index.as_str(), Err("no regular file")),
        (index.as_str(), Err("no UTF-8")),
        (index.as_str(), Ok("[")),
        (index.as_str(), Ok(r#"{"entries": [], "entries": []}"#)),
    ];
    for (name, case) in OVER_THE_INDEX {
        assert_eq!(case(&document), Ok(()), "{name}");
        for (path, state) in &states {
            let planted = |read: &str| match state {
                _ if read != *path => document(read),
                Ok(text) => Ok((*text).to_owned()),
                Err(reason) => Err((*reason).to_owned()),
            };
            let failure = case(&planted).expect_err(name);
            let said = match state {
                Ok(_) => format!("{path}: no JSON: "),
                Err(reason) => format!("{path}: {reason}"),
            };
            assert!(
                failure.starts_with(&said),
                "{name} over {path} {state:?}: {failure}"
            );
        }
    }
    for (name, case) in OVER_THE_INDEX.into_iter().chain([STORE_RUNBOOK]) {
        for reason in ["no regular file", "no UTF-8"] {
            let planted = |read: &str| {
                if guide(read) {
                    Err(reason.to_owned())
                } else {
                    document(read)
                }
            };
            let failure = case(&planted).expect_err(name);
            let (path, said) = failure
                .split_once(": ")
                .unwrap_or_else(|| panic!("{name}: {failure}"));
            assert!(guide(path) && said == reason, "{name}: {failure}");
        }
    }
}

#[test]
fn the_paging_case_fails_and_names_a_row_whose_slug_guide_line_or_cells_it_cannot_read() {
    let (rows, entries) = tree();
    let (_, paging) = OVER_THE_INDEX[5];
    let guides = guides(&entries).unwrap_or_else(|refusal| panic!("{refusal}"));
    let row = rows
        .iter()
        .find(|row| {
            equals(row, "severity", "page") == Ok(true)
                && word(row, "runbook").is_ok_and(|slug| guides.contains_key(slug))
        })
        .expect("a paging row names a guide");
    let id = word(row, "id").unwrap_or_else(|refusal| panic!("{refusal}"));
    let file = guides[word(row, "runbook").unwrap_or_else(|refusal| panic!("{refusal}"))];
    let mut moved = row.clone();
    if let Value::Object(object) = &mut moved {
        object.insert("runbook", Value::String(Text::from("RB-missing")));
    }
    let mut catalog =
        json::parse_unique(&document(ALARMS).unwrap_or_else(|reason| panic!("{reason}")))
            .unwrap_or_else(|error| panic!("{error}"));
    if let Value::Object(object) = &mut catalog
        && let Some(Value::Array(all)) = object.get_mut("rows")
    {
        all.retain(|each| each != row);
        all.push(moved);
    }
    let catalog = json::line(&catalog);
    let slugless = |path: &str| {
        if path == ALARMS {
            Ok(catalog.clone())
        } else {
            document(path)
        }
    };
    assert_eq!(
        paging(&slugless),
        Err(format!("row {id}: runbook RB-missing has no index entry"))
    );
    let lead = format!("| `{id}` |");
    let text = document(file).unwrap_or_else(|reason| panic!("{reason}"));
    let lines: Vec<&str> = text.split('\n').collect();
    let without: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|line| !line.starts_with(&lead))
        .collect();
    let short: Vec<String> = lines
        .iter()
        .map(|line| {
            if line.starts_with(&lead) {
                format!("{lead} page |")
            } else {
                (*line).to_owned()
            }
        })
        .collect();
    for (planted, failure) in [
        (
            without.join("\n"),
            format!("row {id}: {file} holds no decision table line for it"),
        ),
        (short.join("\n"), format!("row {id}: {file} holds 2 cells")),
    ] {
        let read = |path: &str| {
            if path == file {
                Ok(planted.clone())
            } else {
                document(path)
            }
        };
        assert_eq!(paging(&read), Err(failure));
    }
}
