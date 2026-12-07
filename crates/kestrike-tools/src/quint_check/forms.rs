//! A directed run checks safety before reachability. Both cases bind the action count to the recipe length.

use super::{Case, CaseFields, Command, Expected, Refusal};
use std::ffi::{OsStr, OsString};
use std::path::Path;

fn declaration(family: &str, name: String) -> CaseFields {
    CaseFields {
        family: family.into(),
        ..CaseFields::new(name)
    }
}

pub fn typecheck(family: &str) -> Result<Case, Refusal> {
    let mut f = declaration(family, format!("{family}-typecheck"));
    f.command = Command::Typecheck;
    Case::try_from(f)
}

pub fn safety(family: &str) -> Result<Case, Refusal> {
    let mut f = declaration(family, format!("{family}-safety"));
    f.invariant = Some("safety".into());
    Case::try_from(f)
}

pub fn reach(family: &str, witness: &str) -> Result<Case, Refusal> {
    let mut f = declaration(family, format!("{family}-reach-{witness}"));
    f.invariant = Some("unreached".into());
    f.expected = Expected::Violation;
    f.extra = format!("  val unreached = not({witness})\n");
    Case::try_from(f)
}

pub fn directed(
    family: &str,
    name: &str,
    recipe: &[String],
    outcome: &str,
) -> Result<[Case; 2], Refusal> {
    let mut run = declaration(family, name.into());
    let len = recipe.len();
    run.recipe = recipe.to_vec();
    run.settings.insert("BOUND".into(), len.to_string());
    let mut reached = run.clone();
    run.invariant = Some("runSafety".into());
    run.extra = format!("  val runSafety = safety and (turn == {len} implies ({outcome}))\n");
    reached.name.push_str("-reached");
    reached.expected = Expected::Violation;
    reached.invariant = Some("runWitness".into());
    reached.extra = format!("  val runWitness = not(turn == {len} and ({outcome}))\n");
    Ok([Case::try_from(run)?, Case::try_from(reached)?])
}

pub fn mutate(case: &Case, mut text: String) -> Result<String, Refusal> {
    let f = case.fields();
    for (old, new) in &f.mutations {
        if text.matches(old).count() != 1 {
            return Err(Refusal(format!(
                "{}: mutation target is not unique",
                f.name
            )));
        }
        text = text.replace(old, new);
    }
    Ok(text)
}

pub fn typecheck_argv(quint: &OsStr, model_file: &str) -> Vec<OsString> {
    vec![quint.into(), "typecheck".into(), model_file.into()]
}

pub fn verify_argv(
    quint: &OsStr,
    directory: &Path,
    port: Option<u16>,
    main: &str,
    invariant: &str,
    step: Option<&str>,
) -> Vec<OsString> {
    let endpoint = format!(
        "127.0.0.1:{}",
        port.map_or_else(|| "None".into(), |p| p.to_string())
    );
    let mut argv = vec![
        quint.into(),
        "verify".into(),
        "case.qnt".into(),
        "--main".into(),
        main.into(),
        "--server-endpoint".into(),
        endpoint.into(),
        "--backend".into(),
        "tlc".into(),
        "--tlc-config".into(),
        directory.join("tlc.json").into(),
        "--invariant".into(),
        invariant.into(),
    ];
    if let Some(step) = step {
        argv.extend(["--step".into(), step.into()]);
    }
    argv
}

pub fn replay_argv(test: &str) -> Vec<OsString> {
    [
        "cargo",
        "test",
        "-p",
        "kestrike",
        "--lib",
        "--",
        "--ignored",
        "--exact",
        test,
        "--nocapture",
    ]
    .into_iter()
    .map(Into::into)
    .collect()
}
