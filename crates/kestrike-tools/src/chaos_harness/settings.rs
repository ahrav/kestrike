//! The harness checks every value a run takes from `chaos/ledger.json` once, before the run makes a
//! directory or starts a command.

use std::path::Path;

use crate::chaos_judges::core::rows::{COUNT_PREFIX, LOAD_KEYS, is_count_key, is_name};
use crate::chaos_judges::core::values::{natural, object, string, whole};
use crate::chaos_judges::core::{LEDGER_BYTES, parse};
use crate::json::{Integer, Object, Text, Value};
use crate::python;
use crate::text::{strip_str, text};

use super::files::read_bounded;

/// A judge tool the harness may start, with the digest a receipt of that judge names.
#[derive(Clone, Copy, Debug)]
pub struct Judge<'a> {
    pub tool: &'a str,
    pub digest: &'a str,
}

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
    pub(super) workers: u64,
    pub(super) batch_s: u64,
    pub(super) for_s: u64,
    pub(super) deadline_s: u64,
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

/// `rows_in` returns the rows of the section `name`, none for an absent section.
fn rows_in<'a>(ledger: &'a Object, name: &str) -> Result<Vec<&'a Object>, Lacking> {
    let listed = match ledger.get(name) {
        None => return Ok(Vec::new()),
        Some(Value::Array(listed)) => listed,
        Some(_) => return Err(("TypeError", Text::from("a section is no list of rows"))),
    };
    let row = |row| object(row).ok_or(("TypeError", Text::from("a row is no object")));
    listed.iter().map(row).collect()
}

/// `keyed` returns the rows of a section a run reads by their ids.
fn keyed<'a>(ledger: &'a Object, name: &str) -> Result<Vec<&'a Object>, Text> {
    let failed = |(class, words): Lacking| text!("the harness failed: ", class, ": ", words);
    member(ledger, name).map_err(failed)?;
    let rows = rows_in(ledger, name).map_err(failed)?;
    let unhashable =
        |row: &&Object| matches!(row.get("id"), Some(Value::Array(_) | Value::Object(_)));
    match rows.iter().any(unhashable) {
        true => Err(failed((
            "TypeError",
            Text::from("a row's id is a list or an object"),
        ))),
        false => Ok(rows),
    }
}

/// `profiles_of` returns the scenario's ordered sweep list: `load.reference` up to its first `;`, a
/// comma-separated list of profile names.
fn profiles_of(load: &Object) -> Result<Vec<String>, Lacking> {
    let reference = member(load, "reference")?;
    let reference =
        string(reference).ok_or(("AttributeError", Text::from("load.reference is no string")))?;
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
            ("ValueError", text!(rule, shown.repr()))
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
            let (value, keys) = (python::repr(value), LOAD_KEYS.join(", "));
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

/// `judge_of` returns the tool of a row's `judge`, which is `<judge tool> <row id>` for a tool of
/// `judges`.
fn judge_of(name: &str, row: &Object, judges: &[Judge<'_>]) -> Result<String, Lacking> {
    let command = member(row, "judge")?;
    let words = string(command).map(Text::split).unwrap_or_default();
    let tool = match words.as_slice() {
        [tool, id] if *id == name => judges.iter().find(|judge| *tool == judge.tool),
        _ => None,
    };
    tool.map(|judge| judge.tool.to_owned()).ok_or_else(|| {
        let tools: Vec<&str> = judges.iter().map(|judge| judge.tool).collect();
        let head = text!("the judge of ", name, " is ", python::repr(command));
        let rule = text!("; a judge is one of ", tools.join(", "), " and its row id");
        ("ValueError", text!(head, rule))
    })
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
    if listed
        .iter()
        .any(|name| matches!(name, Value::Array(_) | Value::Object(_)))
    {
        return Err((
            "TypeError",
            Text::from("invariants holds a list or an object"),
        ));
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
    /// `judges`.
    pub fn read(top: &Path, scenario: &Text, judges: &[Judge<'_>]) -> Result<Self, Text> {
        let unread =
            |(class, words): Lacking| text!("cannot read chaos/ledger.json: ", class, ": ", words);
        let path = top.join("chaos").join("ledger.json");
        let data = read_bounded(&path, LEDGER_BYTES)
            .map_err(|error| unread(("RunError", error.words().clone())))?;
        let parsed =
            parse(&data).map_err(|error| unread((error.class(), Text::from(error.to_string()))))?;
        let Value::Object(ledger) = parsed else {
            return Err(unread((
                "TypeError",
                Text::from("the ledger is no JSON object"),
            )));
        };
        let mut ids = Vec::new();
        for name in ["fences", "invariants", "scenarios"] {
            for row in rows_in(&ledger, name).map_err(unread)? {
                ids.push(member(row, "id").map_err(unread)?);
            }
        }
        let twice = |id: &&&Value| ids.iter().filter(|other| python::equal(id, other)).count() > 1;
        let mut shared: Vec<Text> = ids
            .iter()
            .filter(twice)
            .map(|id| python::str_of(id))
            .collect();
        shared.sort();
        if let Some(shared) = shared.first() {
            let rule = " to more than one row";
            return Err(text!(
                "chaos/ledger.json gives the id ",
                shared.repr(),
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
                scenario.repr(),
                " in chaos/ledger.json"
            ));
        };
        let needed = || -> Result<(Self, [Value; 4]), Lacking> {
            let load = member(&row, "load")?;
            let load = object(load).ok_or(("TypeError", Text::from("load is no object")))?;
            let (profiles, counts) = (profiles_of(load)?, counts_of(load)?);
            let numbers = [
                member(load, "workers")?.clone(),
                member(load, "batch_s")?.clone(),
                member(load, "for_s")?.clone(),
                member(&row, "deadline_s")?.clone(),
            ];
            let mut rows = vec![(id.to_owned(), row.clone())];
            for name in listed_of(&row, id)? {
                let invariant = named(&invariants, name).ok_or_else(|| key_error(name))?;
                rows.push((name.to_owned(), invariant));
            }
            let judged = |(id, row): (String, Object)| {
                let tool = judge_of(&id, &row, judges)?;
                Ok(Judged { id, row, tool })
            };
            let settings = Self {
                scenario: id.to_owned(),
                profiles,
                counts,
                workers: 0,
                batch_s: 0,
                for_s: 0,
                deadline_s: 0,
                rows: rows
                    .into_iter()
                    .map(judged)
                    .collect::<Result<_, Lacking>>()?,
            };
            Ok((settings, numbers))
        };
        let (mut settings, numbers) = needed().map_err(|(class, words)| {
            let head = text!("chaos/ledger.json lacks what a run of ", id, " needs: ");
            text!(head, class, ": ", words)
        })?;
        let positive = |value: &Value| natural(value).filter(|&number| number > 0);
        let [Some(workers), Some(batch_s), Some(for_s), Some(deadline_s)] =
            numbers.each_ref().map(positive)
        else {
            let head = "the workers, batch_s, for_s and deadline_s of ";
            return Err(text!(head, id, " are positive integers"));
        };
        (settings.workers, settings.batch_s) = (workers, batch_s);
        (settings.for_s, settings.deadline_s) = (for_s, deadline_s);
        Ok(settings)
    }
}

#[cfg(test)]
#[path = "settings_tests.rs"]
mod tests;
