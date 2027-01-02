//! The Quint judge's rules on its registry, the object a caller read from
//! `verification/quint/expected.json`, checked against the runner's cases, which the caller passes in
//! the runner's order. A refusal is a tool failure; `Error::Key` is a member the registry or the
//! outcomes lack, and `Error::Type` a member of another JSON type than the rule reads.

use std::collections::{BTreeMap, BTreeSet};

use sha2::{Digest, Sha256};

use super::run::Run;
use crate::genmc::refusal::{Error, tool_failure};
use crate::json::{Integer, Object, Value};
use crate::python;
use crate::quint_check::{Case, Command, Expected};
use crate::text::Text;

/// Whether [`declared_cases`] also holds the registry's `cases` map to the runner's cases.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Pinned {
    Checked,
    Unchecked,
}

/// The runner's cases in the runner's order, each name once: [`runner_cases`] alone builds one, so
/// [`check_entries`] and [`shard_cases`] read cases whose names are unique.
#[derive(Clone, Copy, Debug)]
pub struct RunnerCases<'a>(&'a [Case]);

impl<'a> RunnerCases<'a> {
    pub fn as_slice(&self) -> &'a [Case] {
        self.0
    }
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

/// `outcome` maps `expected` to `ok` or `violation`. For `tlc`, `outcome` follows that word with one
/// space and the invariant, or the temporal property where the invariant is absent or empty.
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

/// `counted` holds for a passing `tlc` case, the one kind whose registry entry pins a count.
pub fn counted(case: &Case) -> bool {
    let fields = case.fields();
    fields.command == Command::Tlc && fields.expected == Expected::Ok
}

/// `entry` writes `outcome` and then `distinct` where `distinct` is given and not `null`, copying
/// the value as given. [`check_entries`] accepts a `distinct` only on a [`counted`] case, and only
/// as a positive integer.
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
pub fn runner_cases(cases: &[Case]) -> Result<RunnerCases<'_>, Error> {
    let names: Vec<Text> = cases.iter().map(name).collect();
    let twice = repeated(&names);
    if !twice.is_empty() {
        return Err(tool_failure(format!(
            "the runner declares {} more than once",
            listed(twice)
        )));
    }
    Ok(RunnerCases(cases))
}

/// The registry's member `tests` in the two forms the rules read: a list of names, or an object whose
/// keys are the names and whose values count them. A count no greater than 1 by Python's order names
/// its key once.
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

    fn names(&self) -> BTreeSet<&'a Text> {
        match self {
            Self::Names(names) => names.iter().copied().collect(),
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
) -> Result<RunnerCases<'a>, Error> {
    let cases = runner_cases(cases)?;
    let declaration = Declaration::read(registry)?;
    let twice = declaration.repeated()?;
    if !twice.is_empty() {
        return Err(tool_failure(format!(
            "the declaration names {} more than once",
            listed(twice)
        )));
    }
    let declared = declaration.names();
    let runner: Vec<Text> = cases.0.iter().map(name).collect();
    let runner: BTreeSet<&Text> = runner.iter().collect();
    if declared != runner {
        return Err(tool_failure(format!(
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
///
/// # Errors
///
/// The first check that fails ends the call with its refusal.
pub fn check_entries(declared: Option<&Value>, cases: &RunnerCases<'_>) -> Result<(), Error> {
    let Some(Value::Object(declared)) = declared else {
        return Err(tool_failure(
            "the registry declares no cases map".to_owned(),
        ));
    };
    let keys: Vec<Text> = cases.0.iter().map(name).collect();
    let runner: BTreeSet<&Text> = keys.iter().collect();
    let pins: BTreeMap<&Text, &Value> = declared.iter().map(|(name, pin)| (name, pin)).collect();
    let named: BTreeSet<&Text> = pins.keys().copied().collect();
    if named != runner {
        return Err(tool_failure(format!(
            "the registry's cases omit {} and add {}",
            listed(runner.difference(&named).copied()),
            listed(named.difference(&runner).copied())
        )));
    }
    for (case, key) in cases.0.iter().zip(&keys) {
        let name = &case.fields().name;
        let entry = *pins
            .get(key)
            .expect("the pins' names equal the runner's names");
        let Value::Object(pin) = entry else {
            return Err(tool_failure(format!(
                "{name}: the registry entry {} is not a mapping",
                python::repr(entry)
            )));
        };
        let stated = pin.get("outcome").unwrap_or(&Value::Null);
        let runner = Value::String(Text::from(outcome(case)));
        if !python::equal(stated, &runner) {
            return Err(tool_failure(format!(
                "{name}: the registry declares outcome {}, the runner {}",
                python::repr(stated),
                python::repr(&runner)
            )));
        }
        let distinct = pin.get("distinct");
        if distinct.is_some() != counted(case) {
            return Err(tool_failure(if distinct.is_some() {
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
            return Err(tool_failure(format!(
                "{name}: the registry entry {} holds fields other than its outcome and count",
                python::repr(entry)
            )));
        }
        if let Some(distinct) = distinct
            && !matches!(distinct, Value::Integer(count) if *count > Integer::from(0u64))
        {
            return Err(tool_failure(format!(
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
/// to nonempty texts, `tests` read as names or as an object's keys. For a nonempty `blocked`, reading
/// `tests` comes before any gate, and its `Error::Key` or `Error::Type` ends the call.
pub fn blocked_cases(registry: &Object) -> Result<Object, Error> {
    let undeclared =
        || tool_failure("the blocked mapping names an undeclared case or empty gate".to_owned());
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

/// `shard_cases` selects the cases of shard `index` of `run`: those whose name's UTF-8 bytes have a
/// SHA-256 whose last byte, modulo the count of the run's shards, is `index`, in name order. So the
/// shards of one run partition every declaration whatever its order.
///
/// # Errors
///
/// `shard_cases` returns a refusal when the shard selects no cases.
pub fn shard_cases<'a>(
    cases: &RunnerCases<'a>,
    run: &Run,
    index: u64,
) -> Result<Vec<&'a Case>, Error> {
    let count = run.shards().len() as u64;
    let mut selected: Vec<&Case> = cases
        .0
        .iter()
        .filter(|case| {
            let digest = Sha256::digest(case.fields().name.as_bytes());
            u64::from(digest[digest.len() - 1]) % count == index
        })
        .collect();
    selected.sort_by(|left, right| left.fields().name.cmp(&right.fields().name));
    if selected.is_empty() {
        return Err(tool_failure(format!(
            "Quint shard {index} selects no cases"
        )));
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
    if blocked.is_empty() {
        return Ok(outcomes);
    }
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
