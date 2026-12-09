//! Marklog cases check each listed invariant, `RECIPES[0]` to `RECIPES[2]` as directed runs, and
//! one invariant-violation case for each row of [`MUTANTS`]. Two more cases take their mutation
//! from a named row of [`MUTANTS`]. Each marklog case's `case.qnt` holds one recipe branch per turn.

use super::dispatch::Module;
use super::{Case, CaseFields, Expected, Family, Refusal, Traces, forms};
use crate::fixtures::case::turned;
use crate::tools::marklog_fixtures::RECIPES;

#[cfg(test)]
#[path = "marklog_tests.rs"]
mod tests;

const FAMILY_NAME: &str = "marklog";
const BOUND: &str = "6";

const INVARIANTS: [&str; 4] = [
    "MarksFillPrefix",
    "OneSlotPerKey",
    "LoadsBeforeOrAfter",
    "ReturnedMarksAreDurable",
];

#[rustfmt::skip]
const WITNESSES: [&str; 14] = [
    "witnessFirstMark", "witnessRaisedInPlace", "witnessTwoRaisedInPlace", "witnessWhole",
    "witnessNothingRaised", "witnessOutOfKeyOrder", "witnessCrashNothingLanded", "witnessCrashPartlyLanded",
    "witnessCrashAllLanded", "witnessCrashNewMarkLost", "witnessCrashWholeOld", "witnessCrashWholeNew",
    "witnessWrite", "witnessRestart",
];

#[rustfmt::skip]
const RUNS: [forms::Run; 3] = [
    (RECIPES[0], "ev.how == \"inPlace\" and mark == Map(1 -> 2, 2 -> 2, 3 -> 0) and acked == mark"),
    (RECIPES[1], "ev.how == \"whole\" and file[0] == {key: 1, ver: 1} and file[2] == {key: 3, ver: 1}"),
    (RECIPES[2], "file[0] == {key: 2, ver: 2} and file[1] == {key: 1, ver: 1} and mark == acked"),
];

/// Each mutant's name, the invariant it breaks, and the one replacement of the model's text.
#[rustfmt::skip]
const MUTANTS: [(&str, &str, forms::Mutation); 5] = [
    ("two-new-marks-in-place", "MarksFillPrefix", (
        "raised(batch).filter(k => mark.get(k) == 0).size() <= 1",
        "raised(batch).filter(k => mark.get(k) == 0).size() <= 3",
    )),
    ("new-mark-skips-a-slot", "MarksFillPrefix", ("else free + earlier", "else free + earlier + 1")),
    ("held-key-takes-a-new-slot", "OneSlotPerKey", (
        "if (at.size() > 0) at.fold(0, (a, i) => i) else free + earlier",
        "free + earlier",
    )),
    ("whole-replacement-tears", "LoadsBeforeOrAfter", (
        "else if (landed == raised(batch)) whole(risen(batch)) else file",
        "else if (landed == raised(batch)) whole(risen(batch)) else whole(NONE)",
    )),
    ("restart-forgets-the-file", "ReturnedMarksAreDurable", (
        "mark' = marksOf(file), file' = file, acked' = acked, store' = store,",
        "mark' = NONE, file' = file, acked' = acked, store' = store,",
    )),
];

/// The first two turns of `RECIPES[1]`: the crash inside the batch that replaces the file whole.
const TEARS: &[&str] = RECIPES[1].1.split_at(2).0;

fn declaration(name: String, invariant: &str) -> CaseFields {
    CaseFields {
        family: FAMILY_NAME.into(),
        invariant: Some(invariant.into()),
        ..CaseFields::new(name)
    }
}

fn mutation_of(
    mutants: &[(&str, &str, forms::Mutation)],
    name: &str,
) -> Result<(String, String), Refusal> {
    mutants
        .iter()
        .find(|(mutant, ..)| *mutant == name)
        .map(|&(_, _, (old, new))| (old.into(), new.into()))
        .ok_or_else(|| Refusal(format!("{FAMILY_NAME}: no mutant is named {name}")))
}

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = vec![forms::typecheck(FAMILY_NAME)?, forms::safety(FAMILY_NAME)?];
    for invariant in INVARIANTS {
        let name = format!("{FAMILY_NAME}-{invariant}");
        cases.push(Case::try_from(declaration(name, invariant))?);
    }
    for witness in WITNESSES {
        cases.push(forms::reach(FAMILY_NAME, witness)?);
    }
    for ((row, recipe), outcome) in RUNS {
        let name = format!("{FAMILY_NAME}-run-{}", row.replace('_', "-"));
        cases.extend(forms::directed(FAMILY_NAME, &name, recipe, outcome)?);
    }
    for (name, invariant, (old, new)) in MUTANTS {
        let mut f = declaration(format!("{FAMILY_NAME}-mutant-{name}"), invariant);
        f.expected = Expected::Violation;
        f.mutations = vec![(old.into(), new.into())];
        cases.push(Case::try_from(f)?);
    }
    let mut safety = declaration(
        format!("{FAMILY_NAME}-mutant-safety-two-new-marks-in-place"),
        "safety",
    );
    safety.expected = Expected::Violation;
    safety.mutations = vec![mutation_of(&MUTANTS, "two-new-marks-in-place")?];
    cases.push(Case::try_from(safety)?);
    let mut tears = declaration(
        format!("{FAMILY_NAME}-run-whole-replacement-tears"),
        "runSafety",
    );
    tears.expected = Expected::Violation;
    tears.recipe = TEARS.iter().map(|&action| action.into()).collect();
    tears
        .settings
        .insert("BOUND".into(), TEARS.len().to_string());
    tears.mutations = vec![mutation_of(&MUTANTS, "whole-replacement-tears")?];
    tears.extra = format!(
        "  val runSafety = safety and (turn == {} implies true)\n",
        TEARS.len()
    );
    cases.push(Case::try_from(tears)?);
    Ok(cases)
}

pub(super) const FAMILY: Family = Family {
    constants: &[("BOUND", BOUND)],
    module: &Module {
        witness_model: None,
        cases,
    },
    inputs: |case, source| forms::instance(case, source, FAMILY_NAME, BOUND, turned),
    argv: |case, quint, directory, port, _| {
        forms::instance_argv(case, quint, directory, port, FAMILY_NAME)
    },
    binds_traces: Traces::None,
};
