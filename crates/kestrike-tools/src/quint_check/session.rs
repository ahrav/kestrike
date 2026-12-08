//! Session inputs pair the model copy with an instance. Replay uses its declared bindings; other cases
//! apply setting overrides in the constants' declaration order.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::dispatch::Module;
use super::{
    Case, Command, DISPATCH, Family, InputTexts, Refusal, Traces, session_argv, session_cases,
};
use crate::json::{Object, Value};
use crate::{classes, fixtures, python, text::newlines};

const CONSTANTS: &[(&str, &str)] = &[
    ("CLIENTS", r#"Set("c1", "c2")"#),
    ("BOOTS", "2"),
    ("REKEYS", "1"),
    ("FAULTS", "2"),
    ("CAP_TO_OWNER", "2"),
    ("CAP_TO_CLIENT", "1"),
    ("COPIES", "2"),
    ("REPEATS", "2"),
];

pub(super) const FAMILY: Family = Family {
    constants: CONSTANTS,
    module: &Module {
        witness_model: Some("session.qnt"),
        cases: session_cases::cases,
    },
    inputs,
    argv: session_argv::command,
    binds_traces: Traces::None,
};

fn read(path: &Path) -> Result<String, Refusal> {
    let failed = |e| Refusal(format!("{}: {e}", path.display()));
    let mut file = File::open(path).map_err(failed)?;
    let mut text = String::new();
    let read = file.read_to_string(&mut text);
    fixtures::close(file).map_err(failed)?;
    read.map(|_| newlines(text)).map_err(failed)
}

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

pub(super) fn apply_mutations(case: &Case, mut text: String) -> Result<String, Refusal> {
    let f = case.fields();
    for (old, new) in &f.mutations {
        let n = text.matches(old).count();
        if n != 1 {
            return Err(Refusal(format!(
                "{}: mutation target count is {n}, expected 1",
                f.name
            )));
        }
        text = text.replace(old, new);
    }
    Ok(text)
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

fn inputs(case: &Case, source: &Path) -> Result<InputTexts, Refusal> {
    let model = apply_mutations(case, read(&source.join("session.qnt"))?)?;
    let second = if case.fields().command == Command::Replay {
        (
            "replay.qnt",
            replay_instance(read(&source.join("replay.qnt"))?)?,
        )
    } else {
        ("case.qnt", instance(case)?)
    };
    Ok(vec![
        ("session.qnt".into(), model),
        (second.0.into(), second.1),
    ])
}
