//! The reader of the benchmark's recorded baseline. [`Record::read`] takes a record that is
//! whole and refuses every other: a fault of the bytes as JSON is named in the reader's own
//! words, and every other refusal names the path of the member at fault, which is empty for
//! the record itself.
//!
//! WHOLE-RECORD: a record that [`Record::read`] returns holds each member of its form and no
//! other, each of the form's type; its `rows` and the `values` of each of its five runs name
//! the same targets, each once and under the record's kind; and each row's `figure` is the
//! median of the five runs' values of its target, written as the token of a run, and its
//! `spread` their greatest less their least, in exact decimals.

use crate::decimal::Decimal;
use crate::gameday::exact;
use crate::json;
use crate::measure::reader::{self, Value};
use crate::measure::sha256;

/// A number of an input file: its token as the file writes it, and the token's exact value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Number {
    pub(super) token: String,
    pub(super) value: Decimal,
}

/// One row of the record: a target with the figure and the spread of its five runs.
#[derive(Debug)]
pub(super) struct Row {
    pub(super) target: String,
    pub(super) figure: Number,
    pub(super) spread: Number,
}

/// What the comparison reads of a whole record.
#[derive(Debug)]
pub(super) struct Record {
    pub(super) kind: String,
    pub(super) rows: Vec<Row>,
    pub(super) floors_read_on: String,
}

/// The refusal `why` of the member at `path`; the root's path is empty.
pub(super) fn refused(path: &str, why: &str) -> String {
    match path {
        "" => why.to_owned(),
        path => format!("{path}: {why}"),
    }
}

/// The path of the member `name` of the object at `path`.
fn under(path: &str, name: &str) -> String {
    match path {
        "" => name.to_owned(),
        path => format!("{path}.{name}"),
    }
}

/// The members of the object `value` at `path`, in the file's order.
pub(super) fn held<'v>(value: &'v Value, path: &str) -> Result<&'v [(String, Value)], String> {
    match value {
        Value::Object(members) => Ok(members),
        _ => Err(refused(path, "is not an object")),
    }
}

/// The items of the array `value` at `path`.
pub(super) fn list<'v>(value: &'v Value, path: &str) -> Result<&'v [Value], String> {
    match value {
        Value::Array(items) => Ok(items),
        _ => Err(refused(path, "is not an array")),
    }
}

/// The text of the string `value` at `path`.
pub(super) fn text<'v>(value: &'v Value, path: &str) -> Result<&'v str, String> {
    match value {
        Value::Text(text) => Ok(text),
        _ => Err(refused(path, "is not a string")),
    }
}

/// The number `value` at `path`: a whole number by its digits and every other number by its
/// token, each with the exact value that the strict reader and the game-day judge's `exact`
/// give the token. A token whose fraction a double does not carry is refused in that reader's
/// words.
pub(super) fn number(value: &Value, path: &str) -> Result<Number, String> {
    let token = match value {
        Value::Integer(whole) => whole.to_string(),
        Value::Decimal(token) => token.clone(),
        _ => return Err(refused(path, "is not a number")),
    };
    let read = json::parse_strict(&token).map_err(|error| refused(path, &error.to_string()))?;
    let value = exact(&read).ok_or_else(|| refused(path, "is no finite number"))?;
    Ok(Number { token, value })
}

/// The values of the members `names` of the object `value` at `path`, which holds each of them
/// and no other member.
fn members<'v, const N: usize>(
    value: &'v Value,
    path: &str,
    names: [&str; N],
) -> Result<[&'v Value; N], String> {
    let held = held(value, path)?;
    if let Some((key, _)) = held.iter().find(|(key, _)| !names.contains(&key.as_str())) {
        return Err(refused(&under(path, key), "the member is unknown"));
    }
    let mut values = [value; N];
    for (value, name) in values.iter_mut().zip(names) {
        let member = held.iter().find(|(key, _)| key == name);
        let missing = || refused(&under(path, name), "the member is missing");
        *value = &member.ok_or_else(missing)?.1;
    }
    Ok(values)
}

/// Holds the string `value` at `path` to the form of a SHA-256.
fn digest(value: &Value, path: &str) -> Result<(), String> {
    match sha256::is_hex(text(value, path)?) {
        true => Ok(()),
        false => Err(refused(path, "is not 64 lowercase hexadecimal digits")),
    }
}

/// The five items of the array `value` at `path`.
fn five<'v>(value: &'v Value, path: &str) -> Result<&'v [Value; 5], String> {
    let items = list(value, path)?.try_into();
    items.map_err(|_| refused(path, "holds another count of entries than five"))
}

impl Record {
    /// Reads `bytes` as a record, as WHOLE-RECORD holds it.
    ///
    /// # Errors
    ///
    /// The reader's fault for bytes that are no JSON value, and otherwise the path of the
    /// first member at fault with what it lacks.
    pub(super) fn read(bytes: &[u8]) -> Result<Record, String> {
        let root = reader::parse(bytes).map_err(|fault| fault.to_string())?;
        let names = [
            "form",
            "kind",
            "hosts",
            "workload_sha256",
            "seal",
            "commit",
            "runs",
            "gate_runs",
            "rows",
            "floors_read_on",
        ];
        let [
            form,
            kind,
            hosts,
            workload,
            seal,
            commit,
            runs,
            gates,
            rows,
            floors,
        ] = members(&root, "", names)?;
        if *form != Value::Integer(1) {
            return Err(refused("form", "is not 1"));
        }
        let kind = text(kind, "kind")?;
        for (host, name) in members(hosts, "hosts", ["client", "owner", "volume"])?
            .iter()
            .zip(["hosts.client", "hosts.owner", "hosts.volume"])
        {
            text(host, name)?;
        }
        digest(workload, "workload_sha256")?;
        let [id, sealed] = members(seal, "seal", ["id", "sha256"])?;
        text(id, "seal.id")?;
        digest(sealed, "seal.sha256")?;
        text(commit, "commit")?;
        for (at, gate) in five(gates, "gate_runs")?.iter().enumerate() {
            text(gate, &format!("gate_runs[{at}]"))?;
        }
        let mut seeds = Vec::new();
        let mut printed = Vec::new();
        for (at, run) in five(runs, "runs")?.iter().enumerate() {
            let path = format!("runs[{at}]");
            let [id, seed, values, sizes] = members(run, &path, ["id", "seed", "values", "sizes"])?;
            text(id, &under(&path, "id"))?;
            held(sizes, &under(&path, "sizes"))?;
            let Value::Integer(seed) = seed else {
                return Err(refused(&under(&path, "seed"), "is not a whole number"));
            };
            if seeds.contains(seed) {
                return Err(refused(
                    &under(&path, "seed"),
                    "repeats an earlier run's seed",
                ));
            }
            seeds.push(*seed);
            let path = under(&path, "values");
            let values = held(values, &path)?.iter().map(|(target, value)| {
                number(value, &under(&path, target)).map(|value| (target.as_str(), value))
            });
            let values = values.collect::<Result<Vec<_>, _>>()?;
            printed.push((path, values));
        }
        let rows = list(rows, "rows")?;
        if rows.is_empty() {
            return Err(refused("rows", "holds no row"));
        }
        let mut read: Vec<Row> = Vec::new();
        for (at, row) in rows.iter().enumerate() {
            let path = format!("rows[{at}]");
            let [target, figure, spread] = members(row, &path, ["target", "figure", "spread"])?;
            let name = under(&path, "target");
            let target = text(target, &name)?;
            if !target
                .strip_prefix(kind)
                .is_some_and(|rest| rest.starts_with('.'))
            {
                return Err(refused(&name, "names another kind than the record's"));
            }
            if read.iter().any(|row| row.target == target) {
                return Err(refused(&name, "repeats an earlier row's target"));
            }
            let figure = number(figure, &under(&path, "figure"))?;
            let spread = number(spread, &under(&path, "spread"))?;
            let of = |(_, values): &(String, Vec<(&str, Number)>)| {
                let value = values.iter().find(|(name, _)| *name == target);
                value.map(|(_, value)| value.clone())
            };
            let Some(mut values) = printed.iter().map(of).collect::<Option<Vec<Number>>>() else {
                return Err(refused(&name, "a run's values hold no such target"));
            };
            values.sort_by(|one, other| one.value.cmp(&other.value));
            let token = values.iter().any(|run| run.token == figure.token);
            if figure.value != values[2].value || !token {
                let why = "is not the median of the five runs' values, as a run's token";
                return Err(refused(&under(&path, "figure"), why));
            }
            if spread.value != &values[4].value - &values[0].value {
                let why = "is not the greatest of the five runs' values less their least";
                return Err(refused(&under(&path, "spread"), why));
            }
            let target = target.to_owned();
            read.push(Row {
                target,
                figure,
                spread,
            });
        }
        if let Some((path, _)) = printed
            .iter()
            .find(|(_, values)| values.len() != read.len())
        {
            return Err(refused(path, "names other targets than the record's rows"));
        }
        Ok(Record {
            kind: kind.to_owned(),
            rows: read,
            floors_read_on: text(floors, "floors_read_on")?.to_owned(),
        })
    }
}

#[cfg(test)]
#[path = "record_tests.rs"]
mod tests;
