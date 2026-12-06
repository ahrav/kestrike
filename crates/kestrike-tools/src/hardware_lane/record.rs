//! The hardware lane checks one host and one recorded case from a receipt against the manifest: the
//! platform row a role's section records, the arguments that run one case, the declared inputs whose
//! recorded values differ, the mappings file a case's inputs name and its recorded identity, the
//! containment exchange a case recorded, the untracked files outside the artifacts directory, and the
//! reasons a platform row refuses a profile or a host.
//!
//! Each rule uses only its arguments and returns a value or a sentence. The rules read decoded values
//! with Python's semantics: a set keeps the first member of each group of equal members, and a sort
//! orders numbers by value and strings by code point. The sort takes the steps of Python 3.9's sort of a
//! list of fewer than 64 items, over the missing features of [`envelope_gaps`] in the wanted list's
//! order and over the declared devices of [`function_gap`]. Python sorts the missing features from a
//! set's order, and in a device list of 64 items or more that holds more than one run it merges the
//! runs. At those two places a list that holds a NaN can come out in another order than Python's, and
//! the pair a sort's fault names can differ from the pair Python fails on first. Where Python raises on a value (a missing key, a
//! keyed read on a non-object, which for a rule that first reads `value or {}` is a truthy one, or a
//! value that Python rejects during iteration, hashing, sorting or path joining), the rule returns a
//! [`Text`] fault that names the member read.

use std::borrow::Cow;
use std::collections::BTreeSet;

use super::constants::OBSERVED;
use super::shape::{self, Fault, Item};
use crate::json::{Object, Value};
use crate::paths;
use crate::python::{equal, iterated, less, repr, same, str_of, truthy};
use crate::text::{Text, text};

/// The one mappings file format that the binder's mappings reader accepts, which a case's recorded
/// mappings must name.
pub const MAPPINGS_FORMAT: &str = "4";

/// The inputs of a case that name a path the case opens.
pub const PATH_INPUTS: [&str; 2] = ["KESTRIKE_MAPPINGS", "KESTRIKE_RELEASE_STATE_DIR"];

/// The value of an absent member.
static NULL: Value = Value::Null;

pub(super) fn shaped(at: &str, fault: &Fault) -> Text {
    text!(at, ": ", fault.to_string())
}

pub(super) fn member<'a>(object: &'a Object, holder: &str, key: &str) -> Result<&'a Value, Text> {
    object
        .get(key)
        .ok_or_else(|| text!(holder, " holds no `", key, "`"))
}

/// `value or {}` before a read by key: `None` for an absent or falsy value, the object for a truthy
/// object, and a fault at `at` for any other truthy value.
pub(super) fn object_or_empty<'a>(
    value: Option<&'a Value>,
    at: &str,
) -> Result<Option<&'a Object>, Text> {
    match value {
        Some(value) if truthy(value) => shape::object(value)
            .map(Some)
            .map_err(|fault| shaped(at, &fault)),
        _ => Ok(None),
    }
}

pub(super) fn keyed<'a>(object: Option<&'a Object>, key: &str) -> &'a Value {
    object.and_then(|object| object.get(key)).unwrap_or(&NULL)
}

pub(super) fn string<'a>(value: &'a Value, at: &str) -> Result<&'a Text, Text> {
    match value {
        Value::String(text) => Ok(text),
        other => Err(shaped(
            at,
            &Item::Entry(other)
                .starts_with("")
                .expect_err("`starts_with` refuses every entry that is no string"),
        )),
    }
}

/// The items a set built from `value or []` holds before deduplication: none for a falsy `value`,
/// else the iterated items of a value [`shape::members`] accepts, and a fault at `at` for one it refuses.
fn set_items<'a>(value: &'a Value, at: &str) -> Result<Cow<'a, [Value]>, Text> {
    if !truthy(value) {
        return Ok(Cow::Borrowed(&[]));
    }
    shape::members(value).map_err(|fault| shaped(at, &fault))?;
    Ok(iterated(value).expect("a value `shape::members` accepts iterates"))
}

/// `set(items) - set(taken)`: each item equal to no item of `taken`, once per group of equal items, the
/// first of the group kept, so `1`, `1.0` and `true` give one item.
pub(super) fn difference<'a>(items: &'a [Value], taken: &[Value]) -> Vec<&'a Value> {
    let mut kept: Vec<&Value> = Vec::new();
    for item in items {
        if !kept.iter().any(|other| same(other, item))
            && !taken.iter().any(|other| same(other, item))
        {
            kept.push(item);
        }
    }
    kept
}

/// `sorted(items)` for scalar items: the leading run, reversed where it strictly descends, then a binary
/// insertion of each later item, the steps by which Python 3.9 sorts a list of fewer than 64 items. `less`
/// is no total order over a NaN, so the result depends on which pairs are compared, and these steps
/// compare the pairs Python compares. A list of 64 items or more takes the same steps, where Python
/// merges the runs of a list that holds more than one. The fault at `at` names the first pair that `less` cannot order, the earlier item first.
pub(super) fn sorted<'a>(mut items: Vec<&'a Value>, at: &str) -> Result<Vec<&'a Value>, Text> {
    let below = |later: &Value, earlier: &Value| {
        less(later, earlier).ok_or_else(|| {
            text!(
                at,
                ": ",
                repr(earlier),
                " and ",
                repr(later),
                " stand where items are sorted"
            )
        })
    };
    if items.len() < 2 {
        return Ok(items);
    }
    let mut run = 2;
    if below(items[1], items[0])? {
        while run < items.len() && below(items[run], items[run - 1])? {
            run += 1;
        }
        items[..run].reverse();
    } else {
        while run < items.len() && !below(items[run], items[run - 1])? {
            run += 1;
        }
    }
    for placed in run..items.len() {
        let (mut low, mut high) = (0, placed);
        while low < high {
            let middle = low + (high - low) / 2;
            if below(items[placed], items[middle])? {
                high = middle;
            } else {
                low = middle + 1;
            }
        }
        items[low..=placed].rotate_right(1);
    }
    Ok(items)
}

pub(super) fn listed(items: &[&Value]) -> Text {
    Text::from(repr(&Value::Array(
        items.iter().map(|&item| item.clone()).collect(),
    )))
}

fn as_text(value: &Value) -> Option<&Text> {
    match value {
        Value::String(text) => Some(text),
        _ => None,
    }
}

/// `ordinal` returns `true` for integers of any size and sign and `false` for booleans and floats,
/// including `1.0`.
pub fn ordinal(value: &Value) -> bool {
    matches!(value, Value::Integer(_))
}

/// The name of the platform row that one role's receipt section records: the string `row` of the
/// object `platform`. `recorded_row` returns `None` if either member is missing or has another type.
pub fn recorded_row(section: &Object) -> Option<&Text> {
    match section.get("platform") {
        Some(Value::Object(platform)) => match platform.get("row") {
            Some(Value::String(name)) => Some(name),
            _ => None,
        },
        _ => None,
    }
}

/// The five arguments after the test executable that run exactly the one declared case `case`, its
/// `id` second, of whatever kind it is.
///
/// # Errors
///
/// The function returns `Err` if `case` has no `id`.
pub fn case_arguments(case: &Object) -> Result<[Value; 5], Text> {
    let id = member(case, "the case", "id")?;
    let word = |word: &str| Value::String(Text::from(word));
    Ok([
        word("--exact"),
        id.clone(),
        word("--test-threads=1"),
        word("--ignored"),
        word("--nocapture"),
    ])
}

/// The result maps each `env` name of `role` whose recorded and declared values differ to the value
/// `inputs` records, null where `inputs` lacks the name, in the order of `env`; it is empty for a role
/// with no `env`.
///
/// # Errors
///
/// The function returns `Err` if `env` has a non-object value, or if `env` contains a name and
/// `inputs` has a non-object value.
pub fn declared_inputs_differ(role: &Object, inputs: &Value) -> Result<Object, Text> {
    let mut differ = Object::new();
    let Some(env) = role.get("env") else {
        return Ok(differ);
    };
    let env = shape::object(env).map_err(|fault| shaped("the role's `env`", &fault))?;
    for (name, declared) in env.iter() {
        let inputs =
            shape::object(inputs).map_err(|fault| shaped("the case's `inputs`", &fault))?;
        let recorded = inputs.get_text(name).unwrap_or(&NULL);
        if !equal(recorded, declared) {
            differ.insert(name.clone(), recorded.clone());
        }
    }
    Ok(differ)
}

/// The function returns any `KESTRIKE_MAPPINGS` value unchanged, else `mappings` joined under the
/// directory `KESTRIKE_RELEASE_STATE_DIR` names, else null. An empty directory gives `mappings`. For
/// a nonempty directory, the function inserts `/` before `mappings` only when the directory ends in a
/// character other than `/`.
///
/// # Errors
///
/// The function returns `Err` if it uses `KESTRIKE_RELEASE_STATE_DIR` and the value has a non-string
/// type.
pub fn mappings_path(inputs: &Object) -> Result<Value, Text> {
    if let Some(path) = inputs.get("KESTRIKE_MAPPINGS") {
        return Ok(path.clone());
    }
    let Some(directory) = inputs.get("KESTRIKE_RELEASE_STATE_DIR") else {
        return Ok(Value::Null);
    };
    let mut path = string(directory, "the input `KESTRIKE_RELEASE_STATE_DIR`")?.clone();
    if !path.is_empty() && !path.as_bytes().ends_with(b"/") {
        path.push_str("/");
    }
    path.push_str("mappings");
    Ok(Value::String(path))
}

/// Whether a case's recorded `mappings` names the file its `inputs` point at by its path, digest and
/// format together. The five tests run in order, and each runs only where every earlier one holds:
/// `mappings` is an object; the recorded `path` equals the [`mappings_path`] of `inputs`, where `inputs`
/// that are falsy or no object read as the empty object; `path` is a string that starts with `/`;
/// `sha256` is exactly 64 of
/// `0-9a-f`; and `format` is [`MAPPINGS_FORMAT`].
///
/// # Errors
///
/// Where `mappings` is an object, the function returns `Err` where [`mappings_path`] does, and where
/// `mappings` holds no `path` and the mappings path of `inputs` is null.
pub fn mappings_identity(entry: &Object) -> Result<bool, Text> {
    let Some(Value::Object(facts)) = entry.get("mappings") else {
        return Ok(false);
    };
    let empty = Object::new();
    let inputs = match entry.get("inputs") {
        Some(Value::Object(inputs)) => inputs,
        _ => &empty,
    };
    let named = mappings_path(inputs)?;
    if !equal(facts.get("path").unwrap_or(&NULL), &named) {
        return Ok(false);
    }
    let Value::String(path) = member(facts, "the recorded mappings", "path")? else {
        return Ok(false);
    };
    let digest = |value: &Value| {
        matches!(value, Value::String(digest) if digest.as_bytes().len() == 64
            && digest.as_bytes().iter().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')))
    };
    Ok(path.as_bytes().starts_with(b"/")
        && facts.get("sha256").is_some_and(digest)
        && matches!(facts.get("format"), Some(Value::String(format)) if *format == MAPPINGS_FORMAT))
}

/// Whether a case's recorded `channel` is one acknowledged request for its mappings endpoint with a
/// census. The tests short-circuit in this order: `channel` is an array of one object; its `request`
/// is the string `contain ` followed by `str()` of the input `KESTRIKE_MAPPINGS`, which is `None`
/// where `inputs` are falsy or lack it; its `acknowledged` is `true` itself, so `1` fails; and its
/// `census` is a nonempty array.
///
/// # Errors
///
/// The function returns `Err` if the request test runs and `inputs` are truthy and no object.
pub fn acknowledged_exchange(entry: &Object) -> Result<bool, Text> {
    let Some(Value::Array(exchanges)) = entry.get("channel") else {
        return Ok(false);
    };
    let [Value::Object(exchange)] = exchanges.as_slice() else {
        return Ok(false);
    };
    let inputs = object_or_empty(entry.get("inputs"), "the case's `inputs`")?;
    let request = text!("contain ", str_of(keyed(inputs, "KESTRIKE_MAPPINGS")));
    Ok(
        matches!(exchange.get("request"), Some(Value::String(sent)) if *sent == request)
            && matches!(exchange.get("acknowledged"), Some(Value::Bool(true)))
            && matches!(exchange.get("census"), Some(Value::Array(census)) if !census.is_empty()),
    )
}

/// The untracked files that stand outside the artifacts directory, both relative to the checkout:
/// `['unrecorded']` unless `untracked` is an array and `artifacts` a string; every entry of `untracked`
/// where the parts of `artifacts` are none or start with `..`; else each entry whose leading parts
/// differ from the parts of `artifacts`. Absolute paths start with a root part (`/` or `//`); the
/// remaining parts, or all parts of a relative path, are names with empty and `.` names dropped.
///
/// # Errors
///
/// The function returns `Err` for an entry that is no string, where it reads the entries' parts.
pub fn stray_untracked(untracked: &Value, artifacts: &Value) -> Result<Vec<Value>, Text> {
    let (Value::Array(entries), Value::String(artifacts)) = (untracked, artifacts) else {
        return Ok(vec![Value::String(Text::from("unrecorded"))]);
    };
    let (root, inside) = paths::parts_os(artifacts.as_bytes());
    if root.is_empty() && inside.first().is_none_or(|first| *first == b"..") {
        return Ok(entries.clone());
    }
    let mut stray = Vec::new();
    for entry in entries {
        let path = string(entry, "an untracked entry")?;
        let (entry_root, names) = paths::parts_os(path.as_bytes());
        if entry_root != root || !names.starts_with(&inside) {
            stray.push(entry.clone());
        }
    }
    Ok(stray)
}

/// Each reason the host facts `host` fall outside the approved envelope of the platform row `row`, one
/// sentence per field with a gap, in [`OBSERVED`] order. The host lacks a wanted `cpu_features`
/// member, the members sorted; a wanted `devices` function is null or differs from the host's, the
/// functions sorted; another field's host value is unequal to the wanted one or the wanted one is null.
/// A falsy wanted `cpu_features` or `devices` is itself a gap, written by `str()`, such as `None`, `[]`
/// or `{}`. A falsy `envelope` reads as the empty object.
///
/// # Errors
///
/// The function returns `Err` for a truthy `envelope` that is no object; for a truthy wanted
/// `cpu_features` that does not iterate or is an array holding an array or an object, or whose missing
/// members do not sort; and for a truthy wanted `devices` that is no object.
pub fn envelope_gaps(row: &Object, host: &Object) -> Result<Vec<Text>, Text> {
    let envelope = object_or_empty(row.get("envelope"), "the platform row's `envelope`")?;
    let mut gaps = Vec::new();
    for field in OBSERVED {
        let wanted = keyed(envelope, field);
        let seen = host.get(field).unwrap_or(&NULL);
        let written = match field {
            "cpu_features" => cpu_features_gap(wanted, seen)?,
            "devices" => devices_gap(wanted, seen)?,
            _ => (matches!(wanted, Value::Null) || !equal(seen, wanted)).then(|| {
                text!(
                    "the host's ",
                    field,
                    " ",
                    repr(seen),
                    " is not the envelope's ",
                    repr(wanted)
                )
            }),
        };
        gaps.extend(written);
    }
    Ok(gaps)
}

/// The wanted features `wanted` that the host's `seen` lacks, where `seen` counts only as an array of
/// strings.
fn cpu_features_gap(wanted: &Value, seen: &Value) -> Result<Option<Text>, Text> {
    let features: &[Value] = match seen {
        Value::Array(flags) if flags.iter().all(|flag| matches!(flag, Value::String(_))) => flags,
        _ => &[],
    };
    let at = "the envelope's `cpu_features`";
    let items = set_items(wanted, at)?;
    let missing = sorted(difference(&items, features), at)?;
    if missing.is_empty() && truthy(wanted) {
        return Ok(None);
    }
    let written = if missing.is_empty() {
        str_of(wanted)
    } else {
        listed(&missing)
    };
    Ok(Some(text!(
        "the host lacks the envelope's cpu_features ",
        written
    )))
}

/// The wanted PCI functions `wanted` whose identity is null or differs from the one the host's `seen`
/// presents, where `seen` counts only as an object.
fn devices_gap(wanted: &Value, seen: &Value) -> Result<Option<Text>, Text> {
    let presented = match seen {
        Value::Object(presented) => Some(presented),
        _ => None,
    };
    let declared = object_or_empty(Some(wanted), "the envelope's `devices`")?;
    let mut differing: Vec<&Text> = declared
        .into_iter()
        .flat_map(Object::iter)
        .filter(|(function, identity)| {
            let shown = presented.and_then(|presented| presented.get_text(function));
            matches!(identity, Value::Null) || !equal(shown.unwrap_or(&NULL), identity)
        })
        .map(|(function, _)| function)
        .collect();
    if differing.is_empty() && truthy(wanted) {
        return Ok(None);
    }
    differing.sort();
    let written = if differing.is_empty() {
        str_of(wanted)
    } else {
        let functions: Vec<Value> = differing.into_iter().cloned().map(Value::String).collect();
        Text::from(repr(&Value::Array(functions)))
    };
    Ok(Some(text!(
        "the host's devices ",
        written,
        " are not the envelope's ",
        str_of(wanted)
    )))
}

/// Why the manifest alone keeps `profile` off the platform row `name`, or `None` where the profile runs
/// there: the row's `supported` is falsy, or the profile's disposition on the row is other than `runs`,
/// written by `str()`, so a row the profile lacks reads `None`.
///
/// # Errors
///
/// The function returns `Err` if `row` has no `supported`, and where it reads the disposition, if
/// `profile` has no `platforms` or its `platforms` has a non-object value.
pub fn manifest_refusal(name: &Text, row: &Object, profile: &Object) -> Result<Option<Text>, Text> {
    if !truthy(member(row, "the platform row", "supported")?) {
        return Ok(Some(text!(
            "Inconclusive: platform row unsupported: ",
            name
        )));
    }
    let platforms = member(profile, "the profile", "platforms")?;
    let platforms =
        shape::object(platforms).map_err(|fault| shaped("the profile's `platforms`", &fault))?;
    let disposition = platforms.get_text(name).unwrap_or(&NULL);
    if matches!(disposition, Value::String(runs) if *runs == "runs") {
        return Ok(None);
    }
    Ok(Some(text!(
        "Inconclusive: the profile's disposition on platform row ",
        name,
        " is ",
        str_of(disposition)
    )))
}

/// Why a role of `profile` on the platform row `name` earns no credit on the host facts `host`, or
/// `None`: the [`manifest_refusal`]; else the row's `machine`, written by `str()`, unequal to the
/// host's, which the sentence writes by `repr` or, where the host records a null or no machine, as a
/// host that records none; else the first of the [`envelope_gaps`].
///
/// # Errors
///
/// The function returns `Err` where [`manifest_refusal`] or, on a host of the row's machine,
/// [`envelope_gaps`] does, and if the profile runs on `row` and `row` has no `machine`.
pub fn platform_defect(
    name: &Text,
    row: &Object,
    profile: &Object,
    host: &Object,
) -> Result<Option<Text>, Text> {
    if let Some(refusal) = manifest_refusal(name, row, profile)? {
        return Ok(Some(refusal));
    }
    let machine = host.get("machine").unwrap_or(&NULL);
    let named = member(row, "the platform row", "machine")?;
    if !equal(machine, named) {
        let seen = match machine {
            Value::Null => Text::from("a host that records no machine"),
            _ => text!("the host's ", repr(machine)),
        };
        return Ok(Some(text!(
            "Inconclusive: platform row ",
            name,
            " names machine ",
            str_of(named),
            ", not ",
            seen
        )));
    }
    let gap = envelope_gaps(row, host)?.into_iter().next();
    Ok(gap.map(|gap| {
        text!(
            "Inconclusive: the host is outside platform row ",
            name,
            "'s envelope: ",
            gap
        )
    }))
}

/// The function reports which mapped PCI functions fall outside the envelope that the platform row
/// `name` declares, and returns `None` if the envelope covers them all. The case records no function
/// where its `mappings` is no object or `functions` is no nonempty array of strings, and the sentence
/// writes `functions` by `repr`; else the functions outside the envelope's `devices` and the devices
/// stand sorted. A falsy `envelope` or `devices` reads as the empty object, and the function takes
/// `devices` members by iteration: an object's keys, an array's items or a string's code points.
///
/// # Errors
///
/// Where `functions` is a nonempty array of strings, the function returns `Err` for a truthy
/// `envelope` that is no object and for a truthy `devices` that does not iterate or is an array holding
/// an array or an object; where functions stand outside the envelope, it returns `Err` for `devices`
/// whose items do not sort.
pub fn function_gap(name: &Text, row: &Object, entry: &Object) -> Result<Option<Text>, Text> {
    let functions = match entry.get("mappings") {
        Some(Value::Object(mappings)) => mappings.get("functions").unwrap_or(&NULL),
        _ => &NULL,
    };
    let bound = match functions {
        Value::Array(bound)
            if !bound.is_empty() && bound.iter().all(|bdf| matches!(bdf, Value::String(_))) =>
        {
            bound
        }
        _ => {
            return Ok(Some(text!(
                "records no PCI function its mappings file binds: ",
                repr(functions)
            )));
        }
    };
    let envelope = object_or_empty(row.get("envelope"), "the platform row's `envelope`")?;
    let at = "the envelope's `devices`";
    let declared = set_items(keyed(envelope, "devices"), at)?;
    // Every bound function is a string, and a string equals no item of another kind, so the strings
    // of `declared` alone decide which functions stand outside it.
    let covered: BTreeSet<&Text> = declared.iter().filter_map(as_text).collect();
    let outside: BTreeSet<&Text> = bound
        .iter()
        .filter_map(as_text)
        .filter(|bdf| !covered.contains(bdf))
        .collect();
    if outside.is_empty() {
        return Ok(None);
    }
    let outside: Vec<Value> = outside.into_iter().cloned().map(Value::String).collect();
    let declared = sorted(declared.iter().collect(), at)?;
    Ok(Some(text!(
        "binds PCI functions ",
        repr(&Value::Array(outside)),
        " outside platform row ",
        name,
        "'s envelope devices ",
        listed(&declared)
    )))
}

#[cfg(test)]
#[path = "record_tests.rs"]
mod tests;
