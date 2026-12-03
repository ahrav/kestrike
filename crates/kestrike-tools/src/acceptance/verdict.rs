//! The readers extract one citation's verdict and reasons from a judge's output: a catalog record
//! from its lane's credit ([`lane_verdict`]), a package verdict from a package receipt
//! ([`package_verdict`]), and a comparison row or outcome from a comparison receipt
//! ([`comparison_read`]). Verdicts and reasons are [`Value`]s, since a comparison row and a label
//! may hold any decoded value.
//!
//! Each reader takes decoded values alone. A read of a member the rule requires that is absent, or
//! of a kind its rule cannot read, returns a refusal of kind
//! [`Kind::Fault`](crate::hit_gate::Kind::Fault). A reader writes a value into a reason through
//! [`str_of`], which recurses once for each level of the value's nesting, so the caller keeps each
//! value within [`json::MAX_DEPTH`](crate::json::MAX_DEPTH) levels, the JSON reader's limit.

use std::borrow::Cow;
use std::cmp::Ordering;

use crate::hit_gate::{Refusal, worst};
use crate::json::{Object, Value};
use crate::measurement_frame::NO_PATCH;
use crate::python::{equal, iterated, less, same, str_of, truthy};
use crate::text::{Text, text};

/// What a lane's judge returned under the job and module the inputs file names. `module` is `None`
/// where the inputs file names none, and an `entry` that is `null` stands for no entry.
#[derive(Clone, Debug, PartialEq)]
pub struct LaneEntry {
    pub job: Text,
    pub module: Option<Text>,
    pub entry: Value,
}

fn string(value: impl Into<Text>) -> Value {
    Value::String(value.into())
}

fn fault(what: &str, rule: &str, value: &Value) -> Refusal {
    Refusal::fault(text!("the ", what, " ", rule, ": ", str_of(value)))
}

fn object<'a>(value: &'a Value, what: &str) -> Result<&'a Object, Refusal> {
    match value {
        Value::Object(object) => Ok(object),
        other => Err(fault(what, "is no object", other)),
    }
}

fn member<'a>(object: &'a Object, key: &str, what: &str) -> Result<&'a Value, Refusal> {
    object
        .get(key)
        .ok_or_else(|| Refusal::fault(text!("the ", what, " holds no ", key)))
}

/// Whether `container` holds `id` as Python's `in` reads it: an object by key, an array by a member
/// that is the same text, a text by substring. A number, a boolean or `null` is a fault.
fn holds(container: &Value, id: &Text, what: &str) -> Result<bool, Refusal> {
    match container {
        Value::Object(object) => Ok(object.get_text(id).is_some()),
        Value::Array(items) => {
            let wanted = string(id.clone());
            Ok(items.iter().any(|item| same(item, &wanted)))
        }
        Value::String(holder) => Ok(holder.contains(id)),
        other => Err(fault(what, "cannot hold an id", other)),
    }
}

fn member_object<'a>(holder: &'a Object, key: &str, what: &str) -> Result<&'a Object, Refusal> {
    match member(holder, key, what)? {
        Value::Object(found) => Ok(found),
        other => Err(fault(
            &format!("{key} of the {what}"),
            "is no object",
            other,
        )),
    }
}

fn member_items<'a>(
    object: &'a Object,
    key: &str,
    what: &str,
) -> Result<Cow<'a, [Value]>, Refusal> {
    let value = member(object, key, what)?;
    iterated(value)
        .ok_or_else(|| fault(&format!("{key} of the {what}"), "cannot be iterated", value))
}

fn joined<'a>(items: impl IntoIterator<Item = &'a Value>, what: &str) -> Result<Text, Refusal> {
    let texts = items
        .into_iter()
        .map(|item| match item {
            Value::String(text) => Ok(text),
            other => Err(fault(what, "joins a value that is no text", other)),
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Text::join("; ", texts))
}

fn unhashable(value: &Value) -> bool {
    matches!(value, Value::Array(_) | Value::Object(_))
}

/// `first_of_each` keeps the first value in each `python::same` equivalence class, in input order.
/// An array or object in `values` triggers a fault whose message uses `what` and `rule`.
fn first_of_each<'a>(
    values: impl IntoIterator<Item = &'a Value>,
    what: &str,
    rule: &str,
) -> Result<Vec<Value>, Refusal> {
    let mut distinct: Vec<Value> = Vec::new();
    for value in values {
        if unhashable(value) {
            return Err(fault(what, rule, value));
        }
        if !distinct.iter().any(|kept| same(kept, value)) {
            distinct.push(value.clone());
        }
    }
    Ok(distinct)
}

/// `combine` gives `unrun` where `verdicts` is not empty and each verdict is the text `unrun`, and
/// otherwise the verdict [`worst`] reads from `verdicts`, which is `inconclusive` for an empty list.
pub fn combine(verdicts: &[Value]) -> &'static str {
    let unrun = string("unrun");
    if !verdicts.is_empty() && verdicts.iter().all(|verdict| equal(verdict, &unrun)) {
        return "unrun";
    }
    worst(verdicts)
}

pub fn demoted(verdict: &Value, reasons: &[Value]) -> Value {
    if !reasons.is_empty() && equal(verdict, &string("pass")) {
        string("inconclusive")
    } else {
        verdict.clone()
    }
}

/// `decided` gives `inconclusive` with `binding` followed by `reasons` where `binding` is not
/// empty, whatever `verdict` is, and otherwise [`demoted`] with `reasons`. A binding is a reason
/// that the evidence stands for another package, class, revision or patch, or under a label.
pub fn decided(verdict: &Value, binding: &[Value], reasons: &[Value]) -> (Value, Vec<Value>) {
    if binding.is_empty() {
        (demoted(verdict, reasons), reasons.to_vec())
    } else {
        let mut held = binding.to_vec();
        held.extend_from_slice(reasons);
        (string("inconclusive"), held)
    }
}

/// `lane_verdict` returns the verdict, the reasons and the identity of the catalog record
/// `record_id`. `catalog` holds each record under its id; of two entries of `lanes` with the
/// record's `job` and `module`, the last stands. The identity is an object of the record's `job` and
/// `module` and the entry's `receipt_sha256` and `judge_sha256`, in that order, and `null` where no
/// entry stands, the entry is `null` or the entry holds `missing`. `lane_verdict` reads the entries
/// as judged. The caller supplies entries judged at the intended revision, or checks that binding
/// itself.
pub fn lane_verdict(
    record_id: &Text,
    lanes: &[LaneEntry],
    catalog: &Object,
) -> Result<(Value, Vec<Value>, Value), Refusal> {
    let record = catalog
        .get_text(record_id)
        .ok_or_else(|| Refusal::fault(text!("the catalog holds no record ", record_id)))?;
    let record = object(record, "catalog record")?;
    let job = member(record, "job", "catalog record")?;
    let module = record.get("module").unwrap_or(&Value::Null);
    for (name, value) in [("job", job), ("module", module)] {
        if unhashable(value) {
            return Err(fault(&format!("record's {name}"), "is no key", value));
        }
    }
    let found = lanes.iter().rev().find(|lane| {
        matches!(job, Value::String(job) if *job == lane.job)
            && match (module, &lane.module) {
                (Value::Null, None) => true,
                (Value::String(module), Some(named)) => module == named,
                _ => false,
            }
    });
    let Some(lane) = found
        .map(|lane| &lane.entry)
        .filter(|entry| **entry != Value::Null)
    else {
        let mut reason = text!("no lane evidence for job ", str_of(job));
        if truthy(module) {
            reason.push_text(&text!(" module ", str_of(module)));
        }
        return Ok((string("unrun"), vec![Value::String(reason)], Value::Null));
    };
    let lane = object(lane, "lane entry")?;
    if let Some(missing) = lane.get("missing") {
        return Ok((string("inconclusive"), vec![missing.clone()], Value::Null));
    }
    let mut identity = Object::new();
    identity.insert("job", job.clone());
    identity.insert("module", module.clone());
    for key in ["receipt_sha256", "judge_sha256"] {
        identity.insert(key, member(lane, key, "lane entry")?.clone());
    }
    let identity = Value::Object(identity);
    let at = match lane.get("blocked") {
        None => None,
        Some(Value::Object(blocked)) => blocked.get_text(record_id),
        Some(blocked) => {
            if holds(blocked, record_id, "lane's blocked")? {
                return Err(fault("lane's blocked", "is no object", blocked));
            }
            None
        }
    };
    if let Some(at) = at {
        let values = withheld(object(at, "record's blocked")?)?;
        let reason = text!("withheld at ", str_of(&Value::Array(values)));
        return Ok((
            string("inconclusive"),
            vec![Value::String(reason)],
            identity,
        ));
    }
    let obligations = member(lane, "obligations", "lane entry")?;
    if !holds(obligations, record_id, "lane's obligations")? {
        let reason = string("the lane's credit judged no such record");
        return Ok((string("inconclusive"), vec![reason], identity));
    }
    let listed = member_items(lane, "refusals", "lane entry")?;
    let wanted = string(record_id.clone());
    let mut matched = Vec::new();
    for refusal in listed.iter() {
        let refusal = object(refusal, "refusal")?;
        let named = refusal.get("record").unwrap_or(&Value::Null);
        if equal(named, &Value::Null) || equal(named, &wanted) {
            matched.push(refusal);
        }
    }
    let mut reasons = Vec::new();
    for refusal in matched {
        let code = member(refusal, "code", "refusal")?;
        let reason = member(refusal, "reason", "refusal")?;
        reasons.push(Value::String(text!(str_of(code), ": ", str_of(reason))));
    }
    let verdict = if reasons.is_empty() {
        "pass"
    } else {
        "inconclusive"
    };
    Ok((string(verdict), reasons, identity))
}

/// `withheld` keeps the first of each group of equal `blocked` values and returns the distinct
/// values in ascending order. A NaN is a fault, since its place among sorted numbers depends on the
/// order of the input. Under `less`, numbers order among themselves, texts among themselves and
/// `null` with nothing, so the first value orders against each other one exactly when every pair
/// has an order.
fn withheld(blocked: &Object) -> Result<Vec<Value>, Refusal> {
    let mut distinct = first_of_each(
        blocked.iter().map(|(_, value)| value),
        "record's blocked",
        "holds an unhashable value",
    )?;
    if distinct
        .iter()
        .any(|value| matches!(value, Value::Float(float) if float.is_nan()))
    {
        return Err(Refusal::fault(text!("the record's blocked holds a NaN")));
    }
    if let [first, rest @ ..] = distinct.as_slice()
        && let Some(other) = rest.iter().find(|value| less(first, value).is_none())
    {
        let pair = text!(str_of(first), " and ", str_of(other));
        let sentence = text!("the record's blocked holds ", pair, " without an order");
        return Err(Refusal::fault(sentence));
    }
    distinct.sort_by(|left, right| match (less(left, right), less(right, left)) {
        (Some(true), _) => Ordering::Less,
        (_, Some(true)) => Ordering::Greater,
        _ => Ordering::Equal,
    });
    Ok(distinct)
}

/// `package_verdict` returns the verdict and the reasons of `item` in the package receipt `entry`,
/// with a binding reason where the receipt's `package`, `class` or `revision` differs from the one
/// passed. An `entry` that is `None` or `null` gives `unrun`, and an entry that holds `missing` gives
/// `inconclusive` with that value as its one reason, ahead of every other read.
pub fn package_verdict(
    entry: Option<&Value>,
    item: &Text,
    revision: &Text,
    package: &Text,
    class: &Text,
) -> Result<(Value, Vec<Value>), Refusal> {
    let Some(entry) = entry.filter(|entry| **entry != Value::Null) else {
        return Ok((string("unrun"), vec![string("no package campaign")]));
    };
    let entry = object(entry, "package entry")?;
    if let Some(missing) = entry.get("missing") {
        return Ok((string("inconclusive"), vec![missing.clone()]));
    }
    let ran = member(entry, "package", "package entry")?;
    let of = member(entry, "class", "package entry")?;
    let mut binding = Vec::new();
    if !(equal(ran, &string(package.clone())) && equal(of, &string(class.clone()))) {
        let named = text!("package ", str_of(ran), " of class ", str_of(of));
        let passed = text!(package, " of ", class);
        binding.push(Value::String(text!(
            "the campaign is ",
            named,
            ", not ",
            passed
        )));
    }
    let at = member(entry, "revision", "package entry")?;
    if !equal(at, &string(revision.clone())) {
        let sentence = text!("the package ran at ", str_of(at), ", not ", revision);
        binding.push(Value::String(sentence));
    }
    let raw = member_object(entry, "verdicts", "package entry")?
        .get_text(item)
        .ok_or_else(|| Refusal::fault(text!("the package's verdicts hold no ", item)))?;
    let verdict = match raw {
        Value::String(raw) if *raw == "pass" => "pass",
        Value::String(raw) if raw.starts_with(&Text::from("fail")) => "fail",
        Value::String(_) => "inconclusive",
        other => {
            return Err(fault("raw verdict", "is no text", other));
        }
    };
    let mut reasons = if verdict == "pass" {
        Vec::new()
    } else {
        vec![raw.clone()]
    };
    if !truthy(member(entry, "credited", "package entry")?) {
        let open = member_items(entry, "open", "package entry")?;
        let held = member_items(entry, "reasons", "package entry")?;
        let mut why = joined(open.iter().chain(held.iter()), "package's open and reasons")?;
        if why.is_empty() {
            why = Text::from("a kind failed");
        }
        reasons.push(Value::String(text!("the package is uncredited: ", why)));
    }
    Ok(decided(&string(verdict), &binding, &reasons))
}

/// `comparison_read` returns the verdict and the reasons of the hardware row `key` of `frame_class`
/// in `entry.receipt` when `rows` is true, and of outcome `key` otherwise. A receipt without
/// `columns` gives `inconclusive` with one sentence of its `verdict` and its joined `reasons`. The
/// binding is a sentence where the entry's `revision` differs from `revision` or its `patch` from
/// [`NO_PATCH`], then the hardware column's `label` where truthy, and goes to [`decided`] ahead of
/// the reasons. The reasons are the receipt's `reasons`, its `ranking.withheld` and `extra`, each
/// value at its first place. An `entry` that is `None` or `null` gives `unrun`, and an entry that
/// holds `missing` gives `inconclusive` with that value as its one reason, ahead of every other read.
pub fn comparison_read(
    entry: Option<&Value>,
    revision: &Text,
    frame_class: &Text,
    key: &Text,
    rows: bool,
    extra: &[Text],
) -> Result<(Value, Vec<Value>), Refusal> {
    let Some(entry) = entry.filter(|entry| **entry != Value::Null) else {
        return Ok((string("unrun"), vec![string("no comparison campaign")]));
    };
    let entry = object(entry, "comparison entry")?;
    if let Some(missing) = entry.get("missing") {
        return Ok((string("inconclusive"), vec![missing.clone()]));
    }
    let receipt = member_object(entry, "receipt", "comparison entry")?;
    let Some(columns) = receipt.get("columns") else {
        let verdict = member(receipt, "verdict", "comparison receipt")?;
        let reasons = member_items(receipt, "reasons", "comparison receipt")?;
        let why = joined(reasons.iter(), "receipt's reasons")?;
        let sentence = text!("the comparison reads ", str_of(verdict), ": ", why);
        return Ok((string("inconclusive"), vec![Value::String(sentence)]));
    };
    let hardware = member_object(
        object(columns, "receipt's columns")?,
        "hardware",
        "receipt's columns",
    )?;
    let label = member(hardware, "label", "receipt's hardware column")?;
    let at = member(entry, "revision", "comparison entry")?;
    let patch = member(entry, "patch", "comparison entry")?;
    let mut binding = Vec::new();
    if !(equal(at, &string(revision.clone())) && equal(patch, &string(NO_PATCH))) {
        let ran = text!(str_of(at), " with patch ", str_of(patch));
        let sentence = text!(
            "the campaign ran at ",
            ran,
            ", not the unpatched ",
            revision
        );
        binding.push(Value::String(sentence));
    }
    if truthy(label) {
        binding.push(label.clone());
    }
    let held = member_items(receipt, "reasons", "comparison receipt")?;
    let ranking = member_object(receipt, "ranking", "comparison receipt")?;
    let withheld = member_items(ranking, "withheld", "receipt's ranking")?;
    let extra: Vec<Value> = extra.iter().cloned().map(Value::String).collect();
    let reasons = first_of_each(
        held.iter().chain(withheld.iter()).chain(&extra),
        "comparison's reasons",
        "hold an unhashable value",
    )?;
    let values = if rows {
        member(hardware, "rows", "receipt's hardware column")?
    } else {
        member(receipt, "outcomes", "comparison receipt")?
    };
    let value = object(values, "receipt's values")?
        .get_text(frame_class)
        .ok_or_else(|| Refusal::fault(text!("the receipt's values hold no ", frame_class)))?;
    let value = object(value, "receipt's class values")?
        .get_text(key)
        .ok_or_else(|| Refusal::fault(text!("the receipt's class values hold no ", key)))?;
    Ok(decided(value, &binding, &reasons))
}

#[cfg(test)]
#[path = "verdict_tests.rs"]
mod tests;
