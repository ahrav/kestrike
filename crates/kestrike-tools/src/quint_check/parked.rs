//! Parked cases bound each reach case at twelve actions, check six directed runs and add one mutant
//! for each listed invariant.

use super::dispatch::Module;
use super::{Case, Family, Refusal, Traces, forms};
use crate::fixtures::case::grouped;
use crate::json::Integer;

#[cfg(test)]
#[path = "parked_tests.rs"]
mod tests;

const FAMILY_NAME: &str = "parked";
const BOUND: &str = "12";

#[rustfmt::skip]
const WITNESSES: [&str; 26] = [
    "witnessPlaced", "witnessFollowed", "witnessUntracked", "witnessTaken", "witnessPlaceFreed", "witnessOwed",
    "witnessOweEmpty", "witnessOweAll", "witnessDepartedFollowers", "witnessDepartedAll", "witnessDepartedNone",
    "witnessOweFillFollowers", "witnessOweFillAll", "witnessPending", "witnessElapsed", "witnessCheckStarts",
    "witnessCheckOwesAll", "witnessAdmissionChanged", "witnessHalfShare", "witnessChecked", "witnessCheckContinues",
    "witnessVisited", "witnessVisitWraps", "witnessAllowanceSpent", "witnessIdlePass", "witnessPassEnds",
];

const PASS: &[&str] = &["beginPass(true)", "beginVisits"];

/// A recipe is the concatenation of its parts.
type Parts = &'static [&'static [&'static str]];

#[rustfmt::skip]
const RUNS: [(&str, Parts, &str); 6] = [
    ("parked-run-allowance",
        &[&["park(0, 0)", "park(1, 1)", "park(2, 2)", "park(3, 3)"], PASS,
          &["visit", "take(0)", "visit", "take(1)", "visit", "take(2)", "visit", "endPass"], PASS,
          &["visit", "take(3)", "endPass"]],
        "parkedSlots(t) == Set() and t.due == Set() and t.cursor == 4 and t.visits == 1"),
    ("parked-run-departure",
        &[&["park(0, 0)", "park(2, 1)", "park(3, 1)"], PASS, &["visit", "visit", "visit", "endPass", "departed(1)"]],
        r#"t.ev.res == "followers" and t.due == Set(2, 3)"#),
    ("parked-run-check",
        &[&["park(1, 1)", "park(3, 3)", "park(2, 2)", "beginPass(true)", "check", "notePending(1)", "check",
            "oweFillOf(3)", "beginVisits", "visit", "visit", "endPass", "beginPass(true)", "check",
            "beginVisits", "visit", "visit", "endPass"]],
        r#"t.due == Set() and t.checking == Set() and not(t.elapsed) and t.ev.act == "endPass""#),
    ("parked-run-untracked",
        &[&["park(0, 0)", "park(1, 1)", "park(2, 2)", "park(3, 3)", "park(4, 4)"], PASS,
          &["visit", "visit", "visit", "endPass"], PASS, &["visit", "visit", "endPass", "elapse", "beginPass(true)"]],
        "t.due == parkedSlots(t) and t.checking == Set() and untracked(t) == Set(4)"),
    ("parked-run-admission",
        &[&["park(0, 0)", "park(2, 2)"], PASS,
          &["visit", "visit", "endPass", "beginPass(false)", "beginVisits", "visit", "visit", "endPass"]],
        "t.due == Set() and t.cursor == 3 and not(t.admits)"),
    ("parked-run-owedAtStart",
        &[&["park(0, 0)"], PASS, &["visit", "owe(0)", "visit"]],
        r#"t.ev.res == "none" and t.due == Set(0) and t.visits == 1 and not(witnessAllowanceSpent)"#),
];

/// Each mutant's first field is the invariant that rejects it.
#[rustfmt::skip]
const MUTANTS: [(&str, Parts, forms::Mutation); 5] = [
    ("WithinWake", &[&["park(0, 0)", "park(2, 2)", "park(4, 4)", "park(1, 0)"], PASS, &["visit", "visit", "visit", "visit"]],
        ("pass: if (WAKE < limit) WAKE else limit,", "pass: limit,")),
    ("OncePerPass", &[&["park(0, 0)", "park(2, 2)"], PASS, &["visit", "owe(0)", "visit", "visit"]],
        ("val limit = t.visits + t.due.size()", "val limit = WAKE")),
    ("OwedIsParked", &[&["park(0, 0)", "park(2, 2)"], PASS, &["visit", "owe(0)", "take(0)"]],
        ("places: t.places.set(slot, -1), due: t.due.exclude(Set(slot)),", "places: t.places.set(slot, -1),")),
    ("DepartureOwesFollowers",
        &[&["park(0, 0)", "park(1, 1)", "park(2, 2)", "park(3, 3)", "park(4, 4)"], PASS,
          &["visit", "visit", "visit", "endPass"], PASS, &["visit", "visit", "endPass", "departed(0)"]],
        ("      t' = if (untracked(t) != Set()) {...owedAll(t), ev: event(\"departed\", \"all\", fill)}\n        else if (k != Set())",
         "      t' = if (k != Set())")),
    ("OnlyOwedVisited",
        &[&["park(0, 0)", "park(2, 2)"], PASS, &["visit", "visit", "endPass", "owe(2)"], PASS, &["visit"]],
        ("val slot = if (ahead != Set()) lowest(ahead) else lowest(t.due)", "val slot = lowest(parkedSlots(t))")),
];

/// The mutants whose violating trace ends at the second `visit` of their recipe. In the recipe of
/// `OnlyOwedVisited` the first visit leaves slot 0 parked but no longer owed; with slot 2 still owed,
/// the mutation's `lowest(parkedSlots(t))` picks slot 0 again at the second visit.
const KILLS: [&str; 1] = ["OnlyOwedVisited"];

/// The violating trace holds the initial state and one state for each action through the second
/// `visit` of `recipe`.
fn kill(name: &str, recipe: &[&str]) -> Result<Integer, Refusal> {
    let mut visits = recipe
        .iter()
        .enumerate()
        .filter(|(_, step)| **step == "visit");
    visits
        .nth(1)
        .map(|(at, _)| Integer::from(at + 2))
        .ok_or_else(|| {
            Refusal(format!(
                "{FAMILY_NAME}-mutant-{name}: the recipe holds no second visit"
            ))
        })
}

fn traces<'k>(
    kills: &[&'k str],
    mutants: &[(&str, Parts, forms::Mutation)],
) -> Result<Vec<(&'k str, Integer)>, Refusal> {
    kills
        .iter()
        .map(|&name| {
            let (_, parts, _) = mutants
                .iter()
                .find(|(invariant, ..)| *invariant == name)
                .ok_or_else(|| {
                    Refusal(format!("{FAMILY_NAME}: the kill {name} names no mutant"))
                })?;
            Ok((name, kill(name, &parts.concat())?))
        })
        .collect()
}

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let traces = traces(&KILLS, &MUTANTS)?;
    let mut cases = vec![forms::typecheck(FAMILY_NAME)?, forms::safety(FAMILY_NAME)?];
    for witness in WITNESSES {
        let mut f = forms::reach(FAMILY_NAME, witness)?.fields().clone();
        f.settings.insert("BOUND".into(), BOUND.into());
        cases.push(Case::try_from(f)?);
    }
    for (name, parts, outcome) in RUNS {
        cases.extend(forms::directed(
            FAMILY_NAME,
            name,
            &parts.concat(),
            outcome,
        )?);
    }
    for (invariant, parts, mutation) in MUTANTS {
        let trace = traces
            .iter()
            .find(|(name, _)| *name == invariant)
            .map(|(_, trace)| trace.clone());
        let name = format!("{FAMILY_NAME}-mutant-{invariant}");
        cases.push(forms::mutant(
            FAMILY_NAME,
            name,
            invariant,
            parts,
            mutation,
            trace,
        )?);
    }
    Ok(cases)
}

pub(super) const FAMILY: Family = Family {
    constants: &[("BOUND", BOUND)],
    module: &Module {
        witness_model: None,
        cases,
    },
    inputs: |case, source| forms::instance(case, source, FAMILY_NAME, BOUND, grouped),
    argv: |case, quint, directory, port, _| {
        forms::instance_argv(case, quint, directory, port, FAMILY_NAME)
    },
    binds_traces: Traces::None,
};
