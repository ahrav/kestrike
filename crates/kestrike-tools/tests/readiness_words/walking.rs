//! The walking cases read the tables in file-name order and check each word row and entries row
//! against the committed documents. `walk` returns the failure lines, and each case prints them.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use kestrike_tools::json::Value;
use kestrike_tools::readiness;
use kestrike_tools::text::Text;

use super::held::{Documents, held_on};
use super::read::{Form, Keys, read_table};
use super::tables as tables_directory;
use super::{Row, Table, hand, hand_rows, shown, table, top};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Words,
    Entries,
    Forms,
}

/// `tables` reads the entries of `directory` in file-name byte order and reports a case that stands
/// in two tables at the later table's first row of it.
pub(super) fn tables(directory: &Path) -> (Vec<Table>, Vec<String>) {
    let shown_directory = directory.display();
    let listing = match fs::read_dir(directory) {
        Ok(listing) => listing,
        Err(error) => {
            return (
                Vec::new(),
                vec![format!(
                    "{shown_directory}: the directory does not list: {error}"
                )],
            );
        }
    };
    let (mut names, mut failures) = (Vec::new(), Vec::new());
    for entry in listing {
        match entry {
            Ok(entry) => names.push(entry.file_name()),
            Err(error) => failures.push(format!(
                "{shown_directory}: an entry does not list: {error}"
            )),
        }
    }
    names.sort_unstable_by(|a, b| a.as_encoded_bytes().cmp(b.as_encoded_bytes()));
    if names.is_empty() && failures.is_empty() {
        failures.push(format!("{shown_directory}: the directory is empty"));
    }
    let mut read = Vec::new();
    for name in names {
        let path = directory.join(&name);
        let regular = fs::symlink_metadata(&path).is_ok_and(|status| status.is_file());
        let label = match name.to_str() {
            Some(name) => format!("tables/{}", shown(name)),
            None => format!("tables/{name:?}"),
        };
        if !regular || !name.as_encoded_bytes().ends_with(b".json") {
            failures.push(format!("{label}: no regular *.json file"));
            continue;
        }
        match read_table(directory, Path::new(&name), &label) {
            Ok(table) => read.push(table),
            Err(refused) => failures.extend(refused),
        }
    }
    let mut homes: HashMap<&str, usize> = HashMap::new();
    for (ordinal, table) in read.iter().enumerate() {
        let mut met = HashSet::new();
        for row in table.rows() {
            let home = *homes.entry(row.case()).or_insert(ordinal);
            if home != ordinal && met.insert(row.case()) {
                failures.push(format!(
                    "{} row {} case {}: the case stands in {} too",
                    row.table,
                    row.index,
                    shown(row.case()),
                    read[home].rows()[0].table
                ));
            }
        }
    }
    (read, failures)
}

/// `walk` returns the table failures of `directory` and, for `Kind::Words` and `Kind::Entries`, the
/// failures of each row of that kind checked against the documents under `root`. A `Kind::Words` or
/// `Kind::Entries` walk that meets no row of its kind fails.
pub(super) fn walk(directory: &Path, root: &Path, kind: Kind) -> Vec<String> {
    let (tables, mut failures) = tables(directory);
    if kind == Kind::Forms {
        return failures;
    }
    let mut documents = Documents::new(root);
    let mut walked = 0;
    for row in tables.iter().flat_map(Table::rows) {
        let of_kind = match row.form {
            Form::Words { .. } => kind == Kind::Words,
            Form::Entries { .. } => kind == Kind::Entries,
            Form::Hand { .. } => false,
        };
        if of_kind {
            walked += 1;
            failures.extend(held_on(&mut documents, row));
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
    holds(&tables_directory(), &top(), kind);
}

/// Fails unless the walk of `kind` over the tables of `directory` and the documents under `root`
/// prints no failure. The failure's first line holds the count of the walk's failures, and each
/// line behind it one of them.
fn holds(directory: &Path, root: &Path, kind: Kind) {
    let failures = walk(directory, root, kind);
    assert!(
        failures.is_empty(),
        "{} failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// Fails unless every word row of the tables of `directory` holds on the documents under `root`.
/// The case runs it over the checkout, and a control over a copy whose document it changed.
pub(super) fn word_rows_hold(directory: &Path, root: &Path) {
    holds(directory, root, Kind::Words);
}

#[test]
fn every_word_row_of_the_tables_holds() {
    word_rows_hold(&tables_directory(), &top());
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

/// `marks` are the marks a row asks its region to hold: those of `in`, `order`, `count`, `starts`,
/// `ends`, the texts of `equals`, and the `in` of an entries row whose `ids` names an element.
pub(super) fn marks(row: &Row) -> Vec<&str> {
    let mut marks = Vec::new();
    match &row.form {
        Form::Words { keys, .. } => {
            let Keys {
                within,
                out: _,
                count,
                equals,
                order,
                starts,
                ends,
                nonempty: _,
            } = keys;
            marks.extend(within.iter().chain(order).map(String::as_str));
            marks.extend(count.iter().map(|(mark, _)| mark.as_str()));
            marks.extend(starts.iter().chain(ends).map(String::as_str));
            match equals {
                Some(Value::String(text)) => marks.extend(text.to_str()),
                Some(Value::Array(items)) => {
                    marks.extend(items.iter().filter_map(|item| match item {
                        Value::String(text) => text.to_str(),
                        _ => None,
                    }))
                }
                _ => {}
            }
        }
        Form::Entries {
            marks: within, ids, ..
        } if !ids.is_empty() => marks.extend(within.iter().map(String::as_str)),
        Form::Entries { .. } | Form::Hand { .. } => {}
    }
    marks
}

/// `tbd_holds` returns `Ok(())` when `tbd` of the case `APPROVALS` is the table's only hand row, its
/// words equal [`readiness::TBD`], and one mark of [`marks`] of a row of the case ends in `": "` and
/// that marker.
pub(super) fn tbd_holds(table: &Table) -> Result<(), String> {
    if hand_rows(table) != [(APPROVALS, "tbd")] {
        return Err(format!("the hand rows are {:?}", hand_rows(table)));
    }
    let words = hand(table, APPROVALS, "tbd")?;
    if words != &Value::String(Text::from(readiness::TBD)) {
        return Err(format!("the hand row tbd holds {words:?}"));
    }
    let ending = format!(": {}", readiness::TBD);
    let ended = table
        .rows()
        .iter()
        .filter(|row| row.case() == APPROVALS)
        .flat_map(marks)
        .any(|mark| mark.ends_with(&ending));
    if ended {
        Ok(())
    } else {
        Err(format!(
            "no mark of the case {APPROVALS} ends in {ending:?}"
        ))
    }
}

/// The hand row `tbd` holds the marker that ends a blocked prerequisite: a change of
/// [`readiness::TBD`] requires a matching `tbd` value and at least one `APPROVALS` mark the region
/// must hold ending in `": "` followed by the new marker.
#[test]
fn the_hand_row_tbd_holds_the_readiness_marker() {
    let gamedays = table("gamedays").unwrap_or_else(|refused| panic!("{}", refused.join("\n")));
    assert_eq!(tbd_holds(&gamedays), Ok(()));
}
