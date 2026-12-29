//! The four evidence columns of a receipt, filled from its judged cells, and the gaps a frame and a
//! campaign header leave open. The module owns two readings of a frame. [`frame_term`] is the term
//! a name finds in the frame's stages and fields, which a report asks for a cell, the columns for
//! a row and [`cited`](super::cited) for a target. [`admits_class`] reads the frame's
//! `comparison.row_classes`, which the columns ask for their rows and `cited` for a target.

use super::cell::{
    admits_kind, contains, key_of, keys_of, label, member, object, platform_problem,
};
use super::vocabulary::{CLASSES, COLD, EVIDENCE, IDENTITY, WARM_ONLY, string};
use crate::hit_gate::{Refusal, worst};
use crate::json::{self, Object, Value};
use crate::python::{equal, str_of, type_name};
use crate::text::{Text, text, try_text};

/// `identity_values` maps each name of [`IDENTITY`] to its value in the cell key `key`, in the order
/// of [`IDENTITY`]. The map is empty, inside `Ok`, if `key` contains a lone surrogate, if
/// [`json::try_parse`] returns its inner error for a text that is no JSON, or if the parsed value
/// is anything other than an array of length `IDENTITY.len()`: such a key names no cell.
///
/// [`json::try_parse`] tracks open containers on the heap and refuses nesting past
/// [`json::MAX_DEPTH`] levels, but dropping a parsed value recurses through its levels and can
/// overflow a small thread stack on a key nested near that bound.
///
/// # Errors
///
/// `identity_values` returns [`Refusal::unfit`] where a reservation of the reader, of a name or of
/// the map fails: the outer error of [`json::try_parse`], and the marked fault with an empty
/// sentence that the parse of a campaign file's JSON gives for a failed reservation. A failed
/// reservation outranks a syntax error later in the text: the reader stops at the reservation, and
/// `identity_values` returns the refusal.
#[must_use = "identity_values only computes the map"]
pub fn identity_values(key: &Text) -> Result<Object, Refusal> {
    let mut values = Object::new();
    let Some(spelled) = key.to_str() else {
        return Ok(values);
    };
    let Ok(Value::Array(named)) = json::try_parse(spelled)? else {
        return Ok(values);
    };
    if named.len() == IDENTITY.len() {
        for (name, value) in IDENTITY.iter().zip(named) {
            let name = try_text!(*name).map_err(|_| Refusal::unfit())?;
            values.try_insert(name, value)?;
        }
    }
    Ok(values)
}

/// `columns` returns, for each kind of [`EVIDENCE`] in order, an object of `header`, `label` and
/// `rows`. `header` holds the campaign `header`'s values of the [`HEADER`](super::HEADER) keys of
/// that kind, and the campaign `header` holds every key of [`HEADER`](super::HEADER). `label` is
/// null for `simulation` and `model`. It is the column's label of [`COLUMNS`](super::COLUMNS) for
/// `store`, and for `hardware` where a gathered platform row is null or has a [`platform_problem`]
/// against `platforms`. The rows gathered are the campaign `header`'s `platform_row`, then that of
/// the `header` of each entry of `cells` whose own `evidence` member is `hardware` and that holds a
/// `header`, null where that `header` lacks one. The test reads the rows in that order and stops at
/// the first null row or problem. `rows` holds each class of [`CLASSES`] in order, with one row
/// `<name>/<stratum>` at `unrun` for each name and stratum of the frame's `comparison.cells` whose
/// term takes the kind and whose `comparison.row_classes` entry, where it has one, holds the class. A
/// term is the frame's stage of that name, else its field.
///
/// `cells` maps a cell key, the text of its [`IDENTITY`] values, to its judged entry. Each entry in
/// order fills the row of its key's `evidence` and `class` whose name its key's `field` and
/// `stratum` join to with a slash, if that row exists. A row that reads `unrun` takes the entry's
/// verdict and a row with any other value
/// takes [`worst`] of the two. Writing a nested field or stratum into a row's name and dropping the
/// parsed key values make one call per level, so a small thread stack can overflow on a key nested
/// near [`json::MAX_DEPTH`] levels.
///
/// # Errors
///
/// `columns` returns [`Refusal::fault`] for a key that [`identity_values`] maps to an empty object,
/// for a key's `evidence` or `class` that is an array or an object, for an entry that fills a row and
/// holds no `verdict`, or when the frame, header, entry, or platform row lacks a required member or
/// supplies a value of the wrong type. It returns the [`Refusal::unfit`] of [`identity_values`]
/// unchanged for a key whose decode fails a reservation.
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
    let campaign = object(header, "the campaign's header")?;
    let mut rows = vec![campaign.get("platform_row").unwrap_or(&Value::Null)];
    for (_, cell) in cells.iter() {
        let entry = object(cell, "a judged cell")?;
        let hardware = entry
            .get("evidence")
            .is_some_and(|kind| equal(kind, &string("hardware")));
        if let (true, Some(own)) = (hardware, entry.get("header")) {
            let own = object(own, "a judged cell's header")?;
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
                string(label(kind))
            } else {
                Value::Null
            },
        );
        column.insert("rows", Value::Object(unrun(kind, terms, required, only)?));
        out.insert(kind, Value::Object(column));
    }
    for (key, cell) in cells.iter() {
        fill(&mut out, key, cell)?;
    }
    Ok(out)
}

/// `terms` reads the two term tables of `frame`: its `fields` and its `stages`, in that order.
/// [`columns`] reads them for its rows and [`cited`](super::cited) for a target.
///
/// # Errors
///
/// A [`Refusal::fault`] where `frame` is no object, or lacks `fields` or `stages`, or holds one of
/// them as another value than an object.
pub(super) fn terms(frame: &Value) -> Result<(&Object, &Object), Refusal> {
    let section = |name: &str| {
        object(
            member(frame, name, "the frame")?,
            "a section of the frame's terms",
        )
    };
    Ok((section("fields")?, section("stages")?))
}

/// `frame_term` is the term that `name` finds in a frame's two tables: the stage of that name,
/// else the field, and `None` where the frame defines neither. For a name both tables hold the
/// stage decides, as it does in the frame's own check, which lays the stages over the fields.
///
/// A report asks it for the term of a cell's field, the columns for the term of a row's name and
/// [`cited`](super::cited) for the term of a target's field, each over the tables of the frame it
/// judges under, so the three agree on what a frame defines.
pub(super) fn frame_term<'f>(
    stages: &'f Object,
    fields: &'f Object,
    name: &Text,
) -> Option<&'f Value> {
    stages.get_text(name).or_else(|| fields.get_text(name))
}

/// `admits_class` tells whether `only` admits `class` for the field or stage `name`. `only` is the
/// frame's `comparison.row_classes`, which maps a name to the classes it has rows under: a name
/// with no member there is admitted under every class, and a name with one under the classes its
/// member holds alone. The answer states what the frame excludes. It does not show that the frame
/// defines a field or a stage of that name, which [`frame_term`] answers, nor that the frame has a
/// row for it or holds a bound on it.
///
/// It has two uses, and `for_target` tells them apart. [`columns`] asks with `false` for the class
/// restriction of a column's rows, which the list alone decides. [`cited`](super::cited) asks with
/// `true` whether the frame excludes the class for a target's field or stage, and then the cold
/// class [`COLD`] also admits no field
/// of [`WARM_ONLY`], on which no stratum of that class holds a bound
/// ([`member_keys`](super::member_keys)), whatever the list states.
///
/// # Errors
///
/// A [`Refusal::fault`] where `only` is no object, and where the member of `name` is a number, a
/// boolean or null, which holds no class. Both stand ahead of the cold class's test.
pub(super) fn admits_class(
    only: &Value,
    name: &Text,
    class: &Text,
    for_target: bool,
) -> Result<bool, Refusal> {
    let only = object(only, "the comparison's row classes")?;
    if let Some(classes) = only.get_text(name)
        && !contains(classes, class, "a row's classes")?
    {
        return Ok(false);
    }
    let warm_only = name.to_str().is_some_and(|name| WARM_ONLY.contains(&name));
    Ok(!(for_target && class.to_str() == Some(COLD) && warm_only))
}

fn unrun(
    kind: &str,
    (fields, stages): (&Object, &Object),
    required: &Value,
    only: &Value,
) -> Result<Object, Refusal> {
    let required = object(required, "the comparison's cells")?;
    let kind_text = Text::from(kind);
    let mut rows = Object::new();
    for (class, _) in CLASSES {
        let class_text = Text::from(class);
        let mut keys = Object::new();
        for (name, strata) in required.iter() {
            let term = frame_term(stages, fields, name)
                .ok_or_else(|| Refusal::fault(text!("the frame names no term ", name)))?;
            if !admits_kind(term, &kind_text, ["a term", "a term's evidence"])? {
                continue;
            }
            if !admits_class(only, name, &class_text, false)? {
                continue;
            }
            let mut add = |stratum: &Text| keys.insert(text!(name, "/", stratum), string("unrun"));
            match strata {
                Value::Array(strata) => strata.iter().for_each(|stratum| add(&str_of(stratum))),
                Value::Object(strata) => strata.iter().for_each(|(stratum, _)| add(stratum)),
                Value::String(strata) => strata.code_points().for_each(|code| {
                    add(&Text::from_code_points([code]).expect("a code point of a text"));
                }),
                other => {
                    return Err(Refusal::fault(text!(
                        "the strata of ",
                        name,
                        " are of type ",
                        type_name(other)
                    )));
                }
            }
        }
        rows.insert(class, Value::Object(keys));
    }
    Ok(rows)
}

fn fill(out: &mut Object, key: &Text, cell: &Value) -> Result<(), Refusal> {
    let values = identity_values(key)?;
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
    let filled = if equal(held, &string("unrun")) {
        verdict.clone()
    } else {
        string(worst(&[held.clone(), verdict.clone()]))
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
///
/// # Errors
///
/// `frame_gaps` returns [`Refusal::fault`] where `frame`, its `envelope` or its `population` is no
/// object, `frame` lacks `envelope` or `population`, or `population` lacks `manifest`.
pub fn frame_gaps(frame: &Value) -> Result<Vec<Text>, Refusal> {
    let envelope = object(
        member(frame, "envelope", "the frame")?,
        "the frame's envelope",
    )?;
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

/// `hardware_gaps` returns a sentence for each key of [`HEADER`](super::HEADER) whose kinds hold
/// `hardware`, in its order, that `header` leaves null, then the [`platform_problem`] of its
/// `platform_row`, if [`platform_problem`] reports a problem, followed by `, so no block bound
/// decides`.
///
/// # Errors
///
/// `hardware_gaps` returns [`Refusal::fault`] where `header` is no object or lacks one of those keys,
/// and the fault of [`platform_problem`].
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
