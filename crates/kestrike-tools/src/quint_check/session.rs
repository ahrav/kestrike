//! Session inputs pair the model copy with an instance. Replay uses its declared bindings; other cases
//! apply setting overrides in the constants' declaration order.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::dispatch::{Module, WitnessModel};
use super::{
    Case, Command, DISPATCH, Family, InputTexts, Refusal, Traces, forms, session_argv,
    session_cases,
};
use crate::json::{Object, Value};
use crate::{classes, fixtures, python};

pub(crate) const CONSTANTS: &[(&str, &str)] = &[
    ("CLIENTS", r#"Set("c1", "c2")"#),
    ("BOOTS", "2"),
    ("REKEYS", "1"),
    ("FAULTS", "2"),
    ("CAP_TO_OWNER", "2"),
    ("CAP_TO_CLIENT", "1"),
    ("COPIES", "2"),
    ("REPEATS", "2"),
];

pub(crate) const MODEL: &str = "session.qnt";

pub(super) const FAMILY: Family = Family {
    constants: CONSTANTS,
    module: &Module {
        witness_model: Some(WitnessModel {
            file: MODEL,
            bare_names: true,
        }),
        cases: session_cases::cases,
    },
    inputs,
    argv: session_argv::command,
    binds_traces: Traces::None,
};

fn instance(case: &Case) -> Result<String, Refusal> {
    let bindings = DISPATCH
        .constants(case)?
        .entries()
        .iter()
        .map(|(k, v)| format!("{k} = {v}"))
        .collect::<Vec<_>>()
        .join(", ");
    Ok(fixtures::case::module(
        "q1case",
        "session",
        &bindings,
        &case.fields().extra,
    ))
}

pub(super) fn apply_mutations(case: &Case, text: String) -> Result<String, Refusal> {
    let f = case.fields();
    forms::replaced(text, &f.mutations).map_err(|n| {
        Refusal(format!(
            "{}: mutation target count is {n}, expected 1",
            f.name
        ))
    })
}

static IMPORT: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(r"(?s)import session\((.*?)\) as Q"));
static BINDING: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(&format!(r"({0}+) = (Set\([^)]*\)|-?{0}+)", *python::WORD)));

fn replay_instance(text: String) -> Result<String, Refusal> {
    let mut bindings = BTreeMap::new();
    if let Some(import) = IMPORT.captures(&text) {
        for (_, [name, value]) in BINDING
            .captures_iter(import.extract::<1>().1[0])
            .map(|c| c.extract())
        {
            bindings.insert(name, value);
        }
    }
    let mut differ = BTreeSet::new();
    for &(name, value) in CONSTANTS {
        if bindings.remove(name) != Some(value) {
            differ.insert(name);
        }
    }
    differ.extend(bindings.into_keys());
    if differ.is_empty() {
        return Ok(text);
    }
    let names = Value::Array(
        differ
            .into_iter()
            .map(|s| Value::String(s.into()))
            .collect(),
    );
    let mut constants = Object::new();
    for &(k, v) in CONSTANTS {
        constants.insert(k, Value::String(v.into()));
    }
    Err(Refusal(format!(
        "replay.qnt binds {} other than the runner's constants {}",
        python::repr(&names),
        python::repr(&Value::Object(constants))
    )))
}

/// Under the runner the session replay's Cargo test reads the staged pair, which holds the model with no alteration,
/// and it reports the agreement of its traces alone. So `inputs` refuses a replay that carries a setting, a mutation or
/// extra text, that declares a violation, a depth or a lasso, or that names an invariant, a temporal property or a
/// step, before reading a model file, and `command` refuses it before naming the test. `unaltered_replay` refuses an
/// empty step, which `Case` preserves; `Case` refuses a nonempty step of the session family.
pub(super) fn unaltered_replay(case: &Case) -> Result<(), Refusal> {
    let f = case.fields();
    if f.command != Command::Replay {
        return Ok(());
    }
    if !f.settings.entries().is_empty() {
        return Err(Refusal(format!("{}: a replay applies no settings", f.name)));
    }
    if !(f.mutations.is_empty() && f.extra.is_empty()) {
        return Err(Refusal(format!(
            "{}: the session replay's test reads the staged pair, which holds the model with no alteration, so the replay applies no mutation and no extra text",
            f.name
        )));
    }
    if super::traces::declares_more_than_agreement(case) {
        return Err(Refusal(format!(
            "{}: the session replay's verdict is the agreement of its traces, which shows no violation, depth or lasso",
            f.name
        )));
    }
    if super::traces::names_a_property_or_step(case) {
        return Err(Refusal(format!(
            "{}: the session replay's verdict is the agreement of its traces, which checks no invariant, temporal property or step",
            f.name
        )));
    }
    Ok(())
}

fn inputs(case: &Case, source: &Path) -> Result<InputTexts, Refusal> {
    unaltered_replay(case)?;
    let read = |file| super::coverage::read(source, file);
    let model = apply_mutations(case, read(MODEL)?)?;
    let second = if case.fields().command == Command::Replay {
        ("replay.qnt", replay_instance(read("replay.qnt")?)?)
    } else {
        ("case.qnt", instance(case)?)
    };
    Ok(vec![(MODEL.into(), model), (second.0.into(), second.1)])
}
