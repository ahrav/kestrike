//! [`judge_cell`] turns one campaign cell into its receipt entry. A read that cannot take the value it
//! needs (a member of a value that is no object or lacks that member, a membership in a number, a
//! boolean or null, an array or an object used as a key) gives a [`Refusal::fault`] whose sentence
//! names the value read. Membership tests and key lookups use the value's actual type, so a text or a
//! list in place of an object can give a reason in place of a fault.

use super::values::VALUES;
use super::vocabulary::{CLASSES, COLUMNS, EVIDENCE, HEADER, READERS, string};
use crate::hit_gate::Refusal;
use crate::json::{Object, Value};
use crate::python::{equal, iterated, len, repr, str_of, truthy, type_name};
use crate::text::{Text, text};

/// The pair the `summarize_samples` argument of [`judge_cell`] returns: `None` or an object mapping
/// each field to a `[summary, reasons]` array, and the reasons of the samples read.
pub type Summarized = (Option<Object>, Vec<Text>);

/// `platform_problem` checks `row` against `platforms`, the manifest's object of platform rows. It
/// returns `None` for a null `row` and for a named row whose `supported` is `true`, the hardware label
/// of [`COLUMNS`] for a named row with any other `supported` or none, and `platform row <repr(row)> is
/// not in the manifest` for a non-null, non-string `row` or a string that `platforms` does not hold.
/// Writing `row` into that sentence makes one call per level of its nesting.
///
/// # Errors
///
/// A [`Refusal::fault`] for a string `row` where `platforms` is a number, a boolean or null, and for a
/// string `row` that `platforms` holds unless `platforms` is an object whose member under `row` is an
/// object.
pub fn platform_problem(row: &Value, platforms: &Value) -> Result<Option<Text>, Refusal> {
    if matches!(row, Value::Null) {
        return Ok(None);
    }
    let held = match row {
        Value::String(name) => {
            contains(platforms, name, "the manifest's platforms")?.then_some(name)
        }
        _ => None,
    };
    let Some(name) = held else {
        return Ok(Some(text!(
            "platform row ",
            repr(row),
            " is not in the manifest"
        )));
    };
    let platform = match platforms {
        Value::Object(rows) => rows.get_text(name),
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

/// `label` is the label [`COLUMNS`] gives `kind`; every caller passes `hardware` or `store`.
pub(super) fn label(kind: &str) -> &'static str {
    COLUMNS
        .iter()
        .find(|(name, _)| *name == kind)
        .map_or_else(|| unreachable!("COLUMNS labels {kind}"), |(_, label)| label)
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

/// `what` names `value` in the fault for a non-object `value`.
pub(super) fn object<'a>(value: &'a Value, what: &str) -> Result<&'a Object, Refusal> {
    match value {
        Value::Object(object) => Ok(object),
        other => Err(Refusal::fault(text!(
            what,
            " is of type ",
            type_name(other),
            ", not an object"
        ))),
    }
}

/// `what` names `value` in the fault for a non-object `value` or a missing `key`.
pub(super) fn member<'a>(value: &'a Value, key: &str, what: &str) -> Result<&'a Value, Refusal> {
    member_of(object(value, what)?, key, what)
}

fn member_of<'a>(object: &'a Object, key: &str, what: &str) -> Result<&'a Value, Refusal> {
    object
        .get(key)
        .ok_or_else(|| Refusal::fault(text!(what, " lacks the member ", key)))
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

/// `contains` returns `true` when `item` is a text among the members of an array `container`, a key
/// of an object, or a substring of a text. A number, a boolean or null as `container` gives a fault.
pub(super) fn contains(container: &Value, item: &Text, what: &str) -> Result<bool, Refusal> {
    match container {
        Value::Array(members) => Ok(members
            .iter()
            .any(|member| matches!(member, Value::String(member) if member == item))),
        Value::Object(object) => Ok(object.get_text(item).is_some()),
        Value::String(whole) => Ok(whole.contains(item)),
        _ => Err(Refusal::fault(text!(
            what,
            " is of type ",
            type_name(container),
            ", which cannot hold a value of type str"
        ))),
    }
}

/// `admits_kind` tells whether `term`, a field or a stage of a frame, admits evidence of `kind`:
/// whether [`contains`] finds `kind` in the term's `evidence`. [`judge_cell`] asks it for a cell,
/// the columns for a row and [`cited`](super::cited) for a target's entry and for the evidence
/// word of the target's key. `what` names the term and then its `evidence` in the faults, so each
/// caller keeps its own words.
///
/// # Errors
///
/// A [`Refusal::fault`] under `what[0]` where `term` is no object or holds no `evidence`, and the
/// fault of [`contains`] under `what[1]` where that `evidence` is a number, a boolean or null.
pub(super) fn admits_kind(term: &Value, kind: &Text, what: [&str; 2]) -> Result<bool, Refusal> {
    contains(member(term, "evidence", what[0])?, kind, what[1])
}

/// The sentence for evidence of `kind` under `field`, whose term does not admit that kind.
/// [`judge_cell`] gives it as the reason of a cell whose own kind its field does not admit; the
/// entry it returns for that cell holds no kind. [`cited`](super::cited) gives it as a citation
/// problem, for a campaign above the last targetless version, where the cited entry itself holds
/// such a kind or the cited key holds such an evidence word.
pub(super) fn unadmitted(field: &Text, kind: &Text) -> Text {
    text!(
        "field ",
        field,
        " admits no ",
        kind,
        " evidence; a column credits only its own kind"
    )
}

const CELL: &str = "the cell";

const UNNAMED: &str = "the cell names no frame field, class or evidence kind";

const UNBOUND: [&str; 2] = [
    "no hit-gate run binds a recovery class, so the cell's class is the campaign's statement",
    "the hit gate's run identity records no platform row or CPU identity, so the cell's are the \
     campaign's statement",
];

/// `judge_cell` returns one cell's receipt entry, whose `verdict` is `inconclusive` and whose
/// `reasons` explain that verdict.
///
/// `term` is the frame's field or stage that the cell's `field` names, or null. `host` is the cell's
/// host in the admitted hosts object, an object of `instance`, `cpu_family`, `clock`, `reasons` and
/// `admitted`, or null. `header` is the campaign's header and holds each key of [`HEADER`] of the
/// cell's evidence kind, including keys the cell's `header` overrides. `envelope` is the frame's
/// envelope, `offered` the qualification's offered rate or null, `platforms` the manifest's object of
/// platform rows, and `bound` maps a samples digest to its bound run, an object of `run`, `workload`,
/// `phase` and `client`.
///
/// The entry holds `verdict` and `reasons` alone where `term` is null, the cell's class or evidence
/// kind is unknown, or the term admits no evidence of that kind. Otherwise it holds `evidence`,
/// `header`, `degraded` and `verdict`, then `run` where the cell's field has a reader and a run binds
/// the cell's samples, then `summary` where `summarize_samples` gave summaries, then `reasons`.
/// Copying a header value into the entry and writing a value into a reason make one call per level
/// of the value's nesting.
///
/// `summarize_samples` runs at most once, with the cell's `samples` and the bound run's `workload`,
/// where the cell's field has a reader, a run binds its samples, the run's `phase` is the cell's
/// `stratum` and the run's `client` is the host's `instance`. The reasons of the pair under the cell's
/// field precede the sample reasons from `summarize_samples`, which join the entry whether or not it
/// gave summaries.
///
/// # Errors
///
/// A [`Refusal::fault`] where a member the judgment reads is absent or of a type that cannot give it:
/// of the cell, the term, the host, the campaign's or the cell's header, the envelope, the manifest's
/// platforms, the cell's samples, the bound run, or the summaries and the pair under the cell's field.
/// `judge_cell` returns a refusal from `summarize_samples` unchanged.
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
    if matches!(term, Value::Null) {
        return Ok(unjudged(string(UNNAMED)));
    }
    let fields = object(cell, CELL)?;
    if !is_class(member_of(fields, "class", CELL)?)? {
        return Ok(unjudged(string(UNNAMED)));
    }
    let evidence = member_of(fields, "evidence", CELL)?;
    let Some(kind) = EVIDENCE
        .into_iter()
        .find(|kind| matches!(evidence, Value::String(named) if *named == *kind))
    else {
        return Ok(unjudged(string(UNNAMED)));
    };
    let kind_text = Text::from(kind);
    if !admits_kind(term, &kind_text, ["the term", "the term's evidence"])? {
        let field = str_of(member_of(fields, "field", CELL)?);
        return Ok(unjudged(Value::String(unadmitted(&field, &kind_text))));
    }
    let present = truthy(host);
    let mut reasons = Vec::new();
    if !present {
        reasons.push(text!(
            "the cell names an undeclared host ",
            repr(member_of(fields, "host", CELL)?)
        ));
    }
    if present && !truthy(member(host, "admitted", "the host")?) {
        reasons.push(text!("host ", host_name(fields)?, " is not admitted"));
    }
    let degraded = present && equal(member(host, "clock", "the host")?, &string("untrusted"));
    if degraded {
        reasons.push(text!(
            "host ",
            host_name(fields)?,
            "'s clock is untrusted, so its cells read degraded"
        ));
    }
    let applicable = effective(fields, header, kind)?;
    for (key, value) in &applicable {
        if let Some(reason) = header_reason(key, value, kind, fields, host, envelope, offered)? {
            reasons.push(reason);
        }
    }
    let row = applicable
        .iter()
        .find(|(key, _)| *key == "platform_row")
        .map_or(&Value::Null, |(_, row)| row);
    let platform = platform_problem(row, platforms)?;
    let mut effective = Object::new();
    for (key, value) in applicable {
        effective.insert(key, value);
    }
    let mut entry = Object::new();
    entry.insert("evidence", string(kind));
    entry.insert("header", Value::Object(effective));
    entry.insert("degraded", Value::Bool(degraded));
    entry.insert("verdict", string("inconclusive"));
    reasons.extend(platform);
    let reasons: Vec<Value> = reasons.into_iter().map(Value::String).collect();
    bound_entry(fields, host, bound, entry, reasons, summarize_samples)
}

fn host_name(fields: &Object) -> Result<Text, Refusal> {
    member_of(fields, "host", CELL).map(str_of)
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

/// `effective` returns every pair of the effective header, in the order of [`keys_of`], before its
/// caller judges one, so a campaign header that lacks a key faults where the cell's own header holds
/// that key too.
fn effective(
    fields: &Object,
    header: &Value,
    kind: &str,
) -> Result<Vec<(&'static str, Value)>, Refusal> {
    let own = fields
        .get("header")
        .map(|own| object(own, "the cell's header"))
        .transpose()?;
    keys_of(kind)
        .map(|key| {
            let campaign = member(header, key, "the campaign's header")?;
            let value = own.and_then(|own| own.get(key)).unwrap_or(campaign);
            Ok((key, value.clone()))
        })
        .collect()
}

fn header_reason(
    key: &str,
    value: &Value,
    kind: &str,
    fields: &Object,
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
        .unwrap_or_else(|| unreachable!("VALUES tests each key of HEADER, and {key} is one"));
    if !test(value) {
        return Ok(Some(text!(
            "header ",
            key,
            " ",
            repr(value),
            " is off its type"
        )));
    }
    let envelope = object(envelope, "the envelope")?;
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
                host_name(fields)?,
                "'s ",
                str_of(family)
            )));
        }
    }
    Ok(None)
}

fn bound_entry(
    fields: &Object,
    host: &Value,
    bound: &Object,
    mut entry: Object,
    mut reasons: Vec<Value>,
    summarize_samples: impl FnOnce(&Value, &Value) -> Result<Summarized, Refusal>,
) -> Result<Object, Refusal> {
    let field = member_of(fields, "field", CELL)?;
    let reader = READERS
        .into_iter()
        .find(|reader| matches!(field, Value::String(name) if *name == *reader));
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
            host_name(fields)?,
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
        let (summary, more) = pair(summaries, reader)?;
        entry.insert("summary", summary);
        reasons.extend(more);
    }
    reasons.extend(faults.into_iter().map(Value::String));
    Ok(with_reasons(entry, reasons))
}

/// `pair` takes the pair under `field` out of `summaries` and returns its first member and the
/// members of its second. `pair` checks the length of two before it lists the members of a text or an
/// object.
fn pair(mut summaries: Object, field: &str) -> Result<(Value, Vec<Value>), Refusal> {
    let what = text!("the summary of field ", field);
    let pair = summaries
        .remove(field)
        .ok_or_else(|| Refusal::fault(text!("the summaries hold no field ", field)))?;
    let count = len(&pair).ok_or_else(|| {
        Refusal::fault(text!(
            &what,
            " is of type ",
            type_name(&pair),
            ", not a pair"
        ))
    })?;
    if count != 2 {
        return Err(Refusal::fault(text!(
            &what,
            " holds ",
            count,
            " members, not 2"
        )));
    }
    let [summary, more] = <[Value; 2]>::try_from(owned_members(pair))
        .unwrap_or_else(|_| unreachable!("a value of length 2 iterates to two members"));
    let more = match more {
        Value::Array(reasons) => reasons,
        other => iterated(&other)
            .ok_or_else(|| {
                Refusal::fault(text!(
                    &what,
                    " holds reasons of type ",
                    type_name(&other),
                    ", not a list"
                ))
            })?
            .into_owned(),
    };
    Ok((summary, more))
}

/// `owned_members` returns the members Python iterates over in `value`, which has a length; an
/// array's members move out of it.
fn owned_members(value: Value) -> Vec<Value> {
    match value {
        Value::Array(members) => members,
        other => iterated(&other)
            .unwrap_or_else(|| unreachable!("a value with a length iterates"))
            .into_owned(),
    }
}

#[cfg(test)]
#[path = "cell_tests.rs"]
pub(super) mod tests;
