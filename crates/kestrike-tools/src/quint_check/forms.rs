//! Shared family declarations, model mutations and arguments. Directed cases bind the action count to the recipe length.

use super::{
    Case, CaseFields, Command, Declaration, Depth, Expected, InputTexts, Refusal, Settings, Trace,
};
use crate::json::{Integer, Object, Value};
use crate::{classes, fixtures, paths, python};
use regex::Regex;
use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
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

pub fn opening_end(model: &[u8]) -> usize {
    const CLOSE: &[u8] = b"\n}\n";
    let close = model.windows(CLOSE.len()).position(|at| at == CLOSE);
    let further = |end: &usize| {
        let mut lines = model[*end..].split(|&byte| byte == b'\n');
        lines.any(|line| line.starts_with(b"module "))
    };
    close
        .map(|at| at + CLOSE.len())
        .filter(further)
        .unwrap_or(model.len())
}

pub(crate) fn is_copy(input: &str, file: &str) -> bool {
    input == file || input == &file[..opening_end(file.as_bytes())]
}

#[test]
fn a_model_s_first_module_ends_behind_its_closing_line_only_where_a_further_module_follows() {
    let one = "/// The head.\nmodule one {\n  val a = {\n  }\n}\n";
    let ends = |text: &str| opening_end(text.as_bytes());
    for alone in [one, "", "module one {}\n", "module one {\n}"] {
        assert_eq!(ends(alone), alone.len(), "{alone:?}");
    }
    for behind in ["// a module line\n", "\n  module two {\n}\n"] {
        let text = format!("{one}{behind}");
        assert_eq!(ends(&text), text.len(), "{behind:?} opens no module");
    }
    let further = "\n/// The next.\nmodule two {\n}\n";
    let both = format!("{one}{further}");
    assert_eq!(ends(&both), one.len());
    assert_eq!(ends(&format!("{both}{further}")), one.len());
    assert!(is_copy(&both, &both) && is_copy(one, &both));
    for other in [further, "", one.trim_end()] {
        assert!(!is_copy(other, &both), "{other:?}");
    }
}

/// The committed traces under `directory`, recorded under `key` of their `#meta`: one trace of `model` for each name and
/// recipe, which binds by the recipe, its count of steps and the model's digest.
pub(super) fn recipe_traces<'n, R: AsRef<str>>(
    (directory, key, model): (&str, &str, &str),
    recipes: impl IntoIterator<Item = (&'n str, impl AsRef<[R]>)>,
) -> Result<Declaration, Refusal> {
    let trace = |(name, recipe): (&'n str, _)| {
        let recipe: &[R] = AsRef::as_ref(&recipe);
        let actions = recipe
            .iter()
            .map(|action| Value::String(action.as_ref().into()));
        let mut metadata = Object::new();
        metadata.insert("recipe", Value::Array(actions.collect()));
        metadata.insert("steps", Value::Integer(Integer::from(recipe.len())));
        Trace::new(name, model, metadata)
    };
    let traces = recipes
        .into_iter()
        .map(trace)
        .collect::<Result<Vec<_>, _>>()?;
    Declaration::new(directory, key, traces)
}

pub(super) fn declaration(family: &str, name: String) -> CaseFields {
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
/// The companion's witness holds at the turn the recipe's last action reaches, so it declares a violating
/// trace of the recipe's length plus one states: the initial state and the state after each action.
///
/// # Errors
///
/// For an empty `recipe`, `directed` returns a `Refusal` containing `name`. An empty recipe would place
/// the companion's witness at turn 0, the initial state.
pub fn directed(
    family: &str,
    name: &str,
    recipe: &[&str],
    outcome: &str,
) -> Result<[Case; 2], Refusal> {
    if recipe.is_empty() {
        return Err(Refusal(format!(
            "{name}: a directed run takes a recipe of one action or more"
        )));
    }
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
    reached.trace = Some(Integer::from(len + 1));
    reached.extra = format!("  val runWitness = not(turn == {len} and ({outcome}))\n");
    Ok([Case::try_from(run)?, Case::try_from(reached)?])
}

/// Each mutation requires one non-overlapping match in the text produced by earlier mutations.
pub fn mutate(case: &Case, text: String) -> Result<String, Refusal> {
    let f = case.fields();
    mutated(&f.name, text, &f.mutations)
}

pub(super) fn mutated<'m>(
    case: &str,
    text: String,
    mutations: impl IntoIterator<Item = &'m (String, String)>,
) -> Result<String, Refusal> {
    replaced(text, mutations).map_err(|_| Refusal(format!("{case}: mutation target is not unique")))
}

/// Applies `mutations` in order, each to the text the earlier ones leave.
///
/// # Errors
///
/// The count of non-overlapping matches of the first target that does not occur exactly once.
pub(super) fn replaced<'m>(
    mut text: String,
    mutations: impl IntoIterator<Item = &'m (String, String)>,
) -> Result<String, usize> {
    for (old, new) in mutations {
        let count = text.matches(old.as_str()).count();
        if count != 1 {
            return Err(count);
        }
        text = text.replace(old.as_str(), new);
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

pub(super) fn temporal_argv(
    quint: &OsStr,
    directory: &Path,
    port: Option<u16>,
    main: &str,
    property: &str,
    step: Option<&str>,
) -> Vec<OsString> {
    let mut argv = verify_argv(quint, directory, port, main, property, step);
    if let Some(flag) = argv.iter_mut().skip(1).find(|arg| *arg == "--invariant") {
        *flag = "--temporal".into();
    }
    argv
}

pub fn replay_argv(test: &str) -> Vec<OsString> {
    target_replay_argv(&["--lib"], test)
}

pub fn target_replay_argv(target: &[&str], test: &str) -> Vec<OsString> {
    [
        &["cargo", "test", "-p", "kestrike"],
        target,
        &["--", "--ignored", "--exact", test, "--nocapture"],
    ]
    .concat()
    .into_iter()
    .map(Into::into)
    .collect()
}

/// A fixture row's name and recipe, paired with the outcome that holds at the recipe's last turn.
pub(super) type Run = ((&'static str, &'static [&'static str]), &'static str);

/// A target text of the model and its replacement.
pub(super) type Mutation = (&'static str, &'static str);

/// Returns the [`witnesses`] of `model`, the text the dispatch read for a family that names its
/// witness model, and refuses with the family's name where `model` is `None`.
pub(super) fn model_witnesses<'m>(
    family: &str,
    model: Option<&'m str>,
) -> Result<impl Iterator<Item = &'m str> + use<'m>, Refusal> {
    model
        .map(witnesses)
        .ok_or_else(|| Refusal(format!("{family}: the cases need the model's text")))
}

/// Returns the typecheck, safety and reach cases, then each run's two [`directed`] cases. Each run
/// is named `<family>-run-` followed by its row's name with every `_` replaced by `-`.
pub(super) fn checked<'w>(
    family: &str,
    witnesses: impl IntoIterator<Item = &'w str>,
    runs: &[Run],
) -> Result<Vec<Case>, Refusal> {
    let mut cases = vec![typecheck(family)?, safety(family)?];
    for witness in witnesses {
        cases.push(reach(family, witness)?);
    }
    for &((row, recipe), outcome) in runs {
        let name = format!("{family}-run-{}", row.replace('_', "-"));
        cases.extend(directed(family, &name, recipe, outcome)?);
    }
    Ok(cases)
}

/// `bounded` selects cases by name. It sets the depth of `<family>-safety` to `Depth::after(bound)`, and the
/// `after` of `<family>-reach-<witness>` to 1 for each name in `witnesses`. It returns every other case
/// unchanged and keeps the order of `cases`.
///
/// # Errors
///
/// `bounded` returns a `Refusal` if a selected name repeats, if `Case::try_from` rejects the updated fields,
/// or if the count of distinct selected names differs from `1 + witnesses.len()`.
pub(super) fn bounded(
    family: &str,
    bound: &str,
    witnesses: &[&str],
    mut cases: Vec<Case>,
) -> Result<Vec<Case>, Refusal> {
    let bound: u64 = bound
        .parse()
        .expect("a family's bound is a decimal literal");
    let safety = format!("{family}-safety");
    let reach = format!("{family}-reach-");
    let mut given = BTreeSet::new();
    for case in &mut cases {
        let mut fields = case.fields().clone();
        let witness = fields.name.strip_prefix(&reach);
        if fields.name == safety {
            fields.depth = Some(Depth::after(&Integer::from(bound)));
        } else if witness.is_some_and(|witness| witnesses.contains(&witness)) {
            fields.after = Some(Integer::from(1u64));
        } else {
            continue;
        }
        if !given.insert(fields.name.clone()) {
            return Err(Refusal(format!(
                "{}: the case is listed twice",
                fields.name
            )));
        }
        *case = Case::try_from(fields)?;
    }
    if given.len() != 1 + witnesses.len() {
        return Err(Refusal(format!(
            "{family}: {} cases take a bound, not the safety case and the reach case of each of the {} \
             witnesses",
            given.len(),
            witnesses.len()
        )));
    }
    Ok(cases)
}

/// The mutant's recipe is the concatenation of `parts`, and its `BOUND` setting is that recipe's length.
pub(super) fn mutant(
    family: &str,
    name: String,
    invariant: &str,
    parts: &[&[&str]],
    (old, new): (&str, &str),
    trace: Option<Integer>,
) -> Result<Case, Refusal> {
    let mut f = declaration(family, name);
    f.recipe = parts.concat().into_iter().map(Into::into).collect();
    f.settings
        .insert("BOUND".into(), f.recipe.len().to_string());
    f.invariant = Some(invariant.into());
    f.expected = Expected::Violation;
    f.mutations = vec![(old.into(), new.into())];
    f.trace = trace;
    Case::try_from(f)
}

/// The fields of a case that takes the recipe of `parts` under `settings` and a `BOUND` of the recipe's length, and
/// ends in a violation of `invariant` at the recipe's last step.
pub(super) fn stepped(
    family: &str,
    name: String,
    invariant: &str,
    settings: &[(&str, &str)],
    parts: &[&[&str]],
) -> Result<CaseFields, Refusal> {
    let recipe: Vec<String> = parts.concat().into_iter().map(String::from).collect();
    let bound = recipe.len().to_string();
    let mut settings = settings.to_vec();
    settings.push(("BOUND", &bound));
    let case = Case::try_from(CaseFields {
        invariant: Some(invariant.into()),
        expected: Expected::Violation,
        trace: Some(Integer::from(recipe.len() + 1)),
        recipe,
        ..declaration(family, name)
    })?;
    Ok(settled(case, &settings)?.fields().clone())
}

pub(super) fn owned(mutations: &[Mutation]) -> Vec<(String, String)> {
    let pair = |&(old, new): &Mutation| (old.to_owned(), new.to_owned());
    mutations.iter().map(pair).collect()
}

/// Returns `<family>.qnt` after the case's mutations, then `case.qnt` for module `<family>Case`.
///
/// # Errors
///
/// `instance` returns a `Refusal` naming the model path if opening, reading, closing, or UTF-8
/// decoding fails. It returns a mutation refusal if a target occurs zero or multiple times.
pub(super) fn instance(
    case: &Case,
    source: &Path,
    family: &str,
    bound: &str,
    frame: fn(Option<&[&str]>) -> String,
) -> Result<InputTexts, Refusal> {
    let bindings = format!("BOUND = {}", setting(case, "BOUND", bound));
    framed(case, source, family, &bindings, frame)
}

/// Returns `<family>.qnt` after the case's mutations, then `case.qnt` for module `<family>Case`.
/// The model's CRLF and lone CR read as LF before the mutations apply, and `frame` receives the
/// case's recipe, an empty slice for a case without one. `bindings` stands as given between the
/// parentheses of the model's import.
///
/// # Errors
///
/// `Refusal` names the model's path when opening, reading, closing or UTF-8 decoding fails, and
/// carries the [`mutate`] refusal for a mutation target that does not occur exactly once.
pub(super) fn framed(
    case: &Case,
    source: &Path,
    family: &str,
    bindings: &str,
    frame: fn(Option<&[&str]>) -> String,
) -> Result<InputTexts, Refusal> {
    framed_with(
        case,
        source,
        family,
        bindings,
        frame,
        super::dispatch::read_model,
    )
}

/// `framed_with` follows [`framed`]'s contract using the supplied model reader.
pub(super) fn framed_with(
    case: &Case,
    source: &Path,
    family: &str,
    bindings: &str,
    frame: fn(Option<&[&str]>) -> String,
    read: impl FnOnce(&Path) -> Result<String, Refusal>,
) -> Result<InputTexts, Refusal> {
    instance_as(
        case,
        source,
        family,
        &format!("{family}Case"),
        bindings,
        frame,
        read,
    )
}

/// `instance_as` is [`framed`] with `case.qnt` for module `main`. [`paths::pure_bytes`] strips `.`
/// components from `<source>/<family>.qnt` before the model opens.
pub(super) fn instance_as(
    case: &Case,
    source: &Path,
    family: &str,
    main: &str,
    bindings: &str,
    frame: fn(Option<&[&str]>) -> String,
    read: impl FnOnce(&Path) -> Result<String, Refusal>,
) -> Result<InputTexts, Refusal> {
    let file = format!("{family}.qnt");
    let path = pure_joined(source, &file);
    let text = mutate(case, read(&path)?)?;
    let f = case.fields();
    let recipe: Vec<&str> = f.recipe.iter().map(String::as_str).collect();
    let extra = f.extra.clone() + &frame(Some(&recipe));
    let instance = fixtures::case::module(main, family, bindings, &extra);
    Ok(vec![(file, text), ("case.qnt".into(), instance)])
}

/// `text` without the lines that open with `///`. Quint repeats each doc comment of a case's copy in the string
/// it hands the checker, twice in its table and once in its modules, and the checker's server reads at most
/// 20,000,000 characters of that string.
pub(super) fn undocumented(text: &str) -> String {
    let kept = text
        .split('\n')
        .filter(|line| !line.trim_start().starts_with("///"));
    kept.collect::<Vec<_>>().join("\n")
}

/// `pure_joined` strips `.` components before the model reader receives the path.
pub(super) fn pure_joined(base: &Path, tail: impl AsRef<OsStr>) -> PathBuf {
    let joined = paths::join(base.as_os_str().as_bytes(), tail.as_ref().as_bytes());
    PathBuf::from(OsString::from_vec(paths::pure_bytes(&joined)))
}

pub(super) fn setting<'c>(case: &'c Case, name: &str, default: &'c str) -> &'c str {
    case.fields()
        .settings
        .entries()
        .iter()
        .find(|(key, _)| key == name)
        .map_or(default, |(_, value)| value.as_str())
}

/// `bindings` formats `constants` in table order as `name = value`. A matching case setting
/// replaces the value at its constant's place, and settings that name no constant follow in the
/// case's order.
pub(super) fn bindings(constants: &[(&str, &str)], case: &Case) -> String {
    binding_text(&Settings::overlaid(constants, &case.fields().settings))
}

pub(super) fn binding_text(merged: &Settings) -> String {
    let pairs: Vec<String> = merged
        .entries()
        .iter()
        .map(|(name, value)| format!("{name} = {value}"))
        .collect();
    pairs.join(", ")
}

/// An empty `settings` returns `case` as given. Otherwise each setting keeps the position of a name
/// already present, and the result passes [`Case`]'s validation again.
pub(super) fn settled(case: Case, settings: &[(&str, &str)]) -> Result<Case, Refusal> {
    if settings.is_empty() {
        return Ok(case);
    }
    let mut f = case.fields().clone();
    for &(name, value) in settings {
        f.settings.insert(name.into(), value.into());
    }
    Case::try_from(f)
}

/// `Command::Typecheck` checks `<family>.qnt`; every other command verifies the case's invariant in
/// `<family>Case`, with `--step recipe` when the case's recipe is nonempty.
pub(super) fn instance_argv(
    case: &Case,
    quint: &OsStr,
    directory: &Path,
    port: Option<u16>,
    family: &str,
) -> Result<Vec<OsString>, Refusal> {
    let f = case.fields();
    if f.command == Command::Typecheck {
        return Ok(typecheck_argv(quint, &format!("{family}.qnt")));
    }
    let Some(invariant) = f.invariant.as_deref() else {
        let reason = match f.step.as_deref().filter(|step| !step.is_empty()) {
            Some(step) if f.command == Command::Tlc => format!("drops the case's step {step}"),
            _ => "needs an invariant".into(),
        };
        return Err(Refusal(format!(
            "{}: the {family} command {reason}",
            f.name
        )));
    };
    let main = format!("{family}Case");
    let step = (!f.recipe.is_empty()).then_some("recipe");
    Ok(verify_argv(quint, directory, port, &main, invariant, step))
}
