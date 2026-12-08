use std::ffi::{OsStr, OsString};
use std::path::Path;

use super::cases::family_cases;
use super::reduce::{entries, prune};
use super::roots::CONSTANT_BINDINGS;
use crate::fixtures::case::{grouped, module};
use crate::quint_check::dispatch::Module;
use crate::quint_check::{Case, Command, DISPATCH, Family, InputTexts, Refusal, forms};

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
    binds_traces: true,
};

pub(super) fn inputs(case: &Case, source: &Path) -> Result<InputTexts, Refusal> {
    let f = case.fields();
    let original = forms::read_model(&source.join("standbys.qnt"))?;
    let mut text = forms::mutate(&f.name, original.clone(), &f.mutations)?;
    if !matches!(f.command, Command::Typecheck | Command::Replay) {
        let keep = entries(case);
        text = prune(&text, &keep, &f.name)?;
        for at in 0..f.mutations.len() {
            let others = f.mutations.iter().take(at).chain(&f.mutations[at + 1..]);
            let others = forms::mutate(&f.name, original.clone(), others).map_err(|_| {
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
    let bindings = DISPATCH
        .constants(case)?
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
