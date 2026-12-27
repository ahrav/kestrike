//! Watchdog cases check `RECIPES[0]` and `RECIPES[1]` as directed runs and add one mutant for each
//! listed invariant.

use super::dispatch::Module;
use super::{Case, Family, Refusal, Traces, forms};
use crate::fixtures::case::grouped;
use crate::json::Integer;
use crate::tools::watchdog_fixtures::RECIPES;

#[cfg(test)]
#[path = "watchdog_tests.rs"]
mod tests;

const FAMILY_NAME: &str = "watchdog";
const BOUND: &str = "8";

#[rustfmt::skip]
const WITNESSES: [&str; 13] = [
    "witnessArmed", "witnessRefused", "witnessRunning", "witnessExpiredDisarm", "witnessPassed", "witnessIdle",
    "witnessWaiting", "witnessPartial", "witnessContained", "witnessEnded", "witnessSecondEpisode",
    "witnessDisarmWinsRace", "witnessIdlePastDeadline",
];

#[rustfmt::skip]
const RUNS: [forms::Run; 2] = [
    (RECIPES[0], "st.expired and st.contained == 1 and witnessRefused and st.waits == 4"),
    (RECIPES[1], "st.expired and st.contained == 1 and st.latched and witnessEnded and st.arms == 2"),
];

/// Each mutant's first field is the invariant that rejects it.
#[rustfmt::skip]
const MUTANTS: [(&str, &[&str], forms::Mutation); 5] = [
    ("ContainsAtMostOnce", &["rearm", "wake(2)", "wake(0)"], (
        "{...s, expired: true, ended: true, contained",
        "{...s, expired: true, ended: false, contained",
    )),
    ("IdleNeverContains", &["wake(3)"], (
        "else if (s.armed == IDLE) {...s, waits",
        "else if (s.armed == IDLE and s.now < DEADLINE) {...s, waits",
    )),
    ("DeadlineFromOwnArm", &["pass(2)", "rearm", "wake(0)"], (
        "armed: st.now, armedAt: st.now",
        "armed: 0, armedAt: st.now",
    )),
    ("ExpiredRefusesRearm", &["rearm", "wake(2)", "rearm"], (
        "st' = if (st.expired) {...st, ev: event(\"rearm\", \"Refused\", 0)}",
        "st' = if (false) {...st, ev: event(\"rearm\", \"Refused\", 0)}",
    )),
    ("WorkerOutlivesDisarm", &["rearm", "disarm"], (
        "armed: IDLE, ev: event(\"disarm\"",
        "armed: IDLE, ended: true, ev: event(\"disarm\"",
    )),
];

/// Each named mutant's rule breaks at the first occurrence of the paired action in its recipe, before
/// the recipe's last action.
const KILLS: [(&str, &str); 1] = [("DeadlineFromOwnArm", "rearm")];

/// The violating trace holds the initial state and one state for each action through the first
/// `action` of `recipe`.
fn kill(name: &str, recipe: &[&str], action: &str) -> Result<Integer, Refusal> {
    let at = recipe.iter().position(|step| *step == action);
    at.map(|at| Integer::from(at + 2)).ok_or_else(|| {
        Refusal(format!(
            "{FAMILY_NAME}-mutant-{name}: the recipe holds no {action}"
        ))
    })
}

fn traces<'k>(
    kills: &[(&'k str, &str)],
    mutants: &[(&str, &[&str], forms::Mutation)],
) -> Result<Vec<(&'k str, Integer)>, Refusal> {
    kills
        .iter()
        .map(|&(name, action)| {
            let (_, recipe, _) = mutants
                .iter()
                .find(|(invariant, ..)| *invariant == name)
                .ok_or_else(|| {
                    Refusal(format!("{FAMILY_NAME}: the kill {name} names no mutant"))
                })?;
            Ok((name, kill(name, recipe, action)?))
        })
        .collect()
}

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = forms::checked(FAMILY_NAME, WITNESSES, &RUNS)?;
    let traces = traces(&KILLS, &MUTANTS)?;
    for (invariant, recipe, mutation) in MUTANTS {
        let trace = traces
            .iter()
            .find(|(name, _)| *name == invariant)
            .map(|(_, trace)| trace.clone());
        let name = format!("{FAMILY_NAME}-mutant-{invariant}");
        cases.push(forms::mutant(
            FAMILY_NAME,
            name,
            invariant,
            &[recipe],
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
