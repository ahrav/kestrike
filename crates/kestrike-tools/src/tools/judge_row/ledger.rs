//! The row of a verification ledger a run judges: its statement file and its mutant.

use crate::json::{self, Object, Value};

/// The one-line change of a row: `old` stands once in the file at `path`, and `new` takes its
/// place in the copy. `expect` is the text the row's own check prints when the change breaks it.
/// The judge compares it with nothing: the grader looks for it in the `detail` of the mutant
/// run's receipt, so a row without one names no check that its mutant must fail.
pub struct Mutant {
    pub path: String,
    pub old: String,
    pub new: String,
    pub expect: String,
}

/// What a run reads of a row. Both paths are relative to the tree's top.
pub struct Row {
    pub statement: String,
    pub mutant: Mutant,
}

fn object<'a>(held: &'a Object, key: &str) -> Option<&'a Object> {
    match held.get(key) {
        Some(Value::Object(found)) => Some(found),
        _ => None,
    }
}

fn string(held: &Object, key: &str) -> Option<String> {
    match held.get(key) {
        Some(Value::String(text)) => text.to_str().map(str::to_owned),
        _ => None,
    }
}

/// `row` reads the row `id` from the ledger's text.
///
/// # Errors
///
/// The reason of a text that is no JSON object with a `rows` list, of a ledger that holds no row
/// `id` or several, and of a row without a `statement.path` or without a `mutant` of the four
/// strings `path`, `old`, `new` and `expect`, the last of them not empty.
pub fn row(ledger: &str, id: &str) -> Result<Row, String> {
    let parsed = json::parse(ledger).map_err(|error| format!("the ledger is no JSON: {error}"))?;
    let rows = match &parsed {
        Value::Object(top) => match top.get("rows") {
            Some(Value::Array(rows)) => rows.as_slice(),
            _ => &[],
        },
        _ => &[],
    };
    let mut named = rows.iter().filter_map(|row| match row {
        Value::Object(row) if string(row, "id").as_deref() == Some(id) => Some(row),
        _ => None,
    });
    let (Some(found), None) = (named.next(), named.next()) else {
        return Err(format!("the ledger holds no single row {id}"));
    };
    let statement = object(found, "statement").and_then(|statement| string(statement, "path"));
    let mutant = object(found, "mutant").and_then(|mutant| {
        Some(Mutant {
            path: string(mutant, "path")?,
            old: string(mutant, "old")?,
            new: string(mutant, "new")?,
            expect: string(mutant, "expect").filter(|expect| !expect.is_empty())?,
        })
    });
    match (statement, mutant) {
        (Some(statement), Some(mutant)) => Ok(Row { statement, mutant }),
        (None, _) => Err(format!("the row {id} names no statement path")),
        (_, None) => Err(format!(
            "the row {id} holds no mutant of a path, an old, a new and an expected text"
        )),
    }
}
