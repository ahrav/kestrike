//! The walking cases read the tables in file-name order and check each word row and entries row
//! against the committed documents. `walk` returns the failure lines, and each case prints them.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use kestrike_tools::json::Value;
use kestrike_tools::readiness;
use kestrike_tools::text::Text;

use super::held::{held_in, read_file};
use super::read::{Form, read_text};
use super::{Row, Table, hand, hand_rows, table};
use super::{TABLES, top};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Words,
    Entries,
    Forms,
}

/// `tables` reads the entries of `directory` in file-name byte order and reports a case that stands
/// in two tables at the later table's first row of it.
pub(super) fn tables(directory: &Path) -> (Vec<Table>, Vec<String>) {
    let shown = directory.display();
    let listing = match fs::read_dir(directory) {
        Ok(listing) => listing,
        Err(error) => {
            return (
                Vec::new(),
                vec![format!("{shown}: the directory does not list: {error}")],
            );
        }
    };
    let (mut names, mut failures) = (Vec::new(), Vec::new());
    for entry in listing {
        match entry {
            Ok(entry) => names.push(entry.file_name()),
            Err(error) => failures.push(format!("{shown}: an entry does not list: {error}")),
        }
    }
    names.sort_unstable_by(|a, b| a.as_encoded_bytes().cmp(b.as_encoded_bytes()));
    if names.is_empty() && failures.is_empty() {
        failures.push(format!("{shown}: the directory is empty"));
    }
    let mut read = Vec::new();
    for name in names {
        let path = directory.join(&name);
        let regular = fs::symlink_metadata(&path).is_ok_and(|status| status.is_file());
        if !regular || !name.as_encoded_bytes().ends_with(b".json") {
            failures.push(format!("{}: no regular *.json file", path.display()));
            continue;
        }
        let shown = format!("tables/{}", name.to_string_lossy());
        match read_file(&path) {
            Ok(text) => match read_text(&shown, &text) {
                Ok(table) => read.push((shown, table)),
                Err(refused) => failures.extend(refused),
            },
            Err(error) => failures.push(format!("{}: {error}", path.display())),
        }
    }
    let mut homes: HashMap<&str, &str> = HashMap::new();
    for (shown, table) in &read {
        let mut met: HashMap<&str, ()> = HashMap::new();
        for row in table.rows() {
            match homes.get(row.case()) {
                Some(home) if home != shown => {
                    if met.insert(row.case(), ()).is_none() {
                        failures.push(format!(
                            "{shown} row {} case {}: the case stands in {home} too",
                            row.index,
                            row.case()
                        ));
                    }
                }
                _ => {
                    homes.insert(row.case(), shown);
                }
            }
        }
    }
    (read.into_iter().map(|(_, table)| table).collect(), failures)
}

/// `walk` returns the table failures of `directory` and, for `Kind::Words` and `Kind::Entries`, the
/// failures of each row of that kind checked against the documents under `root`. A `Kind::Words` or
/// `Kind::Entries` walk that meets no row of its kind fails.
pub(super) fn walk(directory: &Path, root: &Path, kind: Kind) -> Vec<String> {
    let (tables, mut failures) = tables(directory);
    if kind == Kind::Forms {
        return failures;
    }
    let mut walked = 0;
    for row in tables.iter().flat_map(Table::rows) {
        let of_kind = match row.form {
            Form::Words { .. } => kind == Kind::Words,
            Form::Entries { .. } => kind == Kind::Entries,
            Form::Hand { .. } => false,
        };
        if of_kind {
            walked += 1;
            failures.extend(held_in(root, row));
        }
    }
    if walked == 0 {
        let named = if kind == Kind::Words {
            "a word"
        } else {
            "an entries"
        };
        failures.push(format!(
            "{}: no table holds {named} row",
            directory.display()
        ));
    }
    failures
}

fn walked(kind: Kind) {
    let failures = walk(&top().join(TABLES), &top(), kind);
    assert!(
        failures.is_empty(),
        "{} failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn every_word_row_of_the_tables_holds() {
    walked(Kind::Words);
}

#[test]
fn every_entries_row_of_the_tables_holds() {
    walked(Kind::Entries);
}

#[test]
fn every_table_has_its_form() {
    walked(Kind::Forms);
}

const APPROVALS: &str =
    "a_committed_package_whose_restoration_stops_actuation_names_the_restarts_approvals";

pub(super) fn marks(row: &Row) -> Vec<&str> {
    let mut marks = Vec::new();
    match &row.form {
        Form::Words { keys, .. } => {
            marks.extend(
                keys.within
                    .iter()
                    .chain(&keys.out)
                    .chain(&keys.order)
                    .map(String::as_str),
            );
            marks.extend(keys.count.iter().map(|(mark, _)| mark.as_str()));
            marks.extend(keys.starts.iter().chain(&keys.ends).map(String::as_str));
            if let Some(Value::String(text)) = &keys.equals {
                marks.extend(text.to_str());
            }
        }
        Form::Entries { marks: within, .. } => marks.extend(within.iter().map(String::as_str)),
        Form::Hand { .. } => {}
    }
    marks
}

/// The hand row `tbd` holds the marker that ends a blocked prerequisite: a change of
/// [`readiness::TBD`] requires a matching `tbd` value and at least one `APPROVALS` mark ending in
/// `": "` followed by the new marker.
#[test]
fn the_hand_row_tbd_holds_the_readiness_marker() {
    let gamedays = table("gamedays").unwrap_or_else(|refused| panic!("{}", refused.join("\n")));
    assert_eq!(hand_rows(&gamedays), [(APPROVALS, "tbd")]);
    let words = hand(&gamedays, APPROVALS, "tbd").unwrap_or_else(|refused| panic!("{refused}"));
    assert_eq!(words, &Value::String(Text::from(readiness::TBD)));
    let ending = format!(": {}", readiness::TBD);
    let ended = gamedays
        .rows()
        .iter()
        .filter(|row| row.case() == APPROVALS)
        .flat_map(marks)
        .filter(|mark| mark.ends_with(&ending))
        .count();
    assert!(
        ended > 0,
        "no mark of the case {APPROVALS} ends in {ending:?}"
    );
}
