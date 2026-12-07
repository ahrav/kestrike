//! The extent-allocator family covers `quint/extent.qnt` and gives each case's input texts and command.
//! Its cases are the typecheck, `safety` and one reach case per declared witness.
//! Each directed run follows with its `-reached` twin, and one mutant per invariant comes last.
//!
//! The extent, pool and visit families use [`groups`], [`mutant`], [`texts`] and [`argv`] to build
//! cases, input texts and commands. [`texts`] reads the entire model as UTF-8 and normalizes its line
//! ends to line feeds.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::dispatch::{Family, Module};
use super::{Case, CaseFields, Command, Expected, InputTexts, Refusal, forms};
use crate::fixtures::case;
use crate::text::newlines;
use crate::{classes, python};

/// Each `Run` pairs a safety case name and recipe with the predicate its final turn satisfies.
pub(crate) type Run = (&'static str, &'static [&'static str], &'static str);

#[rustfmt::skip]
pub(super) type MutantRow = (&'static str, &'static str, &'static [&'static str], (&'static str, &'static str));

#[cfg(test)]
#[path = "extent_tests.rs"]
pub(super) mod tests;

const BOUND: &str = "15";

pub(super) const FAMILY: Family = Family {
    constants: &[("BOUND", BOUND)],
    module: &Module {
        witness_model: Some("extent.qnt"),
        cases,
    },
    inputs: |case, source| bounded("extent", BOUND, case, source),
    argv: |case, quint, directory, port, _| argv("extent", case, quint, directory, port),
    binds_traces: false,
};

#[rustfmt::skip]
const BEST_FIT: &[&str] = &["reserve(3)", "reserve(2)", "reserve(1)", "release(0, 3)", "reserve(1)"];

#[rustfmt::skip]
pub(crate) const RUNS: [Run; 4] = [
    ("extent-run-bestFit", BEST_FIT,
     "st.ev == {act: \"reserve\", res: \"Indexed\", start: 6, len: 1} and \
      st.index == Set({len: 3, start: 0}, {len: 1, start: 7})"),
    ("extent-run-fullIndexDrop",
     &["reserve(1)", "reserve(1)", "reserve(1)", "reserve(1)", "reserve(1)", "reserve(1)", "release(0, 1)",
       "release(1, 1)", "release(3, 1)", "release(4, 1)"],
     "st.drops == 2 and st.index == Set({len: 2, start: 6}, {len: 2, start: 3}) and \
      runs(st.free) == Set({len: 2, start: 0}, {len: 2, start: 3}, {len: 2, start: 6})"),
    ("extent-run-fallback",
     &["reserve(1)", "reserve(1)", "reserve(1)", "reserve(1)", "reserve(1)", "reserve(1)", "release(0, 1)",
       "release(1, 1)", "release(3, 1)", "release(4, 1)", "reserve(1)", "reserve(1)", "reserve(1)", "reserve(1)",
       "reserve(2)"],
     "st.ev == {act: \"reserve\", res: \"Fallback\", start: 0, len: 2} and st.index == Set() and st.free == Set()"),
    ("extent-run-notHeld", &["reserve(2)", "release(1, 2)", "release(0, 2)", "release(0, 2)"],
     "st.ev.res == \"NotHeld\" and st.free == UNITS and st.index == Set({len: 8, start: 0}) and st.held == Set()"),
];

/// Each row holds a mutant's name, the invariant that rejects it and the recipe that reaches the violation.
/// The final pair specifies the model fragment to replace and its replacement.
#[rustfmt::skip]
const MUTANTS: [MutantRow; 5] = [
    ("extent-mutant-join-keeps-neighbour-key", "IndexNamesMaximalRuns",
     &["reserve(1)", "reserve(1)", "release(0, 1)", "release(1, 1)"],
     ("val apart = {...freed, index: freed.index.exclude(Set({len: start - low, start: low}, \
       {len: high - end, start: end}))}",
      "val apart = freed")),
    ("extent-mutant-split-forgets-remainder", "NoDropsMeansWholeFreeSet", &["reserve(1)"],
     (".union(if (rest.len > 0) Set(rest) else Set())}", "}")),
    ("extent-mutant-full-offer-drops-nothing", "IndexWithinCapacity",
     &["reserve(1)", "reserve(1)", "reserve(1)", "reserve(1)", "release(0, 1)", "release(2, 1)"],
     ("index: s.index.exclude(Set(least(s.index))).union(Set(r))}", "index: s.index.union(Set(r))}")),
    ("extent-mutant-indexed-fit-by-start", "PlacementFollowsFit", BEST_FIT,
     ("val best = least(indexed)", "val best = lowest(indexed)")),
    ("extent-mutant-reservation-leaves-units-free", "HeldDisjoint", &["reserve(1)"],
     ("val taken = {...s, free: s.free.exclude(units({len: n, start: from.start})),",
      "val taken = {...s, free: s.free,")),
];

/// `recipes` gives the writer's directed traces in table order.
/// Each recipe takes its name from the suffix after `extent-run-` in [`RUNS`].
pub(crate) fn recipes() -> Vec<(&'static str, &'static [&'static str])> {
    RUNS.iter()
        .map(|&(name, recipe, _)| (name.strip_prefix("extent-run-").unwrap_or(name), recipe))
        .collect()
}

fn cases(model: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = groups("extent", &witnesses("extent", model)?, &RUNS)?;
    for (name, invariant, recipe, mutation) in MUTANTS {
        cases.push(mutant("extent", name, invariant, recipe, &[], mutation)?);
    }
    Ok(cases)
}

pub(super) fn bounded(
    model: &str,
    default: &str,
    case: &Case,
    source: &Path,
) -> Result<InputTexts, Refusal> {
    let settings = case.fields().settings.entries();
    let bound = settings.iter().find(|(key, _)| key == "BOUND");
    let bindings = format!("BOUND = {}", bound.map_or(default, |(_, value)| value));
    texts(model, &bindings, case, source)
}

static WITNESS: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(&format!(r"(?m)^  val (witness{}+) =", *python::WORD)));

/// `witnesses` returns the names of matching declarations in model order; `groups` creates one reach
/// case per name. `witnesses` refuses a `None` model, and an empty model yields an empty list.
pub(super) fn witnesses<'m>(family: &str, model: Option<&'m str>) -> Result<Vec<&'m str>, Refusal> {
    let model = model
        .ok_or_else(|| Refusal(format!("{family}: the cases need the witness model's text")))?;
    let names = WITNESS.captures_iter(model);
    Ok(names
        .map(|found| found.get(1).expect("the pattern holds one group").as_str())
        .collect())
}

/// `groups` returns the family's typecheck and `safety`, one reach case per witness in order, and the
/// `forms::directed` cases of each run in `runs` order.
pub(super) fn groups(family: &str, witnesses: &[&str], runs: &[Run]) -> Result<Vec<Case>, Refusal> {
    let mut cases = vec![forms::typecheck(family)?, forms::safety(family)?];
    for witness in witnesses {
        cases.push(forms::reach(family, witness)?);
    }
    for &(name, recipe, outcome) in runs {
        cases.extend(forms::directed(family, name, recipe, outcome)?);
    }
    Ok(cases)
}

/// `mutant` expects `recipe` to violate `invariant` once the model's `old` text becomes `new`.
/// `mutant` defaults `BOUND` to `recipe.len()`; for each key, the last entry in `settings` wins.
pub(super) fn mutant(
    family: &str,
    name: &str,
    invariant: &str,
    recipe: &[&str],
    settings: &[(&str, &str)],
    (old, new): (&str, &str),
) -> Result<Case, Refusal> {
    let mut f = CaseFields {
        family: family.into(),
        ..CaseFields::new(name)
    };
    f.invariant = Some(invariant.into());
    f.expected = Expected::Violation;
    f.recipe = recipe.iter().map(|&action| action.into()).collect();
    f.settings.insert("BOUND".into(), recipe.len().to_string());
    for &(key, value) in settings {
        f.settings.insert(key.into(), value.into());
    }
    f.mutations = vec![(old.into(), new.into())];
    Case::try_from(f)
}

/// `texts` returns the model's copy and then `case.qnt`. The copy is `<model>.qnt` under `source` with
/// the case's mutations applied. `case.qnt` is the module `<model>Case`, which imports the model with
/// `bindings` and holds the case's extra definitions and its recipe action.
///
/// # Errors
///
/// `texts` includes the model path in open, read, close and UTF-8 decoding errors. Read errors take
/// precedence over mutation errors.
pub(super) fn texts(
    model: &str,
    bindings: &str,
    case: &Case,
    source: &Path,
) -> Result<InputTexts, Refusal> {
    let file = format!("{model}.qnt");
    let text = forms::mutate(case, read(&source.join(&file))?)?;
    let f = case.fields();
    let recipe: Vec<&str> = f.recipe.iter().map(String::as_str).collect();
    let extra = format!("{}{}", f.extra, case::grouped(Some(&recipe)));
    let instance = case::module(&format!("{model}Case"), model, bindings, &extra);
    Ok(vec![(file, text), ("case.qnt".into(), instance)])
}

/// `read` reports a failed close of the file ahead of a failed read.
fn read(path: &Path) -> Result<String, Refusal> {
    let failed = |error: std::io::Error| Refusal(format!("{}: {error}", path.display()));
    let mut file = File::open(path).map_err(failed)?;
    let mut text = String::new();
    let read = file.read_to_string(&mut text);
    crate::fixtures::close(file).map_err(failed)?;
    read.map(|_| newlines(text)).map_err(failed)
}

pub(super) fn argv(
    model: &str,
    case: &Case,
    quint: &OsStr,
    directory: &Path,
    port: Option<u16>,
) -> Result<Vec<OsString>, Refusal> {
    let f = case.fields();
    if f.command == Command::Typecheck {
        return Ok(forms::typecheck_argv(quint, &format!("{model}.qnt")));
    }
    let invariant = f.invariant.as_deref().ok_or_else(|| {
        Refusal(format!(
            "{}: the {model} command names no invariant",
            f.name
        ))
    })?;
    let step = (!f.recipe.is_empty()).then_some("recipe");
    let main = format!("{model}Case");
    Ok(forms::verify_argv(
        quint, directory, port, &main, invariant, step,
    ))
}
