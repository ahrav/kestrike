//! The four evidence columns of a receipt, filled from its judged cells, and the gaps a frame and a
//! campaign header leave open.

use super::cell::{contains, key_of, keys_of, label, member, not_object, platform_problem};
use super::vocabulary::{CLASSES, EVIDENCE, IDENTITY};
use crate::hit_gate::{Refusal, worst};
use crate::json::{self, Object, Value};
use crate::python::{equal, iterated, str_of, type_name};
use crate::text::{Text, text};

/// `identity_values` maps each name of [`IDENTITY`] to its value in the cell key `key`, in the order
/// of [`IDENTITY`]. The map is empty if `key` contains a lone surrogate, [`json::parse`] fails, or the
/// parsed value is anything other than an array of length `IDENTITY.len()`.
pub fn identity_values(key: &Text) -> Object {
    let mut values = Object::new();
    let Some(Ok(Value::Array(named))) = key.to_str().map(json::parse) else {
        return values;
    };
    if named.len() == IDENTITY.len() {
        for (name, value) in IDENTITY.iter().zip(named) {
            values.insert(*name, value);
        }
    }
    values
}

/// `columns` returns, for each kind of [`EVIDENCE`] in order, an object of the campaign `header`'s
/// values of that kind, the column's `label` and its `rows`: for each class, each required
/// `<name>/<stratum>` of the frame's `comparison.cells` that the column takes, at `unrun`. The first
/// matching cell of `cells` supplies the row's verdict, and each later one updates it to [`worst`] of
/// the row's verdict and the cell's.
pub fn columns(
    frame: &Value,
    header: &Value,
    cells: &Object,
    platforms: &Value,
) -> Result<Object, Refusal> {
    let terms = terms(frame)?;
    let comparison = member(frame, "comparison", "the frame")?;
    let required = member(comparison, "cells", "the comparison")?;
    let only = member(comparison, "row_classes", "the comparison")?;
    let Value::Object(campaign) = header else {
        return Err(not_object("the campaign's header", header));
    };
    let mut rows = vec![campaign.get("platform_row").unwrap_or(&Value::Null)];
    for (_, cell) in cells.iter() {
        let Value::Object(entry) = cell else {
            return Err(not_object("a judged cell", cell));
        };
        let hardware = entry
            .get("evidence")
            .is_some_and(|kind| equal(kind, &Value::String(Text::from("hardware"))));
        if let (true, Some(own)) = (hardware, entry.get("header")) {
            let Value::Object(own) = own else {
                return Err(not_object("a judged cell's header", own));
            };
            rows.push(own.get("platform_row").unwrap_or(&Value::Null));
        }
    }
    let mut supported = true;
    for row in rows {
        if matches!(row, Value::Null) || platform_problem(row, platforms)?.is_some() {
            supported = false;
            break;
        }
    }
    let mut out = Object::new();
    for kind in EVIDENCE {
        let mut values = Object::new();
        for key in keys_of(kind) {
            values.insert(key, member(header, key, "the campaign's header")?.clone());
        }
        let labelled = kind == "store" || (kind == "hardware" && !supported);
        let mut column = Object::new();
        column.insert("header", Value::Object(values));
        column.insert(
            "label",
            if labelled {
                Value::String(Text::from(label(kind)))
            } else {
                Value::Null
            },
        );
        column.insert("rows", Value::Object(unrun(kind, &terms, required, only)?));
        out.insert(kind, Value::Object(column));
    }
    for (key, cell) in cells.iter() {
        fill(&mut out, key, cell)?;
    }
    Ok(out)
}

fn terms(frame: &Value) -> Result<Object, Refusal> {
    let mut terms = Object::new();
    for section in ["fields", "stages"] {
        let named = member(frame, section, "the frame")?;
        let Value::Object(named) = named else {
            return Err(not_object("a section of the frame's terms", named));
        };
        for (name, term) in named.iter() {
            terms.insert(name.clone(), term.clone());
        }
    }
    Ok(terms)
}

fn unrun(kind: &str, terms: &Object, required: &Value, only: &Value) -> Result<Object, Refusal> {
    let Value::Object(required) = required else {
        return Err(not_object("the comparison's cells", required));
    };
    let kind_value = Value::String(Text::from(kind));
    let mut rows = Object::new();
    for (class, _) in CLASSES {
        let class_value = Value::String(Text::from(class));
        let mut keys = Object::new();
        for (name, strata) in required.iter() {
            let term = terms
                .get_text(name)
                .ok_or_else(|| Refusal::fault(text!("the frame names no term ", name)))?;
            if !contains(
                member(term, "evidence", "a term")?,
                &kind_value,
                "a term's evidence",
            )? {
                continue;
            }
            let Value::Object(only) = only else {
                return Err(not_object("the comparison's row classes", only));
            };
            if let Some(classes) = only.get_text(name)
                && !contains(classes, &class_value, "a row's classes")?
            {
                continue;
            }
            let strata = iterated(strata).ok_or_else(|| {
                Refusal::fault(text!(
                    "the strata of ",
                    name,
                    " are of type ",
                    type_name(strata)
                ))
            })?;
            for stratum in strata.iter() {
                keys.insert(
                    text!(name, "/", str_of(stratum)),
                    Value::String(Text::from("unrun")),
                );
            }
        }
        rows.insert(class, Value::Object(keys));
    }
    Ok(rows)
}

fn fill(out: &mut Object, key: &Text, cell: &Value) -> Result<(), Refusal> {
    let values = identity_values(key);
    let value = |name: &str| {
        values
            .get(name)
            .ok_or_else(|| Refusal::fault(text!("the cell key ", key.repr(), " names no ", name)))
    };
    let kind = key_of(value("evidence")?, "a cell key's evidence")?;
    let class = key_of(value("class")?, "a cell key's class")?;
    let row = text!(str_of(value("field")?), "/", str_of(value("stratum")?));
    let (Some(kind), Some(class)) = (kind.and_then(Text::to_str), class.and_then(Text::to_str))
    else {
        return Ok(());
    };
    let Some(rows) = rows_of(out, kind, class) else {
        return Ok(());
    };
    let Some(held) = rows.get_text(&row) else {
        return Ok(());
    };
    let verdict = member(cell, "verdict", "a judged cell")?;
    let filled = if equal(held, &Value::String(Text::from("unrun"))) {
        verdict.clone()
    } else {
        Value::String(Text::from(worst(&[held.clone(), verdict.clone()])))
    };
    rows.insert(row, filled);
    Ok(())
}

fn rows_of<'a>(out: &'a mut Object, kind: &str, class: &str) -> Option<&'a mut Object> {
    let Some(Value::Object(column)) = out.get_mut(kind) else {
        return None;
    };
    let Some(Value::Object(rows)) = column.get_mut("rows") else {
        return None;
    };
    match rows.get_mut(class) {
        Some(Value::Object(rows)) => Some(rows),
        _ => None,
    }
}

/// `frame_gaps` returns a sentence for each key of the frame's `envelope`, in its order, whose value
/// is null, then one where `population.manifest` is null.
pub fn frame_gaps(frame: &Value) -> Result<Vec<Text>, Refusal> {
    let envelope = member(frame, "envelope", "the frame")?;
    let Value::Object(envelope) = envelope else {
        return Err(not_object("the frame's envelope", envelope));
    };
    let mut gaps: Vec<Text> = envelope
        .iter()
        .filter(|(_, value)| matches!(value, Value::Null))
        .map(|(key, _)| {
            text!(
                "the envelope declares no ",
                key,
                ", so the blocks' header is unfrozen"
            )
        })
        .collect();
    let population = member(frame, "population", "the frame")?;
    if matches!(
        member(population, "manifest", "the frame's population")?,
        Value::Null
    ) {
        gaps.push(Text::from(
            "the frame names no frozen population manifest, so the blocks' workload is unfrozen",
        ));
    }
    Ok(gaps)
}

/// `hardware_gaps` returns a sentence for each key of `keys_of("hardware")`, in its order, that
/// `header` leaves null, then the [`platform_problem`] of its `platform_row`, where it has one,
/// followed by `, so no block bound decides`.
pub fn hardware_gaps(header: &Value, platforms: &Value) -> Result<Vec<Text>, Refusal> {
    let mut gaps = Vec::new();
    for key in keys_of("hardware") {
        if matches!(member(header, key, "the campaign's header")?, Value::Null) {
            gaps.push(text!(
                "header ",
                key,
                " is undeclared for hardware evidence, so no block bound decides"
            ));
        }
    }
    let row = member(header, "platform_row", "the campaign's header")?;
    if let Some(problem) = platform_problem(row, platforms)? {
        gaps.push(text!(problem, ", so no block bound decides"));
    }
    Ok(gaps)
}

#[cfg(test)]
#[path = "columns_tests.rs"]
mod tests;
