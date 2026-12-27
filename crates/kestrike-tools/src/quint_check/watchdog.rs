//! Each listed invariant rejects one mutant. The deadline-boundary run rejects [`READS_PAST`].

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

/// `AT_DEADLINE` checks that expiry includes the `DEADLINE` boundary.
const AT_DEADLINE: &str = concat!(
    "st.expired and st.contained == 1 and st.now - st.armedAt == DEADLINE and witnessExpiredDisarm ",
    "and not(witnessDisarmWinsRace)",
);

const LATCH: (&str, &[&str]) = ("latch_at_deadline", RECIPES[4].1.split_at(3).0);

/// `LATCH` ends at the first boundary disarm so `LATCHES` checks that disarm before `RECIPES[4]` repeats it.
const LATCHES: &str = "st.expired and st.contained == 1 and st.now - st.armedAt == DEADLINE and witnessDisarmWinsRace";

#[rustfmt::skip]
const RUNS: [forms::Run; 4] = [
    (RECIPES[0], "st.expired and st.contained == 1 and witnessRefused and st.waits == 4"),
    (RECIPES[1], "st.expired and st.contained == 1 and st.latched and witnessEnded and st.arms == 2"),
    (LATCH, LATCHES),
    (RECIPES[4], AT_DEADLINE),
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

/// A disarm that expires a running deadline only when the clock reads past it.
const READS_PAST: forms::Mutation = (
    "s.now - s.armed >= DEADLINE) {...woken(s)",
    "s.now - s.armed > DEADLINE) {...woken(s)",
);

/// `READS_PAST` violates the `runSafety` condition of `RUNS[3]` after the recipe's final action, so the
/// violating trace holds one state more than the recipe holds actions.
fn reads_past() -> Result<Case, Refusal> {
    let ((_, recipe), outcome) = RUNS[3];
    let name = format!("{FAMILY_NAME}-mutant-disarm-reads-past-the-deadline");
    let [run, _] = forms::directed(FAMILY_NAME, &name, recipe, outcome)?;
    let trace = Some(Integer::from(recipe.len() + 1));
    let mutant = forms::mutant(FAMILY_NAME, name, "runSafety", &[recipe], READS_PAST, trace)?;
    let mut fields = mutant.fields().clone();
    fields.extra.clone_from(&run.fields().extra);
    Case::try_from(fields)
}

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
    cases.push(reads_past()?);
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
