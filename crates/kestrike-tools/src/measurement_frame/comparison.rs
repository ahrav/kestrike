use super::values::{malformed, text, texts};
use super::vocabulary::{CLASSES, COLUMNS, COMPARISON_KEYS, CONTRASTS, SETS, SIZING, VERDICTS};
use crate::hit_gate::Refusal;
use crate::json::{Object, Value};
use crate::python::equal;
use crate::text::{Text, text};

const KEYS_WRITTEN: &str = "['cells', 'columns', 'contrasts', 'frozen', 'requalification', \
                            'row_classes', 'sets', 'sizing', 'verdicts']";

const COLUMNS_WRITTEN: &str = "{'hardware': 'Inconclusive: platform row unsupported', 'store': \
                               'Conditional: #123 records no ST1 to ST8 qualification'}";

const VERDICTS_WRITTEN: &str = "('PASS', 'UNACCEPTABLE_REGRESSION', 'INCONCLUSIVE')";

pub fn check_comparison(comparison: &Value, terms: &Object) -> Result<(), Refusal> {
    let Some(comparison) = keyed(comparison) else {
        return Err(malformed(&text!(
            "the comparison keys are not ",
            KEYS_WRITTEN
        )));
    };
    for (key, names, written) in [
        ("contrasts", &CONTRASTS[..], "('class', 'revision')"),
        ("sets", &SETS[..], "('null', 'pilot', 'held-out')"),
    ] {
        if !named(member(comparison, key)?, names) {
            return Err(malformed(&text!(
                "the comparison ",
                key,
                " are not ",
                written,
                ", each with its meaning"
            )));
        }
    }
    let Some(rows) = rows(member(comparison, "cells")?, terms) else {
        return Err(refused(
            "the comparison's report rows name a term the frame lacks or no distinct strata",
        ));
    };
    if !classed(member(comparison, "row_classes")?, rows) {
        return Err(refused(
            "the comparison's row classes name a row outside the report rows or a class outside \
             the classes",
        ));
    }
    if !equal(member(comparison, "columns")?, &columns()) {
        return Err(malformed(&text!(
            "the comparison's column labels are not ",
            COLUMNS_WRITTEN
        )));
    }
    if !equal(member(comparison, "verdicts")?, &verdicts()) {
        return Err(malformed(&text!(
            "the comparison's verdicts are not ",
            VERDICTS_WRITTEN
        )));
    }
    if !(texts(member(comparison, "requalification")?) && texts(member(comparison, "frozen")?)) {
        return Err(refused(
            "the requalification or frozen-rule list is no list of distinct statements",
        ));
    }
    if !sized(member(comparison, "sizing")?, terms) {
        return Err(malformed(&text!(
            "the sizing hand-off does not name ",
            SIZING,
            " and frame fields"
        )));
    }
    Ok(())
}

fn refused(message: &str) -> Refusal {
    malformed(&Text::from(message))
}

fn keyed(comparison: &Value) -> Option<&Object> {
    let Value::Object(comparison) = comparison else {
        return None;
    };
    (comparison.len() == COMPARISON_KEYS.len()
        && COMPARISON_KEYS
            .iter()
            .all(|key| comparison.get(key).is_some()))
    .then_some(comparison)
}

fn member<'a>(comparison: &'a Object, key: &str) -> Result<&'a Value, Refusal> {
    comparison
        .get(key)
        .ok_or_else(|| Refusal::fault(text!("the comparison lacks ", key)))
}

fn rows<'a>(cells: &'a Value, terms: &Object) -> Option<&'a Object> {
    let Value::Object(rows) = cells else {
        return None;
    };
    let named = rows
        .iter()
        .all(|(name, strata)| terms.get_text(name).is_some() && texts(strata));
    (!rows.is_empty() && named).then_some(rows)
}

fn named(table: &Value, names: &[&str]) -> bool {
    let Value::Object(table) = table else {
        return false;
    };
    table.len() == names.len()
        && table.iter().zip(names).all(|((key, _), name)| key == name)
        && table.iter().all(|(_, meaning)| text(meaning))
}

fn classed(only: &Value, rows: &Object) -> bool {
    let Value::Object(only) = only else {
        return false;
    };
    only.iter().all(|(name, classes)| {
        rows.get_text(name).is_some()
            && texts(classes)
            && matches!(classes, Value::Array(classes) if classes.iter().all(|class| {
                matches!(class, Value::String(class) if CLASSES.iter().any(|(name, _)| class == name))
            }))
    })
}

fn columns() -> Value {
    let mut columns = Object::new();
    for (name, label) in COLUMNS {
        columns.insert(name, Value::String(Text::from(label)));
    }
    Value::Object(columns)
}

fn verdicts() -> Value {
    Value::Array(
        VERDICTS
            .iter()
            .map(|&verdict| Value::String(Text::from(verdict)))
            .collect(),
    )
}

fn sized(sizing: &Value, terms: &Object) -> bool {
    let Value::Object(sizing) = sizing else {
        return false;
    };
    let (Some(owner), Some(fields)) = (sizing.get("owner"), sizing.get("fields")) else {
        return false;
    };
    sizing.len() == 2
        && equal(owner, &Value::String(Text::from(SIZING)))
        && texts(fields)
        && matches!(fields, Value::Array(fields) if fields.iter().all(|field| {
            matches!(field, Value::String(field) if terms.get_text(field).is_some())
        }))
}

#[cfg(test)]
#[path = "comparison_tests.rs"]
mod tests;
