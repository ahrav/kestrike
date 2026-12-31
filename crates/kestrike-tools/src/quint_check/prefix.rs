//! `refusal_frame!` constrains each listed variable to retain its value across a refusal step. The replay case comes
//! last and binds the committed traces of [`REPLAY_TRACES`], which the replay against the checkpoint drives.

use std::ffi::{OsStr, OsString};
use std::path::Path;

use super::coverage::{Planted, framed_argv, steps};
use super::dispatch::{Family, Module};
use super::{Case, CaseFields, Command, Expected, InputTexts, Refusal, Settings, Traces, forms};
use crate::fixtures::case::grouped;

#[cfg(test)]
#[path = "prefix_tests.rs"]
mod tests;

const BOUND: &str = "8";
const FIXTURES: &str = "crates/kestrike/src/storage/prefix_replay_fixtures";
const REPLAY_TEST: &str = "storage::prefix_replay_tests::generated_prefix_traces_replay";
const CONSTANTS: &[(&str, &str)] = &[("BOUND", BOUND)];
const INVARIANTS: &[&str] = &[
    "NamedSlotHoldsItsCapture",
    "EntriesBounded",
    "RefusalSubmitsNothing",
    "NamedIsPossible",
];
const WITNESSES: &[&str] = &[
    "witnessSlotRefused",
    "witnessEntriesRefused",
    "witnessShrunk",
    "witnessCaptured",
    "witnessReused",
    "witnessStrayed",
    "witnessSettledUnderAStage",
];

macro_rules! slot_refusal {
    () => {
        "else if (open.size() == 0) all { tick(\"refusedSlot\"), "
    };
}
macro_rules! entries_refusal {
    () => {
        "if (not(bounded)) all { tick(\"refusedEntries\"), "
    };
}
macro_rules! refusal_frame {
    () => {
        concat!(
            "knownNamed' = knownNamed, knownId' = knownId, possible' = possible, quar' = quar, ",
            "pending' = pending, inflight' = inflight, succeeded' = succeeded, nextId' = nextId, ",
            "content' = content"
        )
    };
}
const MUTANTS: &[Planted] = &[
    (
        "placement-ignores-named",
        "NamedSlotHoldsItsCapture",
        &[(
            "val open = free(possible.union(quar))",
            "val open = free(Set())",
        )],
    ),
    (
        "placement-against-named-only",
        "NamedSlotHoldsItsCapture",
        &[(
            "val open = free(possible.union(quar))",
            "val open = free(Set(named))",
        )],
    ),
    (
        "entries-unchecked",
        "EntriesBounded",
        &[("val bounded = entries <= NMAX", "val bounded = true")],
    ),
    (
        "refusal-writes",
        "RefusalSubmitsNothing",
        &[(
            concat!(slot_refusal!(), "unchangedHost }"),
            concat!(
                slot_refusal!(),
                refusal_frame!(),
                ", written' = written.union(Set((0, entries, 0))), submits' = submits + 1 }"
            ),
        )],
    ),
    (
        "entries-refusal-writes",
        "RefusalSubmitsNothing",
        &[(
            concat!(entries_refusal!(), "unchangedHost }"),
            concat!(
                entries_refusal!(),
                refusal_frame!(),
                ", written' = written.union(Set((0, 0, 0))), submits' = submits + 1 }"
            ),
        )],
    ),
    (
        "refusal-resubmits",
        "RefusalSubmitsNothing",
        &[(
            concat!(slot_refusal!(), "unchangedHost }"),
            concat!(
                slot_refusal!(),
                refusal_frame!(),
                ", written' = written, submits' = submits + 1 }"
            ),
        )],
    ),
    (
        "shrink-ignores-later",
        "NamedIsPossible",
        &[(
            "val shrink = newest and submitted.forall(q => q == p.id or succeeded.contains(q) or q < p.id)",
            "val shrink = newest",
        )],
    ),
    (
        "shrink-on-stale-success",
        "NamedIsPossible",
        &[("val newest = p.at + 1 >= known", "val newest = true")],
    ),
    (
        "timeout-frees-slot",
        "NamedIsPossible",
        &[(
            concat!(
                "pending' = pending.exclude(Set(p)),\n    known' = known, knownNamed' = knownNamed, ",
                "knownId' = knownId, possible' = possible,"
            ),
            concat!(
                "pending' = pending.exclude(Set(p)),\n    known' = known, knownNamed' = knownNamed, ",
                "knownId' = knownId, possible' = possible.exclude(Set(p.slot)),"
            ),
        )],
    ),
    (
        "stage-numbered-at-placement",
        "NamedIsPossible",
        &[
            (
                "nextId' = nextId, possible' = possible,",
                "nextId' = nextId + 1, possible' = possible.union(Set(slot)),",
            ),
            (
                "val p = { id: nextId, slot: stage.slot,",
                "val p = { id: stage.capture, slot: stage.slot,",
            ),
            (
                "possible' = possible.union(Set(stage.slot)), nextId' = nextId + 1,",
                "possible' = possible, nextId' = nextId,",
            ),
        ],
    ),
];

const SLOTS_EXHAUSTED: &[&str] = &["capture(1)", "capture(1)", "capture(1)"];
const ENTRIES_ABOVE_CAP: &[&str] = &["capture(2)", "capture(3)"];
const CXA2: &[&str] = &[
    "capture(1)",
    "unresolvedId(1)",
    "read",
    "confirm",
    "applyId(2)",
    "succeedId(2)",
    "applyId(1)",
];
const CXA2F: &[&str] = &[
    "capture(1)",
    "unresolvedId(1)",
    "read",
    "confirm",
    "applyId(2)",
    "succeedId(2)",
    "capture(1)",
    "applyId(1)",
];
const CONFIRM_EXACT: &[&str] = &[
    "capture(1)",
    "applyId(1)",
    "succeedId(1)",
    "read",
    "confirm",
    "capture(1)",
    "applyId(3)",
    "succeedId(3)",
    "capture(1)",
    "applyId(2)",
];
const CE_WARM: &[&str] = &["capture(1)", "applyId(1)", "succeedId(1)", "recover"];
const CE_E4: &[&str] = &[
    "capture(1)",
    "applyId(1)",
    "succeedId(1)",
    "capture(1)",
    "applyId(2)",
    "succeedId(2)",
    "capture(1)",
    "applyId(3)",
    "succeedId(3)",
    "capture(1)",
    "recover",
];
const UNKNOWN_LANDS: &[&str] = &[
    "capture(1)",
    "unresolvedId(1)",
    "applyId(1)",
    "recover",
    "read",
    "confirm",
    "applyId(2)",
    "succeedId(2)",
    "capture(1)",
    "applyId(3)",
    "succeedId(3)",
];
/// The steps of `CE_E4` through its third published capture, with which the recipe of the two shrink mutants starts.
const THREE_PUBLISHED: usize = 9;
/// A tenure whose set takes a quarantined slot again publishes three captures, each with every unit command ended in
/// a posted success: the third goes into slot 1, which the second capture's success quarantined.
const REUSED_BEHIND_SUCCESS: &[&str] = &[
    "drain",
    "placed(1,false)",
    "applyId(1)",
    "succeedId(1)",
    "placed(1,false)",
    "applyId(2)",
    "succeedId(2)",
    "placed(1,false)",
    "applyId(3)",
    "succeedId(3)",
    "recover",
];
/// The same tenure, whose first capture has a unit command that ended in another way than a posted success: the third
/// capture leaves the quarantined slot 1 and goes into slot 2.
const STRAYED_KEEPS_THE_QUARANTINE: &[&str] = &[
    "drain",
    "placed(1,true)",
    "applyId(1)",
    "succeedId(1)",
    "placed(1,false)",
    "applyId(2)",
    "succeedId(2)",
    "placed(1,false)",
    "applyId(3)",
    "succeedId(3)",
    "recover",
];
/// A capture in three steps with the success of a Confirm between its unit writes and its Publish: the success
/// settles the set to slot 0, and the Publish then enters slot 1, commits and settles the set to it.
const SUCCESS_UNDER_A_STAGE: &[&str] = &[
    "place(1)",
    "writeUnits(true)",
    "confirm",
    "applyId(1)",
    "succeedId(1)",
    "publish",
    "applyId(2)",
    "succeedId(2)",
];
/// Each committed replay trace's name with its recipe: the recipe of each registered run that the unchanged model
/// takes. `cxA2field` and `confirmField` run two of them under the `FIELD` mutation.
pub(crate) const REPLAY_TRACES: [(&str, &[&str]); 11] = [
    ("slotsExhausted", SLOTS_EXHAUSTED),
    ("entriesAboveCap", ENTRIES_ABOVE_CAP),
    ("cxA2", CXA2),
    ("cxA2f", CXA2F),
    ("confirmExact", CONFIRM_EXACT),
    ("ceWarm", CE_WARM),
    ("ceE4", CE_E4),
    ("unknownLands", UNKNOWN_LANDS),
    ("reusedBehindSuccess", REUSED_BEHIND_SUCCESS),
    ("strayedKeepsTheQuarantine", STRAYED_KEEPS_THE_QUARANTINE),
    ("successUnderAStage", SUCCESS_UNDER_A_STAGE),
];
const RUNS: &[(&str, &[&str], &str)] = &[
    (
        "slotsExhausted",
        SLOTS_EXHAUSTED,
        "ev == \"refusedSlot\" and written.size() == 2",
    ),
    (
        "entriesAboveCap",
        ENTRIES_ABOVE_CAP,
        "ev == \"refusedEntries\" and written.size() == 1",
    ),
    (
        "cxA2",
        CXA2,
        "ev == \"apply\" and named == 0 and not(committed.contains(1)) and possible == Set(0)",
    ),
    (
        "cxA2f",
        CXA2F,
        concat!(
            "ev == \"apply\" and named == 0 and content.get(2) == 3 and content.get(1) == 1 ",
            "and quar == Set(1) and not(committed.contains(1))"
        ),
    ),
];
const FIELD: (&str, &str) = ("pure val FIELD = false", "pure val FIELD = true");
const QUARANTINE: &str = "quar' = if (shrink) quar.union(possible.exclude(Set(p.slot)).filter(s => written.exists(w => w._1 == s))) else quar,";
const COLD: &str = "recovered' = if (content.get(named) == namedId) \"warm\" else \"cold\",";
const STALE: &str = "staleOf(1, 1)";
const FLAG_CLEARED: &str = "reuses' = if (stages and strays) false else reuses,";
const STALE_SAFETY: &str = "safety and NoStaleLoad";

/// Three published captures, then the first one's stale attempt and a recovery.
fn reused() -> Vec<String> {
    steps(&[&CE_E4[..THREE_PUBLISHED], &[STALE, "recover"]].concat())
}

fn bounded(recipe: &[String]) -> Settings {
    let mut settings = Settings::default();
    settings.insert("BOUND".into(), recipe.len().to_string());
    settings
}

fn named(name: &str) -> CaseFields {
    forms::declaration("prefix", name.into())
}

fn changes(mutations: &[(&str, &str)]) -> Vec<(String, String)> {
    mutations
        .iter()
        .map(|&(old, new)| (old.into(), new.into()))
        .collect()
}

fn run(name: &str, recipe: Vec<String>, safety: &str, clause: &str) -> Result<Case, Refusal> {
    let len = recipe.len();
    Case::try_from(CaseFields {
        invariant: Some("runSafety".into()),
        settings: bounded(&recipe),
        recipe,
        extra: format!("  val runSafety = {safety} and (turn == {len} implies {clause})\n"),
        ..named(name)
    })
}

fn violation(
    name: &str,
    property: &str,
    recipe: Vec<String>,
    mutations: &[(&str, &str)],
) -> CaseFields {
    CaseFields {
        invariant: Some(property.into()),
        expected: Expected::Violation,
        settings: bounded(&recipe),
        recipe,
        mutations: changes(mutations),
        ..named(name)
    }
}

fn shrink(reused: &[String]) -> Result<[Case; 2], Refusal> {
    let name = "prefix-mutant-shrink-frees-slot";
    let stale = reused
        .iter()
        .position(|action| action == STALE)
        .ok_or_else(|| Refusal(format!("{name}: its recipe holds no {STALE}")))?;
    let kept = (QUARANTINE, "quar' = quar,");
    Ok([
        Case::try_from(CaseFields {
            trace: Some((stale + 2).into()),
            ..violation(name, "NamedSlotHoldsItsCapture", reused.to_vec(), &[kept])
        })?,
        Case::try_from(violation(
            "prefix-mutant-shrink-frees-slot-warm",
            "NoStaleLoad",
            reused.to_vec(),
            &[kept, (COLD, "recovered' = \"warm\",")],
        ))?,
    ])
}

/// A unit command of the first capture ends badly and the flag stays up: the third capture takes the quarantined slot
/// 1 again, and the first capture's attempt lands on it.
fn stray_kept() -> Result<Case, Refusal> {
    let published = STRAYED_KEEPS_THE_QUARANTINE.len() - 1;
    let recipe = steps(
        &[
            &STRAYED_KEEPS_THE_QUARANTINE[..published],
            &[STALE, "recover"],
        ]
        .concat(),
    );
    let kept = (FLAG_CLEARED, "reuses' = reuses,");
    Case::try_from(CaseFields {
        trace: Some((published + 2).into()),
        ..violation(
            "prefix-mutant-stray-leaves-the-flag",
            "NamedSlotHoldsItsCapture",
            recipe,
            &[kept],
        )
    })
}

fn cases_with(reused: &[String]) -> Result<Vec<Case>, Refusal> {
    let mut cases = vec![forms::typecheck("prefix")?, forms::safety("prefix")?];
    for name in INVARIANTS {
        cases.push(Case::try_from(CaseFields {
            invariant: Some((*name).into()),
            ..named(&format!("prefix-{name}"))
        })?);
    }
    for witness in WITNESSES {
        cases.push(forms::reach("prefix", witness)?);
    }
    for &(name, recipe, outcome) in RUNS {
        cases.push(run(
            &format!("prefix-run-{name}"),
            steps(recipe),
            "safety",
            &format!("({outcome})"),
        )?);
    }
    cases.push(Case::try_from(violation(
        "prefix-run-cxA2field",
        "safety",
        steps(CXA2F),
        &[FIELD],
    ))?);
    cases.push(run(
        "prefix-run-confirmExact",
        steps(CONFIRM_EXACT),
        "safety",
        "(named == 0 and not(committed.contains(2)))",
    )?);
    cases.push(Case::try_from(violation(
        "prefix-run-confirmField",
        "safety",
        steps(CONFIRM_EXACT),
        &[FIELD],
    ))?);
    cases.push(run(
        "prefix-run-ceWarm",
        steps(CE_WARM),
        STALE_SAFETY,
        "recovered == \"warm\"",
    )?);
    cases.push(run(
        "prefix-run-ceE4",
        steps(CE_E4),
        STALE_SAFETY,
        "(recovered == \"warm\" and written.size() == 3 and quar == Set(0, 1))",
    )?);
    cases.push(run(
        "prefix-run-unknownLands",
        steps(UNKNOWN_LANDS),
        STALE_SAFETY,
        "(recovered == \"warm\" and named == 0 and namedId == 3 and quar == Set(1))",
    )?);
    cases.push(run(
        "prefix-run-reusedBehindSuccess",
        steps(REUSED_BEHIND_SUCCESS),
        STALE_SAFETY,
        concat!(
            "(recovered == \"warm\" and named == 1 and namedId == 3 and content.get(1) == 3 ",
            "and quar == Set(0, 1) and reuses and loose == Set())"
        ),
    )?);
    cases.push(run(
        "prefix-run-strayedKeepsTheQuarantine",
        steps(STRAYED_KEEPS_THE_QUARANTINE),
        STALE_SAFETY,
        concat!(
            "(recovered == \"warm\" and named == 2 and namedId == 3 and content.get(1) == 1 ",
            "and quar == Set(0, 1) and not(reuses) and loose == Set((1, 1, 1)))"
        ),
    )?);
    cases.push(run(
        "prefix-run-successUnderAStage",
        steps(SUCCESS_UNDER_A_STAGE),
        "safety",
        "(ev == \"succeed\" and named == 1 and namedId == 1 and possible == Set(1) and quar == Set())",
    )?);
    cases.extend(shrink(reused)?);
    cases.push(stray_kept()?);
    for &(name, property, mutations) in MUTANTS {
        cases.push(Case::try_from(CaseFields {
            invariant: Some(property.into()),
            expected: Expected::Violation,
            mutations: changes(mutations),
            ..named(&format!("prefix-mutant-{name}"))
        })?);
    }
    cases.push(Case::try_from(CaseFields {
        command: Command::Replay,
        ..named("prefix-replay")
    })?);
    Ok(cases)
}

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    cases_with(&reused())
}

fn inputs(case: &Case, source: &Path) -> Result<InputTexts, Refusal> {
    forms::instance(case, source, "prefix", BOUND, grouped)
}

fn argv(
    case: &Case,
    quint: &OsStr,
    directory: &Path,
    port: Option<u16>,
    _model: Option<&str>,
) -> Result<Vec<OsString>, Refusal> {
    if case.fields().command == Command::Replay {
        return Ok(forms::replay_argv(REPLAY_TEST));
    }
    let step = (!case.fields().recipe.is_empty()).then_some("recipe");
    framed_argv(case, quint, directory, port, "prefix", step)
}

pub(super) const FAMILY: Family = Family {
    constants: CONSTANTS,
    module: &Module {
        witness_model: None,
        cases,
    },
    inputs,
    argv,
    binds_traces: Traces::Bound(|_| {
        forms::recipe_traces((FIXTURES, "prefix", "prefix.qnt"), REPLAY_TRACES)
    }),
};
