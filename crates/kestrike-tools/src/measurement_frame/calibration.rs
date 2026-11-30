use std::collections::BTreeSet;

use super::bound::{Control, index, object, ordered};
use super::numbers::term_drift;
use super::records::evidence_problem;
use crate::hit_gate::Refusal;
use crate::json::{Object, Value};
use crate::python::{equal, iterated, repr, same, str_of, truthy};
use crate::text::{Text, text};

/// The calibration section's reason for a null `reservation`.
pub const RESERVATION: &str =
    "the policy declares no foreground reservation, so the worker slots are measured under none";

const PHASES: [&str; 2] = ["start", "end"];

fn fault(sentence: Text) -> Refusal {
    Refusal::fault(sentence)
}

/// `key_of` returns the text of a string `value`, or `None` for a number, a boolean or null, which no
/// key of a decoded object equals; a fault for an array or an object.
fn key_of<'a>(value: &'a Value, of: &str) -> Result<Option<&'a Text>, Refusal> {
    match value {
        Value::String(name) => Ok(Some(name)),
        Value::Array(_) | Value::Object(_) => {
            Err(fault(text!("the ", of, " ", repr(value), " is unhashable")))
        }
        _ => Ok(None),
    }
}

/// `members_of` returns the values an iteration over `value` gives, in order and with repeats; a fault for
/// a `value` that does not iterate or a member that is an array or an object.
fn members_of(value: &Value, of: &str) -> Result<Vec<Value>, Refusal> {
    let items = iterated(value).ok_or_else(|| fault(text!("the ", of, " are not iterable")))?;
    for item in items.iter() {
        key_of(item, of)?;
    }
    Ok(items.into_owned())
}

fn subset(left: &[Value], right: &[Value]) -> bool {
    left.iter()
        .all(|item| right.iter().any(|other| same(item, other)))
}

/// The calibration section, an object of `terms` and `reasons`, and the calibration-drift control.
///
/// `calibrate` checks the evidence's `sha256` against `scored` when [`evidence_problem`] accepts the
/// phase's `evidence`, and takes `terms` in their input order. The control is unreached with the
/// section's reasons that stand ahead of [`RESERVATION`], or, where those are empty and `band` is null,
/// with the band's reason; `drifted` where a term's lower drift is above `band`; unreached where a term's
/// upper drift is above it; else `stable`. `scored` holds the scored positions' evidence digests, `hosts`
/// the admitted hosts by name and `block_hosts` the usable blocks' hosts.
pub fn calibrate(
    calibration: Option<&Value>,
    terms: &Value,
    band: &Value,
    reservation: &Value,
    scored: &BTreeSet<Text>,
    hosts: &Object,
    block_hosts: &BTreeSet<Text>,
) -> Result<(Object, Control), Refusal> {
    let Some(calibration) = calibration.filter(|value| !matches!(value, Value::Null)) else {
        let reasons = vec![Text::from("the campaign holds no calibration")];
        let mut section = Object::new();
        section.insert("terms", Value::Object(Object::new()));
        section.insert("reasons", texts(&reasons));
        return Ok((section, (None, reasons)));
    };
    let start = index(calibration, "calibration", "start")?;
    let end = index(calibration, "calibration", "end")?;
    let mut reasons = Vec::new();
    for (name, phase) in PHASES.into_iter().zip([start, end]) {
        let evidence = index(phase, "calibration phase", "evidence")?;
        let what = text!("calibration ", name, " evidence");
        match evidence_problem(evidence, &what)? {
            Err(problem) => reasons.push(problem),
            Ok(_) => {
                let digest = index(evidence, "calibration evidence", "sha256")?;
                if key_of(digest, "evidence digest")?.is_some_and(|digest| scored.contains(digest))
                {
                    reasons.push(text!(
                        "the calibration's ",
                        name,
                        " evidence is a scored position's, so it is not measured apart from scored elapsed time"
                    ));
                }
            }
        }
        let named = index(phase, "calibration phase", "host")?;
        let host = key_of(named, "calibration host")?.and_then(|name| hosts.get_text(name));
        let admitted = match host {
            Some(host) if truthy(host) => truthy(index(host, "admitted host", "admitted")?),
            _ => false,
        };
        if !admitted {
            reasons.push(text!(
                "the calibration's ",
                name,
                " host ",
                str_of(named),
                " is no admitted host"
            ));
        } else if let Some(host) = host
            && equal(
                index(host, "admitted host", "clock")?,
                &Value::String(Text::from("untrusted")),
            )
        {
            reasons.push(text!(
                "the calibration's ",
                name,
                " host ",
                str_of(named),
                " has an untrusted clock, so its rates are not measured"
            ));
        }
    }
    let host = |phase| index(phase, "calibration phase", "host");
    if !equal(host(start)?, host(end)?) {
        reasons.push(Text::from(
            "the calibration's start and end ran on different hosts, so their drift compares nothing",
        ));
    }
    let digest = |phase| {
        index(
            index(phase, "calibration phase", "evidence")?,
            "calibration evidence",
            "sha256",
        )
    };
    if equal(digest(start)?, digest(end)?) {
        reasons.push(Text::from(
            "the calibration's start and end name one evidence file, so they are one measurement",
        ));
    }
    let volumes = |phase| {
        members_of(
            index(phase, "calibration phase", "volumes")?,
            "calibration volumes",
        )
    };
    let (first, last) = (volumes(start)?, volumes(end)?);
    if !(subset(&first, &last) && subset(&last, &first)) {
        reasons.push(Text::from(
            "the calibration's start and end measured different volumes, so their drift compares nothing",
        ));
    }
    if block_hosts.is_empty() {
        reasons.push(Text::from(
            "the campaign holds no usable block, so the calibration's drift describes no scored host",
        ));
    } else if !key_of(host(start)?, "calibration host")?
        .is_some_and(|name| block_hosts.contains(name))
    {
        reasons.push(text!(
            "the calibration host ",
            str_of(host(start)?),
            " ran no usable block, so its drift describes no scored host"
        ));
    }
    let mut out = Object::new();
    let names = iterated(terms)
        .ok_or_else(|| fault(Text::from("the frame's calibration terms are not iterable")))?;
    for name in names.iter() {
        let mut pair = [None, None];
        for (slot, phase) in pair.iter_mut().zip([start, end]) {
            let values = object(
                index(phase, "calibration phase", "values")?,
                "calibration values",
            )?;
            *slot = key_of(name, "calibration term")?.and_then(|name| values.get_text(name));
        }
        match term_drift(&str_of(name), pair) {
            Err(problem) => reasons.push(problem),
            Ok(entry) => out.insert(str_of(name), Value::Object(entry)),
        }
    }
    let mut listed = reasons.clone();
    if matches!(reservation, Value::Null) {
        listed.push(Text::from(RESERVATION));
    }
    let control = drift(&out, band, reasons)?;
    let mut section = Object::new();
    section.insert("terms", Value::Object(out));
    section.insert("reasons", texts(&listed));
    Ok((section, control))
}

fn drift(terms: &Object, band: &Value, reasons: Vec<Text>) -> Result<Control, Refusal> {
    if !reasons.is_empty() {
        return Ok((None, reasons));
    }
    if matches!(band, Value::Null) {
        let reasons = vec![Text::from("the statistics version declares no drift band")];
        return Ok((None, reasons));
    }
    let side = |entry: &Value, at: usize| -> Result<Value, Refusal> {
        match index(entry, "calibration term", "range")? {
            Value::Array(range) if range.len() == 2 => Ok(range[at].clone()),
            _ => Err(fault(Text::from("the calibration term's range is no pair"))),
        }
    };
    for (_, entry) in terms.iter() {
        if ordered(band, &side(entry, 0)?)? {
            return Ok((Some("drifted"), Vec::new()));
        }
    }
    let mut spanned = Vec::new();
    for (name, entry) in terms.iter() {
        if ordered(band, &side(entry, 1)?)? {
            spanned.push(Value::String(name.clone()));
        }
    }
    if spanned.is_empty() {
        return Ok((Some("stable"), Vec::new()));
    }
    Ok((
        None,
        vec![text!(
            "the uncertainty of calibration terms ",
            repr(&Value::Array(spanned)),
            " spans the drift band"
        )],
    ))
}

fn texts(items: &[Text]) -> Value {
    Value::Array(items.iter().cloned().map(Value::String).collect())
}

#[cfg(test)]
#[path = "calibration_tests.rs"]
mod tests;
