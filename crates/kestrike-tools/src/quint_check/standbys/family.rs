use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::Read;
use std::path::Path;

use super::cases::family_cases;
use super::reduce::{entries, mutated, prune};
use super::roots::{CONSTANT_BINDINGS, CONSTANTS};
use crate::fixtures::case::{grouped, module};
use crate::quint_check::dispatch::Module;
use crate::quint_check::{Case, Command, Family, InputTexts, Refusal, Traces, forms};
use crate::text::newlines;

pub(super) const REPLAY_TEST: &str =
    "failover::reconcile_tests::standbys_replay::generated_standbys_traces_replay";

pub(in crate::quint_check) const FAMILY: Family = Family {
    constants: CONSTANT_BINDINGS,
    module: &Module {
        witness_model: None,
        cases: |_| family_cases(),
    },
    inputs,
    argv,
    binds_traces: Traces::Pending,
};

fn model(path: &Path) -> Result<String, Refusal> {
    let failed = |e| Refusal(format!("{}: {e}", path.display()));
    let mut file = File::open(path).map_err(failed)?;
    let mut text = String::new();
    let read = file.read_to_string(&mut text);
    crate::fixtures::close(file).map_err(failed)?;
    read.map(|_| newlines(text)).map_err(failed)
}

pub(super) fn inputs(case: &Case, source: &Path) -> Result<InputTexts, Refusal> {
    let f = case.fields();
    let original = model(&source.join("standbys.qnt"))?;
    let mut text = mutated(&original, &f.mutations, &f.name)?;
    if !matches!(f.command, Command::Typecheck | Command::Replay) {
        let keep = entries(case);
        text = prune(&text, &keep, &f.name)?;
        for at in 0..f.mutations.len() {
            let others = f.mutations.iter().take(at).chain(&f.mutations[at + 1..]);
            let others = mutated(&original, others, &f.name).map_err(|_| {
                Refusal(format!(
                    "{}: mutation {} cannot be left out: a later mutation needs it",
                    f.name,
                    at + 1
                ))
            })?;
            if prune(&others, &keep, &f.name)? == text {
                return Err(Refusal(format!(
                    "{}: mutation {} changes no item of the case's instance",
                    f.name,
                    at + 1
                )));
            }
        }
    }
    let mut settings = CONSTANTS.clone();
    for (name, value) in f.settings.entries() {
        settings.insert(name.clone(), value.clone());
    }
    let bindings = settings
        .entries()
        .iter()
        .map(|(name, value)| format!("{name} = {value}"))
        .collect::<Vec<_>>()
        .join(", ");
    let recipe: Vec<&str> = f.recipe.iter().map(String::as_str).collect();
    let extra = format!("{}{}", f.extra, grouped(Some(&recipe)));
    let instance = module("standbysCase", "standbys", &bindings, &extra);
    Ok(vec![
        ("standbys.qnt".into(), text),
        ("case.qnt".into(), instance),
    ])
}

pub(super) fn argv(
    case: &Case,
    quint: &OsStr,
    directory: &Path,
    port: Option<u16>,
    _model: Option<&str>,
) -> Result<Vec<OsString>, Refusal> {
    let f = case.fields();
    Ok(match f.command {
        Command::Replay => forms::replay_argv(REPLAY_TEST),
        Command::Typecheck => forms::typecheck_argv(quint, "standbys.qnt"),
        Command::Tlc | Command::Simulate => {
            let step = if f.recipe.is_empty() {
                f.step.as_deref().filter(|step| !step.is_empty())
            } else {
                Some("recipe")
            };
            let invariant = f.invariant.as_deref().ok_or_else(|| {
                Refusal(format!(
                    "{}: the standbys command names no invariant",
                    f.name
                ))
            })?;
            forms::verify_argv(quint, directory, port, "standbysCase", invariant, step)
        }
    })
}
