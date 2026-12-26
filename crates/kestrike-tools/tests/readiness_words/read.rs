//! The table reader checks each row for one of the three forms before it reads any document.
//!
//! The reader rejects a table and reports one line per row with any of these errors: no matching
//! form, a word row with no key, an unknown key or cut, an empty mark, a mark in both `in` and `out`,
//! a zero `count`, a single-mark `order`, or a `nonempty` other than `true`.

use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::verify_receipts::SOURCE_BYTES;
use rustix::fs::{Mode, OFlags, ResolveFlags, open, openat2};

use super::cuts::{Cut, Step};
use super::tables;

pub(crate) struct Table {
    rows: Vec<Row>,
}

pub(crate) struct Row {
    pub(super) table: String,
    pub(super) index: usize,
    pub(super) case: String,
    pub(super) form: Form,
}

pub(super) enum Form {
    Words {
        document: String,
        region: Vec<Cut>,
        keys: Keys,
    },
    Entries {
        document: String,
        each: Vec<Step>,
        region: Vec<Cut>,
        marks: Vec<String>,
        ids: Vec<String>,
    },
    Hand {
        label: String,
        words: Value,
    },
}

#[derive(Default, PartialEq)]
pub(super) struct Keys {
    pub(super) within: Vec<String>,
    pub(super) out: Vec<String>,
    pub(super) count: Vec<(String, usize)>,
    pub(super) equals: Option<Value>,
    pub(super) order: Vec<String>,
    pub(super) starts: Option<String>,
    pub(super) ends: Option<String>,
    pub(super) nonempty: bool,
}

impl Table {
    pub(crate) fn rows(&self) -> &[Row] {
        &self.rows
    }
}

impl Row {
    pub(crate) fn case(&self) -> &str {
        &self.case
    }
}

/// `table` reads `tables/<name>.json` of the case directory.
///
/// # Errors
///
/// `table` returns one line for a file, JSON or table-level error, and otherwise one line per invalid
/// row in table order, each with the row's index from 0.
pub(crate) fn table(name: &str) -> Result<Table, Vec<String>> {
    read_table(
        &tables(),
        Path::new(&format!("{name}.json")),
        &format!("tables/{name}.json"),
    )
}

/// `shown` labels the table in refusal messages.
pub(super) fn read_table(root: &Path, path: &Path, shown: &str) -> Result<Table, Vec<String>> {
    let text = read_file(root, path).map_err(|error| vec![format!("{shown}: {error}")])?;
    read_text(shown, &text)
}

pub(super) fn read_file(root: &Path, path: &Path) -> Result<String, String> {
    let refused = |error| format!("no regular file: {}", io::Error::from(error));
    let root = open(
        root,
        OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(refused)?;
    let file = File::from(
        openat2(
            &root,
            path,
            OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
            ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS,
        )
        .map_err(refused)?,
    );
    let status = file
        .metadata()
        .map_err(|error| format!("no regular file: {error}"))?;
    if !status.is_file() {
        return Err("no regular file".to_owned());
    }
    bounded(file, SOURCE_BYTES)
}

/// `bounded` uses the first byte beyond `limit` to distinguish an oversized source from one exactly
/// `limit` bytes long.
pub(super) fn bounded(source: impl Read, limit: u64) -> Result<String, String> {
    let mut bytes = Vec::new();
    source
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|error| format!("the read fails: {error}"))?;
    if bytes.len() as u64 > limit {
        return Err(format!("the file exceeds {limit} bytes"));
    }
    String::from_utf8(bytes).map_err(|_| "no UTF-8".to_owned())
}

/// `hand` returns `words` from the unique hand row matching `case` and `label`.
///
/// # Errors
///
/// For zero or multiple matches, the error reports the match count.
pub(crate) fn hand<'a>(table: &'a Table, case: &str, label: &str) -> Result<&'a Value, String> {
    let found: Vec<&Value> = table
        .rows
        .iter()
        .filter_map(|row| match &row.form {
            Form::Hand { label: held, words } if row.case == case && held == label => Some(words),
            _ => None,
        })
        .collect();
    match found[..] {
        [words] => Ok(words),
        _ => Err(format!(
            "{} hand rows of case {case:?} have the label {label:?}",
            found.len()
        )),
    }
}

pub(crate) fn hand_rows(table: &Table) -> Vec<(&str, &str)> {
    table
        .rows
        .iter()
        .filter_map(|row| match &row.form {
            Form::Hand { label, .. } => Some((row.case.as_str(), label.as_str())),
            _ => None,
        })
        .collect()
}

pub(super) fn read_text(shown: &str, text: &str) -> Result<Table, Vec<String>> {
    let refused = |reason: String| vec![format!("{shown}: {reason}")];
    let value = json::parse_unique(text).map_err(|error| refused(format!("no JSON: {error}")))?;
    let Value::Object(top) = value else {
        return Err(refused("the table is no object".to_owned()));
    };
    known(&top, &["rows"]).map_err(refused)?;
    let rows = match top.get("rows") {
        Some(Value::Array(rows)) if !rows.is_empty() => rows,
        _ => return Err(refused("rows is absent or empty".to_owned())),
    };
    let (mut read, mut failures) = (Vec::new(), Vec::new());
    for (index, row) in rows.iter().enumerate() {
        match read_row(shown, index, row) {
            Ok(row) => read.push(row),
            Err((Some(case), reason)) => {
                let case = super::shown(&case);
                failures.push(format!("{shown} row {index} case {case}: {reason}"));
            }
            Err((None, reason)) => failures.push(format!("{shown} row {index}: {reason}")),
        }
    }
    if failures.is_empty() {
        Ok(Table { rows: read })
    } else {
        Err(failures)
    }
}

const HAND: [&str; 3] = ["case", "hand", "words"];
const ENTRIES: [&str; 6] = ["case", "document", "region", "each", "ids", "in"];
const WORDS: [&str; 11] = [
    "case", "document", "region", "in", "out", "count", "equals", "order", "starts", "ends",
    "nonempty",
];

fn read_row(shown: &str, index: usize, value: &Value) -> Result<Row, (Option<String>, String)> {
    let Value::Object(row) = value else {
        return Err((None, "the row is no object".to_owned()));
    };
    let case = required(row, "case")
        .and_then(|case| text(case, "case"))
        .map_err(|reason| (None, reason))?;
    let form = if row.get("hand").is_some() {
        known(row, &HAND).and_then(|()| {
            Ok(Form::Hand {
                label: text(required(row, "hand")?, "hand")?,
                words: required(row, "words")?.clone(),
            })
        })
    } else if row.get("each").is_some() || row.get("ids").is_some() {
        known(row, &ENTRIES).and_then(|()| entries(row))
    } else {
        known(row, &WORDS).and_then(|()| words(row))
    }
    .map_err(|reason| (Some(case.clone()), reason))?;
    Ok(Row {
        table: shown.to_owned(),
        index,
        case,
        form,
    })
}

fn entries(row: &Object) -> Result<Form, String> {
    let region = cuts(required(row, "region")?)?;
    if !matches!(region.first(), Some(Cut::Member(_))) {
        return Err("an entries row's region opens with a member cut".to_owned());
    }
    written_first("", &region)?;
    let Value::Array(ids) = required(row, "ids")? else {
        return Err("ids is no list".to_owned());
    };
    Ok(Form::Entries {
        document: text(required(row, "document")?, "document")?,
        each: path(required(row, "each")?)?,
        region,
        marks: marks(required(row, "in")?, "in")?,
        ids: ids
            .iter()
            .map(|id| text(id, "an id"))
            .collect::<Result<_, _>>()?,
    })
}

fn words(row: &Object) -> Result<Form, String> {
    let mut keys = Keys::default();
    if let Some(value) = row.get("in") {
        keys.within = marks(value, "in")?;
    }
    if let Some(value) = row.get("out") {
        keys.out = marks(value, "out")?;
    }
    if let Some(both) = keys.within.iter().find(|within| keys.out.contains(within)) {
        return Err(format!("the mark {both:?} stands in both in and out"));
    }
    if let Some(value) = row.get("count") {
        let Value::Object(counts) = value else {
            return Err("count is no object".to_owned());
        };
        if counts.is_empty() {
            return Err("count is empty".to_owned());
        }
        for (key, n) in counts.iter() {
            let mark = mark(&Value::String(key.clone()), "count")?;
            let n = match n {
                Value::Integer(n) => native::<usize>(n),
                _ => None,
            };
            match n {
                Some(0) => return Err(format!("the count of {mark:?} is 0")),
                Some(n) => keys.count.push((mark, n)),
                None => return Err(format!("the count of {mark:?} is no integer above 0")),
            }
        }
    }
    keys.equals = row.get("equals").cloned();
    if let Some(value) = row.get("order") {
        keys.order = marks(value, "order")?;
        if keys.order.len() < 2 {
            return Err("an order holds one mark".to_owned());
        }
    }
    keys.starts = row
        .get("starts")
        .map(|value| mark(value, "starts"))
        .transpose()?;
    keys.ends = row
        .get("ends")
        .map(|value| mark(value, "ends"))
        .transpose()?;
    keys.nonempty = match row.get("nonempty") {
        None => false,
        Some(Value::Bool(true)) => true,
        Some(_) => return Err("nonempty is no true".to_owned()),
    };
    let document = text(required(row, "document")?, "document")?;
    let region = cuts(required(row, "region")?)?;
    written_first(&document, &region)?;
    if keys == Keys::default() {
        return Err("the row has none of the three forms: a word row holds no key".to_owned());
    }
    Ok(Form::Words {
        document,
        region,
        keys,
    })
}

fn written_first(document: &str, region: &[Cut]) -> Result<(), String> {
    let first = matches!(region.first(), Some(Cut::Written));
    let later = region.iter().skip(1).any(|cut| *cut == Cut::Written);
    if later || (first && !document.ends_with(".rs")) {
        return Err(
            "the cut written stands elsewhere than first in the region of a row over a `.rs` \
             document"
                .to_owned(),
        );
    }
    Ok(())
}

fn known(row: &Object, keys: &[&str]) -> Result<(), String> {
    match row
        .iter()
        .find(|(key, _)| !keys.iter().any(|known| key == known))
    {
        Some((key, _)) => Err(format!(
            "the key {} is unknown",
            json::line(&Value::String(key.clone()))
        )),
        None => Ok(()),
    }
}

fn required<'a>(row: &'a Object, key: &str) -> Result<&'a Value, String> {
    row.get(key)
        .ok_or_else(|| format!("the row has none of the three forms: {key} is absent"))
}

fn text(value: &Value, what: &str) -> Result<String, String> {
    match value {
        Value::String(text) => match text.to_str() {
            Some("") => Err(format!("{what} is empty")),
            Some(text) => Ok(text.to_owned()),
            None => Err(format!("{what} holds a lone surrogate")),
        },
        _ => Err(format!("{what} is no text")),
    }
}

fn mark(value: &Value, what: &str) -> Result<String, String> {
    match value {
        Value::String(text) if text.is_empty() => Err(format!("a mark is empty: {what}")),
        _ => text(value, what),
    }
}

fn native<T: std::str::FromStr>(integer: &json::Integer) -> Option<T> {
    integer.to_string().parse().ok()
}

fn marks(value: &Value, what: &str) -> Result<Vec<String>, String> {
    match value {
        Value::Array(marks) if !marks.is_empty() => {
            marks.iter().map(|each| mark(each, what)).collect()
        }
        _ => Err(format!("{what} is no list of marks")),
    }
}

pub(super) fn cuts(value: &Value) -> Result<Vec<Cut>, String> {
    let Value::Array(cuts) = value else {
        return Err("region is no list of cuts".to_owned());
    };
    cuts.iter().map(cut_of).collect()
}

fn cut_of(value: &Value) -> Result<Cut, String> {
    let unknown = || format!("the cut {} is unknown", json::line(value));
    let Value::Object(cut) = value else {
        return Err(unknown());
    };
    let mark = |key: &str| mark(required(cut, key)?, key);
    let keys: Vec<&str> = cut.iter().filter_map(|(key, _)| key.to_str()).collect();
    if keys.len() != cut.len() {
        return Err(unknown());
    }
    Ok(match keys[..] {
        ["step"] => Cut::Step(mark("step")?),
        ["step", "field"] | ["field", "step"] => Cut::Field {
            step: mark("step")?,
            field: mark("field")?,
        },
        ["section"] => Cut::Section(mark("section")?),
        ["row"] => Cut::Row(mark("row")?),
        ["line"] => Cut::Line(mark("line")?),
        ["cells", "cell"] | ["cell", "cells"] => Cut::Cells {
            id: mark("cells")?,
            cell: match cut.get("cell") {
                Some(Value::Integer(cell)) => native(cell).ok_or_else(unknown)?,
                _ => return Err(unknown()),
            },
        },
        ["member"] => Cut::Member(path(required(cut, "member")?)?),
        ["after"] => Cut::After(mark("after")?),
        ["before"] => Cut::Before(mark("before")?),
        ["after_last"] => Cut::AfterLast(mark("after_last")?),
        ["flat"] if cut.get("flat") == Some(&Value::Bool(true)) => Cut::Flat,
        ["written"] if cut.get("written") == Some(&Value::Bool(true)) => Cut::Written,
        _ => return Err(unknown()),
    })
}

fn path(value: &Value) -> Result<Vec<Step>, String> {
    let Value::Array(steps) = value else {
        return Err(format!("the member path {} is no list", json::line(value)));
    };
    steps
        .iter()
        .map(|step| {
            let unknown = || format!("the step {} of a member path is unknown", json::line(step));
            Ok(match step {
                Value::String(key) if *key == "*" => Step::Every,
                Value::String(key) => Step::Key(
                    key.to_str()
                        .ok_or_else(|| "a key of a member path holds a lone surrogate".to_owned())?
                        .to_owned(),
                ),
                Value::Integer(index) => Step::Index(native(index).ok_or_else(unknown)?),
                Value::Object(id) if id.len() == 1 => Step::Id(text(
                    id.get("id").ok_or_else(unknown)?,
                    "an id of a member path",
                )?),
                _ => return Err(unknown()),
            })
        })
        .collect()
}
