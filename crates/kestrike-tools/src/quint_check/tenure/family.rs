//! `inputs` reads `tenure.qnt` from the caller's source directory.

use std::ffi::{OsStr, OsString};
use std::path::Path;

use super::cases::family_cases;
use super::head::CONSTANTS;
use crate::fixtures::case::{grouped, module};
use crate::quint_check::dispatch::Module;
use crate::quint_check::standbys::reduce::{Names, instance, model};
use crate::quint_check::{Case, Command, Family, InputTexts, Refusal, Traces, forms};

pub(super) const REPLAY_TEST: &str =
    "failover::tenure_replay_tests::generated_tenure_traces_replay";
const OWN_INIT: &str = "action caseInit";

pub(in crate::quint_check) const FAMILY: Family = Family {
    constants: CONSTANTS,
    module: &Module {
        witness_model: None,
        cases: |_| family_cases(),
    },
    inputs,
    argv,
    binds_traces: Traces::Pending,
};

pub(super) fn inputs(case: &Case, source: &Path) -> Result<InputTexts, Refusal> {
    let f = case.fields();
    let original = model(source, "tenure.qnt")?;
    let text = instance(case, &original, Some(OWN_INIT), Names::TypesApart)?;
    let given = f
        .settings
        .entries()
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()));
    let bound = given
        .chain(CONSTANTS.iter().copied())
        .find(|&(name, _)| name == "BOUND");
    let refusal = || Refusal(format!("{}: the tenure constants hold no BOUND", f.name));
    let (_, bound) = bound.ok_or_else(refusal)?;
    let recipe: Vec<&str> = f.recipe.iter().map(String::as_str).collect();
    let extra = format!("{}{}", f.extra, grouped(Some(&recipe)));
    let instance = module("coreCase", "tenure", &format!("BOUND = {bound}"), &extra);
    Ok(vec![
        ("tenure.qnt".into(), text),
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
        Command::Typecheck => forms::typecheck_argv(quint, "tenure.qnt"),
        Command::Tlc | Command::Simulate => {
            let step = if f.recipe.is_empty() {
                f.step.as_deref().filter(|step| !step.is_empty())
            } else {
                Some("recipe")
            };
            let invariant = f.invariant.as_deref().ok_or_else(|| {
                Refusal(format!("{}: the tenure command names no invariant", f.name))
            })?;
            let mut argv = forms::verify_argv(quint, directory, port, "coreCase", invariant, None);
            if f.extra.contains(OWN_INIT) {
                argv.extend(["--init".into(), "caseInit".into()]);
            }
            argv.extend(
                step.into_iter()
                    .flat_map(|step| ["--step".into(), step.into()]),
            );
            argv
        }
    })
}
