//! Shared family declarations, model mutations and arguments. Directed cases bind the action count to the recipe length.

use super::{Case, CaseFields, Command, Expected, Refusal};
use crate::{classes, paths, python};
use regex::Regex;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::Path;
use std::sync::LazyLock;

/// Witness names retain their declaration order and duplicates in the normalized model text.
pub(super) fn witnesses(model: &str) -> impl Iterator<Item = &str> {
    static WITNESS: LazyLock<Regex> =
        LazyLock::new(|| classes::compiled(&format!(r"(?m)^  val (witness{}+) =", *python::WORD)));
    WITNESS.captures_iter(model).map(|c| c.extract::<1>().1[0])
}

#[test]
fn witnesses_keep_order_and_duplicates_and_require_a_word_suffix() {
    let model = "  val witness² = 1\n  val witness = 2\n   val witnessExtra = 3\n  val witnessα = 4\n  val witnessa\u{301} = 5\n  val witness² = 6";
    assert_eq!(
        witnesses(model).collect::<Vec<_>>(),
        ["witness²", "witnessα", "witness²"]
    );
}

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

/// Callers provide the full safety-case name; its `-reached` companion shares the recipe and bound.
pub fn directed(
    family: &str,
    name: &str,
    recipe: &[&str],
    outcome: &str,
) -> Result<[Case; 2], Refusal> {
    let mut run = declaration(family, name.into());
    let len = recipe.len();
    run.recipe = recipe.iter().map(|&action| action.into()).collect();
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

/// Each mutation requires one non-overlapping match in the text produced by earlier mutations.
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

/// The config path omits `.` components and preserves an initial double slash. An absent port
/// still contributes an endpoint argument: `127.0.0.1:None`.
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
        OsString::from_vec(paths::pure_bytes(&paths::join(
            directory.as_os_str().as_bytes(),
            b"tlc.json",
        ))),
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
