//! `refusal_frame!` constrains each listed variable to retain its value across a refusal step.

use std::ffi::{OsStr, OsString};
use std::path::Path;

use super::coverage::{Planted, declared, framed, framed_argv, setting, steps};
use super::dispatch::{Family, Module};
use super::{Case, CaseFields, Expected, InputTexts, Refusal, Settings, forms};

#[cfg(test)]
#[path = "prefix_tests.rs"]
mod tests;

const CONSTANTS: &[(&str, &str)] = &[("BOUND", "8")];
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
const CONFIRM_FIELD: &[&str] = &[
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
const RUNS: &[(&str, &[&str], &str)] = &[
    (
        "slotsExhausted",
        &["capture(1)", "capture(1)", "capture(1)"],
        "ev == \"refusedSlot\" and written.size() == 2",
    ),
    (
        "entriesAboveCap",
        &["capture(2)", "capture(3)"],
        "ev == \"refusedEntries\" and written.size() == 1",
    ),
    (
        "cxA2",
        &[
            "capture(1)",
            "unresolvedId(1)",
            "read",
            "confirm",
            "applyId(2)",
            "succeedId(2)",
            "applyId(1)",
        ],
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
const STALE_SAFETY: &str = "safety and NoStaleLoad";

fn published(at: u32) -> Vec<String> {
    vec![
        "capture(1)".into(),
        format!("applyId({at})"),
        format!("succeedId({at})"),
    ]
}

fn published_three(last: &[&str]) -> Vec<String> {
    [published(1), published(2), published(3), steps(last)].concat()
}

fn bounded(recipe: &[String]) -> Settings {
    let mut settings = Settings::default();
    settings.insert("BOUND".into(), recipe.len().to_string());
    settings
}

fn named(name: &str) -> CaseFields {
    declared("prefix", name.into())
}

fn changes(mutations: &[(&str, &str)]) -> Vec<(String, String)> {
    mutations
        .iter()
        .map(|&(old, new)| (old.into(), new.into()))
        .collect()
}

fn run(name: &str, recipe: Vec<String>, outcome: &str) -> Result<Case, Refusal> {
    let len = recipe.len();
    Case::try_from(CaseFields {
        invariant: Some("runSafety".into()),
        settings: bounded(&recipe),
        recipe,
        extra: format!("  val runSafety = safety and (turn == {len} implies ({outcome}))\n"),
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

fn stale_run(name: &str, recipe: Vec<String>, outcome: &str) -> Result<Case, Refusal> {
    let len = recipe.len();
    Case::try_from(CaseFields {
        invariant: Some("runSafety".into()),
        settings: bounded(&recipe),
        recipe,
        extra: format!("  val runSafety = {STALE_SAFETY} and (turn == {len} implies {outcome})\n"),
        ..named(name)
    })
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
        cases.push(run(&format!("prefix-run-{name}"), steps(recipe), outcome)?);
    }
    cases.push(Case::try_from(violation(
        "prefix-run-cxA2field",
        "safety",
        steps(CXA2F),
        &[FIELD],
    ))?);
    cases.push(run(
        "prefix-run-confirmExact",
        steps(CONFIRM_FIELD),
        "named == 0 and not(committed.contains(2))",
    )?);
    cases.push(Case::try_from(violation(
        "prefix-run-confirmField",
        "safety",
        steps(CONFIRM_FIELD),
        &[FIELD],
    ))?);
    cases.push(stale_run(
        "prefix-run-ceWarm",
        [published(1), steps(&["recover"])].concat(),
        "recovered == \"warm\"",
    )?);
    cases.push(stale_run(
        "prefix-run-ceE4",
        published_three(&["capture(1)", "recover"]),
        "(recovered == \"warm\" and written.size() == 3 and quar == Set(0, 1))",
    )?);
    cases.extend(shrink(reused)?);
    for &(name, property, mutations) in MUTANTS {
        cases.push(Case::try_from(CaseFields {
            invariant: Some(property.into()),
            expected: Expected::Violation,
            mutations: changes(mutations),
            ..named(&format!("prefix-mutant-{name}"))
        })?);
    }
    Ok(cases)
}

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    cases_with(&published_three(&[STALE, "recover"]))
}

fn inputs(case: &Case, source: &Path) -> Result<InputTexts, Refusal> {
    let bound = setting(case, "BOUND", CONSTANTS[0].1);
    framed(case, source, "prefix", &format!("BOUND = {bound}"))
}

fn argv(
    case: &Case,
    quint: &OsStr,
    directory: &Path,
    port: Option<u16>,
    _model: Option<&str>,
) -> Result<Vec<OsString>, Refusal> {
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
    binds_traces: false,
};
