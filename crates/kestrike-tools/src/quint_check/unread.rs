//! `quint/unread.qnt` models a checkpoint pass that publishes behind its units' write ends, and the starts that read
//! the slot. `cases` returns the typecheck, the whole searches, one reach case for each `RUNS` row, one case for each
//! `FALLS` row and one control for each `CONTROLS` row, in that order. A case with a recipe binds `BOUND` to its length.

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
    ("LOSES", "\"unit\""),
    ("CHANGES", "true"),
    ("MISREADS", "true"),
    ("READS_BACK", "\"none\""),
];
const ALL: (&str, &str) = ("READS_BACK", "\"all\"");
const LAST: (&str, &str) = ("READS_BACK", "\"last\"");
const WHOLE_PASS: (&str, &str) = ("LOSES", "\"pass\"");
const NO_CHANGE: (&str, &str) = ("CHANGES", "false");
const NO_MISREAD: (&str, &str) = ("MISREADS", "false");

const IDENTITY: &str = "def whole(u: int): bool = seen(u).id == named.id";
const SUM_ALONE: forms::Mutation = (IDENTITY, "def whole(u: int): bool = seen(u).id > 0");
const FREE: &str = "SLOTS.exclude(Set(st.record.slot, st.asked.of.slot))";

/// The whole searches: each one's name, its invariant, its constants and its change of the model. Those behind the
/// first say what the read of each unit ahead of the Publish adds, and what the read of the last one alone.
const SEARCHES: [(&str, &str, Settings, &[forms::Mutation]); 6] = [
    ("safety", "safety", &[], &[]),
    ("read-back-safety", "comparedSafety", &[ALL], &[]),
    ("last-unit-read-back-safety", "comparedSafety", &[LAST], &[]),
    (
        "read-back-serves-every-durable-row-under-lost-writes",
        "DurableRowIsServed",
        &[ALL, NO_CHANGE, NO_MISREAD],
        &[],
    ),
    (
        "last-unit-read-back-serves-every-durable-row-under-lost-passes",
        "DurableRowIsServed",
        &[LAST, WHOLE_PASS, NO_CHANGE, NO_MISREAD],
        &[],
    ),
    (
        "read-back-carries-the-cut-with-no-identity",
        "OnlyTheNamedCut",
        &[ALL],
        &[SUM_ALONE],
    ),
];

const FILLED: &[&str] = &["fill(0)", "fill(1)"];
const WRITTEN: &[&str] = &[
    "startPass(false)",
    "writeEnds(0, true)",
    "writeEnds(1, true)",
    "submit",
];
const COMMITTED: &[&str] = &["commit"];
const ONE_LOST: &[&str] = &[
    "startPass(false)",
    "writeEnds(0, false)",
    "writeEnds(1, true)",
    "submit",
    "commit",
];
const BOTH_LOST: &[&str] = &[
    "startPass(false)",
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

/// A pass that the device loses whole, over the slot of an earlier one and two later records of the journal. The read of
/// its last unit differs, the pass sends no Publish, and the next start reads the old slot and the journal.
const LOST_UNPUBLISHED: Parts = &[
    FILLED,
    &[
        "startPass(false)",
        "writeEnds(0, true)",
        "writeEnds(1, true)",
        "readBack(1, false)",
        "submit",
        "commit",
    ],
    &[
        "evict(0)",
        "fill(0)",
        "startPass(true)",
        "writeEnds(0, false)",
        "writeEnds(1, false)",
        "readBack(1, true)",
    ],
    &["endPass", "start(Set(), 2)"],
];
/// What a pass's form leaves open: each case's name, the property that falls, its constants, its steps and its change of
/// the model.
const FALLS: [(&str, &str, Settings, Parts, &[forms::Mutation]); 3] = [
    (
        "with-no-unit-read-back-the-record-names-a-lost-pass",
        "LostPassIsNotNamed",
        &[WHOLE_PASS],
        &[
            FILLED,
            &[
                "startPass(true)",
                "writeEnds(0, false)",
                "writeEnds(1, false)",
                "submit",
                "commit",
            ],
        ],
        &[],
    ),
    (
        "with-the-last-unit-read-back-another-lost-unit-costs-its-row",
        "DurableRowIsServed",
        &[LAST, NO_CHANGE, NO_MISREAD],
        &[
            FILLED,
            &[
                "startPass(false)",
                "writeEnds(0, false)",
                "writeEnds(1, true)",
                "readBack(1, false)",
                "submit",
                "commit",
            ],
            START,
        ],
        &[],
    ),
    (
        "with-the-last-unit-alone-written-again-a-lost-pass-costs-its-rows",
        "DurableRowIsServed",
        &[LAST, WHOLE_PASS, NO_CHANGE, NO_MISREAD],
        &[
            FILLED,
            &[
                "startPass(true)",
                "writeEnds(0, false)",
                "writeEnds(1, false)",
                "readBack(1, false)",
            ],
            &[
                "writeEnds(1, true)",
                "readBack(1, false)",
                "submit",
                "commit",
            ],
            START,
        ],
        &[("if (READS_BACK == \"last\") UNITS else Set(u)", "Set(u)")],
    ),
];

#[rustfmt::skip]
const RUNS: [(&str, Settings, Parts, &str); 9] = [
    ("lost-write-costs-a-row-that-the-journal-held", &[], &[FILLED, &["start(Set(), 2)"], ONE_LOST, START],
     "not(DurableRowIsServed) and st.failing == Set(0) and st.index.get(1) > 0"),
    ("lost-write-costs-the-journal-s-rows-where-the-start-is-cold", &[], COLD_OVER_A_RECORD,
     "st.cold and st.failing == Set(0) and st.owed.get(1) > 0 and st.index == NO_ROWS"),
    ("lost-write-costs-its-row-alone-and-both-keys-serve-again", &[],
     &[FILLED, ONE_LOST, START, WRITTEN, COMMITTED, &["fill(0)"]], FILLED_AGAIN),
    ("changed-unit-costs-its-row-alone-and-both-keys-serve-again", &[],
     &[FILLED, WRITTEN, COMMITTED, &["change(0)"], START, WRITTEN, COMMITTED, &["fill(0)"]], FILLED_AGAIN),
    ("misread-unit-costs-its-row-alone-and-both-keys-serve-again", &[],
     &[FILLED, WRITTEN, COMMITTED, MISREAD, WRITTEN, COMMITTED, &["fill(0)"]], FILLED_AGAIN),
    ("misread-unit-read-whole-at-the-next-start", &[], &[FILLED, WRITTEN, COMMITTED, MISREAD, START],
     "st.loaded and st.failing == Set() and st.index == st.record.rows and KEYS.forall(k => st.index.get(k) > 0)"),
    ("both-writes-lost-and-the-start-is-cold", &[], &[FILLED, BOTH_LOST, START],
     "st.loaded and st.failing == UNITS and st.index == NO_ROWS and st.cold"),
    ("cold-start-clears-the-record-and-both-keys-serve-again", &[], &[FILLED, BOTH_LOST, START, &["drop"], FILLED],
     "st.record == NOWHERE and KEYS.forall(k => st.index.get(k) > 0)"),
    ("lost-pass-ends-unpublished-and-the-old-slot-and-the-journal-serve", &[LAST, WHOLE_PASS], LOST_UNPUBLISHED,
     "st.loaded and st.failing == Set() and st.index == st.owed and st.index.get(0) > st.record.rows.get(0) \
      and st.record.rows.get(0) > 0 and st.index.get(1) == st.record.rows.get(1) and st.index.get(1) > 0"),
];

const CUT: &str = "OnlyTheNamedCut";
const OLDER: &str = "NoOlderVersion";
const LOSS: &str = "LossIsAccounted";
const TOLD: &str = "DurableRowIsServedOrTold";
const SLOT: &str = "NamedSlotIsNotWritten";

#[rustfmt::skip]
const CONTROLS: [Control; 9] = [
    ("sum-checked-and-not-the-identity", CUT,
     &[&["fill(0)", "startPass(false)", "writeEnds(0, true)", "start(Set(), 1)", "evict(0)"], ONE_LOST, START], SUM_ALONE),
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
    ("pass-takes-the-named-slot", SLOT, &[FILLED, WRITTEN, COMMITTED, &["startPass(false)"]],
     (FREE, "SLOTS.exclude(Set(st.asked.of.slot))")),
    ("pass-takes-the-slot-of-a-Publish-on-its-way", SLOT, &[FILLED, WRITTEN, &["startPass(false)"]],
     (FREE, "SLOTS.exclude(Set(st.record.slot))")),
];

fn stepped(
    name: String,
    invariant: &str,
    settings: Settings,
    parts: Parts,
) -> Result<CaseFields, Refusal> {
    let recipe: Vec<String> = parts.concat().into_iter().map(String::from).collect();
    let bound = recipe.len().to_string();
    let case = Case::try_from(CaseFields {
        invariant: Some(invariant.into()),
        expected: Expected::Violation,
        trace: Some(Integer::from(recipe.len() + 1)),
        recipe,
        ..forms::declaration(FAMILY_NAME, name)
    })?;
    let settings = [settings, &[("BOUND", bound.as_str())]].concat();
    Ok(forms::settled(case, &settings)?.fields().clone())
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
    for (name, settings, parts, outcome) in RUNS {
        let run = stepped(
            format!("{FAMILY_NAME}-reach-{name}"),
            "unreached",
            settings,
            parts,
        )?;
        let turn = run.recipe.len();
        cases.push(Case::try_from(CaseFields {
            extra: format!("  val unreached = not(turn == {turn} and {outcome})\n"),
            ..run
        })?);
    }
    for (name, invariant, settings, parts, mutations) in FALLS {
        let name = format!("{FAMILY_NAME}-{name}");
        cases.push(Case::try_from(CaseFields {
            mutations: mutations.iter().map(owned).collect(),
            ..stepped(name, invariant, settings, parts)?
        })?);
    }
    for (name, invariant, parts, mutation) in CONTROLS {
        let name = format!("{FAMILY_NAME}-control-{name}");
        cases.push(Case::try_from(CaseFields {
            mutations: vec![owned(&mutation)],
            ..stepped(name, invariant, &[], parts)?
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
