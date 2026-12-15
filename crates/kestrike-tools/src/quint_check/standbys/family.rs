//! `inputs` reads `standbys.qnt` from the caller's source directory and pairs the case's instance of it with
//! `case.qnt`, which binds every constant of the family and lays the case's settings over the family's values.

use std::ffi::{OsStr, OsString};
use std::path::Path;

use super::cases::family_cases;
use super::reduce::{Names, instance, model};
use super::roots::CONSTANT_BINDINGS;
use crate::fixtures::case::{grouped, module};
use crate::quint_check::dispatch::Module;
use crate::quint_check::{Case, Command, Family, InputTexts, Refusal, Traces, forms};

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
    binds_traces: Traces::Bound(|_| super::declaration()),
};

pub(super) fn inputs(case: &Case, source: &Path) -> Result<InputTexts, Refusal> {
    let f = case.fields();
    let original = model(source, "standbys.qnt")?;
    let text = instance(case, &original, None, Names::Shared)?;
    let bindings = forms::bindings(CONSTANT_BINDINGS, case);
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
