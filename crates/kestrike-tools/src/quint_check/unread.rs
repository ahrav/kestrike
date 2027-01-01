//! `quint/unread.qnt` models a checkpoint pass that publishes behind its units' write ends, and the starts that read
//! the slot. `cases` returns the typecheck, the whole searches, one reach case for each `RUNS` row and one control for
//! each `CONTROLS` row, in that order. A reach case and a control bind `BOUND` to the length of their recipe.

use super::dispatch::Module;
use super::{Case, CaseFields, Expected, Family, Refusal, Traces, forms};
use crate::fixtures::case::grouped;
use crate::json::Integer;

#[cfg(test)]
#[path = "unread_tests.rs"]
mod tests;

type Settings = &'static [(&'static str, &'static str)];
type Parts = &'static [&'static [&'static str]];
type Control = (&'static str, &'static str, Parts, forms::Mutation);

const FAMILY_NAME: &str = "unread";
const CONSTANTS: Settings = &[
    ("BOUND", "0"),
    ("LOG", "2"),
    ("LOSES", "true"),
    ("CHANGES", "true"),
    ("MISREADS", "true"),
    ("READS_BACK", "false"),
];
const READ_BACK: (&str, &str) = ("READS_BACK", "true");

const IDENTITY: &str = "def whole(u: int): bool = seen(u).id == named.id";
const SUM_ALONE: forms::Mutation = (IDENTITY, "def whole(u: int): bool = seen(u).id > 0");
const FREE: &str = "SLOTS.exclude(Set(st.record.slot, st.asked.of.slot))";

/// The whole searches: each one's name, its invariant, its constants and its change of the model. The last two say
/// what the read of each unit ahead of the Publish adds.
const SEARCHES: [(&str, &str, Settings, &[forms::Mutation]); 4] = [
    ("safety", "safety", &[], &[]),
    ("read-back-safety", "safety", &[READ_BACK], &[]),
    (
        "read-back-serves-every-durable-row-under-lost-writes",
        "DurableRowIsServed",
        &[READ_BACK, ("CHANGES", "false"), ("MISREADS", "false")],
        &[],
    ),
    (
        "read-back-carries-the-cut-with-no-identity",
        "OnlyTheNamedCut",
        &[READ_BACK],
        &[SUM_ALONE],
    ),
];

const FILLED: &[&str] = &["fill(0)", "fill(1)"];
const WRITTEN: &[&str] = &[
    "startPass",
    "writeEnds(0, true)",
    "writeEnds(1, true)",
    "submit",
];
const COMMITTED: &[&str] = &["commit"];
const ONE_LOST: &[&str] = &[
    "startPass",
    "writeEnds(0, false)",
    "writeEnds(1, true)",
    "submit",
    "commit",
];
const BOTH_LOST: &[&str] = &[
    "startPass",
    "writeEnds(0, false)",
    "writeEnds(1, false)",
    "submit",
    "commit",
];
const START: &[&str] = &["start(Set(), 0)"];
const MISREAD: &[&str] = &["start(Set(0), 0)"];
/// A load with no row whose journal holds a record of another key.
const COLD_OVER_A_RECORD: Parts = &[&["fill(0)"], ONE_LOST, &["fill(1)", "start(Set(), 1)"]];
const LATER_VERSION_REMOVED: &[&str] = &["fill(0)", "evict(0)", "start(Set(), 2)"];

/// Key 1's row came through the start, key 0 has a version that its own fill gave it, and the record names the slot of
/// the tenure's own pass, whose cut had no row of key 0.
const FILLED_AGAIN: &str = "KEYS.forall(k => st.index.get(k) > 0) and st.record.rows.get(0) == 0 \
     and st.record.rows.get(1) == st.index.get(1) and not(st.held)";

#[rustfmt::skip]
const RUNS: [(&str, Parts, &str); 8] = [
    ("lost-write-costs-a-row-that-the-journal-held", &[FILLED, &["start(Set(), 2)"], ONE_LOST, START],
     "not(DurableRowIsServed) and st.failing == Set(0) and st.index.get(1) > 0"),
    ("lost-write-costs-the-journal-s-rows-where-the-start-is-cold", COLD_OVER_A_RECORD,
     "st.cold and st.failing == Set(0) and st.owed.get(1) > 0 and st.index == NO_ROWS"),
    ("lost-write-costs-its-row-alone-and-both-keys-serve-again",
     &[FILLED, ONE_LOST, START, WRITTEN, COMMITTED, &["fill(0)"]], FILLED_AGAIN),
    ("changed-unit-costs-its-row-alone-and-both-keys-serve-again",
     &[FILLED, WRITTEN, COMMITTED, &["change(0)"], START, WRITTEN, COMMITTED, &["fill(0)"]], FILLED_AGAIN),
    ("misread-unit-costs-its-row-alone-and-both-keys-serve-again",
     &[FILLED, WRITTEN, COMMITTED, MISREAD, WRITTEN, COMMITTED, &["fill(0)"]], FILLED_AGAIN),
    ("misread-unit-read-whole-at-the-next-start", &[FILLED, WRITTEN, COMMITTED, MISREAD, START],
     "st.loaded and st.failing == Set() and st.index == st.record.rows and KEYS.forall(k => st.index.get(k) > 0)"),
    ("both-writes-lost-and-the-start-is-cold", &[FILLED, BOTH_LOST, START],
     "st.loaded and st.failing == UNITS and st.index == NO_ROWS and st.cold"),
    ("cold-start-clears-the-record-and-both-keys-serve-again", &[FILLED, BOTH_LOST, START, &["drop"], FILLED],
     "st.record == NOWHERE and KEYS.forall(k => st.index.get(k) > 0)"),
];

const CUT: &str = "OnlyTheNamedCut";
const OLDER: &str = "NoOlderVersion";
const LOSS: &str = "LossIsAccounted";
const TOLD: &str = "DurableRowIsServedOrTold";
const SLOT: &str = "NamedSlotIsNotWritten";

#[rustfmt::skip]
const CONTROLS: [Control; 9] = [
    ("sum-checked-and-not-the-identity", CUT,
     &[&["fill(0)", "startPass", "writeEnds(0, true)", "start(Set(), 1)", "evict(0)"], ONE_LOST, START], SUM_ALONE),
    ("identity-checked-and-not-the-sum", CUT, &[FILLED, WRITTEN, COMMITTED, &["change(0)"], START],
     (IDENTITY, "def whole(u: int): bool = Set(named.id, NONE).contains(seen(u).id)")),
    ("fill-ahead-of-the-Publish", OLDER, &[FILLED, WRITTEN, COMMITTED, MISREAD, LATER_VERSION_REMOVED],
     ("val open = not(st.held)", "val open = not(st.cold)")),
    ("hold-ends-at-the-Publish-s-submission", OLDER,
     &[FILLED, WRITTEN, COMMITTED, MISREAD, WRITTEN, LATER_VERSION_REMOVED],
     ("val held = st.held", "val held = false")),
    ("failing-unit-counted-as-whole", LOSS, &[FILLED, ONE_LOST, START],
     ("val failing: Set[int] = asked.filter(u => not(whole(u)))", "val failing: Set[int] = Set()")),
    ("failing-unit-left-out-of-the-report", LOSS, &[FILLED, ONE_LOST, START],
     ("failing: failing, owed:", "failing: Set(), owed:")),
    ("cold-start-that-tells-of-no-loss", TOLD, COLD_OVER_A_RECORD, ("cold: cold, log:", "cold: false, log:")),
    ("pass-takes-the-named-slot", SLOT, &[FILLED, WRITTEN, COMMITTED, &["startPass"]],
     (FREE, "SLOTS.exclude(Set(st.asked.of.slot))")),
    ("pass-takes-the-slot-of-a-Publish-on-its-way", SLOT, &[FILLED, WRITTEN, &["startPass"]],
     (FREE, "SLOTS.exclude(Set(st.record.slot))")),
];

fn stepped(name: String, invariant: &str, parts: Parts) -> Result<CaseFields, Refusal> {
    let recipe: Vec<String> = parts.concat().into_iter().map(String::from).collect();
    let bound = recipe.len().to_string();
    let case = Case::try_from(CaseFields {
        invariant: Some(invariant.into()),
        expected: Expected::Violation,
        trace: Some(Integer::from(recipe.len() + 1)),
        recipe,
        ..forms::declaration(FAMILY_NAME, name)
    })?;
    Ok(forms::settled(case, &[("BOUND", &bound)])?.fields().clone())
}

fn owned(&(old, new): &forms::Mutation) -> (String, String) {
    (old.to_owned(), new.to_owned())
}

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = vec![forms::typecheck(FAMILY_NAME)?];
    for (name, invariant, settings, mutations) in SEARCHES {
        let search = Case::try_from(CaseFields {
            invariant: Some(invariant.into()),
            mutations: mutations.iter().map(owned).collect(),
            ..forms::declaration(FAMILY_NAME, format!("{FAMILY_NAME}-{name}"))
        })?;
        cases.push(forms::settled(search, settings)?);
    }
    for (name, parts, outcome) in RUNS {
        let run = stepped(format!("{FAMILY_NAME}-reach-{name}"), "unreached", parts)?;
        let turn = run.recipe.len();
        cases.push(Case::try_from(CaseFields {
            extra: format!("  val unreached = not(turn == {turn} and {outcome})\n"),
            ..run
        })?);
    }
    for (name, invariant, parts, mutation) in CONTROLS {
        let name = format!("{FAMILY_NAME}-control-{name}");
        cases.push(Case::try_from(CaseFields {
            mutations: vec![owned(&mutation)],
            ..stepped(name, invariant, parts)?
        })?);
    }
    Ok(cases)
}

pub(super) const FAMILY: Family = Family {
    constants: CONSTANTS,
    module: &Module {
        witness_model: None,
        cases,
    },
    inputs: |case, source| {
        let bindings = forms::bindings(CONSTANTS, case);
        forms::framed(case, source, FAMILY_NAME, &bindings, grouped)
    },
    argv: |case, quint, directory, port, _| {
        forms::instance_argv(case, quint, directory, port, FAMILY_NAME)
    },
    binds_traces: Traces::None,
};
