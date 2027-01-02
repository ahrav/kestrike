//! `admit` resolves one input of the sizing worksheet for a scenario: its value with the conditions the
//! value rests on, or no value with the one sentence that says why the input is missing. For a JSON
//! `null` value, `admit` returns `None` with no text for a structural input and with the value's
//! conditions for a measured input.
//!
//! The caller checks the worksheet and the inputs file's values before it calls `admit`, and builds the
//! [`Context`] from the results of [`receipt_problem`](super::receipt_problem) and
//! [`calibration_problem`](super::calibration_problem). If `admit` needs a member that is missing or has
//! the wrong type, it returns a refusal of kind `Fault`. Value comparisons use [`equal`] for `==` and its
//! negation for `!=`, so `1`, `1.0` and `true` are equal. List membership uses [`same`]. A test for
//! `false` or `true` takes the boolean alone. A sentence writes a value by [`str_of`]; the two sentences
//! that compare a cell's header write both compared values by [`repr`].
//!
//! For each distinct evidence reference of a measured value, [`Context`] reads the evidence file once and
//! caches the problem or `None` for the context's lifetime. A reference whose read faults gets no entry.

use std::collections::HashMap;

use crate::decimal::Decimal;
use crate::hit_gate::{QUANTILES, Refusal};
use crate::json::{self, Integer, Object, Value};
use crate::measurement_frame::{IDENTITY, evidence_problem, floor_kind, identity_values};
use crate::natural::Natural;
use crate::python::{equal, format_g, iterated, len, less, repr, same, str_of, truthy};
use crate::text::{Piece, Text, text, try_text, try_written};

/// The value `admit` gives an input, or `None` for a missing input, with the conditions of the value or
/// the one reason the input is missing. A `null` value also gives `None`: with no text for a structural
/// input, and with the value's conditions for a measured input.
pub type Admitted = (Option<Value>, Vec<Text>);

/// The most `at` inputs that one call of [`admit`] follows, counted over every chain the call resolves.
pub const MAX_AT_INPUTS: usize = 64;

/// The documents [`admit`] reads for one evaluation of the worksheet, and the evidence table it fills.
#[derive(Debug)]
pub struct Context<'a> {
    frame: &'a Value,
    inputs: &'a Object,
    values: &'a Value,
    receipt: Result<&'a Object, Text>,
    calibration: Option<Text>,
    /// `evidence` maps each reference's [`json::line_sorted`] text to the file's problem or `None`.
    evidence: HashMap<String, Option<Text>>,
    /// `followed` counts the `at` inputs the current call of [`admit`] has followed.
    followed: usize,
}

impl<'a> Context<'a> {
    /// `new` holds the frame record's document, the worksheet's `inputs`, the inputs file's `values`, the
    /// receipt and the calibration's problem, with an empty evidence table. `receipt` is `Ok` with the
    /// receipt that [`receipt_problem`](super::receipt_problem) returned, or `Err` with the sentence of
    /// the problem it found. `calibration` is the sentence that
    /// [`calibration_problem`](super::calibration_problem) returned for that receipt, or `None`.
    pub fn new(
        frame: &'a Value,
        inputs: &'a Object,
        values: &'a Value,
        receipt: Result<&'a Object, Text>,
        calibration: Option<Text>,
    ) -> Self {
        Self {
            frame,
            inputs,
            values,
            receipt,
            calibration,
            evidence: HashMap::new(),
            followed: 0,
        }
    }

    /// `evidence_problem` is the problem of the evidence file `reference` names, or `None`, from the
    /// table where it holds the reference's text, and else from one read that the table then keeps. A
    /// read that faults returns the fault and adds nothing to the table.
    fn evidence_problem(&mut self, reference: &Value) -> Result<Option<Text>, Refusal> {
        let line = json::line_sorted(reference);
        if let Some(problem) = self.evidence.get(&line) {
            return Ok(problem.clone());
        }
        let problem = evidence_problem(reference, &Text::from("evidence"))?.err();
        self.evidence.insert(line, problem.clone());
        Ok(problem)
    }
}

/// `admit` resolves input `name` for `scenario` according to the worksheet entry `entry` and its `kind`:
///
/// - `structural`: the entry's `value`, with no condition.
/// - `envelope`: the frame envelope's value under `name`, or missing if that value is `null`.
/// - `owner`: the entry's `value` with its owner, or missing if `value` is `null`.
/// - `handoff`: missing, with its owner and draft.
/// - `calibrated`: missing if the receipt or its calibration has a problem or the calibration lacks the
///   entry's `term`; else the lower of value less uncertainty at `start` and at `end`, the first if they
///   are equal, or missing if that floor is at or below zero. Two integers give their exact difference.
/// - any other kind is measured: the value of the inputs file's one entry for `name` at the scenario's
///   `quantile` on success. If `context.receipt` is `Err(problem)`, `admit` returns a missing value with
///   `name: problem` before checking the quantile. Otherwise, the first failed test gives the reason: the
///   scenario records a quantile; the inputs file holds a value of `name` at it; its samples report a
///   quantile; the quantile's rank `ceil(q * samples)` is at most `samples - censored`; the receipt holds
///   the value's cell; the
///   cell's key is a cell identity; the identity names the entry's field, class and stratum; it names
///   the receipt's campaign; the cell is evidence of a kind the entry admits, not degraded, of a host
///   the receipt admits; a field the frame hands to sizing is in the receipt's sizing hand-off; the
///   cell's header holds each envelope value it carries; the header holds the value of each `at` input;
///   and the evidence file matches its SHA-256.
///
/// `admit` gives a JSON `null` value as `None`. The caller passes the worksheet's entry of `name` as
/// `entry`.
///
/// # Errors
///
/// `admit` returns a `Fault` refusal if a required member is absent or has an unreadable type, if the
/// difference of two integers holds more than [`json::MAX_INTEGER_DIGITS`] digits, if an integer rounds
/// past the largest double, if the call follows more than [`MAX_AT_INPUTS`] `at` inputs, or if reading an
/// evidence file faults. On the measured path it faults if several values of `name` match the scenario's
/// quantile, and where one matches, if a count of the value is no integer from 0 to 2^64 - 1, then if the
/// quantile is none of [`QUANTILES`]. The reference whose read faulted gets no entry in the evidence
/// table, and the entries of earlier reads stay. A fault's sentence names the input whose member failed,
/// which for a fault inside an `at` input is that `at` input. The [`Refusal::unfit`] of
/// [`identity_values`] keeps its empty sentence: `admit` returns it unchanged where the decode of a
/// measured value's cell key fails a reservation. A fault of a reservation the allocator refused, of
/// an evidence file's bytes or of the limbs of the exceedance count, names the input where that name
/// finds room and returns as it came where it finds none, [`Refusal::unfit`] among them.
pub fn admit(
    name: &Text,
    entry: &Value,
    scenario: &Value,
    context: &mut Context<'_>,
) -> Result<Admitted, Refusal> {
    context.followed = 0;
    resolve(name, entry, scenario, context)
}

fn resolve(
    name: &Text,
    entry: &Value,
    scenario: &Value,
    context: &mut Context<'_>,
) -> Result<Admitted, Refusal> {
    let kind = match required(name, entry, "the input", "kind")? {
        Value::String(kind) => kind.to_str(),
        _ => None,
    };
    match kind {
        Some("structural") => {
            return Ok((
                non_null(required(name, entry, "the input", "value")?),
                Vec::new(),
            ));
        }
        Some("envelope") => return envelope(name, context.frame),
        Some("owner") => return owner(name, entry),
        Some("handoff") => {
            let owned_by = required(name, entry, "the input", "owner")?;
            let draft = required(name, entry, "the input", "draft")?;
            return Ok(missing(text!(
                name,
                " has no measured source: ",
                str_of(owned_by),
                ": ",
                str_of(draft)
            )));
        }
        _ => {}
    }
    let receipt = match &context.receipt {
        Ok(receipt) => *receipt,
        Err(problem) => return Ok(missing(text!(name, ": ", problem))),
    };
    let reasons = required_in(name, receipt, "the receipt", "reasons")?;
    let notes = if truthy(reasons) {
        let count =
            len(reasons).ok_or_else(|| fault(name, "the receipt's reasons have no length"))?;
        vec![text!(
            name,
            ": the receipt withholds its ranking on ",
            count,
            " control notes, listed in receipt_reasons"
        )]
    } else {
        Vec::new()
    };
    if kind == Some("calibrated") {
        return calibrated(name, entry, receipt, context.calibration.as_ref(), notes);
    }
    measured(name, entry, scenario, receipt, notes, context)
}

fn envelope(name: &Text, frame: &Value) -> Result<Admitted, Refusal> {
    match table(name, frame, "the frame", "envelope")?.get_text(name) {
        Some(Value::Null) => Ok(missing(text!("the frame envelope declares no ", name))),
        Some(value) => Ok((Some(value.clone()), Vec::new())),
        None => Err(fault(name, "the frame's envelope holds no such key")),
    }
}

fn owner(name: &Text, entry: &Value) -> Result<Admitted, Refusal> {
    let value = required(name, entry, "the input", "value")?;
    let owned_by = required(name, entry, "the input", "owner")?;
    if matches!(value, Value::Null) {
        return Ok(missing(text!(
            "owner input ",
            name,
            " is unrecorded (",
            str_of(owned_by),
            ")"
        )));
    }
    let condition = text!(
        "owner input ",
        name,
        " = ",
        str_of(value),
        " (",
        str_of(owned_by),
        ")"
    );
    Ok((Some(value.clone()), vec![condition]))
}

fn calibrated(
    name: &Text,
    entry: &Value,
    receipt: &Object,
    calibration: Option<&Text>,
    notes: Vec<Text>,
) -> Result<Admitted, Refusal> {
    if let Some(problem) = calibration.filter(|problem| !problem.is_empty()) {
        return Ok(missing(text!(name, ": ", problem)));
    }
    let comparison = required_in(name, receipt, "the receipt", "comparison")?;
    let section = required(name, comparison, "the receipt's comparison", "calibration")?;
    let terms = table(name, section, "the receipt's calibration", "terms")?;
    let wanted = required(name, entry, "the input", "term")?;
    let term = match lookup(name, terms, wanted, "the input's term is unhashable")? {
        None | Some(Value::Null) => {
            return Ok(missing(text!(
                name,
                ": the receipt's calibration holds no term ",
                str_of(wanted)
            )));
        }
        Some(term) => term,
    };
    let end_of = |phase: &str| -> Result<Value, Refusal> {
        let at = required(name, term, "the calibration term", phase)?;
        let value = required(name, at, "the calibration term's phase", "value")?;
        let uncertainty = required(name, at, "the calibration term's phase", "uncertainty")?;
        difference(name, value, uncertainty)
    };
    let (start, end) = (end_of("start")?, end_of("end")?);
    let floor = if less(&end, &start) == Some(true) {
        end
    } else {
        start
    };
    let zero = Value::Integer(Integer::from(0u64));
    if less(&floor, &zero) == Some(true) || equal(&floor, &zero) {
        return Ok(missing(text!(
            name,
            "'s calibrated floor ",
            str_of(&floor),
            " is not positive"
        )));
    }
    let label = column_label(name, receipt, &Value::String(Text::from("hardware")))?;
    let mut conditions = vec![text!(name, ": floor of calibration term ", str_of(wanted))];
    conditions.extend(notes);
    conditions.extend(label.map(|label| text!(name, ": ", label)));
    Ok((Some(floor), conditions))
}

fn measured(
    name: &Text,
    entry: &Value,
    scenario: &Value,
    receipt: &Object,
    notes: Vec<Text>,
    context: &mut Context<'_>,
) -> Result<Admitted, Refusal> {
    let frame = context.frame;
    let quantile = required(name, scenario, "the scenario", "quantile")?;
    if matches!(quantile, Value::Null) {
        return Ok(missing(text!(
            name,
            ": the owner records no quantile for this scenario"
        )));
    }
    let Value::Object(values) = context.values else {
        return Err(fault(name, "the inputs file's values are no object"));
    };
    let entries: &[Value] = match values.get_text(name) {
        None => &[],
        Some(Value::Array(items)) => items,
        Some(Value::Object(listed)) if listed.is_empty() => &[],
        Some(Value::String(listed)) if listed.is_empty() => &[],
        Some(Value::Object(_) | Value::String(_)) => {
            return Err(fault(name, "a value is no object"));
        }
        Some(_) => {
            return Err(fault(
                name,
                "the inputs file's values of the input are not iterable",
            ));
        }
    };
    let mut found = Vec::new();
    for value in entries {
        if equal(required(name, value, "a value", "statistic")?, quantile) {
            found.push(value);
        }
    }
    let value = match found[..] {
        [] => {
            return Ok(missing(text!(
                name,
                " has no measured value at ",
                str_of(quantile)
            )));
        }
        [value] => value,
        _ => {
            return Err(fault(
                name,
                "the inputs file holds several values at the quantile",
            ));
        }
    };
    let samples = whole(name, required(name, value, "the value", "samples")?)?;
    let censored = whole(name, required(name, value, "the value", "censored")?)?;
    let (numerator, denominator) = match quantile {
        Value::String(quantile) => QUANTILES
            .iter()
            .find(|(known, _)| *quantile == *known)
            .map(|&(_, pair)| pair),
        _ => None,
    }
    .ok_or_else(|| fault(name, "the scenario's quantile is none of the hit gate's"))?;
    let floor = floor_kind(samples, (numerator, denominator));
    if floor != "quantile" {
        return Ok(missing(text!(
            name,
            ": ",
            str_of(quantile),
            " over ",
            samples.to_string(),
            " samples reads ",
            floor,
            ", so it reports no quantile"
        )));
    }
    let rank = (u128::from(numerator) * u128::from(samples)).div_ceil(u128::from(denominator));
    if rank + u128::from(censored) > u128::from(samples) {
        return Ok(missing(text!(
            name,
            ": ",
            str_of(quantile),
            " over ",
            samples.to_string(),
            " samples ranks among its ",
            censored.to_string(),
            " censored runs"
        )));
    }
    let key = required(name, value, "the value", "cell")?;
    let cells = table_of(name, receipt, "the receipt", "cells")?;
    let (key, cell) = match (
        key,
        lookup(name, cells, key, "the value's cell is unhashable")?,
    ) {
        (Value::String(key), Some(cell)) if !matches!(cell, Value::Null) => (key, cell),
        _ => {
            return Ok(missing(text!(
                name,
                ": the receipt holds no cell ",
                str_of(key)
            )));
        }
    };
    let identity = identity_values(key)?;
    if identity.is_empty() {
        return Ok(missing(text!(
            name,
            ": cell ",
            key,
            " is no cell identity of ",
            IDENTITY.len(),
            " values"
        )));
    }
    let of = |member: &str| {
        identity
            .get(member)
            .expect("a cell identity holds every name of IDENTITY")
    };
    let [field, class, stratum] =
        ["field", "class", "stratum"].map(|member| required(name, entry, "the input", member));
    let (field, class, stratum) = (field?, class?, stratum?);
    if !(same(of("field"), field) && same(of("class"), class) && same(of("stratum"), stratum)) {
        return Ok(missing(text!(
            name,
            ": cell ",
            key,
            " measures ",
            str_of(of("field")),
            "/",
            str_of(of("class")),
            "/",
            str_of(of("stratum")),
            ", not ",
            str_of(field),
            "/",
            str_of(class),
            "/",
            str_of(stratum)
        )));
    }
    if !equal(
        of("campaign"),
        required_in(name, receipt, "the receipt", "campaign")?,
    ) {
        return Ok(missing(text!(
            name,
            ": cell ",
            key,
            " belongs to campaign ",
            str_of(of("campaign")),
            ", not the receipt's"
        )));
    }
    let admits = evidence_kinds(name, entry, frame, field)?;
    let host = match of("host") {
        Value::String(host) => table_of(name, receipt, "the receipt", "hosts")?.get_text(host),
        _ => None,
    };
    let evidence = of("evidence");
    let cell = object_of(name, cell, "the cell")?;
    let judged = equal(cell.get("evidence").unwrap_or(&Value::Null), evidence)
        && contains(
            name,
            admits,
            evidence,
            "the input's evidence kinds take no membership test",
        )?
        && matches!(cell.get("degraded"), Some(Value::Bool(false)))
        && match host {
            Some(Value::Object(host)) => matches!(host.get("admitted"), Some(Value::Bool(true))),
            _ => false,
        };
    if !judged {
        let kind_list = joined_texts(name, admits)?;
        return Ok(missing(text!(
            name,
            ": cell ",
            key,
            " is no ",
            kind_list,
            " evidence of an admitted host with a trusted clock"
        )));
    }
    let comparison = required(name, frame, "the frame", "comparison")?;
    let sizing = required(name, comparison, "the frame's comparison", "sizing")?;
    let handed = required(name, sizing, "the frame's sizing hand-off", "fields")?;
    if contains(
        name,
        handed,
        field,
        "the frame's sizing fields take no membership test",
    )? {
        let section = required_in(name, receipt, "the receipt", "sizing")?;
        let listed = required(name, section, "the receipt's sizing hand-off", "cells")?;
        let key_value = Value::String(key.clone());
        if !contains(
            name,
            listed,
            &key_value,
            "the receipt's sizing cells take no membership test",
        )? {
            return Ok(missing(text!(
                name,
                ": cell ",
                key,
                " is not in the receipt's sizing hand-off"
            )));
        }
    }
    let empty = Object::new();
    let header = match cell.get("header") {
        None => &empty,
        Some(Value::Object(header)) => header,
        Some(_) => return Err(fault(name, "the cell's header is no object")),
    };
    let declared = table(name, frame, "the frame", "envelope")?;
    for (member, expected) in declared.iter() {
        let Some(held) = header.get_text(member) else {
            continue;
        };
        if !matches!(expected, Value::Null) && !equal(held, expected) {
            return Ok(missing(text!(
                name,
                ": cell ",
                key,
                " was measured at ",
                member,
                " ",
                repr(held),
                ", not the envelope's ",
                repr(expected),
                ", and no value is extrapolated"
            )));
        }
    }
    let mut conditions = Vec::new();
    if let Some(at) = optional(name, entry, "the input", "at")? {
        let Value::Object(at) = at else {
            return Err(fault(name, "the input's at is no object"));
        };
        for (member, other) in at.iter() {
            let absent = "an input of the input's at is no input of the worksheet";
            let (Value::String(other), Some(other_entry)) =
                (other, lookup(name, context.inputs, other, absent)?)
            else {
                return Err(fault(name, absent));
            };
            if context.followed == MAX_AT_INPUTS {
                return Err(fault(
                    name,
                    format!("the call follows more at inputs than {MAX_AT_INPUTS}"),
                ));
            }
            context.followed += 1;
            let (given, why) = resolve(other, other_entry, scenario, context)?;
            let held = header.get_text(member).unwrap_or(&Value::Null);
            match given {
                Some(given) if equal(held, &given) => conditions.extend(why),
                given => {
                    return Ok(missing(text!(
                        name,
                        ": cell ",
                        key,
                        " was measured at ",
                        member,
                        " ",
                        repr(held),
                        ", not ",
                        other,
                        " ",
                        repr(&given.unwrap_or(Value::Null)),
                        ", and no value is extrapolated"
                    )));
                }
            }
        }
    }
    let reference = required(name, value, "the value", "evidence")?;
    if let Some(problem) = context
        .evidence_problem(reference)
        .map_err(|refusal| of_input(name, refusal))?
    {
        return Ok(missing(text!(name, ": ", problem)));
    }
    let label = column_label(name, receipt, evidence)?;
    let admitted_value = non_null(required(name, value, "the value", "value")?);
    let verdict = required_in(name, cell, "the cell", "verdict")?;
    let exceedances = Natural::from_u64(samples)
        .and_then(|samples| samples.product(denominator - numerator))
        .and_then(|product| product.nearest(denominator, 0))
        .map_err(|refusal| of_input(name, refusal))?;
    let mut admitted = vec![
        text!(
            name,
            ": ",
            str_of(quantile),
            " over ",
            samples.to_string(),
            " samples with ",
            censored.to_string(),
            " censored, ",
            format_g(exceedances),
            " expected exceedances, as the inputs file states"
        ),
        text!(name, ": cell verdict ", str_of(verdict)),
    ];
    if let Some(reasons) = cell.get("reasons") {
        let reasons =
            iterated(reasons).ok_or_else(|| fault(name, "the cell's reasons are not iterable"))?;
        admitted.extend(
            reasons
                .iter()
                .map(|reason| text!(name, ": ", str_of(reason))),
        );
    }
    admitted.extend(notes);
    admitted.extend(label.map(|label| text!(name, ": ", label)));
    admitted.extend(conditions);
    Ok((admitted_value, admitted))
}

fn missing(reason: Text) -> Admitted {
    (None, vec![reason])
}

fn non_null(value: &Value) -> Option<Value> {
    match value {
        Value::Null => None,
        value => Some(value.clone()),
    }
}

fn fault(name: &Text, what: impl Piece) -> Refusal {
    Refusal::fault(text!("sizing input ", name.repr(), ": ", what))
}

/// `of_input` is `refusal` as a fault of the input `name`, `sizing input <name>: <sentence>`, as
/// [`fault`] writes it. The refusal can stand behind a reservation the allocator has just refused.
/// So `of_input` returns [`Refusal::unfit`] as it came, ahead of any request; it reserves that
/// sentence fallibly and returns `refusal` as it came where the allocator refuses the room; and
/// the fault it makes answers [`Refusal::found_no_room`] as `refusal` does.
fn of_input(name: &Text, refusal: Refusal) -> Refusal {
    if refusal.is_unfit() {
        return refusal;
    }
    let named = try_written(|out| name.write_repr(out, |_| false))
        .and_then(|name| try_text!("sizing input ", name, ": ", refusal.sentence()));
    match named {
        Ok(named) => refusal.fault_saying(named),
        Err(_) => refusal,
    }
}

fn object_of<'v>(name: &Text, value: &'v Value, holder: &str) -> Result<&'v Object, Refusal> {
    match value {
        Value::Object(object) => Ok(object),
        _ => Err(fault(name, format!("{holder} is no object"))),
    }
}

fn optional<'v>(
    name: &Text,
    value: &'v Value,
    holder: &str,
    key: &str,
) -> Result<Option<&'v Value>, Refusal> {
    Ok(object_of(name, value, holder)?.get(key))
}

fn required_in<'v>(
    name: &Text,
    object: &'v Object,
    holder: &str,
    key: &str,
) -> Result<&'v Value, Refusal> {
    object
        .get(key)
        .ok_or_else(|| fault(name, format!("{holder} holds no {key}")))
}

fn required<'v>(
    name: &Text,
    value: &'v Value,
    holder: &str,
    key: &str,
) -> Result<&'v Value, Refusal> {
    required_in(name, object_of(name, value, holder)?, holder, key)
}

fn table<'v>(
    name: &Text,
    value: &'v Value,
    holder: &str,
    key: &str,
) -> Result<&'v Object, Refusal> {
    table_of(name, object_of(name, value, holder)?, holder, key)
}

fn table_of<'v>(
    name: &Text,
    object: &'v Object,
    holder: &str,
    key: &str,
) -> Result<&'v Object, Refusal> {
    match required_in(name, object, holder, key)? {
        Value::Object(object) => Ok(object),
        _ => Err(fault(name, format!("{holder} holds no object under {key}"))),
    }
}

/// `lookup` is the member under a text key. A number, a boolean or `null` equals no text key and finds
/// nothing; a list or an object hashes to no key and gives the fault `unhashable`.
fn lookup<'v>(
    name: &Text,
    object: &'v Object,
    key: &Value,
    unhashable: &str,
) -> Result<Option<&'v Value>, Refusal> {
    match key {
        Value::String(key) => Ok(object.get_text(key)),
        Value::Array(_) | Value::Object(_) => Err(fault(name, unhashable)),
        Value::Integer(_) | Value::Float(_) | Value::Bool(_) | Value::Null => Ok(None),
    }
}

fn contains(name: &Text, container: &Value, item: &Value, what: &str) -> Result<bool, Refusal> {
    match (container, item) {
        (Value::Array(items), _) => Ok(items.iter().any(|member| same(member, item))),
        (Value::Object(object), _) => lookup(name, object, item, what).map(|found| found.is_some()),
        (Value::String(text), Value::String(needle)) => Ok(text.contains(needle)),
        _ => Err(fault(name, what)),
    }
}

fn joined_texts(name: &Text, kinds: &Value) -> Result<Text, Refusal> {
    let members = iterated(kinds)
        .ok_or_else(|| fault(name, "the input's evidence kinds are not iterable"))?;
    let texts = members
        .iter()
        .map(|member| match member {
            Value::String(text) => Ok(text),
            _ => Err(fault(name, "the input's evidence kinds are no texts")),
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Text::join("/", texts))
}

/// `evidence_kinds` is the entry's `evidence`, or else the evidence kinds of `field` in the frame's
/// `stages`, then its `fields`. `evidence_kinds` requires a matching frame term with `evidence` even when
/// the entry supplies `evidence`.
fn evidence_kinds<'v>(
    name: &Text,
    entry: &'v Value,
    frame: &'v Value,
    field: &Value,
) -> Result<&'v Value, Refusal> {
    let fields = table(name, frame, "the frame", "fields")?;
    let stages = table(name, frame, "the frame", "stages")?;
    let unknown = "the input's field is no field or stage of the frame";
    let term = match lookup(name, stages, field, unknown)? {
        Some(term) => term,
        None => lookup(name, fields, field, unknown)?.ok_or_else(|| fault(name, unknown))?,
    };
    let default = required(name, term, "the frame's term", "evidence")?;
    Ok(optional(name, entry, "the input", "evidence")?.unwrap_or(default))
}

fn whole(name: &Text, value: &Value) -> Result<u64, Refusal> {
    match value {
        Value::Integer(integer) => integer.to_string().parse().ok(),
        _ => None,
    }
    .ok_or_else(|| {
        fault(
            name,
            "a count of the value is no integer from 0 to 2^64 - 1",
        )
    })
}

fn difference(name: &Text, left: &Value, right: &Value) -> Result<Value, Refusal> {
    let integral = |value: &Value| match value {
        Value::Integer(integer) => Some(integer.clone()),
        Value::Bool(flag) => Some(Integer::from(u64::from(*flag))),
        _ => None,
    };
    if let (Some(left), Some(right)) = (integral(left), integral(right)) {
        let digits = right.to_string();
        let (negative, magnitude) = match digits.strip_prefix('-') {
            Some(magnitude) => (true, magnitude),
            None => (false, digits.as_str()),
        };
        let negated = Integer::from_digits(!negative, magnitude)
            .expect("an integer's digits spell an integer");
        return Integer::sum([&left, &negated])
            .map(Value::Integer)
            .ok_or_else(|| {
                fault(
                    name,
                    "the calibrated floor holds more digits than an integer takes",
                )
            });
    }
    let double = |value: &Value| -> Result<f64, Refusal> {
        let integer = match value {
            Value::Float(value) => return Ok(*value),
            Value::Bool(set) => return Ok(f64::from(u8::from(*set))),
            Value::Integer(integer) => integer,
            _ => {
                return Err(fault(
                    name,
                    "the calibration term holds a value that is no number",
                ));
            }
        };
        Some(Decimal::from_integer(integer).nearest())
            .filter(|value| value.is_finite())
            .ok_or_else(|| {
                fault(
                    name,
                    "an integer of the calibration term rounds past the largest double",
                )
            })
    };
    Ok(Value::Float(double(left)? - double(right)?))
}

/// `column_label` is the `label` of the receipt's column of `kind` where that label is truthy, written as
/// a text.
fn column_label(name: &Text, receipt: &Object, kind: &Value) -> Result<Option<Text>, Refusal> {
    let columns = table_of(name, receipt, "the receipt", "columns")?;
    let absent = "the receipt holds no column of the evidence kind";
    let Some(column) = lookup(name, columns, kind, absent)? else {
        return Err(fault(name, absent));
    };
    let label = required(name, column, "the receipt's column", "label")?;
    Ok(truthy(label).then(|| str_of(label)))
}

#[cfg(test)]
#[path = "admit_tests.rs"]
mod tests;
