//! Capture cases check reach cases for two witnesses, three directed runs, each with a twin whose
//! witness holds at any turn, and eight mutants across five invariants. The replay case comes behind them
//! and binds the committed traces of [`REPLAY_TRACES`], which the storage replay drives. Its control comes last:
//! the same test over traces made from a changed model, held to the first trace that differs.

use super::dispatch::Module;
use super::{Case, CaseFields, Command, Declaration, Expected, Family, Refusal, Traces, forms};
use crate::fixtures::case::grouped;
use crate::json::Integer;

#[cfg(test)]
#[path = "capture_tests.rs"]
mod tests;

pub(super) const FAMILY_NAME: &str = "capture";
const MODEL: &str = "capture.qnt";
const BOUND: &str = "10";
const FIXTURES: &str = "crates/kestrike/src/storage/capture_replay_fixtures";
const REPLAY_TEST: &str = "storage::capture_replay_tests::generated_capture_traces_replay";

const WITNESSES: [&str; 2] = ["witnessLoaded", "witnessAbandoned"];

#[rustfmt::skip]
const REUSE: &[&str] = &[
    "bind(0,0)", "publish(0)", "start", "remove(0)", "release(0)", "bind(1,0)", "publish(1)", "scan", "scan", "scan",
    "complete", "crash", "load",
];

#[rustfmt::skip]
const VISITED: &[&str] = &[
    "bind(0,0)", "publish(0)", "start", "scan", "remove(0)", "release(0)", "scan", "scan", "complete", "crash", "load",
];

#[rustfmt::skip]
const BOUND_EXCLUDED: &[&str] = &[
    "bind(0,0)", "start", "publish(0)", "scan", "scan", "scan", "complete", "crash", "load",
];

#[rustfmt::skip]
const OVERFLOW: &[&str] = &[
    "bind(0,0)", "publish(0)", "bind(1,1)", "publish(1)", "bind(2,2)", "publish(2)", "start", "remove(0)",
    "remove(1)", "remove(2)",
];

/// Each run's name, its recipe and the outcome that holds at the recipe's last turn.
#[rustfmt::skip]
const RUNS: [(&str, &[&str], &str); 3] = [
    ("cxT1", REUSE, "witnessLoaded"),
    ("capture-bind-start-publish-scan", BOUND_EXCLUDED, "witnessBoundExcluded"),
    ("capture-overflow", OVERFLOW, "witnessAbandoned"),
];

/// Each committed replay trace's name with its recipe: the recipes of the three runs and the schedule of
/// the cursor mutant, each as the unchanged model takes it.
pub(crate) const REPLAY_TRACES: [(&str, &[&str]); 4] = [
    ("reuse", REUSE),
    ("boundExcluded", BOUND_EXCLUDED),
    ("overflow", OVERFLOW),
    ("visited", VISITED),
];

/// Each mutant's invariant is its name up to the first `-`.
#[rustfmt::skip]
const MUTANTS: [(&str, &[&str], forms::Mutation); 8] = [
    ("CaptureConsistent", REUSE, (
        "val save = st.phase == \"capture\" and not(st.abandoned) and e.insert <= st.t0 and e.slot >= st.cursor",
        "val save = false",
    )),
    ("UnitsExclusive", REUSE, ("e.slot == st.cursor and e.insert <= st.t0", "e.slot == st.cursor")),
    ("LedgerConserved", REUSE, (
        "free:st.free.union(Set(e.unit)),ledgerFree:st.ledgerFree+1,ledgerOwned:st.ledgerOwned-1",
        "free:st.free,ledgerFree:st.ledgerFree,ledgerOwned:st.ledgerOwned",
    )),
    ("LoadGuardNeverFires", REUSE, ("e.slot == st.cursor and e.insert <= st.t0", "e.slot == st.cursor")),
    ("CaptureConsistent-cursor", VISITED, ("e.slot >= st.cursor", "true")),
    ("LedgerConserved-release-before-hook", &["bind(0,0)", "publish(0)", "start", "release(0)"], (
        "nondet e = st.retiring.filter(e => e.slot == slot).oneOf()",
        "nondet e = st.live.union(st.retiring).filter(e => e.slot == slot).oneOf()",
    )),
    // A load that admits nothing raises no alarm and keeps the ledger consistent.
    ("LoadRetains-cold-load", REUSE, (
        "val admitted = if (valid) st.checkpoint else Set()",
        "val admitted: Set[Entry] = Set()",
    )),
    // A load that installs each entry under another incarnation keeps the units, the ledger and the alarm.
    ("LoadRetains-other-id", REUSE, (
        "alarm:alarm,bound:admitted,",
        "alarm:alarm,bound:admitted.map(e => {...e, id: e.id + 1}),",
    )),
];

/// The regeneration's control. A removal that overflows the side list empties it where the model keeps it. `overflow`
/// alone takes that branch, at its last action, every rule of `safety` holds over the emptied list, and the replay
/// compares no side entry of an abandoned pass: the comparison with the committed trace alone sees the change.
const EMPTIED: forms::Mutation = (
    "side:if (grown.size() > CAP) st.side else grown",
    "side:if (grown.size() > CAP) Set() else grown",
);

/// Each named mutant's rule breaks at the paired action of its recipe, counted from zero among that
/// action's occurrences, before the recipe's last action.
#[rustfmt::skip]
const KILLS: [(&str, &str, usize); 4] = [
    // A removal that saves nothing leaves the removed snapshot member out of the side set, so the
    // checkpoint `complete` writes differs from the snapshot.
    ("CaptureConsistent", "complete", 0),
    // The second scan reaches slot 1 and, with the insertion step ignored, collects the entry
    // published after the snapshot, which reuses the unit of the removed entry the side set holds.
    ("UnitsExclusive", "scan", 1),
    // A release that returns no unit and leaves the ledger unchanged counts the released unit as
    // owned in the release's own state.
    ("LedgerConserved", "release(0)", 0),
    // A removal that saves its entry at any cursor saves the entry the first scan already output.
    ("CaptureConsistent-cursor", "remove(0)", 0),
];

/// The violating trace holds the initial state and one state for each action through the
/// `occurrence`th `action` of `recipe`.
fn kill(name: &str, recipe: &[&str], action: &str, occurrence: usize) -> Result<Integer, Refusal> {
    let at = recipe
        .iter()
        .enumerate()
        .filter(|(_, step)| **step == action)
        .nth(occurrence);
    at.map(|(at, _)| Integer::from(at + 2)).ok_or_else(|| {
        Refusal(format!(
            "{FAMILY_NAME}-mutant-{name}: the recipe holds {action} fewer than {} times",
            occurrence + 1
        ))
    })
}

fn traces<'k>(
    kills: &[(&'k str, &str, usize)],
    mutants: &[(&str, &[&str], forms::Mutation)],
) -> Result<Vec<(&'k str, Integer)>, Refusal> {
    kills
        .iter()
        .map(|&(name, action, occurrence)| {
            let (_, recipe, _) = mutants
                .iter()
                .find(|(mutant, ..)| *mutant == name)
                .ok_or_else(|| {
                    Refusal(format!("{FAMILY_NAME}: the kill {name} names no mutant"))
                })?;
            Ok((name, kill(name, recipe, action, occurrence)?))
        })
        .collect()
}

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = vec![forms::typecheck(FAMILY_NAME)?, forms::safety(FAMILY_NAME)?];
    for witness in WITNESSES {
        cases.push(forms::reach(FAMILY_NAME, witness)?);
    }
    for (name, recipe, outcome) in RUNS {
        let [run, reached] = forms::directed(FAMILY_NAME, name, recipe, outcome)?;
        let mut twin = reached.fields().clone();
        twin.name = format!("{name}-reachable");
        twin.trace = None;
        twin.extra = format!("  val runWitness = not({outcome})\n");
        cases.push(run);
        cases.push(Case::try_from(twin)?);
    }
    let traces = traces(&KILLS, &MUTANTS)?;
    for (name, recipe, mutation) in MUTANTS {
        let trace = traces
            .iter()
            .find(|(kill, _)| *kill == name)
            .map(|(_, trace)| trace.clone());
        let invariant = name.split_once('-').map_or(name, |(head, _)| head);
        let full = format!("{FAMILY_NAME}-mutant-{name}");
        let mutant = forms::mutant(FAMILY_NAME, full, invariant, &[recipe], mutation, trace)?;
        cases.push(mutant);
    }
    let replay = CaseFields {
        command: Command::Replay,
        family: FAMILY_NAME.into(),
        ..CaseFields::new("capture-replay")
    };
    cases.push(Case::try_from(replay.clone())?);
    let (kept, emptied) = EMPTIED;
    let control = CaseFields {
        name: "capture-replay-mutant-side-list-emptied".into(),
        expected: Expected::Violation,
        invariant: Some("overflow: the committed trace differs from the model's".into()),
        mutations: vec![(kept.into(), emptied.into())],
        ..replay
    };
    cases.push(Case::try_from(control)?);
    Ok(cases)
}

/// Each committed trace binds by its recipe, its count of steps and the model's digest.
fn declaration() -> Result<Declaration, Refusal> {
    forms::recipe_traces((FIXTURES, FAMILY_NAME, MODEL), REPLAY_TRACES)
}

pub(super) const FAMILY: Family = Family {
    constants: &[("BOUND", BOUND)],
    module: &Module {
        witness_model: None,
        cases,
    },
    inputs: |case, source| forms::instance(case, source, FAMILY_NAME, BOUND, grouped),
    argv: |case, quint, directory, port, _| {
        if case.fields().command == Command::Replay {
            Ok(forms::replay_argv(REPLAY_TEST))
        } else {
            forms::instance_argv(case, quint, directory, port, FAMILY_NAME)
        }
    },
    binds_traces: Traces::Bound(|_| declaration()),
};
