//! The harness checks every value a run takes from `chaos/ledger.json` once, before the run makes a
//! directory or starts a command.

use std::path::Path;

use crate::chaos_judges::core::LEDGER_BYTES;
use crate::chaos_judges::core::rows::{COUNT_PREFIX, LOAD_KEYS, is_count_key, is_name};
use crate::chaos_judges::core::values::{object, string, whole};
use crate::json::{Integer, Object, Text, Value};
use crate::python;
use crate::text::{strip_str, text};

use super::files::{parsed, raised, read_bounded, unparsed};
use super::sweep::Fault;

/// A ledger row a run judges, with the tool its `judge` field names.
#[derive(Clone, Debug, PartialEq)]
pub struct Judged {
    pub(super) id: String,
    pub(super) row: Object,
    pub(super) tool: String,
}

/// The checked settings of the run of one scenario row. `rows` holds the scenario's row first, then
/// the row of each invariant it lists, in the list's order.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub(super) scenario: String,
    pub(super) profiles: Vec<String>,
    pub(super) counts: Object,
    pub(super) workers: Integer,
    pub(super) batch_s: Integer,
    pub(super) for_s: Integer,
    pub(super) deadline_s: Integer,
    pub(super) rows: Vec<Judged>,
}

/// The class and the words of a failed read of the ledger.
type Lacking = (&'static str, Text);

fn key_error(name: &str) -> Lacking {
    ("KeyError", Text::from(format!("'{name}'")))
}

fn member<'a>(object: &'a Object, name: &str) -> Result<&'a Value, Lacking> {
    object.get(name).ok_or_else(|| key_error(name))
}

fn rows_in<'a>(ledger: &'a Object, name: &str) -> Result<&'a [Value], Lacking> {
    match ledger.get(name) {
        None => Ok(&[]),
        Some(Value::Array(listed)) => Ok(listed),
        Some(Value::Object(members)) if members.is_empty() => Ok(&[]),
        Some(Value::String(text)) if text.is_empty() => Ok(&[]),
        Some(Value::Object(_) | Value::String(_)) => Err(no_row(&Value::String(Text::new()))),
        Some(other) => {
            let words = format!("'{}' object is not iterable", python::type_name(other));
            Err(("TypeError", Text::from(words)))
        }
    }
}

/// `no_row` gives the interpreter's words for the read of a member by its name from `value`, a
/// list, a string, a number, a truth value or `null`.
fn no_row(value: &Value) -> Lacking {
    let words = match value {
        Value::Array(_) => String::from("list indices must be integers or slices, not str"),
        Value::String(_) => String::from("string indices must be integers"),
        other => format!("'{}' object is not subscriptable", python::type_name(other)),
    };
    ("TypeError", Text::from(words))
}

fn unhashable(value: &Value) -> Lacking {
    let words = format!("unhashable type: '{}'", python::type_name(value));
    ("TypeError", Text::from(words))
}

fn quoted(text: &Text) -> String {
    python::repr_3_9(&Value::String(text.clone()))
}

/// `keyed` returns the rows of a section a run reads by their ids.
fn keyed<'a>(ledger: &'a Object, name: &str) -> Result<Vec<&'a Object>, Text> {
    let failed = |(class, words): Lacking| text!("the harness failed: ", class, ": ", words);
    member(ledger, name).map_err(failed)?;
    let mut rows = Vec::new();
    for row in rows_in(ledger, name).map_err(failed)? {
        let row = object(row).ok_or_else(|| no_row(row)).map_err(failed)?;
        if let Some(id @ (Value::Array(_) | Value::Object(_))) = row.get("id") {
            return Err(failed(unhashable(id)));
        }
        rows.push(row);
    }
    Ok(rows)
}

/// `profiles_of` returns the scenario's ordered sweep list: `load.reference` up to its first `;`, a
/// comma-separated list of profile names.
fn profiles_of(load: &Object) -> Result<Vec<String>, Lacking> {
    let reference = member(load, "reference")?;
    let reference = string(reference).ok_or_else(|| {
        let kind = python::type_name(reference);
        let words = format!("'{kind}' object has no attribute 'split'");
        ("AttributeError", Text::from(words))
    })?;
    let names: Option<Vec<String>> = reference.partition(b';').0.to_str().map(|listed| {
        let stripped = |name| strip_str(name).to_owned();
        listed.split(',').map(stripped).collect()
    });
    names
        .filter(|names| names.iter().all(|name| is_name(name)))
        .ok_or_else(|| {
            let shown = Text::from_code_points(reference.code_points().take(80))
                .expect("the code points of a text");
            let rule = "load.reference names no profile set before its first `;`: ";
            ("ValueError", text!(rule, quoted(&shown)))
        })
}

/// `counts_of` returns each load parameter `count_<key>` under `<key>`, in the row's order.
fn counts_of(load: &Object) -> Result<Object, Lacking> {
    let mut counts = Object::new();
    for (name, value) in load.iter() {
        if LOAD_KEYS.iter().any(|key| *name == *key) {
            continue;
        }
        let key = name
            .to_str()
            .and_then(|name| name.strip_prefix(COUNT_PREFIX));
        let key = key.filter(|key| is_count_key(key));
        let amount = whole(value).filter(|&amount| *amount >= Integer::from(0_u64));
        let (Some(key), Some(_)) = (key, amount) else {
            let (value, keys) = (python::repr_3_9(value), LOAD_KEYS.join(", "));
            let rule = " or count_<key> with a whole number of at least 0, under a key of lowercase \
                        letters, digits and underscores";
            let head = text!("load.", name, " is ", value);
            let words = text!(head, ": a load parameter is one of ", keys, rule);
            return Err(("ValueError", words));
        };
        counts.insert(key, value.clone());
    }
    Ok(counts)
}

/// `scripted` accepts `chaos/judges/<family>/<file>.py` when both names contain one or more
/// lowercase ASCII letters, digits, or underscores.
fn scripted(tool: &str) -> bool {
    let word = |word: &str| {
        let lower = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_';
        !word.is_empty() && word.bytes().all(lower)
    };
    let path = tool.strip_prefix("chaos/judges/");
    let parts = path.and_then(|path| path.strip_suffix(".py")?.split_once('/'));
    parts.is_some_and(|(family, file)| word(family) && word(file))
}

/// A judge command names a regular script in a family directory and the row it decides.
fn judge_of(top: &Path, name: &str, row: &Object) -> Result<String, Lacking> {
    let command = member(row, "judge")?;
    let words = string(command).map(Text::split).unwrap_or_default();
    let script = match words.as_slice() {
        [tool, id] if *id == name => tool.to_str().filter(|path| scripted(path)),
        _ => None,
    }
    .ok_or_else(|| {
        let head = text!("the judge of ", name, " is ", python::repr_3_9(command));
        (
            "ValueError",
            text!(
                head,
                "; a judge is chaos/judges/<family>/<file>.py and its row id"
            ),
        )
    })?;
    let path = Path::new(script);
    let family = path.parent().expect("scripted requires a family directory");
    for entry in [Path::new("chaos/judges"), family, path] {
        let kind = std::fs::symlink_metadata(top.join(entry));
        if !kind.is_ok_and(|m| {
            if entry == path {
                m.is_file()
            } else {
                m.is_dir()
            }
        }) {
            return Err((
                "ValueError",
                Text::from(format!(
                    "{} is no regular file or directory of the judges",
                    entry.display()
                )),
            ));
        }
    }
    Ok(script.to_owned())
}

/// `listed_of` returns the row ids `invariants` lists, each once and other than the scenario's own.
fn listed_of<'a>(row: &'a Object, scenario: &str) -> Result<Vec<&'a str>, Lacking> {
    let listed = member(row, "invariants")?;
    let rule = || {
        let rule = "invariants lists row ids, each once, other than the scenario's own";
        ("ValueError", Text::from(rule))
    };
    let Value::Array(listed) = listed else {
        return Err(rule());
    };
    if let Some(held) = listed
        .iter()
        .find(|name| matches!(name, Value::Array(_) | Value::Object(_)))
    {
        return Err(unhashable(held));
    }
    let mut names = Vec::new();
    for name in listed {
        let name = string(name).and_then(Text::to_str);
        let name = name.filter(|name| is_name(name) && *name != scenario && !names.contains(name));
        names.push(name.ok_or_else(rule)?);
    }
    Ok(names)
}

impl Settings {
    /// `read` reads `<top>/chaos/ledger.json` and checks what a run of `scenario` takes from it.
    ///
    /// # Errors
    ///
    /// `read` returns the refusal sentence for a ledger it cannot read, an id two rows share, a
    /// scenario the ledger lacks, and a row that lacks what the run needs or names a judge outside
    /// the regular scripts under `chaos/judges/`.
    pub fn read(top: &Path, scenario: &Text) -> Result<Self, Text> {
        let unread =
            |(class, words): Lacking| text!("cannot read chaos/ledger.json: ", class, ": ", words);
        let path = top.join("chaos").join("ledger.json");
        let failed = |fault: Fault| text!("the harness failed: ", fault.shown());
        let data = read_bounded(&path, LEDGER_BYTES).map_err(|fault| match fault {
            Fault::Run(error) => unread(("RunError", error.words().clone())),
            fault => failed(fault),
        })?;
        let parsed = parsed(&data).map_err(|error| match unparsed(error) {
            Ok(error) => {
                let (class, words) = raised(&data, &error, 0);
                unread((class, Text::from(words)))
            }
            Err(fault) => failed(fault),
        })?;
        let Value::Object(ledger) = parsed else {
            return Err(unread((
                "TypeError",
                Text::from("the ledger is no JSON object"),
            )));
        };
        let mut ids = Vec::new();
        for name in ["fences", "invariants", "scenarios"] {
            for row in rows_in(&ledger, name).map_err(unread)? {
                let row = object(row).ok_or_else(|| no_row(row)).map_err(unread)?;
                ids.push(member(row, "id").map_err(unread)?);
            }
        }
        let twice = |id: &&&Value| ids.iter().filter(|other| python::same(id, other)).count() > 1;
        let mut shared: Vec<Text> = ids
            .iter()
            .filter(twice)
            .map(|id| python::str_3_9(id))
            .collect();
        shared.sort();
        if let Some(shared) = shared.first() {
            let rule = " to more than one row";
            return Err(text!(
                "chaos/ledger.json gives the id ",
                quoted(shared),
                rule
            ));
        }
        let (scenarios, invariants) = (keyed(&ledger, "scenarios")?, keyed(&ledger, "invariants")?);
        let named = |rows: &[&'_ Object], id: &str| -> Option<Object> {
            let row = rows.iter().rfind(|row| {
                row.get("id")
                    .and_then(string)
                    .is_some_and(|held| *held == id)
            });
            row.map(|row| (*row).clone())
        };
        let id = scenario.to_str().filter(|id| is_name(id));
        let Some((id, row)) = id.and_then(|id| Some((id, named(&scenarios, id)?))) else {
            return Err(text!(
                "no scenario ",
                quoted(scenario),
                " in chaos/ledger.json"
            ));
        };
        let needed = || -> Result<_, Lacking> {
            let load = member(&row, "load")?;
            let load = object(load).ok_or_else(|| no_row(load))?;
            let (profiles, counts) = (profiles_of(load)?, counts_of(load)?);
            let numbers = [
                member(load, "workers")?,
                member(load, "batch_s")?,
                member(load, "for_s")?,
                member(&row, "deadline_s")?,
            ];
            let mut rows = vec![(id.to_owned(), row.clone())];
            for name in listed_of(&row, id)? {
                let invariant = named(&invariants, name).ok_or_else(|| key_error(name))?;
                rows.push((name.to_owned(), invariant));
            }
            let judged = |(id, row): (String, Object)| {
                let tool = judge_of(top, &id, &row)?;
                Ok(Judged { id, row, tool })
            };
            let rows: Vec<Judged> = rows
                .into_iter()
                .map(judged)
                .collect::<Result<_, Lacking>>()?;
            Ok((profiles, counts, numbers, rows))
        };
        let (profiles, counts, numbers, rows) = needed().map_err(|(class, words)| {
            let head = text!("chaos/ledger.json lacks what a run of ", id, " needs: ");
            text!(head, class, ": ", words)
        })?;
        let zero = Integer::from(0_u64);
        let positive = |value: &Value| whole(value).filter(|&number| *number > zero).cloned();
        let [Some(workers), Some(batch_s), Some(for_s), Some(deadline_s)] = numbers.map(positive)
        else {
            let head = "the workers, batch_s, for_s and deadline_s of ";
            return Err(text!(head, id, " are positive integers"));
        };
        Ok(Self {
            scenario: id.to_owned(),
            profiles,
            counts,
            workers,
            batch_s,
            for_s,
            deadline_s,
            rows,
        })
    }
}

#[cfg(test)]
#[path = "settings_tests.rs"]
mod tests;
