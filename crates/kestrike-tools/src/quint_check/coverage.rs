//! `read` returns a model's text with `\r\n` and `\r` read as `\n`. The coverage family's inputs
//! include `case.qnt`, which imports the mutated model under `bindings`.

use std::ffi::{OsStr, OsString};
use std::path::Path;

use super::dispatch::{Family, Module};
use super::{
    Case, CaseFields, Command, Declaration, Expected, InputTexts, Refusal, Settings, Traces, forms,
};
use crate::fixtures;
use crate::fixtures::case::{grouped, module};

#[cfg(test)]
#[path = "coverage_tests.rs"]
pub(super) mod tests;

/// On open, read, UTF-8 decoding or close failure, `read` returns a `Refusal` containing the path
/// and the I/O error message; a failed close stands ahead of a failed read.
pub(super) fn read(source: &Path, name: &str) -> Result<String, Refusal> {
    super::dispatch::read_model(&forms::pure_joined(source, name))
}

pub(super) fn verify(
    case: &Case,
    quint: &OsStr,
    directory: &Path,
    port: Option<u16>,
    main: &str,
    step: Option<&str>,
) -> Result<Vec<OsString>, Refusal> {
    let f = case.fields();
    let invariant = f
        .invariant
        .as_deref()
        .filter(|p| !p.is_empty())
        .ok_or_else(|| {
            Refusal(format!(
                "{}: the {} command names no invariant",
                f.name, f.family
            ))
        })?;
    Ok(forms::verify_argv(
        quint, directory, port, main, invariant, step,
    ))
}

/// A typecheck checks `<model>.qnt`; any other command verifies `case.qnt` under `<model>Case`.
pub(super) fn framed_argv(
    case: &Case,
    quint: &OsStr,
    directory: &Path,
    port: Option<u16>,
    model: &str,
    step: Option<&str>,
) -> Result<Vec<OsString>, Refusal> {
    if case.fields().command == Command::Typecheck {
        return Ok(forms::typecheck_argv(quint, &format!("{model}.qnt")));
    }
    verify(case, quint, directory, port, &format!("{model}Case"), step)
}

pub(super) fn steps(actions: &[&str]) -> Vec<String> {
    actions.iter().map(|&action| action.into()).collect()
}

/// A mutant's name, the invariant it must violate and its replacements of the model's text.
pub(super) type Planted = (
    &'static str,
    &'static str,
    &'static [(&'static str, &'static str)],
);

const FAMILY_NAME: &str = "coverage";
const MODEL: &str = "coverage.qnt";
const FIXTURES: &str = "crates/kestrike/src/storage/coverage_replay_fixtures";
const REPLAY_TEST: &str = "storage::coverage_replay_tests::generated_coverage_traces_replay";
/// The seed of every replay trace.
const REPLAY_SEED: u64 = 0xc0e0;

const CONSTANTS: &[(&str, &str)] = &[("BOUND", "9"), ("TENURES", "2"), ("FENCED_FIRST", "true")];
const UNFENCED: (&str, &str) = ("FENCED_FIRST", "false");
const INVARIANTS: &[&str] = &[
    "NoAckBeforeAuthoritative",
    "CoverageNeverDecreases",
    "FencedCoverageComplete",
    "NoCoveredResidency",
    "FenceOrder",
    "NoAdoptionFromUnknown",
];
const WITNESSES: &[&str] = &[
    "witnessFencedAll",
    "witnessCarryForward",
    "witnessConfirmed",
    "witnessWithdrawn",
    "witnessCommittedTimeout",
    "witnessFillRefused",
    "witnessAck",
    "witnessSaturated",
];

const MUTANTS: &[Planted] = &[
    (
        "fence-on-read",
        "FencedCoverageComplete",
        &[("val readAdopts = false", "val readAdopts = true")],
    ),
    (
        "fence-on-read-order",
        "FenceOrder",
        &[("val readAdopts = false", "val readAdopts = true")],
    ),
    (
        "ack-before-cas",
        "NoAckBeforeAuthoritative",
        &[(
            "acks' = acks, resident' = resident.exclude(Set((t, k, v))),",
            concat!(
                "acks' = acks.union(Set({ t: t, k: k, v: v, id: nextId })), ",
                "resident' = resident.exclude(Set((t, k, v))),"
            ),
        )],
    ),
    (
        "adopt-own-fence-on-read",
        "NoAdoptionFromUnknown",
        &[("val ownReadAdopts = false", "val ownReadAdopts = true")],
    ),
    (
        "fill-before-fenced",
        "NoCoveredResidency",
        &[("val ready = fenced.get(t) == PAGES", "val ready = true")],
    ),
    (
        "cover-after-submit",
        "NoCoveredResidency",
        &[(
            "cov' = cov.set(t, extend(cov.get(t), p, value)),",
            "cov' = cov,",
        )],
    ),
    (
        "fence-unconditional",
        "CoverageNeverDecreases",
        &[("val newer = pg.fence > t", "val newer = false")],
    ),
    (
        "fence-adopts-empty",
        "FencedCoverageComplete",
        &[(
            "val absorbed = r.value",
            "val absorbed = { ...r.value, entries: Set() }",
        )],
    ),
    (
        "invalidate-before-fenced",
        "NoAckBeforeAuthoritative",
        &[(
            "live(t), fenced.get(t) == PAGES, not(awaiting(t, p)), nextId <= REQUESTS, tick,",
            "live(t), not(awaiting(t, p)), nextId <= REQUESTS, tick,",
        )],
    ),
    (
        "ack-on-committed-timeout",
        "NoAckBeforeAuthoritative",
        &[(
            "keepFills, withdrawn' = withdrawn,\n    acks' = acks,",
            concat!(
                "keepFills, withdrawn' = withdrawn,\n    acks' = if (r.kind == \"cover\" and ",
                "results.keys().contains(r.id) and results.get(r.id).ok) ",
                "acks.union(Set({ t: r.t, k: r.k, v: r.v, id: r.id })) else acks,"
            ),
        )],
    ),
    (
        "cover-drops-entry",
        "NoAckBeforeAuthoritative",
        &[(
            "else { ...pg, entries: grown, ver: pg.ver + 1 }",
            "else { ...pg, ver: pg.ver + 1 }",
        )],
    ),
    (
        "ack-on-failed-reply",
        "NoAckBeforeAuthoritative",
        &[(
            concat!(
                "withdrawn' = withdrawn, keepCoverage, acks' = acks, adoptions' = adoptions, ",
                "succeeded' = succeeded,"
            ),
            concat!(
                "withdrawn' = withdrawn, keepCoverage, acks' = if (r.kind == \"cover\") ",
                "acks.union(Set({ t: r.t, k: r.k, v: r.v, id: r.id })) else acks, ",
                "adoptions' = adoptions, succeeded' = succeeded.union(Set(r.id)),"
            ),
        )],
    ),
    (
        "repeat-from-coverage",
        "NoAckBeforeAuthoritative",
        &[(
            "val answers = blocked(p, pg).contains((k, v))",
            "val answers = covered(cov.get(t), k, v)",
        )],
    ),
    (
        "repeat-on-committed-timeout",
        "NoAckBeforeAuthoritative",
        &[(
            "val wrote = succeeded.filter(i =>",
            "val wrote = results.keys().filter(i =>",
        )],
    ),
    (
        "repeat-without-acknowledged-write",
        "NoAckBeforeAuthoritative",
        &[(
            "live(t), fenced.get(t) == PAGES, wrote != Set(), answers, tick,",
            "live(t), fenced.get(t) == PAGES, answers, tick,",
        )],
    ),
    (
        "repeat-before-fenced",
        "NoAckBeforeAuthoritative",
        &[(
            "live(t), fenced.get(t) == PAGES, wrote != Set(), answers, tick,",
            "live(t), wrote != Set(), answers, tick,",
        )],
    ),
    (
        "answer-on-a-write-that-did-not-carry-it",
        "NoAckBeforeAuthoritative",
        &[(
            "val wrote = writes.filter(i => blocked(p, results.get(i).page).contains((k, v)))",
            "val wrote = writes",
        )],
    ),
    (
        "answer-on-an-unlearned-commit",
        "NoAckBeforeAuthoritative",
        &[(
            "and results.get(i).p == p and succeeded.contains(i))",
            "and results.get(i).p == p and results.get(i).ok)",
        )],
    ),
    (
        "hold-leaves-the-resident",
        "NoCoveredResidency",
        &[(
            "resident' = resident.filter(r => r._1 != t or r._2 != k or (r._3 > hi and not(covered(after, k, r._3)))),",
            "resident' = resident,",
        )],
    ),
    (
        "invalidate-past-the-reread",
        "CoverageNeverDecreases",
        &[(
            "val pg = known.get(t).get(p)\n    val grown = pg.entries.union(Set((k, v)))",
            concat!(
                "val held = known.get(t).get(p)\n    ",
                "val waits = stale.contains((t, p)) or oversized.exists(r => r.t == t and r.page == p)\n    ",
                "val pg = if (waits) { ...held, ver: pages.get(p).ver } else held\n    ",
                "val grown = pg.entries.union(Set((k, v)))"
            ),
        )],
    ),
];
/// The settings of each mutant that the family's defaults do not search. `invalidate-past-the-reread` writes over the
/// store's version at a page marked for a re-read alone, and every other step is the model's, so its violation rests on
/// a re-read that it passed. A lone tenure leaves no newer fence to write over, so what such a write drops is an entry.
const MUTANT_SETTINGS: &[(&str, &[(&str, &str)])] = &[
    ("fence-unconditional", &[UNFENCED]),
    ("invalidate-before-fenced", &[UNFENCED]),
    ("invalidate-past-the-reread", ONE_TENURE),
];

/// The step that adds the purge of the wide key by versions, and the instances of its two safety searches:
/// one tenure over nine steps, and a tenure with its successor over seven.
const VERSIONS: &str = "stepVersions";
const ONE_TENURE: &[(&str, &str)] = &[("TENURES", "1")];
const SUCCESSOR: &[(&str, &str)] = &[("BOUND", "7")];

/// Each mutant is searched under [`VERSIONS`] by one tenure.
const VERSION_MUTANTS: &[Planted] = &[
    (
        "spare-foresees-no-hull",
        "SparedIsAdmitted",
        &[(
            "(r._3 > hi and not(covered(after, k, r._3)))),",
            "(r._3 > hi and not(covered({ ...after, entries: taken }, k, r._3)))),",
        )],
    ),
    (
        "spare-foresees-no-saturation",
        "SparedIsAdmitted",
        &[(
            "(r._3 > hi and not(covered(after, k, r._3)))),",
            "(r._3 > hi and not(covered({ ...after, sat: cov.get(t).sat }, k, r._3)))),",
        )],
    ),
];

fn fence(t: u32, p: u32, at: u32) -> Vec<String> {
    vec![
        format!("fence({t}, {p})"),
        format!("applyId({at})"),
        format!("replyId({at})"),
    ]
}

fn invalidate(t: u32, k: u32, v: u32, at: u32) -> Vec<String> {
    vec![
        format!("invalidate({t}, {k}, {v})"),
        format!("applyId({at})"),
        format!("replyId({at})"),
    ]
}

fn runs() -> Vec<(&'static str, Vec<String>, &'static str)> {
    let first = [fence(1, 0, 1), fence(1, 1, 2)].concat();
    vec![
        (
            "successorRefusesAckedFill",
            [
                first.clone(),
                invalidate(1, 1, 1, 3),
                fence(2, 0, 4),
                fence(2, 1, 5),
                steps(&["fill(2, 1, 1)"]),
            ]
            .concat(),
            concat!(
                "refused == Set((2, 1, 1)) and acks.exists(a => a.t == 1) ",
                "and covered(cov.get(2), 1, 1)"
            ),
        ),
        (
            "successorRefusesAckedFillsOnBothPages",
            [
                first.clone(),
                invalidate(1, 1, 1, 3),
                invalidate(1, 2, 1, 4),
                fence(2, 0, 5),
                fence(2, 1, 6),
                steps(&["fill(2, 1, 1)", "fill(2, 2, 1)"]),
            ]
            .concat(),
            "acks.size() == 2 and refused == Set((2, 1, 1), (2, 2, 1))",
        ),
        (
            "coverLosesToSuccessorFence",
            [
                first.clone(),
                steps(&["invalidate(1, 1, 1)"]),
                fence(2, 0, 4),
                fence(2, 1, 5),
                steps(&["applyId(3)", "replyId(3)", "reread(1, 0)"]),
            ]
            .concat(),
            "withdrawn == Set(1) and acks == Set() and fenced.get(2) == PAGES",
        ),
        (
            "confirmAfterFenceTimeout",
            steps(&[
                "fence(1, 0)",
                "applyId(1)",
                "timeoutId(1)",
                "fence(1, 0)",
                "applyId(2)",
                "replyId(2)",
            ]),
            "timedOut == Set(1) and adoptions == Set({ t: 1, p: 0, basis: 2 })",
        ),
        (
            "newerFenceWithdraws",
            [fence(2, 0, 1), steps(&["fence(1, 0)"])].concat(),
            "withdrawn == Set(1) and adoptions.forall(a => a.t == 2)",
        ),
        (
            "saturationCoveredInFlight",
            [
                first.clone(),
                invalidate(1, 1, 1, 3),
                steps(&["invalidate(1, 3, 1)"]),
            ]
            .concat(),
            concat!(
                "inflight.exists(r => r.id == 4 and r.value.sat and r.value.entries == Set()) ",
                "and cov.get(1).sat == Set(0) and not(pages.get(0).sat)"
            ),
        ),
        (
            "ackBeforeSuccessorFence",
            [first.clone(), invalidate(1, 1, 1, 3), fence(2, 0, 4)].concat(),
            "fenced.get(2) == Set(0) and covered(cov.get(2), 1, 1)",
        ),
        (
            "successorFenceBeforeCover",
            [
                first.clone(),
                steps(&[
                    "invalidate(1, 1, 1)",
                    "fence(2, 0)",
                    "applyId(4)",
                    "applyId(3)",
                    "replyId(3)",
                    "reread(1, 0)",
                    "replyId(4)",
                ]),
            ]
            .concat(),
            concat!(
                "withdrawn == Set(1) and acks == Set() and fenced.get(2) == Set(0) ",
                "and cov.get(2) == { entries: Set(), sat: Set() }"
            ),
        ),
        (
            "rereadAfterCondition",
            [
                first.clone(),
                steps(&[
                    "invalidate(1, 1, 1)",
                    "applyId(3)",
                    "timeoutId(3)",
                    "invalidate(1, 1, 1)",
                    "applyId(4)",
                    "replyId(4)",
                    "reread(1, 0)",
                ]),
                invalidate(1, 1, 1, 5),
            ]
            .concat(),
            "not(results.get(4).ok) and acks == Set({ t: 1, k: 1, v: 1, id: 5 })",
        ),
        (
            "saturateAfterReject",
            [
                first.clone(),
                steps(&[
                    "invalidate(1, 1, 1)",
                    "rejectId(3)",
                    "replyId(3)",
                    "saturateId(3)",
                    "applyId(4)",
                    "replyId(4)",
                ]),
            ]
            .concat(),
            concat!(
                "results.get(3).rejected and pages.get(0) == { fence: 1, ver: 2, entries: Set(), sat: true } ",
                "and acks == Set({ t: 1, k: 1, v: 1, id: 4 })"
            ),
        ),
        (
            "carryAfterConfirm",
            [
                first.clone(),
                invalidate(1, 1, 1, 3),
                steps(&[
                    "fence(2, 0)",
                    "applyId(4)",
                    "timeoutId(4)",
                    "fence(2, 0)",
                    "applyId(5)",
                    "replyId(5)",
                ]),
                fence(2, 1, 6),
                steps(&["fill(2, 1, 1)"]),
            ]
            .concat(),
            concat!(
                "timedOut == Set(4) and results.get(4).ok and results.get(5).kind == \"confirm\" ",
                "and adoptions.exists(a => a.t == 2 and a.p == 0 and a.basis == 5) ",
                "and refused == Set((2, 1, 1))"
            ),
        ),
        (
            "fenceLosesRace",
            [
                first.clone(),
                steps(&[
                    "invalidate(1, 1, 1)",
                    "fence(2, 0)",
                    "applyId(3)",
                    "replyId(3)",
                    "applyId(4)",
                    "replyId(4)",
                ]),
                fence(2, 0, 5),
                fence(2, 1, 6),
                steps(&["fill(2, 1, 1)"]),
            ]
            .concat(),
            concat!(
                "not(results.get(4).ok) and acks == Set({ t: 1, k: 1, v: 1, id: 3 }) ",
                "and refused == Set((2, 1, 1))"
            ),
        ),
        (
            "successorRefusesFillOfAckedResident",
            [
                first.clone(),
                steps(&["fill(1, 1, 1)"]),
                invalidate(1, 1, 1, 3),
                fence(2, 0, 4),
                fence(2, 1, 5),
                steps(&["fill(2, 1, 1)"]),
            ]
            .concat(),
            concat!(
                "acks.exists(a => a.t == 1 and a.k == 1 and a.v == 1) ",
                "and not(resident.contains((1, 1, 1))) ",
                "and refused == Set((2, 1, 1)) and resident.forall(r => r._1 != 2)"
            ),
        ),
        (
            "successorAdmitsUncoveredKey",
            [
                first.clone(),
                steps(&["fill(1, 2, 1)"]),
                invalidate(1, 1, 1, 3),
                fence(2, 0, 4),
                fence(2, 1, 5),
                steps(&["fill(2, 2, 1)", "fill(2, 1, 1)"]),
            ]
            .concat(),
            "resident.contains((2, 2, 1)) and refused == Set((2, 1, 1))",
        ),
        (
            "fencedBeforeFirstFill",
            [
                first.clone(),
                invalidate(1, 1, 1, 3),
                fence(2, 0, 4),
                fence(2, 1, 5),
                steps(&["fill(2, 1, 1)", "fill(2, 2, 1)"]),
            ]
            .concat(),
            "fenced.get(2) == PAGES and refused == Set((2, 1, 1)) and resident == Set((2, 2, 1))",
        ),
        (
            "repeatRestsOnAcknowledgedWrite",
            [
                first.clone(),
                invalidate(1, 1, 1, 3),
                steps(&["repeat(1, 1, 1)"]),
                invalidate(1, 3, 1, 4),
                steps(&["repeat(1, 1, 1)"]),
            ]
            .concat(),
            concat!(
                "acks == Set({ t: 1, k: 1, v: 1, id: 3 }, { t: 1, k: 3, v: 1, id: 4 }, ",
                "{ t: 1, k: 1, v: 1, id: 4 }) and nextId == 5 and pages.get(0).sat"
            ),
        ),
        (
            "repeatBesideSuccessorsFences",
            [
                first.clone(),
                steps(&[
                    "invalidate(1, 3, 1)",
                    "rejectId(3)",
                    "replyId(3)",
                    "saturateId(3)",
                    "applyId(4)",
                    "replyId(4)",
                ]),
                fence(2, 0, 5),
                fence(2, 1, 6),
                steps(&["repeat(1, 1, 1)", "fill(2, 1, 1)"]),
            ]
            .concat(),
            concat!(
                "acks == Set({ t: 1, k: 3, v: 1, id: 4 }, { t: 1, k: 1, v: 1, id: 4 }) ",
                "and fenced.get(2) == PAGES and refused == Set((2, 1, 1)) and nextId == 7"
            ),
        ),
        (
            "repeatRestsOnSuccessorsFenceWrite",
            [
                first.clone(),
                steps(&["invalidate(1, 1, 1)", "applyId(3)", "timeoutId(3)"]),
                fence(2, 0, 4),
                fence(2, 1, 5),
                steps(&["repeat(2, 1, 1)", "fill(2, 1, 1)"]),
            ]
            .concat(),
            concat!(
                "acks == Set({ t: 2, k: 1, v: 1, id: 4 }) and timedOut == Set(3) ",
                "and refused == Set((2, 1, 1)) and nextId == 6"
            ),
        ),
        (
            "heldEntriesShareOneWrite",
            [
                first.clone(),
                steps(&[
                    "fill(1, 1, 1)",
                    "hold(1, 1, 1, false)",
                    "hold(1, 3, 1, true)",
                    "cover(1, 0, true)",
                    "applyId(3)",
                    "replyId(3)",
                ]),
                fence(2, 0, 4),
                fence(2, 1, 5),
                steps(&["fill(2, 1, 1)", "fill(2, 3, 1)"]),
            ]
            .concat(),
            concat!(
                "nextId == 6 and pages.get(0).sat and resident == Set() and acks == Set() ",
                "and refused == Set((2, 1, 1), (2, 3, 1))"
            ),
        ),
        (
            "heldBesideAWriteLeavesWithTheNext",
            [
                first.clone(),
                steps(&[
                    "hold(1, 1, 1, false)",
                    "cover(1, 0, false)",
                    "hold(1, 3, 1, true)",
                    "applyId(3)",
                    "replyId(3)",
                    "cover(1, 0, true)",
                    "applyId(4)",
                    "replyId(4)",
                ]),
            ]
            .concat(),
            concat!(
                "results.get(3).page.entries == Set((1, 1)) and pages.get(0).sat ",
                "and owed(1, 0) == Set() and nextId == 5"
            ),
        ),
        (
            "answerWaitsForTheWriteThatCarriedIt",
            [
                first.clone(),
                steps(&[
                    "hold(1, 1, 1, false)",
                    "cover(1, 0, false)",
                    "hold(1, 3, 1, false)",
                    "applyId(3)",
                    "replyId(3)",
                    "answer(1, 1, 1)",
                    "cover(1, 0, false)",
                    "applyId(4)",
                    "replyId(4)",
                    "answer(1, 3, 1)",
                ]),
            ]
            .concat(),
            concat!(
                "acks == Set({ t: 1, k: 1, v: 1, id: 3 }, { t: 1, k: 3, v: 1, id: 4 }) ",
                "and pages.get(0).entries == Set((1, 1), (3, 1))"
            ),
        ),
        (
            "answersBehindTheWithdrawal",
            [
                first.clone(),
                steps(&[
                    "hold(1, 1, 1, false)",
                    "hold(1, 3, 1, false)",
                    "cover(1, 0, false)",
                    "applyId(3)",
                    "replyId(3)",
                    "hold(1, 2, 1, false)",
                    "cover(1, 1, false)",
                ]),
                fence(2, 0, 5),
                fence(2, 1, 6),
                steps(&[
                    "applyId(4)",
                    "replyId(4)",
                    "reread(1, 1)",
                    "answer(1, 1, 1)",
                    "answer(1, 3, 1)",
                    "fill(2, 1, 1)",
                    "fill(2, 3, 1)",
                    "fill(2, 2, 1)",
                ]),
            ]
            .concat(),
            concat!(
                "withdrawn == Set(1) and acks == Set({ t: 1, k: 1, v: 1, id: 3 }, { t: 1, k: 3, v: 1, id: 3 }) ",
                "and refused == Set((2, 1, 1), (2, 3, 1)) and resident == Set((2, 2, 1))"
            ),
        ),
        (
            "purgeSparesTheNewerVersion",
            [
                first.clone(),
                steps(&[
                    "fill(1, 3, 3)",
                    "fill(1, 3, 1)",
                    "purge(1, 3, 1, 2, false)",
                    "cover(1, 0, false)",
                    "applyId(3)",
                    "replyId(3)",
                    "answer(1, 3, 1)",
                    "answer(1, 3, 2)",
                ]),
            ]
            .concat(),
            concat!(
                "resident == Set((1, 3, 3)) and acks.map(a => (a.k, a.v)) == Set((3, 1), (3, 2)) ",
                "and not(covered(cov.get(1), 3, 3))"
            ),
        ),
        (
            "hullTakesTheVersionBetween",
            [
                first.clone(),
                steps(&[
                    "purge(1, 3, 3, 3, false)",
                    "fill(1, 3, 2)",
                    "purge(1, 3, 1, 1, false)",
                    "fill(1, 3, 2)",
                ]),
            ]
            .concat(),
            concat!(
                "resident == Set() and refused == Set((1, 3, 2)) ",
                "and wide(cov.get(1)) == Set((3, 1), (3, 2), (3, 3))"
            ),
        ),
        (
            "purgeThatSaturatesSparesNothing",
            [
                first.clone(),
                steps(&[
                    "hold(1, 1, 1, false)",
                    "fill(1, 3, 2)",
                    "purge(1, 3, 1, 1, true)",
                ]),
            ]
            .concat(),
            "resident == Set() and cov.get(1).sat == Set(0) and wide(cov.get(1)) == Set((3, 1))",
        ),
        (
            "invalidateOverAConditionReread",
            [
                first.clone(),
                steps(&["invalidate(1, 1, 1)", "applyId(3)", "timeoutId(3)"]),
                invalidate(1, 1, 1, 4),
                invalidate(1, 1, 1, 5),
                steps(&["reread(1, 0)", "fill(1, 1, 1)"]),
            ]
            .concat(),
            concat!(
                "Set(4, 5).forall(i => not(results.get(i).ok) and not(results.get(i).rejected)) ",
                "and acks == Set() and stale == Set() ",
                "and known.get(1).get(0) == pages.get(0) and pages.get(0).ver == 2 ",
                "and refused == Set((1, 1, 1))"
            ),
        ),
        (
            "invalidateOverARejectionReread",
            [
                first.clone(),
                steps(&["invalidate(1, 1, 1)", "rejectId(3)", "replyId(3)"]),
                invalidate(1, 1, 1, 4),
                steps(&["fill(1, 3, 1)"]),
            ]
            .concat(),
            concat!(
                "results.get(3).rejected and oversized.map(r => r.id) == Set(3) ",
                "and acks == Set({ t: 1, k: 1, v: 1, id: 4 }) ",
                "and pages.get(0) == { fence: 1, ver: 2, entries: Set((1, 1)), sat: false } ",
                "and resident == Set((1, 3, 1))"
            ),
        ),
        (
            "secondEntryBehindAnUnknownWrite",
            [
                first.clone(),
                steps(&[
                    "hold(1, 1, 1, false)",
                    "cover(1, 0, false)",
                    "applyId(3)",
                    "timeoutId(3)",
                    "hold(1, 3, 1, true)",
                    "cover(1, 0, true)",
                    "applyId(4)",
                    "replyId(4)",
                    "reread(1, 0)",
                    "cover(1, 0, true)",
                    "applyId(5)",
                    "replyId(5)",
                    "fill(1, 3, 1)",
                ]),
            ]
            .concat(),
            concat!(
                "timedOut == Set(3) and not(results.get(4).ok) and results.get(4).page.sat ",
                "and owed(1, 0) == Set() ",
                "and pages.get(0) == { fence: 1, ver: 3, entries: Set(), sat: true } ",
                "and refused == Set((1, 3, 1))"
            ),
        ),
        (
            "secondEntryAloneBehindAnUnknownWrite",
            [
                first,
                steps(&[
                    "invalidate(1, 1, 1)",
                    "applyId(3)",
                    "timeoutId(3)",
                    "hold(1, 3, 1, true)",
                ]),
                invalidate(1, 3, 1, 4),
                steps(&["reread(1, 0)"]),
                invalidate(1, 3, 1, 5),
                steps(&["fill(1, 1, 1)"]),
            ]
            .concat(),
            concat!(
                "timedOut == Set(3) and not(results.get(4).ok) and not(results.get(4).rejected) ",
                "and results.get(4).page.entries == Set((3, 1)) and not(results.get(4).page.sat) ",
                "and pages.get(0).sat and acks == Set({ t: 1, k: 3, v: 1, id: 5 }) ",
                "and refused == Set((1, 1, 1))"
            ),
        ),
    ]
}

fn unfenced() -> Settings {
    let mut settings = Settings::default();
    settings.insert(UNFENCED.0.into(), UNFENCED.1.into());
    settings
}

/// A run's bound is its recipe's length, and a run starts with every page unfenced.
fn run_settings(steps: usize) -> Settings {
    let mut settings = Settings::default();
    settings.insert("BOUND".into(), steps.to_string());
    settings.insert(UNFENCED.0.into(), UNFENCED.1.into());
    settings
}

fn replayed() -> Vec<(&'static str, Vec<String>, &'static str)> {
    let undriven = |step: &String| {
        step.starts_with("repeat(") || step.starts_with("answer(") || step.starts_with("purge(")
    };
    let mut runs = runs();
    runs.retain(|(_, recipe, _)| !recipe.iter().any(undriven));
    runs
}

pub(crate) fn writer_traces() -> Vec<fixtures::Trace> {
    let trace = |(name, recipe, _): (&str, Vec<String>, _)| {
        let bound = Settings::overlaid(CONSTANTS, &run_settings(recipe.len()));
        let actions: Vec<&str> = recipe.iter().map(String::as_str).collect();
        let case = module(
            "coverageCase",
            FAMILY_NAME,
            &forms::binding_text(&bound),
            &grouped(Some(&actions)),
        );
        fixtures::Trace::directed(name.into(), REPLAY_SEED, recipe, case, Vec::new())
    };
    replayed().into_iter().map(trace).collect()
}

/// Each committed trace binds by its recipe, its count of steps and the model's digest.
fn declaration() -> Result<Declaration, Refusal> {
    let recipes = replayed()
        .into_iter()
        .map(|(name, recipe, _)| (name, recipe));
    forms::recipe_traces((FIXTURES, FAMILY_NAME, MODEL), recipes)
}

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let named = |name: String| forms::declaration("coverage", name);
    let mut cases = vec![
        forms::typecheck("coverage")?,
        forms::safety("coverage")?,
        Case::try_from(CaseFields {
            invariant: Some("safety".into()),
            settings: unfenced(),
            ..named("coverage-safety-unfenced".into())
        })?,
    ];
    for name in INVARIANTS {
        cases.push(Case::try_from(CaseFields {
            invariant: Some((*name).into()),
            ..named(format!("coverage-{name}"))
        })?);
    }
    for witness in WITNESSES {
        cases.push(forms::reach("coverage", witness)?);
    }
    for (name, recipe, outcome) in runs() {
        let len = recipe.len();
        cases.push(Case::try_from(CaseFields {
            invariant: Some("runSafety".into()),
            recipe,
            settings: run_settings(len),
            extra: format!("  val runSafety = safety and (turn == {len} implies ({outcome}))\n"),
            ..named(format!("coverage-run-{name}"))
        })?);
    }
    for &(name, property, mutations) in MUTANTS {
        let settings = MUTANT_SETTINGS.iter().find(|(of, _)| *of == name);
        let planted = Case::try_from(CaseFields {
            invariant: Some(property.into()),
            expected: Expected::Violation,
            mutations: mutations
                .iter()
                .map(|&(a, b)| (a.into(), b.into()))
                .collect(),
            ..named(format!("coverage-mutant-{name}"))
        })?;
        cases.push(forms::settled(
            planted,
            settings.map_or(&[], |(_, settings)| *settings),
        )?);
    }
    let versions = |f: CaseFields, settings: &[(&str, &str)]| {
        let stepped = CaseFields {
            step: Some(VERSIONS.into()),
            ..f
        };
        forms::settled(Case::try_from(stepped)?, settings)
    };
    let safety = |name: &str| CaseFields {
        invariant: Some("safety".into()),
        ..named(name.into())
    };
    cases.push(versions(safety("coverage-safety-versions"), ONE_TENURE)?);
    cases.push(versions(
        safety("coverage-safety-versions-successor"),
        SUCCESSOR,
    )?);
    for &(name, property, mutations) in VERSION_MUTANTS {
        let planted = CaseFields {
            invariant: Some(property.into()),
            expected: Expected::Violation,
            mutations: mutations
                .iter()
                .map(|&(a, b)| (a.into(), b.into()))
                .collect(),
            ..named(format!("coverage-mutant-{name}"))
        };
        cases.push(versions(planted, ONE_TENURE)?);
    }
    let replay = CaseFields {
        command: Command::Replay,
        family: FAMILY_NAME.into(),
        ..CaseFields::new("coverage-replay")
    };
    cases.push(Case::try_from(replay)?);
    Ok(cases)
}

fn inputs(case: &Case, source: &Path) -> Result<InputTexts, Refusal> {
    forms::framed(
        case,
        source,
        "coverage",
        &forms::bindings(CONSTANTS, case),
        grouped,
    )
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
    let recipe = (!case.fields().recipe.is_empty()).then_some("recipe");
    let versions = (case.fields().step.as_deref() == Some(VERSIONS)).then_some(VERSIONS);
    framed_argv(
        case,
        quint,
        directory,
        port,
        "coverage",
        recipe.or(versions),
    )
}

pub(super) const FAMILY: Family = Family {
    constants: CONSTANTS,
    module: &Module {
        witness_model: None,
        cases,
    },
    inputs,
    argv,
    binds_traces: Traces::Bound(|_| declaration()),
};
