//! A value outside the shapes a function states gives a [`Refusal::fault`] whose sentence names the
//! value read.

use super::values::VALUES;
use super::vocabulary::{CLASSES, COLUMNS, EVIDENCE, HEADER, READERS};
use crate::hit_gate::Refusal;
use crate::json::{Object, Value};
use crate::python::{equal, iterated, repr, same, str_of, truthy, type_name};
use crate::text::{Text, text};

/// The pair the `summarize_samples` argument of [`judge_cell`] returns: `None` or an object mapping
/// each field to a `[summary, reasons]` array, and the reasons of the samples read.
pub type Summarized = (Option<Object>, Vec<Text>);

/// `platform_problem` checks `row` against `platforms`, the manifest's object of platform rows. It
/// returns `None` for a null `row` and for a named row whose `supported` is `true`, the hardware label
/// of [`COLUMNS`] for a named row with any other `supported` or none, and `platform row <repr(row)> is
/// not in the manifest` for a non-null, non-string `row` or a string that `platforms` does not hold.
/// A string `row` that `platforms` holds gives a fault unless `platforms` is an object whose member
/// under `row` is an object, and a string `row` gives a fault where `platforms` is a number, a
/// boolean or null.
pub fn platform_problem(row: &Value, platforms: &Value) -> Result<Option<Text>, Refusal> {
    if matches!(row, Value::Null) {
        return Ok(None);
    }
    if !matches!(row, Value::String(_)) || !contains(platforms, row, "the manifest's platforms")? {
        return Ok(Some(text!(
            "platform row ",
            repr(row),
            " is not in the manifest"
        )));
    }
    let platform = match (platforms, row) {
        (Value::Object(rows), Value::String(name)) => rows.get_text(name),
        _ => None,
    };
    let Some(Value::Object(platform)) = platform else {
        return Err(Refusal::fault(text!(
            "the manifest's platforms hold no object under platform row ",
            repr(row)
        )));
    };
    let supported = matches!(platform.get("supported"), Some(Value::Bool(true)));
    Ok((!supported).then(|| Text::from(label("hardware"))))
}

pub(super) fn label(kind: &str) -> &'static str {
    COLUMNS
        .iter()
        .find(|(name, _)| *name == kind)
        .map_or("", |(_, label)| label)
}

/// The keys of [`HEADER`] whose kinds hold `kind`, in the order of [`HEADER`].
pub(super) fn keys_of(kind: &str) -> impl Iterator<Item = &'static str> + '_ {
    let Value::Object(keys) = &*HEADER else {
        unreachable!("HEADER is built as an object of arrays");
    };
    keys.iter()
        .filter(move |(_, kinds)| {
            matches!(kinds, Value::Array(kinds) if kinds.iter().any(|named| {
                matches!(named, Value::String(named) if *named == kind)
            }))
        })
        .filter_map(|(key, _)| key.to_str())
}

/// `what` names `value` in the fault for a non-object `value` or a missing `key`.
pub(super) fn member<'a>(value: &'a Value, key: &str, what: &str) -> Result<&'a Value, Refusal> {
    let Value::Object(object) = value else {
        return Err(not_object(what, value));
    };
    member_of(object, key, what)
}

fn member_of<'a>(object: &'a Object, key: &str, what: &str) -> Result<&'a Value, Refusal> {
    object
        .get(key)
        .ok_or_else(|| Refusal::fault(text!(what, " lacks the member ", key)))
}

pub(super) fn not_object(what: &str, value: &Value) -> Refusal {
    Refusal::fault(text!(
        what,
        " is of type ",
        type_name(value),
        ", not an object"
    ))
}

/// `key_of` returns the text of a string `value`, and `None` for a number, a boolean or null, so a
/// lookup among texts finds nothing for them. An array or an object gives a fault.
pub(super) fn key_of<'a>(value: &'a Value, what: &str) -> Result<Option<&'a Text>, Refusal> {
    match value {
        Value::String(key) => Ok(Some(key)),
        Value::Array(_) | Value::Object(_) => Err(Refusal::fault(text!(
            what,
            " is of type ",
            type_name(value),
            ", which names no key"
        ))),
        _ => Ok(None),
    }
}

/// `contains` is the membership `item in container`: an equal member of an array, a key of an object,
/// or a substring of a text. A number, a boolean or null as `container`, an array or an object as the
/// key of an object, and a non-text `item` in a text give a fault.
pub(super) fn contains(container: &Value, item: &Value, what: &str) -> Result<bool, Refusal> {
    match (container, item) {
        (Value::Array(members), _) => Ok(members.iter().any(|member| same(member, item))),
        (Value::Object(_), Value::Array(_) | Value::Object(_)) => Err(Refusal::fault(text!(
            what,
            " cannot hold a key of type ",
            type_name(item)
        ))),
        (Value::Object(object), _) => {
            Ok(matches!(item, Value::String(key) if object.get_text(key).is_some()))
        }
        (Value::String(whole), Value::String(part)) => Ok(whole.contains(part)),
        _ => Err(Refusal::fault(text!(
            what,
            " is of type ",
            type_name(container),
            ", which cannot hold a value of type ",
            type_name(item)
        ))),
    }
}

pub(super) fn string(word: &str) -> Value {
    Value::String(Text::from(word))
}

const CELL: &str = "the cell";

const UNBOUND: [&str; 2] = [
    "no hit-gate run binds a recovery class, so the cell's class is the campaign's statement",
    "the hit gate's run identity records no platform row or CPU identity, so the cell's are the \
     campaign's statement",
];

/// `judge_cell` returns one cell's receipt entry, whose `verdict` is `inconclusive` and whose last
/// member is `reasons`. `term`, `host` and `offered` are null where the caller has none, and `bound`
/// maps a samples digest to its bound run.
#[allow(clippy::too_many_arguments)]
pub fn judge_cell(
    cell: &Value,
    term: &Value,
    host: &Value,
    header: &Value,
    envelope: &Value,
    offered: &Value,
    platforms: &Value,
    bound: &Object,
    summarize_samples: impl FnOnce(&Value, &Value) -> Result<Summarized, Refusal>,
) -> Result<Object, Refusal> {
    let fields = match (term, cell) {
        (Value::Null, _) => None,
        (_, Value::Object(fields)) => Some(fields),
        (_, other) => return Err(not_object(CELL, other)),
    };
    let kind = match fields {
        Some(fields) if is_class(member_of(fields, "class", CELL)?)? => {
            let evidence = member_of(fields, "evidence", CELL)?;
            EVIDENCE
                .into_iter()
                .find(|kind| matches!(evidence, Value::String(named) if *named == *kind))
        }
        _ => None,
    };
    let (Some(fields), Some(kind)) = (fields, kind) else {
        return Ok(unjudged(string(
            "the cell names no frame field, class or evidence kind",
        )));
    };
    if !contains(
        member(term, "evidence", "the term")?,
        &string(kind),
        "the term's evidence",
    )? {
        let field = str_of(member_of(fields, "field", CELL)?);
        return Ok(unjudged(Value::String(text!(
            "field ",
            field,
            " admits no ",
            kind,
            " evidence; a column credits only its own kind"
        ))));
    }
    let named = || member_of(fields, "host", CELL).map(str_of);
    let present = truthy(host);
    let mut reasons = Vec::new();
    if !present {
        reasons.push(text!(
            "the cell names an undeclared host ",
            repr(member_of(fields, "host", CELL)?)
        ));
    }
    if present && !truthy(member(host, "admitted", "the host")?) {
        reasons.push(text!("host ", named()?, " is not admitted"));
    }
    let degraded = present && equal(member(host, "clock", "the host")?, &string("untrusted"));
    if degraded {
        reasons.push(text!(
            "host ",
            named()?,
            "'s clock is untrusted, so its cells read degraded"
        ));
    }
    let applicable = effective(fields, header, kind)?;
    for key in keys_of(kind) {
        let value = applicable.get(key).unwrap_or(&Value::Null);
        if let Some(reason) = header_reason(key, value, kind, named, host, envelope, offered)? {
            reasons.push(reason);
        }
    }
    let platform = platform_problem(
        applicable.get("platform_row").unwrap_or(&Value::Null),
        platforms,
    )?;
    let mut entry = Object::new();
    entry.insert("evidence", string(kind));
    entry.insert("header", Value::Object(applicable));
    entry.insert("degraded", Value::Bool(degraded));
    entry.insert("verdict", string("inconclusive"));
    reasons.extend(platform);
    let reasons: Vec<Value> = reasons.into_iter().map(Value::String).collect();
    bound_entry(
        fields,
        named,
        host,
        bound,
        entry,
        reasons,
        summarize_samples,
    )
}

fn is_class(class: &Value) -> Result<bool, Refusal> {
    Ok(key_of(class, "the cell's class")?
        .is_some_and(|class| CLASSES.iter().any(|(name, _)| *class == *name)))
}

fn unjudged(reason: Value) -> Object {
    let mut entry = Object::new();
    entry.insert("verdict", string("inconclusive"));
    with_reasons(entry, vec![reason])
}

fn with_reasons(mut entry: Object, reasons: Vec<Value>) -> Object {
    entry.insert("reasons", Value::Array(reasons));
    entry
}

const RUN: &str = "the bound run";

fn effective(fields: &Object, header: &Value, kind: &str) -> Result<Object, Refusal> {
    let own = match fields.get("header") {
        None => None,
        Some(Value::Object(own)) => Some(own),
        Some(other) => return Err(not_object("the cell's header", other)),
    };
    let mut applicable = Object::new();
    for key in keys_of(kind) {
        let campaign = member(header, key, "the campaign's header")?;
        let value = own.and_then(|own| own.get(key)).unwrap_or(campaign);
        applicable.insert(key, value.clone());
    }
    Ok(applicable)
}

fn header_reason(
    key: &str,
    value: &Value,
    kind: &str,
    named: impl Fn() -> Result<Text, Refusal>,
    host: &Value,
    envelope: &Value,
    offered: &Value,
) -> Result<Option<Text>, Refusal> {
    if matches!(value, Value::Null) {
        return Ok(Some(text!(
            "header ",
            key,
            " is undeclared for ",
            kind,
            " evidence"
        )));
    }
    let test = VALUES
        .get(key)
        .ok_or_else(|| Refusal::fault(text!("header ", key, " has no value test")))?;
    if !test(value) {
        return Ok(Some(text!(
            "header ",
            key,
            " ",
            repr(value),
            " is off its type"
        )));
    }
    let Value::Object(envelope) = envelope else {
        return Err(not_object("the envelope", envelope));
    };
    if let Some(declared) = envelope.get(key)
        && !matches!(declared, Value::Null)
        && !equal(value, declared)
    {
        return Ok(Some(text!(
            "header ",
            key,
            " is not the envelope's ",
            str_of(declared)
        )));
    }
    if key == "rate" && !matches!(offered, Value::Null) && !equal(value, offered) {
        return Ok(Some(text!(
            "header rate ",
            str_of(value),
            " is not the qualification's offered rate ",
            str_of(offered)
        )));
    }
    if key == "cpu_family" && truthy(host) {
        let family = member(host, "cpu_family", "the host")?;
        if !equal(value, family) {
            return Ok(Some(text!(
                "header cpu_family ",
                str_of(value),
                " is not host ",
                named()?,
                "'s ",
                str_of(family)
            )));
        }
    }
    Ok(None)
}

fn bound_entry(
    fields: &Object,
    named: impl Fn() -> Result<Text, Refusal>,
    host: &Value,
    bound: &Object,
    mut entry: Object,
    mut reasons: Vec<Value>,
    summarize_samples: impl FnOnce(&Value, &Value) -> Result<Summarized, Refusal>,
) -> Result<Object, Refusal> {
    let field = member_of(fields, "field", CELL)?;
    let reader = match field {
        Value::String(name) if READERS.iter().any(|reader| *name == *reader) => Some(name),
        _ => None,
    };
    let Some(reader) = reader else {
        reasons.push(Value::String(text!(
            "no judge on this revision reads ",
            str_of(field),
            " evidence"
        )));
        return Ok(with_reasons(entry, reasons));
    };
    let samples = fields.get("samples").unwrap_or(&Value::Null);
    let run = if truthy(samples) {
        let digest = member(samples, "sha256", "the cell's samples")?;
        key_of(digest, "the samples' sha256")?
            .and_then(|digest| bound.get_text(digest))
            .filter(|run| !matches!(run, Value::Null))
    } else {
        None
    };
    let Some(run) = run else {
        reasons.push(string(
            "the hit gate admitted these samples for no non-null candidate-arm run of a decided cell",
        ));
        return Ok(with_reasons(entry, reasons));
    };
    let id = member(run, "run", RUN)?;
    let workload = member(run, "workload", RUN)?;
    let mut identity = Object::new();
    identity.insert("id", id.clone());
    identity.insert("workload", workload.clone());
    entry.insert("run", Value::Object(identity));
    let stratum = member_of(fields, "stratum", CELL)?;
    let phase = member(run, "phase", RUN)?;
    let mut mismatch = Vec::new();
    if !equal(stratum, phase) {
        mismatch.push(text!(
            "the cell's stratum ",
            str_of(stratum),
            " is not hit-gate run ",
            str_of(id),
            "'s phase ",
            str_of(phase)
        ));
    }
    let elsewhere = matches!(host, Value::Null)
        || !equal(
            member(host, "instance", "the host")?,
            member(run, "client", RUN)?,
        );
    if elsewhere {
        mismatch.push(text!(
            "host ",
            named()?,
            " is not hit-gate run ",
            str_of(id),
            "'s client instance ",
            str_of(member(run, "client", RUN)?)
        ));
    }
    if !mismatch.is_empty() {
        reasons.extend(mismatch.into_iter().map(Value::String));
        return Ok(with_reasons(entry, reasons));
    }
    let (summaries, faults) = summarize_samples(samples, workload)?;
    reasons.extend(UNBOUND.map(string));
    if let Some(summaries) = summaries {
        let (summary, more) = pair(&summaries, reader)?;
        entry.insert("summary", summary);
        reasons.extend(more);
    }
    reasons.extend(faults.into_iter().map(Value::String));
    Ok(with_reasons(entry, reasons))
}

fn pair(summaries: &Object, field: &Text) -> Result<(Value, Vec<Value>), Refusal> {
    let what = text!("the summary of field ", field);
    let pair = summaries
        .get_text(field)
        .ok_or_else(|| Refusal::fault(text!("the summaries hold no field ", field)))?;
    let members = iterated(pair).ok_or_else(|| {
        Refusal::fault(text!(
            &what,
            " is of type ",
            type_name(pair),
            ", not a pair"
        ))
    })?;
    let [summary, more] = &members[..] else {
        return Err(Refusal::fault(text!(
            &what,
            " holds ",
            members.len(),
            " members, not 2"
        )));
    };
    let more = iterated(more).ok_or_else(|| {
        Refusal::fault(text!(
            &what,
            " holds reasons of type ",
            type_name(more),
            ", not a list"
        ))
    })?;
    Ok((summary.clone(), more.into_owned()))
}

#[cfg(test)]
#[path = "cell_tests.rs"]
pub(super) mod tests;
