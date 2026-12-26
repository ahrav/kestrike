use std::collections::{BTreeSet, HashMap};
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;

use kestrike_tools::json::{self, Value};
use kestrike_tools::readiness::RUNBOOKS;
use kestrike_tools::text::Text;

use super::planted::{entry, object, text};
use super::scans::{
    JOURNAL_LINE, STORE_ALARM, WARM_UP_FLAG, equals, guides, journal_unread, member, still_counts,
    unheld, unrouted, word,
};
use super::tree::{
    ALARMS, OVER_THE_INDEX, SEALED, STORE_RUNBOOK, ids, index_path, inputs, journal_judged, lists,
    paging_procedures, part_judged, route_guides, routed_rows, routing, sent_to, shared,
};
use crate::readiness_words::{document, hand, table_lines};

fn guide(path: &str) -> bool {
    path.starts_with(&format!("{RUNBOOKS}RB-route-"))
}

fn tree() -> (Vec<Value>, Vec<Value>) {
    let (catalog, index) = inputs(&document).unwrap_or_else(|failure| panic!("{failure}"));
    let (rows, entries) = lists(&catalog, &index).unwrap_or_else(|failure| panic!("{failure}"));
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

fn replaced<'a>(planted: &'a str, text: &'a str) -> impl Fn(&str) -> Result<String, String> + 'a {
    move |path| {
        if path == planted {
            Ok(text.to_owned())
        } else {
            document(path)
        }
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

fn edited(path: &str, edit: impl FnOnce(&mut Vec<Value>), key: &str) -> String {
    let mut value = json::parse_unique(&document(path).unwrap_or_else(|reason| panic!("{reason}")))
        .unwrap_or_else(|error| panic!("{error}"));
    let Value::Object(object) = &mut value else {
        panic!("{path} holds no object");
    };
    let Some(Value::Array(items)) = object.get_mut(key) else {
        panic!("{path} holds no list {key:?}");
    };
    edit(items);
    json::line(&value)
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
    assert!(!judged.is_empty(), "journal_unread judges no row");
    assert_eq!(
        alarms(
            journal_unread(&rows, &entries, &withdrew)
                .unwrap_or_else(|refusal| panic!("{refusal}"))
        ),
        judged,
        "journal_unread"
    );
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
    let judged = part_judged(&rows, &entries, &gated).unwrap_or_else(|refusal| panic!("{refusal}"));
    let routing = routing().unwrap_or_else(|refused| panic!("{refused}"));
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
    let (_, entries) = tree();
    let guides: HashMap<String, String> = guides(&entries)
        .unwrap_or_else(|refusal| panic!("{refusal}"))
        .into_iter()
        .map(|(id, file)| {
            let file = file.expect("each committed guide names a file");
            (id.to_owned(), file.to_owned())
        })
        .collect();
    assert_eq!(shared(&entries, &guides), Ok(Vec::new()));
    assert_eq!(routed_rows(&document), Ok(()));
    let file = guides
        .values()
        .next()
        .expect("the index names a guide")
        .clone();
    let index = index_path();
    let aliased = edited(
        &index,
        |entries| entries.push(entry("RB-planted", &file, "procedure")),
        "entries",
    );
    assert_eq!(
        routed_rows(&replaced(&index, &aliased)),
        Err(format!(
            "{index}: the entries [\"RB-planted\"] of another kind name a guide's file"
        ))
    );
}

#[test]
fn the_routed_rows_case_refuses_a_guide_whose_entry_names_no_file() {
    let index = index_path();
    assert_eq!(routed_rows(&document), Ok(()));
    let unfiled = edited(
        &index,
        |entries| {
            for id in ["RB-planted-b", "RB-planted-a"] {
                entries.push(object(vec![
                    ("id", text(id)),
                    ("file", Value::Null),
                    ("kind", text("investigation")),
                ]));
            }
        },
        "entries",
    );
    assert_eq!(
        routed_rows(&replaced(&index, &unfiled)),
        Err(format!("{index}: the guide RB-planted-a names no file"))
    );
}

/// With no path for any guide, a case passes only where it counts a row by the id of its guide:
/// the scans find nothing, and each case still asks for a row of a guide.
#[test]
fn the_tree_cases_count_a_row_by_the_id_of_a_guide_that_names_no_file() {
    let index = index_path();
    let mut unfiled = 0_usize;
    let pathless = edited(
        &index,
        |entries| {
            for entry in entries.iter_mut() {
                if equals(entry, "kind", "investigation") == Ok(true)
                    && let Value::Object(entry) = entry
                {
                    entry.insert("file", Value::Null);
                    unfiled += 1;
                }
            }
        },
        "entries",
    );
    assert!(unfiled > 0, "the index holds no guide");
    let read = |path: &str| {
        if guide(path) {
            Err("a guide is read".to_owned())
        } else if path == index {
            Ok(pathless.clone())
        } else {
            document(path)
        }
    };
    for counted in ["counter_rows", "journal_first", "warm_up_hold"] {
        let (_, case) = OVER_THE_INDEX
            .iter()
            .find(|(name, _)| *name == counted)
            .unwrap_or_else(|| panic!("no case {counted} reads the index"));
        assert_eq!(case(&read), Ok(()), "{counted}");
    }
}

#[test]
fn journal_judged_counts_a_row_whose_runbook_is_the_id_of_a_guide_and_refuses_a_list() {
    let entries = [object(vec![
        ("id", text("g")),
        ("kind", text("investigation")),
        ("file", Value::Null),
    ])];
    let row = |id: &str, runbook: Value| {
        object(vec![
            ("id", text(id)),
            ("runbook", runbook),
            ("signal", text(STORE_ALARM)),
        ])
    };
    let rows = [
        row("a", text("g")),
        row("b", text("h")),
        row("c", Value::Null),
        row("d", Value::Bool(true)),
    ];
    assert_eq!(
        journal_judged(&rows, &entries),
        Ok(BTreeSet::from(["a".to_owned()]))
    );
    let listed = [row("e", Value::Array(Vec::new()))];
    let refusal = journal_judged(&listed, &entries).expect_err("a refusal");
    assert!(refusal.contains("\"runbook\""), "{refusal}");
}

#[test]
fn a_hand_row_of_ids_holds_at_least_one_id() {
    assert!(ids(&Value::Array(Vec::new())).is_err());
    assert_eq!(
        ids(&Value::Array(vec![text("wave-halted")])),
        Ok(BTreeSet::from(["wave-halted".to_owned()]))
    );
}

#[test]
fn the_store_runbook_case_reads_each_route_guide_a_listing_names_in_sorted_order() {
    let names = [
        OsString::from_vec(b"\xffnotes.md".to_vec()),
        OsString::from("RB-route-b.md"),
        OsString::from("README.md"),
        OsString::from("RB-route-a.md"),
        OsString::from("RB-route-a.txt"),
    ];
    assert_eq!(
        route_guides(names.to_vec()),
        Ok(vec!["RB-route-a.md".to_owned(), "RB-route-b.md".to_owned()])
    );
    let unnamed = OsString::from_vec(b"RB-route-\xff.md".to_vec());
    assert_eq!(
        route_guides(vec![unnamed]),
        Err(format!("{RUNBOOKS}RB-route-\u{fffd}.md: no UTF-8 name"))
    );
}

#[test]
fn the_store_runbook_case_reads_the_fifth_cell_of_a_row_behind_an_escaped_pipe() {
    let sent = |text: &str| sent_to(text, "RB-store.md", "guide.md");
    let alarm = |id: &str| Ok(BTreeSet::from([id.to_owned()]));
    let fifth = "| `a` | page | x \\| y | first | [RB-store](RB-store.md) |\n";
    assert_eq!(sent(fifth), alarm("a"));
    let fourth = "| `a` | page | x \\| y | [RB-store](RB-store.md) | none |\n";
    assert_eq!(sent(fourth), Ok(BTreeSet::new()));
    let plain = "| `a` | page | x | first | [RB-store](RB-store.md) |\n";
    assert_eq!(sent(plain), alarm("a"));
    let empty = "| `a` | page | x | first ||\n";
    assert_eq!(sent(empty), Ok(BTreeSet::new()));
    let short = "| `a` | page | x \\| y | first |\n";
    assert_eq!(
        sent(short),
        Err("guide.md: the line of a holds no fifth cell".to_owned())
    );
}

#[test]
fn the_store_runbook_case_reads_a_link_outside_a_code_span_by_its_resolved_path() {
    let sent = |cell: &str| {
        let line = format!("| `a` | page | x | first | {cell} |\n");
        sent_to(&line, "RB-store.md", "docs/guide.md")
    };
    let alarm = Ok(BTreeSet::from(["a".to_owned()]));
    assert_eq!(sent("[RB-store](./RB-store.md)"), alarm);
    assert_eq!(sent("[RB-store](RB-store.md#step-1)"), alarm);
    assert_eq!(sent("`[RB-store](RB-store.md)`"), Ok(BTreeSet::new()));
    assert_eq!(sent("[RB-store](other/RB-store.md)"), Ok(BTreeSet::new()));
    assert_eq!(sent("[RB-store](`x`RB-store.md)"), Ok(BTreeSet::new()));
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

/// `with_row` returns the catalog's text with the one row that equals `row` replaced by `row` under
/// `edit`.
///
/// # Panics
///
/// `with_row` panics where `row` is no object and where the catalog's rows that equal `row` are not
/// exactly one.
fn with_row(row: &Value, edit: impl FnOnce(&mut json::Object)) -> String {
    let mut moved = row.clone();
    let Value::Object(object) = &mut moved else {
        panic!("the row {} is no object", json::line(row));
    };
    edit(object);
    let mut swapped = 0_usize;
    let catalog = edited(
        ALARMS,
        |all| {
            for each in all.iter_mut() {
                if each == row {
                    *each = moved.clone();
                    swapped += 1;
                }
            }
        },
        "rows",
    );
    assert_eq!(
        swapped,
        1,
        "the catalog holds {swapped} rows equal to {}",
        json::line(row)
    );
    catalog
}

#[test]
#[should_panic(expected = "the catalog holds 0 rows equal to {\"id\": \"a-written-row\"}")]
fn with_row_refuses_a_row_that_no_row_of_the_catalog_equals() {
    with_row(&object(vec![("id", text("a-written-row"))]), |_| {});
}

#[test]
#[should_panic(expected = "the row null is no object")]
fn with_row_refuses_a_row_that_is_no_object() {
    with_row(&Value::Null, |_| {});
}

#[test]
fn the_paging_case_fails_and_names_a_row_whose_slug_guide_line_or_cells_it_cannot_read() {
    let (rows, entries) = tree();
    let guides = guides(&entries).unwrap_or_else(|refusal| panic!("{refusal}"));
    let routed_to = |row: &&Value, severity: &str| {
        equals(row, "severity", "page") == Ok(severity == "page")
            && word(row, "runbook").is_ok_and(|slug| guides.contains_key(slug))
    };
    let row = rows
        .iter()
        .find(|row| routed_to(row, "page"))
        .expect("a paging row names a guide");
    let ticket = rows
        .iter()
        .find(|row| routed_to(row, "ticket"))
        .expect("a row of another severity names a guide");
    let id = word(row, "id").unwrap_or_else(|refusal| panic!("{refusal}"));
    let file = guides[word(row, "runbook").unwrap_or_else(|refusal| panic!("{refusal}"))]
        .expect("the guide names a file");
    for moved in [row, ticket] {
        let catalog = with_row(moved, |object| {
            object.insert("runbook", Value::String(Text::from("RB-missing")));
        });
        let moved = word(moved, "id").unwrap_or_else(|refusal| panic!("{refusal}"));
        assert_eq!(
            paging_procedures(&replaced(ALARMS, &catalog)),
            Err(format!(
                "row {moved}: runbook RB-missing has no index entry"
            ))
        );
    }
    let unnamed = with_row(ticket, |object| {
        assert!(object.remove("id").is_some(), "the row holds an id");
    });
    assert_eq!(paging_procedures(&replaced(ALARMS, &unnamed)), Ok(()));
    let procedures: Vec<&str> = entries
        .iter()
        .filter(|entry| equals(entry, "kind", "procedure") == Ok(true))
        .filter_map(|entry| word(entry, "id").ok())
        .collect();
    let proceeding = rows
        .iter()
        .find(|row| {
            equals(row, "severity", "page") == Ok(true)
                && word(row, "runbook").is_ok_and(|slug| procedures.contains(&slug))
        })
        .expect("a paging row names a procedure");
    let unnamed = with_row(proceeding, |object| {
        assert!(object.remove("id").is_some(), "the row holds an id");
    });
    assert_eq!(paging_procedures(&replaced(ALARMS, &unnamed)), Ok(()));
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
        assert_eq!(paging_procedures(&replaced(file, &planted)), Err(failure));
    }
    let second = format!("{text}\n{lead} page |\n");
    assert_eq!(
        table_lines(&second)
            .iter()
            .filter(|(alarm, _)| alarm == id)
            .count(),
        2
    );
    assert_eq!(paging_procedures(&replaced(file, &second)), Ok(()));
    let refused = format!("{text}\n&#{};\n", "1".repeat(5000));
    let failure = paging_procedures(&replaced(file, &refused)).expect_err("routed refuses");
    assert!(
        failure.starts_with(&format!("row {id}: routed refuses {file}: ")),
        "{failure}"
    );
}
