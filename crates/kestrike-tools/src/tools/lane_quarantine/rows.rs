//! The registry's quarantined rows and a row's recipe. A row runs only where its recipe is the
//! launcher's `reproduce-test`, optionally behind exactly the lane's three pinned variables,
//! and the reproducer's `--registry-key` query names the row's own target and test.

use std::ffi::OsString;

use super::host::{Host, Start};
use crate::json::{self, Object, Value};
use crate::python::{equal, type_name};
use crate::shell;
use crate::text::{Text, newlines};
use crate::tools::json_field::document::{Stop, members};

/// The registry document and its rows of class `flaky-quarantine`, in the registry's order.
pub(super) struct Registry {
    pub(super) document: Value,
    pub(super) rows: Vec<Value>,
}

/// The words of the launcher's start of the reproducer, which a runnable recipe opens with.
pub(super) const REPRODUCER: [&str; 3] = ["bash", "scripts/tool.sh", "reproduce-test"];

/// `text` decoded as UTF-8 with each ill-formed sequence replaced, and with `\r\n` and a lone
/// `\r` read as `\n`.
pub(super) fn replaced(bytes: &[u8]) -> String {
    newlines(String::from_utf8_lossy(bytes).into_owned())
}

fn is(value: &Value, word: &str) -> bool {
    matches!(value, Value::String(text) if *text == word)
}

/// `parsed` returns `Ok(Some(value))` on success and `Ok(None)` for parse errors other than the
/// depth refusal.
///
/// # Errors
///
/// `parsed` refuses a text nested deeper than [`json::MAX_DEPTH`].
pub(super) fn parsed(text: &str) -> Result<Option<Value>, Stop> {
    match json::parse(text) {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.reason() == json::DEPTH_REASON => Err(Stop::refused(error.to_string())),
        Err(_) => Ok(None),
    }
}

/// The quarantined rows of the registry text `listed`, or `None` where the text is no JSON
/// object whose `rows` are objects that each hold a `class`.
///
/// # Errors
///
/// `quarantined` returns the refusal of [`parsed`].
pub(super) fn quarantined(listed: &str) -> Result<Option<Registry>, Stop> {
    let Some(document) = parsed(listed)? else {
        return Ok(None);
    };
    let rows = (|| {
        let Value::Object(members) = &document else {
            return None;
        };
        let mut rows = Vec::new();
        for row in crate::python::iterated(members.get("rows")?)?.iter() {
            let Value::Object(row_members) = row else {
                return None;
            };
            if is(row_members.get("class")?, "flaky-quarantine") {
                rows.push(row.clone());
            }
        }
        Some(rows)
    })();
    Ok(rows.map(|rows| Registry { document, rows }))
}

/// A value that names a row beside another: a list and an object name none.
fn named<'v>(row: &'v Value, key: &str) -> Result<&'v Value, Stop> {
    let value = members(row, &[key])?;
    if matches!(value, Value::Array(_) | Value::Object(_)) {
        return Err(Stop::refused(format!(
            "a row's {key} is a {}, which names nothing",
            type_name(value)
        )));
    }
    Ok(value)
}

/// Splits `rows` into the rows the lane runs and the twins: a row of another cfg than
/// `ordinary` whose target and test an ordinary row of `rows` names too.
///
/// # Errors
///
/// `split` refuses a row without `cfg`, `target` or `id` and one whose target or test is a
/// list or an object.
pub(super) fn split(rows: Vec<Value>) -> Result<(Vec<Value>, Vec<Value>), Stop> {
    let mut ordinary = Vec::new();
    for row in &rows {
        if is(members(row, &["cfg"])?, "ordinary") {
            ordinary.push((named(row, "target")?.clone(), named(row, "id")?.clone()));
        }
    }
    let mut twins = Vec::new();
    for row in &rows {
        if is(members(row, &["cfg"])?, "ordinary") {
            continue;
        }
        let (target, id) = (named(row, "target")?, named(row, "id")?);
        if ordinary
            .iter()
            .any(|(held, test)| equal(held, target) && equal(test, id))
        {
            twins.push(row.clone());
        }
    }
    let run = rows
        .into_iter()
        .filter(|row| !twins.iter().any(|twin| equal(twin, row)))
        .collect();
    Ok((run, twins))
}

/// A row's recipe as words, and the command behind the lane's pinned variables where the
/// recipe opens with exactly those.
pub(super) struct Recipe {
    pub(super) words: Vec<Text>,
    /// The words of the command the lane starts.
    pub(super) command: Vec<Text>,
    /// Whether the command starts with the lane's pinned variables set.
    pub(super) pinned: bool,
}

/// The recipe of `row`: its `recipe` split as a shell splits words, with no word for an absent
/// or false recipe and for one that ends inside a quotation or behind a backslash.
///
/// # Errors
///
/// `recipe` refuses a row that is no object and a true recipe that is no string.
pub(super) fn recipe(row: &Value, prefix: &[Text]) -> Result<Recipe, Stop> {
    let stated = crate::tools::json_field::document::get(row, "recipe")?;
    let text = match stated.filter(|recipe| crate::python::truthy(recipe)) {
        Some(Value::String(text)) => text.clone(),
        Some(other) => {
            return Err(Stop::refused(format!(
                "a row's recipe is a {}, not a string",
                type_name(other)
            )));
        }
        None => Text::new(),
    };
    let words = shell::split(&text).unwrap_or_default();
    let pinned = words.len() >= prefix.len() && words[..prefix.len()] == *prefix;
    let command = if pinned {
        words[prefix.len()..].to_vec()
    } else {
        words.clone()
    };
    Ok(Recipe {
        words,
        command,
        pinned,
    })
}

/// The words of `texts` as a command's arguments, or `None` where a word holds a NUL byte or
/// a surrogate no argument can carry.
pub(super) fn arguments(texts: &[Text]) -> Option<Vec<OsString>> {
    texts
        .iter()
        .map(|word| {
            word.to_os()
                .filter(|word| !word.as_encoded_bytes().contains(&0))
        })
        .collect()
}

/// The answer of the reproducer's `--registry-key` query for `command`: an object of exactly
/// `id`, `reported` and `target` whose `reported` is an object, or `None` where the command
/// does not open with the reproducer's words, the query cannot start, exits nonzero, writes to
/// standard error, or prints another document than one such object and a line feed.
///
/// # Errors
///
/// `key` returns the refusal of [`parsed`] for the query's answer.
pub(super) fn key(
    host: &Host<'_>,
    command: &[Text],
    pinned: &[(String, OsString)],
) -> Result<Option<Object>, Stop> {
    if command.len() < 3
        || command[..3]
            .iter()
            .zip(REPRODUCER)
            .any(|(word, own)| *word != own)
    {
        return Ok(None);
    }
    let mut query = command[..3].to_vec();
    query.push(Text::from("--registry-key"));
    query.extend_from_slice(&command[3..]);
    let Some(words) = arguments(&query) else {
        return Ok(None);
    };
    let started = (host.start)(&Start {
        words: &words,
        pinned,
        defaults: false,
    });
    let Ok(ended) = started else {
        return Ok(None);
    };
    let stdout = replaced(&ended.stdout);
    if ended.code != 0 || !ended.stderr.is_empty() || !stdout.ends_with("}\n") {
        return Ok(None);
    }
    let Some(Value::Object(key)) = parsed(&stdout)? else {
        return Ok(None);
    };
    let mut names: Vec<&Text> = key.iter().map(|(name, _)| name).collect();
    names.sort();
    let exact =
        names.len() == 3 && names[0] == &"id" && names[1] == &"reported" && names[2] == &"target";
    Ok((exact && matches!(key.get("reported"), Some(Value::Object(_)))).then_some(key))
}
