//! Each family's cases begin with the same four case groups, which [`groups`] gives.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Component, Path, PathBuf};

use super::dispatch::Call;
use super::{Case, Command, Error, Expected, Fields, Pairs, merged, refused};
use crate::fixtures::case::{grouped, module};

pub fn bindings(constants: &[(&str, &str)], settings: &Pairs) -> String {
    merged(constants, settings)
        .iter()
        .map(|(name, value)| format!("{name} = {value}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// `case_text` returns the contents of `case.qnt`: the module `main` importing `model` with the case's
/// constant bindings, followed by the case's extra text and then its recipe, one branch for each distinct
/// action.
pub fn case_text(main: &str, model: &str, constants: &[(&str, &str)], case: &Case) -> String {
    let recipe: Vec<&str> = case.recipe.iter().map(String::as_str).collect();
    let extra = format!("{}{}", case.extra, grouped(Some(&recipe)));
    module(main, model, &bindings(constants, &case.settings), &extra)
}

/// # Errors
///
/// `mutate` returns [`Error::Refused`] when a mutation's target occurs other than once in the text the
/// mutations before it give.
pub fn mutate(case: &Case, mut text: String) -> Result<String, Error> {
    for (old, new) in &case.mutations {
        if text.matches(old.as_str()).count() != 1 {
            return Err(refused(format!(
                "{}: mutation target is not unique",
                case.name
            )));
        }
        text = text.replace(old.as_str(), new);
    }
    Ok(text)
}

fn words(items: &[&str]) -> Vec<OsString> {
    items.iter().map(OsString::from).collect()
}

pub(crate) fn split(words: &str) -> impl Iterator<Item = OsString> + '_ {
    words.split(' ').map(OsString::from)
}

pub fn typecheck(quint: &OsStr, model: &str) -> Vec<OsString> {
    let mut argv = vec![quint.to_owned()];
    argv.extend(words(&["typecheck", model]));
    argv
}

pub fn replay(test: &str) -> Vec<OsString> {
    let mut argv: Vec<OsString> =
        split("cargo test -p kestrike --lib -- --ignored --exact").collect();
    argv.extend([OsString::from(test), OsString::from("--nocapture")]);
    argv
}

/// # Errors
///
/// `endpoint` returns [`Error::Refused`] when `call` supplies no port.
pub fn endpoint(case: &Case, call: &Call<'_>) -> Result<OsString, Error> {
    call.port
        .map(|port| OsString::from(format!("127.0.0.1:{port}")))
        .ok_or_else(|| {
            refused(format!(
                "{}: a tlc case names no port for its argv",
                case.name
            ))
        })
}

/// `tlc_config` joins `tlc.json` to `directory` as `pathlib` writes the path: without `.` components or
/// repeated separators, and with exactly two leading slashes kept.
pub fn tlc_config(directory: &Path) -> OsString {
    let mut path: PathBuf = directory
        .components()
        .filter(|component| *component != Component::CurDir)
        .collect();
    path.push("tlc.json");
    let bytes = directory.as_os_str().as_bytes();
    if bytes.starts_with(b"//") && !bytes.starts_with(b"///") {
        let mut doubled = b"/".to_vec();
        doubled.extend_from_slice(path.as_os_str().as_bytes());
        return OsString::from_vec(doubled);
    }
    path.into_os_string()
}

/// `verify` gives the argv of a TLC verification of the module `main` under the case's invariant, with a
/// trailing `--step recipe` when `case.recipe` is nonempty.
///
/// # Errors
///
/// `verify` returns [`Error::Refused`] when `call` supplies no port or the case names no invariant.
pub fn verify(case: &Case, call: &Call<'_>, main: &str) -> Result<Vec<OsString>, Error> {
    let endpoint = endpoint(case, call)?;
    let Some(invariant) = case.fields().invariant.as_deref() else {
        return Err(refused(format!(
            "{}: the case names no invariant for its argv",
            case.name
        )));
    };
    let mut argv = vec![call.quint.to_owned()];
    argv.extend(words(&[
        "verify",
        "case.qnt",
        "--main",
        main,
        "--server-endpoint",
    ]));
    argv.push(endpoint);
    argv.extend(words(&["--backend", "tlc", "--tlc-config"]));
    argv.push(tlc_config(call.directory));
    argv.extend(words(&["--invariant", invariant]));
    if !case.recipe.is_empty() {
        argv.extend(words(&["--step", "recipe"]));
    }
    Ok(argv)
}
/// A directed run: its case's name, its recipe and the outcome its last action must hold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub name: String,
    pub recipe: Vec<String>,
    pub outcome: String,
}

/// `Words` holds what a family's case groups vary: the settings of each reach case, the expression a reach
/// case's witness must make false, and the settings of a run's two cases.
pub struct Words<'a> {
    pub reach_settings: Pairs,
    pub reach: &'a dyn Fn(&str) -> String,
    pub run_settings: &'a dyn Fn(&Run) -> Pairs,
}

fn not_reached(witness: &str) -> String {
    format!("not({witness})")
}

fn recipe_bound(run: &Run) -> Pairs {
    vec![("BOUND".to_owned(), run.recipe.len().to_string())]
}

impl Default for Words<'_> {
    fn default() -> Self {
        Self {
            reach_settings: Pairs::new(),
            reach: &not_reached,
            run_settings: &recipe_bound,
        }
    }
}

/// `groups` gives the typecheck, the safety case, one reach case for each witness and, for each run, a
/// passing case under `runSafety` and the case `<run>-reached`, whose `runWitness` must fail at the run's
/// last action.
///
/// # Errors
///
/// `groups` returns the first error from [`Case::new`] in case order.
pub fn groups(
    family: &str,
    witnesses: &[String],
    runs: &[Run],
    words: &Words<'_>,
) -> Result<Vec<Case>, Error> {
    let of = |name: String| Fields {
        family: family.to_owned(),
        ..Fields::named(&name)
    };
    let property = |name: String, invariant: &str| Fields {
        invariant: Some(invariant.to_owned()),
        ..of(name)
    };
    let mut fields = vec![
        Fields {
            command: Command::Typecheck,
            ..of(format!("{family}-typecheck"))
        },
        property(format!("{family}-safety"), "safety"),
    ];
    for witness in witnesses {
        fields.push(Fields {
            expected: Expected::Violation,
            settings: words.reach_settings.clone(),
            extra: format!("  val unreached = {}\n", (words.reach)(witness)),
            ..property(format!("{family}-reach-{witness}"), "unreached")
        });
    }
    for run in runs {
        let (turn, outcome) = (run.recipe.len(), &run.outcome);
        fields.push(Fields {
            recipe: run.recipe.clone(),
            settings: (words.run_settings)(run),
            extra: format!("  val runSafety = safety and (turn == {turn} implies ({outcome}))\n"),
            ..property(run.name.clone(), "runSafety")
        });
        fields.push(Fields {
            expected: Expected::Violation,
            recipe: run.recipe.clone(),
            settings: (words.run_settings)(run),
            extra: format!("  val runWitness = not(turn == {turn} and ({outcome}))\n"),
            ..property(format!("{}-reached", run.name), "runWitness")
        });
    }
    fields.into_iter().map(Case::new).collect()
}
