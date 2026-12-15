use std::ops::Range;

use super::{PINS, SUBJECT, need, pin_digests};
use crate::hit_gate::Refusal;
use crate::json::{self, Value};
use crate::python;
use crate::recovery_packages;
use crate::text::{Text, text};

/// `Pinned` pairs the rewritten record text with the changed `(key, digest)` pairs in [`PINS`] order.
type Pinned = (String, Vec<(&'static str, String)>);

/// `pinned` gives the text of the readiness record `data` with each pin at the value [`pin_digests`]
/// gives for it over `files`, and the pins that changed with their digests in the order of [`PINS`]. A
/// null pin gives null and stays as it is. Only the text of a changed pin's value is replaced, so every
/// other byte of the record stands as it was; where no pin changes, the text is `data` and the list is
/// empty.
///
/// # Errors
///
/// `pinned` passes on a refusal of [`recovery_packages::parse`] and of [`pin_digests`], and refuses a record
/// that contains a non-ASCII byte or a result that parses differently from `data` with its pins set to
/// their digests. A `files` without a key of [`PINS`], or with one twice, is a fault.
pub fn pinned(data: &[u8], files: &[(&'static str, Option<Vec<u8>>)]) -> Result<Pinned, Refusal> {
    let subject = Text::from(SUBJECT);
    let record = recovery_packages::parse(data, &subject)?;
    let null = Value::Null;
    let pins = member(&record, "pins").unwrap_or(&null);
    let digests = pin_digests(pins, files, &PINS).collect::<Result<Vec<_>, _>>()?;
    need(
        data.is_ascii(),
        || {
            text!(
                "the record holds a byte outside ASCII, which `pin` would write in the locale's encoding"
            )
        },
        SUBJECT,
    )?;
    let text = std::str::from_utf8(data)
        .map_err(|_| Refusal::fault(text!("an ASCII record reads as no UTF-8")))?;
    let spans = pin_spans(text)?;
    let changed = changed_pins(pins, &digests)?;
    let text = rewritten(text, &spans, &changed, record, &digests)?;
    Ok((text, changed))
}

fn changed_pins(
    pins: &Value,
    digests: &[(&'static str, Option<String>)],
) -> Result<Vec<(&'static str, String)>, Refusal> {
    let mut changed = Vec::new();
    for (key, digest) in digests {
        let Some(pin) = member(pins, key) else {
            return Err(Refusal::fault(text!("the pins hold no member ", *key)));
        };
        if let Some(digest) = digest
            && !python::equal(&Value::String(Text::from(digest.as_str())), pin)
        {
            changed.push((*key, digest.clone()));
        }
    }
    Ok(changed)
}

fn member<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    match value {
        Value::Object(object) => object.get(key),
        _ => None,
    }
}

fn pin_spans(text: &str) -> Result<Vec<(Text, Range<usize>)>, Refusal> {
    let Some(at) = text.find('{') else {
        return Err(Refusal::fault(text!("the record's text holds no {")));
    };
    let members = json::member_spans(text, at).map_err(walked)?;
    let mut named = members.into_iter().filter(|(key, _)| *key == "pins");
    let (Some((_, span)), None) = (named.next(), named.next()) else {
        return Err(Refusal::fault(text!(
            "the record's text holds other than one top-level member pins"
        )));
    };
    json::member_spans(text, span.start).map_err(walked)
}

fn walked(error: json::Error) -> Refusal {
    Refusal::fault(text!(
        "the walk of the record's pins stops: ",
        error.to_string()
    ))
}

fn rewritten(
    text: &str,
    spans: &[(Text, Range<usize>)],
    changed: &[(&'static str, String)],
    record: Value,
    digests: &[(&'static str, Option<String>)],
) -> Result<String, Refusal> {
    let mut order = Vec::with_capacity(changed.len());
    for (key, digest) in changed {
        let Some((_, span)) = spans.iter().rev().find(|(name, _)| *name == *key) else {
            return Err(Refusal::fault(text!(
                "the record's text holds no span of pin ",
                *key
            )));
        };
        order.push((span.clone(), digest));
    }
    // A replacement shifts only the bytes behind its span, so writing the spans from the last to the first
    // leaves each earlier span naming its own value; spans of one start and end keep the order of PINS.
    order.sort_by_key(|(span, _)| std::cmp::Reverse((span.start, span.end)));
    let mut bytes = text.as_bytes().to_vec();
    for (span, digest) in order {
        let start = span.start.min(bytes.len());
        let end = span.end.min(bytes.len());
        let value = json::line(&Value::String(Text::from(digest.as_str())));
        bytes = [&bytes[..start], value.as_bytes(), &bytes[end..]].concat();
    }
    let text = String::from_utf8(bytes)
        .map_err(|_| Refusal::fault(text!("the rewritten record reads as no UTF-8")))?;
    let parsed = recovery_packages::parse(text.as_bytes(), &Text::from(SUBJECT))?;
    let mut expected = record;
    let Value::Object(object) = &mut expected else {
        return Err(Refusal::fault(text!("the readiness record is no object")));
    };
    let mut pins = json::Object::new();
    for (key, digest) in digests {
        let value = digest
            .clone()
            .map_or(Value::Null, |digest| Value::String(Text::from(digest)));
        pins.insert(*key, value);
    }
    object.insert("pins", Value::Object(pins));
    need(
        python::equal(&parsed, &expected),
        || text!("`pin` would change the record outside its pins' values"),
        SUBJECT,
    )?;
    Ok(text)
}

#[cfg(test)]
#[path = "pin_tests.rs"]
mod tests;
