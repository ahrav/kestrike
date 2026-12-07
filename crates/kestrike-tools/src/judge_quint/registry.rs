//! The Quint judge's rules on its registry, the object a caller read from
//! `verification/quint/expected.json`, checked against the runner's cases, which the caller passes in
//! the runner's order. A refusal is a tool failure; `Error::Key` and `Error::Type` are a member the
//! registry lacks and a member of another JSON type than the rule reads.

use std::collections::{BTreeMap, BTreeSet};

use sha2::{Digest, Sha256};

use crate::genmc::refusal::{Code, Error, Refusal};
use crate::json::{Integer, Object, Value};
use crate::python;
use crate::quint_check::{Case, Command, Expected};
use crate::text::Text;

const SHARDS: u8 = 2;

/// Whether [`declared_cases`] also holds the registry's `cases` map to the runner's cases.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Pinned {
    Checked,
    Unchecked,
}

fn refusal(reason: String) -> Error {
    Error::Refusal(Refusal::new(Code::ToolFailure, reason))
}

fn listed<'a>(names: impl IntoIterator<Item = &'a Text>) -> String {
    python::repr(&Value::Array(
        names.into_iter().cloned().map(Value::String).collect(),
    ))
}

fn name(case: &Case) -> Text {
    Text::from(case.fields().name.as_str())
}

/// The names that occur more than once in `names`, in code point order.
fn repeated<'a>(names: impl IntoIterator<Item = &'a Text>) -> Vec<&'a Text> {
    let mut counts = BTreeMap::new();
    for name in names {
        *counts.entry(name).or_insert(0usize) += 1;
    }
    counts
        .into_iter()
        .filter_map(|(name, count)| (count > 1).then_some(name))
        .collect()
}

/// A validated `tlc` case names one property, so the property text is never empty there.
pub fn outcome(case: &Case) -> String {
    let fields = case.fields();
    let expected = match fields.expected {
        Expected::Ok => "ok",
        Expected::Violation => "violation",
    };
    if fields.command != Command::Tlc {
        return expected.to_owned();
    }
    let property = fields
        .invariant
        .as_deref()
        .filter(|invariant| !invariant.is_empty())
        .or(fields.temporal.as_deref())
        .unwrap_or_default();
    format!("{expected} {property}")
}

pub fn counted(case: &Case) -> bool {
    let fields = case.fields();
    fields.command == Command::Tlc && fields.expected == Expected::Ok
}

pub fn entry(case: &Case, distinct: Option<&Value>) -> Object {
    let mut entry = Object::new();
    entry.insert("outcome", Value::String(Text::from(outcome(case))));
    if let Some(distinct) = distinct.filter(|distinct| **distinct != Value::Null) {
        entry.insert("distinct", distinct.clone());
    }
    entry
}

/// # Errors
///
/// Where cases share a name, across families too, `runner_cases` returns a refusal that lists every
/// repeated name.
pub fn runner_cases(cases: &[Case]) -> Result<Vec<&Case>, Error> {
    let names: Vec<Text> = cases.iter().map(name).collect();
    let twice = repeated(&names);
    if !twice.is_empty() {
        return Err(refusal(format!(
            "the runner declares {} more than once",
            listed(twice)
        )));
    }
    Ok(cases.iter().collect())
}

/// The registry's member `tests` in the two forms the rules read: a list of names, or an object whose
/// keys are the names and whose values count them.
enum Declaration<'a> {
    Names(Vec<&'a Text>),
    Counts(&'a Object),
}

impl<'a> Declaration<'a> {
    fn read(registry: &'a Object) -> Result<Self, Error> {
        match registry.get("tests") {
            None => Err(Error::Key(Text::from("tests").repr())),
            Some(Value::Object(counts)) => Ok(Self::Counts(counts)),
            Some(Value::Array(items)) => items
                .iter()
                .map(|item| match item {
                    Value::String(name) => Ok(name),
                    other => Err(Error::Type(format!(
                        "the declaration's tests hold {}, which is no name",
                        python::repr(other)
                    ))),
                })
                .collect::<Result<_, _>>()
                .map(Self::Names),
            Some(other) => Err(Error::Type(format!(
                "the declaration's tests are of type {}, not a list of names",
                python::type_name(other)
            ))),
        }
    }

    fn names(&self) -> Vec<&'a Text> {
        match self {
            Self::Names(names) => names.clone(),
            Self::Counts(counts) => counts.iter().map(|(name, _)| name).collect(),
        }
    }

    /// A counted name repeats when its count exceeds 1. `repeated` returns `Error::Type` for the first
    /// count in member order that is a text, a list, an object or `null`.
    fn repeated(&self) -> Result<Vec<&'a Text>, Error> {
        let counts = match self {
            Self::Names(names) => return Ok(repeated(names.iter().copied())),
            Self::Counts(counts) => counts,
        };
        let one = Value::Integer(Integer::from(1u64));
        let mut names = Vec::new();
        for (name, count) in counts.iter() {
            match python::less(&one, count) {
                Some(true) => names.push(name),
                Some(false) => {}
                None => {
                    return Err(Error::Type(format!(
                        "'>' not supported between instances of '{}' and 'int'",
                        python::type_name(count)
                    )));
                }
            }
        }
        names.sort();
        Ok(names)
    }

    fn contains(&self, name: &Text) -> bool {
        match self {
            Self::Names(names) => names.contains(&name),
            Self::Counts(counts) => counts.get_text(name).is_some(),
        }
    }
}

/// `declared_cases` checks, in this order, the runner's names, the names `tests` repeats, the names
/// that only one of `tests` and the runner holds, the blocked mapping and, under
/// [`Pinned::Checked`], the `cases` map. It returns the runner's cases in the runner's order.
///
/// # Errors
///
/// The first check that fails ends the call with its refusal, `Error::Key` or `Error::Type`.
pub fn declared_cases<'a>(
    registry: &Object,
    cases: &'a [Case],
    pinned: Pinned,
) -> Result<Vec<&'a Case>, Error> {
    let cases = runner_cases(cases)?;
    let declaration = Declaration::read(registry)?;
    let twice = declaration.repeated()?;
    if !twice.is_empty() {
        return Err(refusal(format!(
            "the declaration names {} more than once",
            listed(twice)
        )));
    }
    let declared: BTreeSet<&Text> = declaration.names().into_iter().collect();
    let runner: Vec<Text> = cases.iter().map(|case| name(case)).collect();
    let runner: BTreeSet<&Text> = runner.iter().collect();
    if declared != runner {
        return Err(refusal(format!(
            "the declaration names {} the runner lacks and omits {}",
            listed(declared.difference(&runner).copied()),
            listed(runner.difference(&declared).copied())
        )));
    }
    blocked_cases(registry)?;
    if pinned == Pinned::Checked {
        check_entries(registry.get("cases"), &cases)?;
    }
    Ok(cases)
}

/// `check_entries` holds the `cases` map `declared` to the runner's `cases`: its names, then for each
/// case in the runner's order the entry's form, its outcome by Python's equality, the presence of its
/// count, its members and the count.
pub fn check_entries(declared: Option<&Value>, cases: &[&Case]) -> Result<(), Error> {
    let Some(Value::Object(declared)) = declared else {
        return Err(refusal("the registry declares no cases map".to_owned()));
    };
    let runner: Vec<Text> = cases.iter().map(|case| name(case)).collect();
    let runner: BTreeSet<&Text> = runner.iter().collect();
    let named: BTreeSet<&Text> = declared.iter().map(|(name, _)| name).collect();
    if named != runner {
        return Err(refusal(format!(
            "the registry's cases omit {} and add {}",
            listed(runner.difference(&named).copied()),
            listed(named.difference(&runner).copied())
        )));
    }
    for case in cases {
        let name = &case.fields().name;
        let pin = declared
            .get(name)
            .expect("the map names each of the runner's cases");
        let Value::Object(pin) = pin else {
            return Err(refusal(format!(
                "{name}: the registry entry {} is not a mapping",
                python::repr(pin)
            )));
        };
        let stated = pin.get("outcome").unwrap_or(&Value::Null);
        let runner = Value::String(Text::from(outcome(case)));
        if !python::equal(stated, &runner) {
            return Err(refusal(format!(
                "{name}: the registry declares outcome {}, the runner {}",
                python::repr(stated),
                python::repr(&runner)
            )));
        }
        let distinct = pin.get("distinct");
        if distinct.is_some() != counted(case) {
            return Err(refusal(if distinct.is_some() {
                format!(
                    "{name}: the registry pins a count on a case other than a passing TLC check"
                )
            } else {
                format!("{name}: the registry pins no count on a passing TLC check")
            }));
        }
        if pin
            .iter()
            .any(|(member, _)| *member != "outcome" && *member != "distinct")
        {
            return Err(refusal(format!(
                "{name}: the registry entry {} holds fields other than its outcome and count",
                python::repr(&Value::Object(pin.clone()))
            )));
        }
        if let Some(distinct) = distinct
            && !matches!(distinct, Value::Integer(count) if *count > Integer::from(0u64))
        {
            return Err(refusal(format!(
                "{name}: the registry count {} is not a positive integer",
                python::repr(distinct)
            )));
        }
    }
    Ok(())
}

/// `blocked_cases` returns the member `blocked`, an empty object where the registry lacks it. It reads
/// `tests` only where `blocked` holds a name.
///
/// # Errors
///
/// `blocked_cases` returns a refusal unless `blocked`, where present, maps names that `tests` declares
/// to nonempty texts. For a nonempty `blocked`, the errors of reading `tests` come before any gate's.
pub fn blocked_cases(registry: &Object) -> Result<Object, Error> {
    let undeclared =
        || refusal("the blocked mapping names an undeclared case or empty gate".to_owned());
    let blocked = match registry.get("blocked") {
        None => return Ok(Object::new()),
        Some(Value::Object(blocked)) => blocked,
        Some(_) => return Err(undeclared()),
    };
    if blocked.is_empty() {
        return Ok(Object::new());
    }
    let declaration = Declaration::read(registry)?;
    for (name, gate) in blocked.iter() {
        let gated = matches!(gate, Value::String(gate) if !gate.is_empty());
        if !declaration.contains(name) || !gated {
            return Err(undeclared());
        }
    }
    Ok(blocked.clone())
}

/// `shard_cases` selects the cases whose name's UTF-8 bytes have a SHA-256 whose last byte has the
/// parity `index`, in name order, so the two shards partition every declaration whatever its order.
///
/// # Errors
///
/// `shard_cases` returns a refusal when the shard selects no cases.
pub fn shard_cases<'a>(cases: &[&'a Case], index: u64) -> Result<Vec<&'a Case>, Error> {
    let mut selected: Vec<&Case> = cases
        .iter()
        .copied()
        .filter(|case| {
            let digest = Sha256::digest(case.fields().name.as_bytes());
            u64::from(digest[digest.len() - 1] % SHARDS) == index
        })
        .collect();
    selected.sort_by(|left, right| left.fields().name.cmp(&right.fields().name));
    if selected.is_empty() {
        return Err(refusal(format!("Quint shard {index} selects no cases")));
    }
    Ok(selected)
}

/// `mark_blocked` sets `blocked` to its gate and `credited` to false in the outcome of each case the
/// registry's `blocked` names, and returns `outcomes` with its members in their order.
///
/// # Errors
///
/// `mark_blocked` returns `Error::Type` where `blocked` or a named outcome holds another JSON type
/// than an object, and `Error::Key` for a blocked name that `outcomes` lacks.
pub fn mark_blocked(outcomes: Object, registry: &Object) -> Result<Object, Error> {
    let blocked = match registry.get("blocked") {
        None => return Ok(outcomes),
        Some(Value::Object(blocked)) => blocked,
        Some(other) => {
            return Err(Error::Type(format!(
                "'{}' object has no attribute 'items'",
                python::type_name(other)
            )));
        }
    };
    let mut members: Vec<(Text, Value)> = outcomes.into_members().collect();
    for (name, gate) in blocked.iter() {
        let Some((_, outcome)) = members.iter_mut().find(|(key, _)| key == name) else {
            return Err(Error::Key(name.repr()));
        };
        let Value::Object(outcome) = outcome else {
            return Err(Error::Type(format!(
                "'{}' object has no attribute 'update'",
                python::type_name(outcome)
            )));
        };
        outcome.insert("blocked", gate.clone());
        outcome.insert("credited", Value::Bool(false));
    }
    let mut marked = Object::new();
    for (name, outcome) in members {
        marked.insert(name, outcome);
    }
    Ok(marked)
}
