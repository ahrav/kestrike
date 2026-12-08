//! The `unreached` and `unreached_read` members of a credited TLC report: for each model of
//! [`SPAN_MODELS`], the spans of its committed text that the coverage reports of its completing cases
//! without a mutation leave unreached, with the text each span covers.
//!
//! `model_spans` checks every section span of a case's listing against its module's committed text
//! before [`unreached`] reads the listing, so the rule decides containment only between locations
//! inside that text.

use std::collections::{BTreeMap, BTreeSet};

use super::registry::Model;
use super::spans::unreached;
use crate::genmc::refusal::Error;
use crate::json::{Integer, Object, Value};
use crate::text::{self, Text};
use crate::tla_check::{self, Case, Location, Section};

/// The models with an `unreached` value, in the order of the report's members.
const SPAN_MODELS: [&str; 3] = ["Recovery.tla", "Lifecycle.tla", "Identity.tla"];

/// `expand_tabs` replaces each tab with spaces up to the next eight-column tab stop, columns counted
/// in characters from 0. `line` holds no line feed and no carriage return.
fn expand_tabs(line: &str) -> String {
    let mut expanded = String::with_capacity(line.len());
    let mut column = 0usize;
    for c in line.chars() {
        if c == '\t' {
            let width = 8 - column % 8;
            expanded.extend(std::iter::repeat_n(' ', width));
            column += width;
        } else {
            expanded.push(c);
            column += 1;
        }
    }
    expanded
}

/// The lines of the model `<module>.tla` of `models`, decoded as UTF-8 with `\r\n` and `\r` read as
/// `\n`, split at `\n` and with tabs expanded by [`expand_tabs`]. A module with no model has no line.
///
/// # Errors
///
/// [`Error::Value`] for a model whose bytes are no UTF-8.
fn source_lines(module: &str, models: &[Model]) -> Result<Vec<String>, Error> {
    let name = format!("{module}.tla");
    let Some(model) = models.iter().find(|model| model.name == name.as_str()) else {
        return Ok(Vec::new());
    };
    let decoded = String::from_utf8(model.bytes.clone())
        .map_err(|error| Error::Value(format!("tla/{name} is no UTF-8 text: {error}")))?;
    Ok(text::newlines(decoded)
        .split('\n')
        .map(expand_tabs)
        .collect())
}

/// The committed models with the [`source_lines`] of each module read so far.
struct Sources<'m> {
    models: &'m [Model],
    lines: BTreeMap<String, Vec<String>>,
}

impl<'m> Sources<'m> {
    fn new(models: &'m [Model]) -> Self {
        Self {
            models,
            lines: BTreeMap::new(),
        }
    }

    fn lines(&mut self, module: &str) -> Result<&[String], Error> {
        if !self.lines.contains_key(module) {
            let read = source_lines(module, self.models)?;
            self.lines.insert(module.to_owned(), read);
        }
        Ok(self.lines.get(module).map_or(&[], Vec::as_slice))
    }
}

fn position(value: &Integer, bound: usize) -> Option<usize> {
    if *value < Integer::from(1u64) || *value > Integer::from(bound) {
        return None;
    }
    value
        .to_string()
        .parse::<usize>()
        .ok()
        .map(|value| value - 1)
}

fn head(line: &str, count: usize) -> &str {
    line.char_indices()
        .nth(count)
        .map_or(line, |(at, _)| &line[..at])
}

fn tail(line: &str, from: usize) -> &str {
    line.char_indices()
        .nth(from)
        .map_or("", |(at, _)| &line[at..])
}

/// `span_text` extracts the committed text between the inclusive endpoints of `location` and joins
/// its [`text::words`] with one space. Lines and columns count from 1, and a column counts characters
/// of the line after [`expand_tabs`].
///
/// # Errors
///
/// `span_text` returns [`Error::Value`] if the end precedes the start, if either endpoint falls
/// outside the module's text, if the module has no model, or if the model contains invalid UTF-8.
fn span_text(location: &Location, sources: &mut Sources<'_>) -> Result<String, Error> {
    let Location {
        module,
        first: (first, start),
        last: (last, end),
    } = location;
    let shown = format!("span {module} {first}:{start}-{last}:{end}");
    if location.first > location.last {
        return Err(Error::Value(format!("{shown} ends before its start")));
    }
    let lines = sources.lines(module)?;
    let outside = || Error::Value(format!("{shown} lies outside the text of tla/{module}.tla"));
    let (Some(top), Some(bottom)) = (position(first, lines.len()), position(last, lines.len()))
    else {
        return Err(outside());
    };
    let Some(chunk) = lines.get(top..=bottom) else {
        return Err(outside());
    };
    let (Some(opening), Some(closing)) = (chunk.first(), chunk.last()) else {
        return Err(outside());
    };
    let (Some(from), Some(to)) = (
        position(start, opening.chars().count()),
        position(end, closing.chars().count()),
    ) else {
        return Err(outside());
    };
    let mut pieces: Vec<&str> = chunk.iter().map(String::as_str).collect();
    if let Some(piece) = pieces.last_mut() {
        *piece = head(piece, to + 1);
    }
    if let Some(piece) = pieces.first_mut() {
        *piece = tail(piece, from);
    }
    Ok(text::words(&pieces.join(" ")).collect::<Vec<_>>().join(" "))
}

fn operator(name: &str) -> &str {
    name.split_once(' ').map_or(name, |(operator, _)| operator)
}

/// `model_spans` visits `cases` in slice order and returns the `unreached` entries of `model` with the
/// listings read for it, or the refusal `<case>: <reason>` of the first case whose log fails.
///
/// A case fails where `logs` keeps no text for it, where [`tla_check::listed`] refuses its text, where
/// [`span_text`] refuses a span of one of its sections, or where an action of its `coverage` did not
/// run. An action ran where the last section of the listing whose operator it is ran. The check of
/// `coverage` stops at its first action that did not run, and an empty action there passes the case.
fn model_spans(
    model: &str,
    cases: &[&Case],
    logs: &BTreeMap<String, String>,
    models: &[Model],
) -> Result<(Vec<Value>, Vec<Vec<Section>>), String> {
    let mut sources = Sources::new(models);
    let mut listings = Vec::new();
    for case in cases {
        let name = &case.name;
        let Some(log) = logs.get(name) else {
            return Err(format!(
                "{name}: the span report failed: no tlc.log text was kept for the case"
            ));
        };
        let listing = tla_check::listed(log).map_err(|error| format!("{name}: {error}"))?;
        for section in &listing {
            for (_, location, _) in &section.spans {
                span_text(location, &mut sources).map_err(|error| format!("{name}: {error}"))?;
            }
        }
        let ran: BTreeMap<&str, bool> = listing
            .iter()
            .map(|section| (operator(&section.name), section.ran))
            .collect();
        let missing = case
            .coverage
            .iter()
            .find(|action| !ran.get(action.as_str()).copied().unwrap_or(false));
        if let Some(action) = missing
            && !action.is_empty()
        {
            return Err(format!(
                "{name}: tlc.log's last complete coverage report does not show {action} as a section that ran"
            ));
        }
        listings.push(listing);
    }
    let read: Vec<&[Section]> = listings.iter().map(Vec::as_slice).collect();
    let mut entries = Vec::new();
    for (section, location) in unreached(&read) {
        let Location {
            module,
            first: (first, start),
            last: (last, end),
        } = &location;
        let shown = if format!("{module}.tla") == model {
            String::new()
        } else {
            format!("{module} ")
        };
        let text = span_text(&location, &mut sources).map_err(|error| {
            let label = cases.first().map_or(model, |case| case.name.as_str());
            format!("{label}: the span report failed: {error}")
        })?;
        let mut entry = Object::new();
        entry.insert("section", Value::String(Text::from(section)));
        entry.insert(
            "at",
            Value::String(Text::from(format!("{shown}{first}:{start}-{last}:{end}"))),
        );
        entry.insert("text", Value::String(Text::from(text)));
        entries.push(Value::Object(entry));
    }
    Ok((entries, listings))
}

/// The `unreached` and `unreached_read` members of a credited report.
///
/// `cases` is the runner's case list, `judged` the names of the cases the judgment credited, `logs`
/// the kept `tlc.log` text of each credited case that completes and has no mutation, and `models` the
/// committed models. For each model of [`SPAN_MODELS`], the member `tla/<model>` reads the credited
/// cases that target the model, complete and have no mutation, in name order. Its value is the array of
/// `{section, at, text}` entries of the spans [`unreached`] reports, or a refusal text: `<model>: the
/// span report failed: <reason>` where [`tla_check::completes`] fails for a case of the model,
/// `<model>: the profile has no completing case of the model without a mutation` where no case is
/// selected, and the refusal of `model_spans`. `at` is `<l>:<c>-<l>:<c>` behind `<module> ` for a
/// span of a module other than the model. For the models with array values, `unreached_read.cases`
/// counts the case listings read and `unreached_read.span_lines` counts the span lines across all
/// sections of those listings.
pub fn span_report(
    cases: &[Case],
    judged: &[String],
    logs: &BTreeMap<String, String>,
    models: &[Model],
) -> (Object, Object) {
    let judged: BTreeSet<&str> = judged.iter().map(String::as_str).collect();
    let credited: Vec<&Case> = cases
        .iter()
        .filter(|case| judged.contains(case.name.as_str()))
        .collect();
    let mut report = Object::new();
    let (mut read_cases, mut read_lines) = (0usize, 0usize);
    for model in SPAN_MODELS {
        let value = match selected(&credited, model) {
            Err(error) => Value::String(Text::from(format!(
                "{model}: the span report failed: {error}"
            ))),
            Ok(names) if names.is_empty() => Value::String(Text::from(format!(
                "{model}: the profile has no completing case of the model without a mutation"
            ))),
            Ok(names) => match model_spans(model, &names, logs, models) {
                Err(refusal) => Value::String(Text::from(refusal)),
                Ok((entries, listings)) => {
                    read_cases += listings.len();
                    read_lines += listings
                        .iter()
                        .flatten()
                        .map(|section| section.spans.len())
                        .sum::<usize>();
                    Value::Array(entries)
                }
            },
        };
        report.insert(format!("tla/{model}"), value);
    }
    let mut read = Object::new();
    read.insert("cases", Value::Integer(Integer::from(read_cases)));
    read.insert("span_lines", Value::Integer(Integer::from(read_lines)));
    (report, read)
}

/// `selected` returns the error of [`tla_check::completes`] for the first case of `credited` that
/// targets `model` and has an outcome with no exit status.
fn selected<'c>(credited: &[&'c Case], model: &str) -> Result<Vec<&'c Case>, tla_check::Error> {
    let mut names = Vec::new();
    for case in credited {
        if case.target == model && tla_check::completes(case)? && case.mutation.is_none() {
            names.push(*case);
        }
    }
    names.sort_by(|one, other| one.name.cmp(&other.name));
    Ok(names)
}

#[cfg(test)]
#[path = "report_tests.rs"]
mod tests;
