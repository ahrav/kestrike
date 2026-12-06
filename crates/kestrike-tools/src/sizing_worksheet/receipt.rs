//! This module checks an inputs file's measured values, the comparison receipt the file names and the
//! receipt's calibration terms. Each check runs its tests in a fixed order, and the first test that
//! fails decides its result.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use super::malformed_inputs;
use crate::hit_gate::{Kind, QUANTILES, Refusal, integer, parse, positive};
use crate::json::{Integer, Object, Value};
use crate::measurement_frame::{
    ENVELOPE, EVIDENCE, RecordKind, Records, VERDICT_NAMES, evidence_problem, pin, term_drift,
    text as is_text,
};
use crate::python::{equal, less, repr, str_of};
use crate::text::{Text, text};

/// The count of keys in each entry of an input's values: `statistic`, `cell`, `value`, `samples`,
/// `censored` and `evidence`, each exactly once.
const ENTRY_KEYS: usize = 6;

static ONE: LazyLock<Integer> = LazyLock::new(|| Integer::from(1_u64));

/// `check_values` requires `values` to be an object whose members each name an input of kind
/// `measured` in `inputs` and hold a list of entries. Each entry is an object of exactly the keys
/// `statistic`, `cell`, `value`, `samples`, `censored` and `evidence`, with a quantile name of
/// [`QUANTILES`], a string cell (the empty string included), a [`positive`] value, from 1 to
/// 2⁶⁴ − 1 samples and from 0 to that many censored samples, and each quantile occurs at most once
/// per input. It checks each member's kind and entries before the next member, and every entry's
/// types before quantile uniqueness.
///
/// # Errors
///
/// `check_values` returns the refusal `malformed inputs file: <sentence>` of the first failed test. It
/// returns a fault where a member names an input whose value is no object, or where an entry with
/// exactly those six keys holds a `statistic` of type array or object.
pub fn check_values(inputs: &Object, values: &Value) -> Result<(), Refusal> {
    let Value::Object(values) = values else {
        return Err(malformed_inputs(&Text::from("its values are no object")));
    };
    for (name, entries) in values.iter() {
        if !measured(inputs, name)? {
            return Err(malformed_inputs(&text!(
                "it supplies ",
                name,
                ", which is no measured input; its value comes from its own source"
            )));
        }
        if !one_per_quantile(name, entries)? {
            return Err(malformed_inputs(&text!(
                "the values of ",
                name,
                " are not one positive value per quantile with its cell, samples, censored count and ",
                "evidence"
            )));
        }
    }
    Ok(())
}

fn measured(inputs: &Object, name: &Text) -> Result<bool, Refusal> {
    match inputs.get_text(name) {
        None => Ok(false),
        Some(Value::Object(input)) => Ok(matches!(
            input.get("kind"),
            Some(Value::String(kind)) if *kind == "measured"
        )),
        Some(_) => Err(Refusal::fault(text!(
            "the worksheet's input ",
            name,
            " is no object"
        ))),
    }
}

fn one_per_quantile(name: &Text, entries: &Value) -> Result<bool, Refusal> {
    let Value::Array(entries) = entries else {
        return Ok(false);
    };
    let mut quantiles = BTreeSet::new();
    for entry in entries {
        match quantile(name, entry)? {
            Some(quantile) => quantiles.insert(quantile),
            None => return Ok(false),
        };
    }
    Ok(quantiles.len() == entries.len())
}

fn quantile<'e>(name: &Text, entry: &'e Value) -> Result<Option<&'e Text>, Refusal> {
    let Value::Object(entry) = entry else {
        return Ok(None);
    };
    if entry.len() != ENTRY_KEYS {
        return Ok(None);
    }
    let (Some(statistic), Some(cell), Some(value), Some(samples), Some(censored), Some(_)) = (
        entry.get("statistic"),
        entry.get("cell"),
        entry.get("value"),
        entry.get("samples"),
        entry.get("censored"),
        entry.get("evidence"),
    ) else {
        return Ok(None);
    };
    let statistic = match statistic {
        Value::String(statistic) if QUANTILES.iter().any(|(named, _)| *statistic == *named) => {
            statistic
        }
        Value::Array(_) | Value::Object(_) => {
            return Err(Refusal::fault(text!(
                "the values of ",
                name,
                " hold a statistic that is an array or an object"
            )));
        }
        _ => return Ok(None),
    };
    let held = matches!(cell, Value::String(_))
        && positive(value)
        && match samples {
            samples @ Value::Integer(count) => {
                integer(samples, Some(&ONE), None) && integer(censored, None, Some(count))
            }
            _ => false,
        };
    Ok(held.then_some(statistic))
}

/// `receipt_shape` returns `true` when `receipt` has: `cells`, an object whose values are objects with
/// a verdict of [`VERDICT_NAMES`] and, where present, a list of text `reasons`, an object `header` and
/// a text `evidence`; `columns`, an object of exactly the keys of [`EVIDENCE`], each an object with a
/// `label` that is null or a text; `hosts`, an object whose values are objects; `sizing`, an object
/// with a list `cells`; `reasons`, a list of texts; `ranking`, an object with a list of text `withheld`
/// reasons; and a text `campaign`. Empty `cells` and `hosts` objects pass. A text here holds at least
/// one code point. [`receipt_problem`] parses the receipt, then tests `envelope`, `records`,
/// `judge_sha256` and `manifest_sha256`, that `comparison` is an object, and that each of `reasons`
/// stands among the ranking's `withheld` reasons. After parsing, both functions accept additional
/// top-level receipt members of any value.
#[must_use]
pub fn receipt_shape(receipt: &Object) -> bool {
    matches!(receipt.get("cells"), Some(Value::Object(cells)) if cells.iter().all(|(_, cell)| cell_shape(cell)))
        && matches!(receipt.get("columns"), Some(Value::Object(columns)) if columns_shape(columns))
        && matches!(receipt.get("hosts"), Some(Value::Object(hosts))
            if hosts.iter().all(|(_, host)| matches!(host, Value::Object(_))))
        && matches!(receipt.get("sizing"), Some(Value::Object(sizing))
            if matches!(sizing.get("cells"), Some(Value::Array(_))))
        && texts(receipt.get("reasons"))
        && matches!(receipt.get("ranking"), Some(Value::Object(ranking)) if texts(ranking.get("withheld")))
        && receipt.get("campaign").is_some_and(is_text)
}

fn columns_shape(columns: &Object) -> bool {
    columns.len() == EVIDENCE.len()
        && EVIDENCE.iter().all(|kind| columns.get(kind).is_some())
        && columns.iter().all(|(_, column)| column_shape(column))
}

fn texts(value: Option<&Value>) -> bool {
    matches!(value, Some(Value::Array(items)) if items.iter().all(is_text))
}

fn cell_shape(cell: &Value) -> bool {
    let Value::Object(cell) = cell else {
        return false;
    };
    matches!(cell.get("verdict"), Some(Value::String(verdict))
        if VERDICT_NAMES.iter().any(|named| *verdict == *named))
        && cell
            .get("reasons")
            .is_none_or(|reasons| texts(Some(reasons)))
        && cell
            .get("header")
            .is_none_or(|header| matches!(header, Value::Object(_)))
        && cell.get("evidence").is_none_or(is_text)
}

fn column_shape(column: &Value) -> bool {
    matches!(column, Value::Object(column)
        if column.get("label").is_some_and(|label| *label == Value::Null || is_text(label)))
}

/// `receipt_problem` returns the comparison receipt that `reference` names, or the sentence of the
/// first of these tests that fails: [`evidence_problem`] of the reference, which reads the file once
/// and returns its bytes only where their SHA-256 equals the reference's `sha256`; the JSON parse of
/// those bytes; the receipt's `envelope` against [`ENVELOPE`]; its `records` against [`pin`] of each
/// [`RecordKind`] of `records`; its `judge_sha256` and `manifest_sha256` against `frame_judge_sha256`
/// and `manifest_sha256`, each the lowercase hexadecimal SHA-256 the caller holds for the measurement
/// frame's judge and the manifest; an object `comparison`; [`receipt_shape`]; and each of its
/// `reasons` among the ranking's `withheld` reasons. Members compare by [`equal`], so `1`, `1.0` and
/// `true` are equal, and an absent member compares as null.
///
/// # Errors
///
/// `receipt_problem` propagates read faults from [`evidence_problem`], ahead of every other test, the
/// fault of the parse where a reservation for the receipt's value fails, and the fault of [`pin`] for
/// a record without a `version`, behind the envelope test.
pub fn receipt_problem(
    reference: &Value,
    records: &Records,
    frame_judge_sha256: &Text,
    manifest_sha256: &Text,
) -> Result<Result<Object, Text>, Refusal> {
    let what = Text::from("comparison receipt");
    let data = match evidence_problem(reference, &what)? {
        Ok(data) => data,
        Err(problem) => return Ok(Err(problem)),
    };
    let parsed = parse(&data, &what);
    drop(data);
    let receipt = match parsed {
        Ok(Value::Object(receipt)) => receipt,
        Ok(_) => return Ok(Err(envelope_problem())),
        Err(refusal) if refusal.kind() == Kind::Refused => {
            return Ok(Err(refusal.sentence().clone()));
        }
        Err(fault) => return Err(fault),
    };
    let member = |key: &str| receipt.get(key).unwrap_or(&Value::Null);
    if !equal(member("envelope"), &ENVELOPE) {
        return Ok(Err(envelope_problem()));
    }
    let mut pins = Object::new();
    for kind in RecordKind::ALL {
        pins.insert(kind.name(), pin(records, kind)?);
    }
    if !equal(member("records"), &Value::Object(pins)) {
        return Ok(Err(Text::from(
            "the receipt was judged under other records than the committed ones",
        )));
    }
    let digest = |sha256: &Text| Value::String(sha256.clone());
    if !(equal(member("judge_sha256"), &digest(frame_judge_sha256))
        && equal(member("manifest_sha256"), &digest(manifest_sha256)))
    {
        return Ok(Err(Text::from(
            "the receipt was judged by another measurement-frame.py or manifest than the committed ones",
        )));
    }
    if !matches!(member("comparison"), Value::Object(_)) {
        return Ok(Err(Text::from(
            "the receipt holds no comparison, so it has no calibration",
        )));
    }
    if !receipt_shape(&receipt) {
        return Ok(Err(Text::from(
            "the receipt's cells, columns, hosts, sizing hand-off, reasons or campaign are off their shape",
        )));
    }
    let (Some(Value::Array(reasons)), Value::Object(ranking)) =
        (receipt.get("reasons"), member("ranking"))
    else {
        unreachable!("receipt_shape holds the reasons as a list and the ranking as an object");
    };
    let (Some(reasons), Some(Value::Array(withheld))) = (strings(reasons), ranking.get("withheld"))
    else {
        unreachable!("receipt_shape holds the reasons as texts and the withheld reasons as a list");
    };
    let unwithheld: Vec<&Text> = reasons
        .into_iter()
        .filter(|reason| {
            !withheld
                .iter()
                .any(|held| matches!(held, Value::String(held) if held == *reason))
        })
        .collect();
    if !unwithheld.is_empty() {
        return Ok(Err(text!(
            "the receipt's campaign is unestablished: ",
            Text::join("; ", unwithheld)
        )));
    }
    Ok(Ok(receipt))
}

fn envelope_problem() -> Text {
    text!("the receipt's format envelope is not ", repr(&ENVELOPE))
}

/// `strings` returns the texts of `items` in order where each item is a text of at least one code
/// point, and `None` where any item is another value.
fn strings(items: &[Value]) -> Option<Vec<&Text>> {
    items
        .iter()
        .map(|item| match item {
            Value::String(text) if is_text(item) => Some(text),
            _ => None,
        })
        .collect()
}

/// `calibration_problem` returns why calibration fails for a receipt from [`receipt_problem`] under
/// the drift band in `statistics`, the statistics record's document, or none. Its tests run in this
/// order: the calibration is an object with a list of text reasons and an object of terms; the list
/// is empty; the band is not null; and each term, in the code point order of its name, has a drift
/// range under [`term_drift`]. A term is drifted where its range starts above the band and spanned
/// where its range ends above the band and does not start above it. The sentence lists the drifted
/// terms if any exist, and otherwise the spanned terms. [`repr`] formats the names.
///
/// A range end is above the band by [`less`], which orders a double against an integer band by the
/// integer's exact value, counts `true` as 1 and `false` as 0, and holds no double above a NaN band.
///
/// # Errors
///
/// `calibration_problem` returns a fault ahead of every test where the receipt's `comparison` is no
/// object; behind the shape and reasons tests where `statistics` is no object or lacks `drift_band`;
/// and at the first term whose range reaches a band that [`less`] orders against no double: a text,
/// an array or an object.
#[must_use = "a calibration fails only where the caller acts on the returned sentence"]
pub fn calibration_problem(receipt: &Object, statistics: &Value) -> Result<Option<Text>, Refusal> {
    let Some(Value::Object(comparison)) = receipt.get("comparison") else {
        return Err(Refusal::fault(Text::from(
            "the receipt's comparison is no object",
        )));
    };
    let (reasons, terms) = if let Some(Value::Object(calibration)) = comparison.get("calibration")
        && let (Some(Value::Array(reasons)), Some(Value::Object(terms))) =
            (calibration.get("reasons"), calibration.get("terms"))
        && let Some(reasons) = strings(reasons)
    {
        (reasons, terms)
    } else {
        return Ok(Some(Text::from(
            "the receipt's calibration holds no list of reasons and table of terms",
        )));
    };
    if !reasons.is_empty() {
        return Ok(Some(text!(
            "the receipt's calibration holds reasons: ",
            Text::join("; ", reasons)
        )));
    }
    let band = match statistics {
        Value::Object(statistics) => statistics.get("drift_band").ok_or_else(|| {
            Refusal::fault(Text::from("the statistics record holds no drift_band"))
        })?,
        _ => {
            return Err(Refusal::fault(Text::from(
                "the statistics record is no object",
            )));
        }
    };
    if *band == Value::Null {
        return Ok(Some(Text::from(
            "the statistics version declares no drift band, so no calibration is stable",
        )));
    }
    let mut named: Vec<&(Text, Value)> = terms.iter().collect();
    named.sort_by(|(one, _), (other, _)| one.cmp(other));
    let (mut drifted, mut spanned) = (Vec::new(), Vec::new());
    for (name, term) in named {
        let pair = match term {
            Value::Object(term) => [term.get("start"), term.get("end")],
            _ => [None, None],
        };
        let entry = match term_drift(name, pair) {
            Ok(entry) => entry,
            Err(problem) => return Ok(Some(problem)),
        };
        let Some(Value::Array(ends)) = entry.get("range") else {
            unreachable!("term_drift writes range into each entry it returns");
        };
        let [low, high] = ends.as_slice() else {
            unreachable!("term_drift writes range as two ends");
        };
        if above(low, band)? {
            drifted.push(name);
        } else if above(high, band)? {
            spanned.push(name);
        }
    }
    Ok(if !drifted.is_empty() {
        Some(text!(
            "calibration terms ",
            names(&drifted),
            " drift past the band ",
            str_of(band)
        ))
    } else if !spanned.is_empty() {
        Some(text!(
            "the uncertainty of calibration terms ",
            names(&spanned),
            " spans the drift band ",
            str_of(band)
        ))
    } else {
        None
    })
}

fn names(terms: &[&Text]) -> String {
    repr(&Value::Array(
        terms
            .iter()
            .map(|name| Value::String((*name).clone()))
            .collect(),
    ))
}

fn above(end: &Value, band: &Value) -> Result<bool, Refusal> {
    less(band, end).ok_or_else(|| {
        Refusal::fault(text!(
            "the drift band ",
            repr(band),
            " has no order with a drift"
        ))
    })
}

#[cfg(test)]
#[path = "receipt_tests.rs"]
mod tests;
