//! [`check_input`] holds one input of the sizing worksheet to the rules of its kind and returns the
//! refusal of the first rule the input breaks.
//!
//! Four rules hold every input: its kind and keys, its unit, its `store` and `persisted` marks and
//! its class. The rules of its kind follow them. `check_input` evaluates each conjunction from left
//! to right and stops at its first false part. A value equals another by [`equal`], and a value is
//! among a list's members by [`same`].

use std::collections::HashSet;
use std::sync::LazyLock;

use super::constants::{Constants, anchored, constant};
use super::malformed;
use crate::hit_gate::{Refusal, integer, positive};
use crate::json::{Integer, Object, Value};
use crate::measurement_frame::{
    CLASSES, HEADER, Sources, UNITS as FRAME_UNITS, finite, spelled_path, text,
};
use crate::python::{equal, repr, same, str_of, type_name};
use crate::text::{Text, text};

/// The count units a caller passes as the `counts` of [`check_input`] by default. Where `counts`
/// holds an owner input's unit, its value is `null` or a JSON integer from 0 to 2^64 − 1.
pub const COUNTS: [&str; 14] = [
    "attachments",
    "attempts",
    "entries",
    "extents",
    "objects",
    "ops",
    "passes",
    "recoveries",
    "requests",
    "shards",
    "slots",
    "suffixes",
    "units",
    "volumes",
];

/// The measurement frame's units, the units of [`COUNTS`] and `extents/object`, `mutations/s` and
/// `requests/s`, sorted in code point order with each unit once. `UNITS` admits the same units for
/// every `counts` argument.
static UNITS: LazyLock<Vec<&'static str>> = LazyLock::new(|| {
    let mut units: Vec<&str> = FRAME_UNITS
        .iter()
        .chain(&COUNTS)
        .chain(&["extents/object", "mutations/s", "requests/s"])
        .copied()
        .collect();
    units.sort_unstable();
    units.dedup();
    units
});

/// Each kind of input, in code point order, with the keys an input of the kind holds beside `kind`
/// and `unit`.
const INPUT_KEYS: [(&str, &[&str]); 6] = [
    ("calibrated", &["term"]),
    ("envelope", &[]),
    ("handoff", &["draft", "owner"]),
    ("measured", &["class", "field", "stratum"]),
    ("owner", &["owner", "value"]),
    ("structural", &["path", "symbol", "value"]),
];

/// The keys an input of any kind may hold.
const OPTIONAL: [&str; 2] = ["persisted", "store"];

/// The further keys an input of a kind may hold.
const OPTIONAL_BY_KIND: [(&str, &[&str]); 3] = [
    ("handoff", &["class"]),
    ("measured", &["at", "evidence"]),
    ("owner", &["class", "floor"]),
];

/// `check_input` returns `Ok(())` when `entry` keeps every rule of its kind, and otherwise the
/// refusal of the first rule it breaks. `name` is the input's key in the worksheet: each rule's
/// sentence writes it, and an envelope input passes where `name` is a key of the frame's envelope,
/// a key whose value is `null` among them. `frame` is the frame record's document. Where `counts`
/// holds an owner input's unit, its value is `null` or a JSON integer from 0 to 2^64 − 1, and in
/// any other unit `null` or a finite number of zero or more; a caller passes [`COUNTS`] by default.
/// `check_input` checks one input against `frame`: an owner's `floor` and the values of a measured
/// input's `at` name other inputs of the worksheet, and `Ok(())` holds whatever inputs they name.
///
/// The structural check calls [`anchored`] and [`constant`] with `sources` and `constants`. The
/// root of `sources` is the checkout's absolute, resolved path, and `constants` is fresh or bound to
/// that root and to the blob limit of `sources`. That check can start Git, Cargo to build the
/// lister, the lister, and the Python command where a path resolves to a file whose name ends in
/// `.py`. Git's listing of the tracked files, Cargo, the lister and
/// the Python command each run under the limit of `sources`.
/// [`tracked`](crate::measurement_frame::tracked) refuses a listing where an output stream of Git
/// is still open when a clock reading reaches that limit, which includes a Git that has exited
/// while a descendant still holds a stream open. While the call
/// runs, the caller keeps the conditions of [`anchored`] and [`constant`]: the call is each
/// child's only waiter until the call reaps the child, SIGCHLD stays at its default disposition or
/// at a handler, with `SA_NOCLDWAIT` clear in both cases, and SIGPIPE stays ignored.
///
/// `entry` and `frame` nest at most [`json::MAX_DEPTH`](crate::json::MAX_DEPTH) levels, the JSON
/// reader's limit: a fault's sentence writes an offending array or object by [`repr`], which
/// recurses once for each level of its nesting.
///
/// # Errors
///
/// A broken rule returns the refusal [`refused`] makes. `check_input` returns a fault for an array
/// or an object as the input's `kind`, `unit`, `class`, `field`, `term`, or a member of its own or
/// of the frame term's `evidence`; for a `frame` that is no object where a rule reads one of its
/// members; for an absent frame member a rule reads, and for one that is no
/// object where the rule reads an object; for a field whose row classes are present and no list;
/// for a frame term's `evidence` that is no list where the
/// rule compares the input's own non-empty list with it; for a `path` that no longer resolves
/// inside the repository behind a passed anchor; and for a `symbol` with no word. A `field` or a `term` that
/// names no frame term, or names one of `null`, gets the rule's refusal, as does an input that
/// names no `evidence` over a term's `evidence` that is no list or is empty. The refusals and
/// faults of [`anchored`] and [`constant`] pass through. The first rule requires `entry` to hold
/// `kind`, `unit` and the keys that [`INPUT_KEYS`] lists for its kind, the members a rule reads
/// through `Input::key`, and admits the kinds of [`INPUT_KEYS`] alone, each of which has a rule.
/// Behind that rule `Input::key` returns a fault for an entry without one of those members and the
/// dispatch returns a fault for a kind without a rule; the first rule's refusal comes ahead of
/// both. A member of [`OPTIONAL`] or [`OPTIONAL_BY_KIND`] may be absent.
pub fn check_input(
    name: &Text,
    entry: &Value,
    frame: &Value,
    sources: &mut Sources,
    constants: &mut Constants,
    counts: &[&str],
) -> Result<(), Refusal> {
    let kinds = INPUT_KEYS.map(|(kind, _)| kind);
    let members = match entry {
        Value::Object(members) => Some(members),
        _ => None,
    };
    let kind = match members.and_then(|members| members.get("kind")) {
        Some(kind) => among(name, "kind", kind, &kinds)?,
        None => None,
    };
    let no_kind = || refused(text!("input ", name, " is no ", listed(&kinds), " input"));
    let (Some(members), Some(kind)) = (members, kind) else {
        return no_kind();
    };
    let own = keys_of(&INPUT_KEYS, kind);
    let allowed = |key: &Text| {
        ["kind", "unit"]
            .iter()
            .chain(own)
            .chain(&OPTIONAL)
            .chain(keys_of(&OPTIONAL_BY_KIND, kind))
            .any(|allowed| *key == *allowed)
    };
    let held = ["kind", "unit"]
        .iter()
        .chain(own)
        .all(|key| members.get(key).is_some());
    if !(held && members.iter().all(|(key, _)| allowed(key))) {
        return no_kind();
    }
    let input = Input { name, members };
    let unit = input.key("unit")?;
    if among(name, "unit", unit, &UNITS)?.is_none() {
        return refused(text!(
            "input ",
            name,
            " unit ",
            repr(unit),
            " is not one of ",
            listed(&UNITS)
        ));
    }
    if OPTIONAL.iter().any(|key| {
        members
            .get(key)
            .is_some_and(|mark| *mark != Value::Bool(true))
    }) {
        return refused(text!(
            "input ",
            name,
            " marks store or persisted with other than true"
        ));
    }
    if let Some(class) = members.get("class")
        && among(name, "class", class, &CLASSES.map(|(class, _)| class))?.is_none()
    {
        return refused(text!("input ", name, " names no frame class"));
    }
    match kind {
        "structural" => structural(&input, sources, constants),
        "envelope" => envelope(&input, frame),
        "measured" => measured(&input, frame),
        "calibrated" => calibrated(&input, frame),
        "handoff" => handoff(&input),
        "owner" => owner(&input, counts),
        _ => Err(Refusal::fault(text!(
            "input ",
            name,
            " is of the kind ",
            kind,
            ", which has no rule"
        ))),
    }
}

/// `refused` returns the refused-kind error that [`malformed`] makes from `message`.
fn refused(message: Text) -> Result<(), Refusal> {
    Err(malformed(&message))
}

/// `among` returns the member of `set` that `value` spells, or `None` for a value that spells none.
///
/// # Errors
///
/// `among` returns a fault when `value` is an array or an object.
fn among(
    name: &Text,
    what: &str,
    value: &Value,
    set: &[&'static str],
) -> Result<Option<&'static str>, Refusal> {
    hashable(name, what, value)?;
    match value {
        Value::String(spelled) => Ok(set.iter().copied().find(|member| *spelled == *member)),
        _ => Ok(None),
    }
}

/// `hashable` returns a fault naming `what` when `value` is an array or an object.
fn hashable(name: &Text, what: &str, value: &Value) -> Result<(), Refusal> {
    match value {
        Value::Array(_) | Value::Object(_) => Err(Refusal::fault(text!(
            "input ",
            name,
            " names its ",
            what,
            " by the ",
            type_name(value),
            " ",
            repr(value)
        ))),
        _ => Ok(()),
    }
}

/// `listed` writes `names` as a list of texts in brackets, as [`repr`] writes an array.
pub(super) fn listed(names: &[&str]) -> String {
    repr(&Value::Array(
        names
            .iter()
            .map(|name| Value::String(Text::from(*name)))
            .collect(),
    ))
}

fn keys_of(table: &[(&str, &'static [&'static str])], kind: &str) -> &'static [&'static str] {
    table
        .iter()
        .find(|(listed, _)| *listed == kind)
        .map_or(&[], |(_, keys)| keys)
}

struct Input<'a> {
    name: &'a Text,
    members: &'a Object,
}

impl Input<'_> {
    /// `key` returns the value stored under `key` in `self.members`.
    ///
    /// # Errors
    ///
    /// `key` returns a fault where the entry holds no member `key`.
    fn key(&self, key: &str) -> Result<&Value, Refusal> {
        self.members
            .get(key)
            .ok_or_else(|| Refusal::fault(text!("input ", self.name, " holds no member ", key)))
    }

    fn text(&self, key: &str) -> Result<bool, Refusal> {
        Ok(text(self.key(key)?))
    }
}

/// `object` returns a fault where `frame` is no object or holds no object under `key`.
fn object<'v>(frame: &'v Value, key: &str) -> Result<&'v Object, Refusal> {
    match frame {
        Value::Object(members) => match members.get(key) {
            Some(Value::Object(found)) => Ok(found),
            _ => Err(Refusal::fault(text!(
                "the frame holds no object under ",
                key
            ))),
        },
        _ => Err(Refusal::fault(Text::from("the frame is no object"))),
    }
}

/// `term` returns the value under `key` in the first of `tables` that holds `key`, or `None` where
/// that value is `null`.
fn term<'v>(tables: &[&'v Object], key: &Text) -> Option<&'v Value> {
    tables
        .iter()
        .find_map(|table| table.get_text(key))
        .filter(|term| **term != Value::Null)
}

/// `member` returns the member `key` of the frame's term `term` named `name`.
///
/// # Errors
///
/// `member` returns a fault where `term` is no object or holds no member `key`.
fn member<'v>(term: &'v Value, name: &Value, key: &str) -> Result<&'v Value, Refusal> {
    match term {
        Value::Object(members) => members.get(key),
        _ => None,
    }
    .ok_or_else(|| {
        Refusal::fault(text!(
            "the frame's term ",
            repr(name),
            " holds no member ",
            key
        ))
    })
}

fn structural(
    input: &Input<'_>,
    sources: &mut Sources,
    constants: &mut Constants,
) -> Result<(), Refusal> {
    let name = input.name;
    let value = input.key("value")?;
    let anchor = if positive(value)
        && let Value::String(path) = input.key("path")?
        && !path.is_empty()
        && let Value::String(symbol) = input.key("symbol")?
        && !symbol.is_empty()
    {
        Some((path, symbol))
    } else {
        None
    };
    let Some((path, symbol)) = anchor else {
        return refused(text!(
            "structural input ",
            name,
            " has no positive value, path or symbol"
        ));
    };
    if let Some(problem) = anchored(sources, constants, path, symbol)? {
        return refused(text!("structural input ", name, ": ", problem));
    }
    let (_, target) = spelled_path(sources.root(), path)
        .map_err(|problem| Refusal::fault(text!("structural input ", name, ": ", problem)))?;
    let Some(word) = symbol.split().pop() else {
        return Err(Refusal::fault(text!(
            "structural input ",
            name,
            " names a symbol of no word"
        )));
    };
    let found = constant(sources, constants, &target, &word)?;
    let declared = found.map(|found| found.to_string());
    // The decimal digits of a `u128` are an integer of the JSON model.
    let matched = declared.as_ref().is_some_and(|digits| {
        let integer = Integer::from_digits(false, digits).expect("a u128 is decimal digits");
        equal(value, &Value::Integer(integer))
    });
    if matched {
        return Ok(());
    }
    refused(text!(
        "structural input ",
        name,
        " records ",
        str_of(value),
        ", but ",
        path,
        " declares ",
        word,
        " as ",
        declared.as_deref().unwrap_or("no integer constant")
    ))
}

fn envelope(input: &Input<'_>, frame: &Value) -> Result<(), Refusal> {
    if object(frame, "envelope")?.get_text(input.name).is_some() {
        return Ok(());
    }
    refused(text!(
        "envelope input ",
        input.name,
        " is no key of the frame's envelope"
    ))
}

fn measured(input: &Input<'_>, frame: &Value) -> Result<(), Refusal> {
    let name = input.name;
    let (fields, stages) = (object(frame, "fields")?, object(frame, "stages")?);
    let field = input.key("field")?;
    hashable(name, "field", field)?;
    let Some(found) = held_term(input, frame, [stages, fields], field)? else {
        return refused(text!(
            "measured input ",
            name,
            " is no frame field of its unit, class and stratum"
        ));
    };
    let Some(kinds) = admitted_kinds(input, found, field)? else {
        return refused(text!(
            "measured input ",
            name,
            " admits evidence kinds outside its field's"
        ));
    };
    if headed_at(input, kinds) {
        return Ok(());
    }
    refused(text!(
        "measured input ",
        name,
        " holds `at` keys outside the frame header of its evidence kinds"
    ))
}

fn held_term<'v>(
    input: &Input<'_>,
    frame: &'v Value,
    tables: [&'v Object; 2],
    field: &Value,
) -> Result<Option<&'v Value>, Refusal> {
    let Value::String(key) = field else {
        return Ok(None);
    };
    let Some(found) = term(&tables, key) else {
        return Ok(None);
    };
    if !(equal(member(found, field, "unit")?, input.key("unit")?) && input.text("stratum")?) {
        return Ok(None);
    }
    let Some(Value::Object(classes)) = object(frame, "comparison")?.get("row_classes") else {
        return Err(Refusal::fault(Text::from(
            "the frame's comparison holds no object under row_classes",
        )));
    };
    let class = input.key("class")?;
    let held = match classes.get_text(key) {
        Some(Value::Array(listed)) => listed.iter().any(|listed| same(listed, class)),
        Some(_) => {
            return Err(Refusal::fault(text!(
                "the frame's row classes of ",
                key,
                " are no list"
            )));
        }
        // The fourth rule has held the class among the frame's classes.
        None => true,
    };
    Ok(held.then_some(found))
}

/// `admitted_kinds` returns the evidence kinds of the input, its own `evidence` or else the term's,
/// where they form a non-empty list whose members are all among the term's. The input's own
/// members pass [`hashable`] before `admitted_kinds` checks the term's list for an array or an
/// object.
fn admitted_kinds<'v>(
    input: &Input<'v>,
    found: &'v Value,
    field: &Value,
) -> Result<Option<&'v [Value]>, Refusal> {
    let own = input.members.get("evidence");
    let listed = member(found, field, "evidence")?;
    let Value::Array(kinds) = own.unwrap_or(listed) else {
        return Ok(None);
    };
    if kinds.is_empty() {
        return Ok(None);
    }
    if own.is_some() {
        for kind in kinds {
            hashable(input.name, "evidence kind", kind)?;
        }
    }
    let Value::Array(field_kinds) = listed else {
        return Err(Refusal::fault(text!(
            "the frame's term ",
            repr(field),
            " lists no evidence"
        )));
    };
    if let Some(kind) = field_kinds
        .iter()
        .find(|kind| matches!(kind, Value::Array(_) | Value::Object(_)))
    {
        return Err(Refusal::fault(text!(
            "the frame's term ",
            repr(field),
            " lists the ",
            type_name(kind),
            " ",
            repr(kind),
            " as an evidence kind"
        )));
    }
    let named: HashSet<&Text> = field_kinds
        .iter()
        .filter_map(|kind| match kind {
            Value::String(kind) => Some(kind),
            _ => None,
        })
        .collect();
    let held = own.is_none()
        || kinds.iter().all(|kind| match kind {
            Value::String(kind) => named.contains(kind),
            _ => field_kinds.iter().any(|listed| same(listed, kind)),
        });
    Ok(held.then_some(kinds.as_slice()))
}

/// `headed_at` holds where the input's `at` is absent, or is an object whose values are texts and
/// whose every key is a key of [`HEADER`] that lists each of `kinds`.
fn headed_at(input: &Input<'_>, kinds: &[Value]) -> bool {
    let at = match input.members.get("at") {
        None => return true,
        Some(Value::Object(at)) => at,
        Some(_) => return false,
    };
    let Value::Object(header) = &*HEADER else {
        unreachable!("HEADER is built as an object of arrays");
    };
    let headed = |key: &Text| match header.get_text(key) {
        Some(Value::Array(listed)) => kinds
            .iter()
            .all(|kind| listed.iter().any(|listed| same(listed, kind))),
        _ => false,
    };
    at.iter()
        .all(|(_, value)| matches!(value, Value::String(_)))
        && at.iter().all(|(key, _)| headed(key))
}

fn calibrated(input: &Input<'_>, frame: &Value) -> Result<(), Refusal> {
    let calibration = object(frame, "calibration")?;
    let key = input.key("term")?;
    hashable(input.name, "term", key)?;
    let found = match key {
        Value::String(key) => term(&[calibration], key),
        _ => None,
    };
    if let Some(found) = found
        && equal(member(found, key, "unit")?, input.key("unit")?)
    {
        return Ok(());
    }
    refused(text!(
        "calibrated input ",
        input.name,
        " is no C2 term of its unit"
    ))
}

fn handoff(input: &Input<'_>) -> Result<(), Refusal> {
    if input.text("owner")? && input.text("draft")? {
        return Ok(());
    }
    refused(text!(
        "handoff input ",
        input.name,
        " names no owner or draft"
    ))
}

fn owner(input: &Input<'_>, counts: &[&str]) -> Result<(), Refusal> {
    let value = input.key("value")?;
    let counted = matches!(input.key("unit")?, Value::String(unit) if counts.iter().any(|count| *unit == *count));
    let number = if counted {
        integer(value, None, None)
    } else {
        finite(value, true).is_some()
    };
    if input.text("owner")? && (*value == Value::Null || number) {
        return Ok(());
    }
    refused(text!(
        "owner input ",
        input.name,
        " names no owner or holds a value that is no finite non-negative number, a whole one in a \
         count unit"
    ))
}

#[cfg(test)]
#[path = "input_tests.rs"]
mod tests;
