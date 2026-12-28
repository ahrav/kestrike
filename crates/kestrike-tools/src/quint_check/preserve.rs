//! The preservation family's cases. The replay case comes last and binds the committed trace of each run that
//! [`REPLAYED`] names, the run's recipe as the unchanged model takes it, which the replay against the takeover
//! histories' first tenure drives.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::path::Path;

use super::coverage::{framed_argv, steps};
use super::dispatch::{Family, Module};
use super::tenure::prefixed;
use super::{
    Case, CaseFields, Command, Declaration, Depth, Expected, InputTexts, Refusal, Settings, Trace,
    Traces, forms,
};
use crate::fixtures;
use crate::fixtures::case::{bounded as case_text, grouped};
use crate::json::{Integer, Object, Value};

#[cfg(test)]
#[path = "preserve_tests.rs"]
mod tests;

const FIXTURES: &str = "crates/kestrike/src/net/takeover_history_tests/preserve_replay_fixtures";
const REPLAY_TEST: &str =
    "net::takeover_history_tests::preserve_replay::generated_preserve_traces_replay";
/// The seed of every replay trace. A recipe's picks are all from singleton sets, so it selects nothing.
const REPLAY_SEED: u64 = 0xbe00;
/// The runs that have a committed trace.
const REPLAYED: [&str; 9] = [
    "slotsExhausted",
    "warmTakeover",
    "chainABC",
    "fencedCrash",
    "tombCompleted",
    "tombLanded",
    "tombLost",
    "faultLocal",
    "faultRepaired",
];
/// The actions the replay drives. It compares each trace up to its first step of another action.
const DRIVEN: [&str; 6] = ["fill", "drop", "tombDone", "capture", "applyId", "ackId"];
const BOUND: &str = "9";
const CONSTANTS: &[(&str, &str)] = &[("BOUND", BOUND)];
const DAMAGE_BOUND: &str = "8";
const WITNESSES: &[&str] = &[
    "witnessWarm",
    "witnessStaleLanding",
    "witnessBarrierFreed",
    "witnessRefusedSlot",
    "witnessRefusedFull",
    "witnessRefusedLog",
    "witnessRefusedReplace",
    "witnessExcluded",
    "witnessTombLanded",
    "witnessChain",
    "witnessReopen",
    "witnessDeposedWrite",
    "witnessFencedCrash",
    "witnessFallback",
    "witnessColdTakeover",
];
const DAMAGE_WITNESSES: &[&str] = &["witnessDamagedLoss"];
const FALLBACK_TURNS: usize = 7;
const FALLBACK_WITNESSES: &[&str] = &["witnessColdRecovered", "witnessColdTenurePublished"];
const UNNAMES: &str = "named: -1, ver: st.ver + 1, known: st.ver + 1,";
const KEEPS_NAMED: Changes = &[(
    UNNAMES,
    "named: st.named, ver: st.ver + 1, known: st.ver + 1,",
)];
const NO_END_RUNS: &[(&str, &str)] = &[
    (
        "warmTakeover",
        "Retained and LossIsFaultLocal and NoResurrection",
    ),
    (
        "chainABC",
        "Retained and LossIsFaultLocal and NoResurrection",
    ),
    (
        "fencedCrash",
        "Retained and LossIsFaultLocal and NoResurrection",
    ),
    ("faultLocal", "LossIsFaultLocal"),
    ("faultLocalRow", "LossIsFaultLocal"),
    ("faultLocalTwo", "LossIsFaultLocal"),
    ("faultRepaired", "LossIsFaultLocal"),
];
const KEPT: &str = "val kept = cut.ws.filter(r => loadable(r, cut.lsn)).map(r => m(r).ref)";
const KEEPS_NOTHING: &[(&str, &str)] = &[(
    "    val kept = cut.ws.filter(r => loadable(r, cut.lsn)).map(r => m(r).ref)",
    "    val kept: Set[int] = Set()",
)];
const ALL_OR_NOTHING: &[(&str, &str)] = &[(
    KEPT,
    concat!(
        "val kept = if (cut.ws.forall(r => m(r).ref == 0 or loadable(r, cut.lsn))) ",
        "cut.ws.filter(r => loadable(r, cut.lsn)).map(r => m(r).ref) else Set()"
    ),
)];
const NO_END: &[(&str, &str)] = &[("pure val END = true", "pure val END = false")];
const REPLAY_SKIP: &[(&str, &str)] = &[(" or tombVisible(w, l)", "")];
const BOTH_HIT_STEP: usize = 20;
const LAND_GUARD: &[(&str, &str)] = &[("all { st.img.get(a.unit) != a.id, land(a) }", "land(a)")];
const LAND_ID_GUARD: &[(&str, &str)] =
    &[("all { i > 0, st.meta.keys().contains(i),", "all { true,")];

fn published() -> Vec<String> {
    steps(&["fill(0)", "fill(1)", "capture", "applyId(5)", "ackId(5)"])
}

fn takeover() -> Vec<String> {
    steps(&["lose", "takeover", "fence", "recover"])
}

fn fallback() -> Vec<String> {
    steps(&[
        "lose", "takeover", "fence", "fallback", "takeover", "fence", "recover",
    ])
}

fn fallback_root() -> Vec<String> {
    [published(), steps(&["lose", "takeover", "fence"])].concat()
}

fn journal_fallback() -> Vec<String> {
    [evicted(), steps(&["tombDone(6)"]), fallback()].concat()
}

fn warm() -> Vec<String> {
    [published(), takeover()].concat()
}

fn fenced_crash() -> Vec<String> {
    [
        published(),
        steps(&[
            "lose", "takeover", "fence", "lose", "takeover", "fence", "recover",
        ]),
    ]
    .concat()
}

fn evicted() -> Vec<String> {
    [published(), steps(&["drop(0, \"evict\")"])].concat()
}

fn cycle(at: u32) -> Vec<String> {
    vec![
        "capture".into(),
        format!("applyId({at})"),
        format!("ackId({at})"),
    ]
}

fn both_hit() -> Vec<String> {
    [
        steps(&["fill(0)"]),
        cycle(4),
        cycle(7),
        cycle(10),
        steps(&["capture", "barrier"]),
        cycle(13),
        steps(&["landId(2)"]),
        cycle(16),
        steps(&["landId(5)"]),
        takeover(),
    ]
    .concat()
}

fn log_full() -> Vec<String> {
    [
        evicted(),
        steps(&[
            "tombDone(6)",
            "fill(0)",
            "capture",
            "applyId(10)",
            "drop(1, \"evict\")",
            "drop(0, \"evict\")",
        ]),
    ]
    .concat()
}

fn preempt() -> Vec<String> {
    [
        steps(&[
            "fill(0)",
            "drop(0, \"invalidate\")",
            "fill(1)",
            "capture",
            "applyId(5)",
            "ackId(5)",
            "lose",
            "takeover",
        ]),
        takeover().into_iter().skip(1).collect(),
        steps(&["fill(0)", "capture", "applyId(9)", "landId(1)"]),
    ]
    .concat()
}

fn rollback() -> Vec<String> {
    [
        steps(&["fill(0)", "capture", "applyId(4)", "ackId(4)"]),
        takeover(),
        steps(&["capture", "applyId(7)", "ackId(7)"]),
        takeover(),
        steps(&["lose", "rollback", "reopen", "takeover", "fence", "recover"]),
    ]
    .concat()
}

fn invisible() -> Vec<String> {
    [
        steps(&[
            "fill(0)",
            "capture",
            "applyId(4)",
            "ackId(4)",
            "drop(0, \"invalidate\")",
            "fill(1)",
            "fill(0)",
            "drop(0, \"expire\")",
            "fill(0)",
            "barrier",
            "fill(0)",
            "landId(1)",
            "capture",
            "applyId(10)",
            "ackId(10)",
        ]),
        takeover(),
    ]
    .concat()
}

fn chain_evict() -> Vec<String> {
    [
        warm(),
        steps(&["drop(1, \"evict\")", "tombDone(6)", "fill(1)"]),
        takeover(),
        steps(&[
            "fill(1)",
            "drop(1, \"invalidate\")",
            "fill(1)",
            "capture",
            "applyId(12)",
            "landId(7)",
        ]),
    ]
    .concat()
}

fn deposed() -> Vec<String> {
    [
        published(),
        steps(&[
            "lose",
            "takeover",
            "drop(1, \"invalidate\")",
            "fill(1)",
            "capture",
            "applyId(9)",
            "fence",
            "recover",
            "landId(6)",
        ]),
    ]
    .concat()
}

fn ancestor() -> Vec<String> {
    [
        steps(&[
            "fill(0)",
            "fill(1)",
            "drop(0, \"invalidate\")",
            "fill(0)",
            "capture",
            "applyId(6)",
            "ackId(6)",
            "drop(0, \"evict\")",
            "tombDone(7)",
        ]),
        takeover(),
        steps(&[
            "drop(1, \"evict\")",
            "fill(0)",
            "capture",
            "drop(0, \"evict\")",
            "tombDone(13)",
        ]),
        takeover(),
    ]
    .concat()
}

fn journal_wrap() -> Vec<String> {
    [
        evicted(),
        steps(&[
            "tombDone(6)",
            "fill(0)",
            "capture",
            "applyId(10)",
            "ackId(10)",
            "barrier",
            "drop(1, \"evict\")",
            "drop(0, \"evict\")",
            "tombDone(12)",
        ]),
        takeover(),
    ]
    .concat()
}

fn release_reuse() -> Vec<String> {
    [
        published(),
        steps(&[
            "drop(1, \"expire\")",
            "drop(0, \"evict\")",
            "tombDone(6)",
            "barrier",
            "fill(0)",
            "fill(1)",
        ]),
        takeover(),
    ]
    .concat()
}

fn journal_reuse() -> Vec<String> {
    [
        steps(&[
            "fill(0)",
            "capture",
            "applyId(4)",
            "ackId(4)",
            "drop(0, \"evict\")",
            "tombDone(5)",
            "fill(0)",
            "capture",
            "applyId(9)",
            "ackId(9)",
            "barrier",
            "drop(0, \"evict\")",
            "tombDone(10)",
            "fill(0)",
            "capture",
            "applyId(14)",
            "ackId(14)",
            "drop(0, \"evict\")",
            "tombDone(15)",
            "landId(5)",
        ]),
        takeover(),
    ]
    .concat()
}

fn rollback_reuse() -> Vec<String> {
    [
        steps(&["fill(0)", "capture", "applyId(4)", "ackId(4)"]),
        takeover(),
        steps(&["drop(0, \"evict\")", "capture", "applyId(8)", "ackId(8)"]),
        takeover(),
        steps(&["fill(0)", "lose", "rollback"]),
    ]
    .concat()
}

fn fault_local(corrupted: &[&str]) -> Vec<String> {
    [published(), steps(corrupted), takeover()].concat()
}

fn tomb(ending: &str) -> Vec<String> {
    [evicted(), steps(&[ending]), takeover()].concat()
}

fn slots_exhausted() -> Vec<String> {
    steps(&["fill(0)", "capture", "capture", "capture", "capture"])
}

fn payload_full() -> Vec<String> {
    [log_full(), steps(&["fill(1)"])].concat()
}

fn invalidated() -> Vec<String> {
    steps(&["fill(0)", "drop(0, \"invalidate\")", "barrier"])
}

struct Run {
    name: &'static str,
    recipe: Vec<String>,
    outcome: &'static str,
    checks: BTreeMap<i64, &'static str>,
}

fn row<const N: usize>(
    name: &'static str,
    recipe: Vec<String>,
    outcome: &'static str,
    checks: [(i64, &'static str); N],
) -> Run {
    Run {
        name,
        recipe,
        outcome,
        checks: BTreeMap::from(checks),
    }
}

fn runs() -> Vec<Run> {
    let landed = "ev == \"landEnded\"";
    vec![
        row("warmTakeover", warm(), "st.recovered == Set(1, 2)", []),
        row(
            "invisibleAttempt",
            invisible(),
            "st.recovered == Set(5, 7)",
            [(9, "ev == \"refusedFull\""), (12, landed)],
        ),
        row(
            "bothCopiesHit",
            both_hit(),
            "st.recovered == Set(1) and st.named == 1",
            [(11, "ev == \"refusedSlot\""), (16, landed), (20, landed)],
        ),
        row(
            "tombCompleted",
            tomb("tombDone(6)"),
            "st.recovered == Set(2)",
            [],
        ),
        row(
            "tombLanded",
            tomb("landId(6)"),
            "st.recovered == Set(2) and st.tombs == Set(6)",
            [],
        ),
        row(
            "tombLost",
            [evicted(), takeover()].concat(),
            "st.recovered == Set(1, 2) and st.tombs == Set()",
            [],
        ),
        row(
            "chainABC",
            [
                published(),
                steps(&["lose", "takeover", "takeover", "fence", "recover"]),
            ]
            .concat(),
            "st.recovered == Set(1, 2) and st.ten == 3",
            [],
        ),
        row(
            "chainABCevict",
            chain_evict(),
            "ev == \"landEnded\" and st.recovered == Set(1) and st.ten == 3 and st.named == 1",
            [],
        ),
        row(
            "deposedWrites",
            deposed(),
            "ev == \"landEnded\" and st.recovered == Set(1) and st.named == 0",
            [],
        ),
        row(
            "slotsExhausted",
            slots_exhausted(),
            "ev == \"refusedSlot\"",
            [],
        ),
        row(
            "logFull",
            log_full(),
            "ev == \"refusedLog\" and st.live.get(0) == 7",
            [],
        ),
        row("payloadFull", payload_full(), "ev == \"refusedFull\"", []),
        row(
            "exhaustedTakeover",
            [payload_full(), takeover()].concat(),
            "st.recovered == Set(2, 7) and st.named == 1",
            [],
        ),
        row(
            "storeRollback",
            rollback(),
            "st.recovered == Set(1) and st.ten == 4",
            [],
        ),
        row(
            "faultLocal",
            fault_local(&["corrupt(1)"]),
            "st.recovered == Set(1) and st.lost == Set(2)",
            [],
        ),
        row(
            "faultLocalRow",
            fault_local(&["corrupt(4)"]),
            "st.recovered == Set(1) and st.lost == Set(2)",
            [],
        ),
        row(
            "takeoverBeforePreempt",
            preempt(),
            "ev == \"landEnded\" and st.named == 1",
            [],
        ),
        row(
            "replaceRefused",
            [
                evicted(),
                steps(&["fill(0)", "tombDone(6)", "fill(0)"]),
                takeover(),
            ]
            .concat(),
            "st.recovered == Set(2) and st.live.get(0) == 0",
            [(7, "ev == \"refusedReplace\""), (9, "st.live.get(0) == 7")],
        ),
        row(
            "journalWrap",
            journal_wrap(),
            "st.recovered == Set(2) and st.tombs == Set(6, 12) and st.own.get(9) == 12",
            [(14, "ev == \"tomb\" and st.own.get(9) == 12")],
        ),
        row(
            "releaseReuse",
            release_reuse(),
            "st.recovered == Set()",
            [(10, "st.own.get(0) == 7"), (11, "st.own.get(1) == 8")],
        ),
        row(
            "fencedCrash",
            fenced_crash(),
            "st.recovered == Set(1, 2) and st.named == 0 and st.ten == 3",
            [],
        ),
        row(
            "faultRepaired",
            fault_local(&["corrupt(1)", "landId(2)"]),
            "st.recovered == Set(1, 2) and st.lost == Set()",
            [(7, "st.corrupted == Set() and st.img.get(1) == 2")],
        ),
        row(
            "faultLocalTwo",
            fault_local(&["corrupt(1)", "corrupt(4)"]),
            "st.recovered == Set(1) and st.lost == Set(2) and st.corrupted == Set(1, 4)",
            [],
        ),
        row(
            "damageRepairedByFill",
            [fault_local(&["corrupt(1)"]), steps(&["fill(1)"])].concat(),
            "st.corrupted == Set() and st.live.get(1) == 6 and st.own.get(1) == 6",
            [],
        ),
        row(
            "rollbackPastReuse",
            [
                rollback_reuse(),
                steps(&["reopen"]),
                takeover().into_iter().skip(1).collect(),
            ]
            .concat(),
            "st.named == 1 and st.recovered == Set() and st.ten == 4",
            [(19, "st.restored and st.named == 0 and st.img.get(0) == 9")],
        ),
        row(
            "coldFallback",
            [published(), fallback()].concat(),
            concat!(
                "st.recovered == Set() and st.named == -1 and st.ten == 3 and st.dropped == Set(1, 2) ",
                "and st.free == UNITS and KEYS.forall(k => st.live.get(k) == 0)"
            ),
            [(
                9,
                "ev == \"fallback\" and st.named == -1 and st.ver == 3 and st.ten == 2 and st.poss == Set()",
            )],
        ),
        row(
            "coldThenWarm",
            [
                published(),
                fallback(),
                steps(&["fill(0)", "capture", "applyId(9)", "ackId(9)"]),
                takeover(),
            ]
            .concat(),
            "st.recovered == Set(6) and st.named == 0 and st.ten == 4 and st.dropped == Set(1, 2)",
            [],
        ),
        row(
            "fallbackEndsStalePublish",
            [
                published(),
                steps(&[
                    "capture",
                    "lose",
                    "takeover",
                    "fence",
                    "fallback",
                    "applyId(8)",
                ]),
            ]
            .concat(),
            "ev == \"apply\" and st.named == -1 and not(st.committed.contains(8)) and st.ver == 3",
            [],
        ),
        row(
            "fallbackKeepsAcked",
            [published(), steps(&["drop(0, \"invalidate\")"]), fallback()].concat(),
            "st.recovered == Set() and st.acked == Set(1) and st.named == -1",
            [],
        ),
        row(
            "coldFallbackFreesJournal",
            journal_fallback(),
            "st.recovered == Set() and st.free == UNITS and st.tombs == Set(6) and st.named == -1",
            [],
        ),
        row(
            "damageRepairedByCapture",
            [
                fault_local(&["corrupt(4)"]),
                steps(&["capture", "applyId(8)", "ackId(8)", "barrier", "capture"]),
            ]
            .concat(),
            "st.corrupted == Set() and st.img.get(4) == 10",
            [],
        ),
    ]
}

type Changes = &'static [(&'static str, &'static str)];

fn mutants() -> Vec<(&'static str, &'static str, Vec<String>, Changes)> {
    vec![
        (
            "total-eviction",
            "LossIsFaultLocal",
            warm(),
            &[(KEPT, "val kept: Set[int] = Set()")],
        ),
        (
            "total-eviction-behind-a-fenced-crash",
            "LossIsFaultLocal",
            fenced_crash(),
            KEEPS_NOTHING,
        ),
        (
            "all-or-nothing-load",
            "LossIsFaultLocal",
            fault_local(&["corrupt(1)"]),
            ALL_OR_NOTHING,
        ),
        (
            "all-or-nothing-load-row",
            "LossIsFaultLocal",
            fault_local(&["corrupt(4)"]),
            ALL_OR_NOTHING,
        ),
        (
            "skipped-tombstone",
            "Retained",
            [
                published(),
                steps(&["drop(0, \"evict\")", "barrier", "fill(0)"]),
            ]
            .concat(),
            &[(
                "val needsTomb = how == \"evict\" and inPoss(w)",
                "val needsTomb = false",
            )],
        ),
        (
            "replay-skips-tombstone",
            "NoResurrection",
            tomb("tombDone(6)"),
            REPLAY_SKIP,
        ),
        (
            "replay-skips-landed-tombstone",
            "NoResurrection",
            tomb("landId(6)"),
            REPLAY_SKIP,
        ),
        (
            "reuse-after-grace",
            "Retained",
            steps(&[
                "fill(0)",
                "capture",
                "applyId(4)",
                "ackId(4)",
                "drop(0, \"invalidate\")",
                "graceRelease",
                "fill(1)",
                "capture",
                "applyId(8)",
                "ackId(8)",
                "landId(1)",
            ]),
            &[("pure val GRACE = false", "pure val GRACE = true")],
        ),
        ("premise-no-end", "Retained", preempt(), NO_END),
        (
            "barrier-no-end",
            "Retained",
            [invalidated(), steps(&["fill(0)", "capture", "landId(1)"])].concat(),
            NO_END,
        ),
        (
            "retained-reads-restored-named",
            "Retained",
            rollback_reuse(),
            &[(
                "if (st.named >= 0 and not(st.restored))",
                "if (st.named >= 0)",
            )],
        ),
        (
            "recover-installs-nothing",
            "RecoveredInstalled",
            warm(),
            &[(
                "live: KEYS.mapBy(k => kept.fold(0, (a, w) => if (m(w).key == k) w else a))",
                "live: KEYS.mapBy(k => 0)",
            )],
        ),
        (
            "preempt-last-owner-only",
            "Retained",
            preempt(),
            &[("a.t >= st.ten", "a.t != st.ten - 1")],
        ),
        (
            "fence-keeps-previous",
            "Retained",
            chain_evict(),
            &[("a.t >= st.ten", "a.t >= st.ten - 1")],
        ),
        (
            "fixed-generation-gap",
            "TenureUnique",
            rollback().into_iter().take(19).collect(),
            &[(
                "ten: st.issued.fold(0, (a, x) => if (x > a) x else a)",
                "ten: st.snap.ten + 1",
            )],
        ),
        (
            "ancestor-truncation",
            "NoResurrection",
            ancestor(),
            &[(".union(required.map(b => (b, st.img.get(b))))", "")],
        ),
        (
            "larger-slots",
            "Retained",
            [
                steps(&["fill(0)"]),
                cycle(4),
                cycle(7),
                steps(&["capture", "applyId(10)", "landId(2)"]),
            ]
            .concat(),
            &[
                ("pure val SLOTS = 3", "pure val SLOTS = 4"),
                (
                    "quar: st.quar.union(out),",
                    "quar: st.quar.union(out.exclude(rows)), free: st.free.union(out.intersect(rows)),",
                ),
            ],
        ),
        (
            "partition-overlap",
            "Partition",
            invalidated(),
            &[(
                "st.att, free: st.free.union(st.quar), quar: Set()",
                "st.att, free: st.free.union(st.quar), quar: st.quar",
            )],
        ),
        (
            "refusal-writes",
            "RefusalChangesNothing",
            log_full(),
            &[(
                "tick(\"refusedLog\"), st' = st }",
                "tick(\"refusedLog\"), st' = { ...st, lsn: st.lsn + 1 } }",
            )],
        ),
        (
            "full-refusal-writes",
            "RefusalChangesNothing",
            payload_full(),
            &[(
                "tick(\"refusedFull\"), st' = st }",
                "tick(\"refusedFull\"), st' = { ...st, nextW: st.nextW + 1 } }",
            )],
        ),
        (
            "slot-refusal-writes",
            "RefusalChangesNothing",
            slots_exhausted(),
            &[(
                "tick(\"refusedSlot\"), st' = st }",
                "tick(\"refusedSlot\"), st' = { ...st, nextW: st.nextW + 1 } }",
            )],
        ),
        (
            "replace-refusal-writes",
            "RefusalChangesNothing",
            [evicted(), steps(&["fill(0)"])].concat(),
            &[(
                "tick(\"refusedReplace\"), st' = st }",
                "tick(\"refusedReplace\"), st' = { ...st, nextW: st.nextW + 1 } }",
            )],
        ),
        (
            "replace-before-tombstone",
            "NoResurrection",
            [evicted(), steps(&["fill(0)"]), takeover()].concat(),
            &[(
                "def replacing(k: int): bool = st.pendTomb.exists(t => m(t).key == k)",
                "def replacing(k: int): bool = false",
            )],
        ),
        (
            "all-or-nothing-load-two",
            "LossIsFaultLocal",
            fault_local(&["corrupt(1)", "corrupt(4)"]),
            ALL_OR_NOTHING,
        ),
        ("journal-no-end", "NoResurrection", journal_reuse(), NO_END),
        (
            "barrier-exposes-free",
            "FreeUnexposed",
            invalidated(),
            NO_END,
        ),
        (
            "barrier-breaks-agreement",
            "AttemptsAgree",
            invalidated(),
            NO_END,
        ),
        (
            "fill-skips-image",
            "OwnedIntact",
            steps(&["fill(0)"]),
            &[(
                "img: st.img.set(u, w), own: st.own.set(u, w)",
                "own: st.own.set(u, w)",
            )],
        ),
        (
            "release-named-rows",
            "CutsOwned",
            published(),
            &[(
                "val rows = st.poss.exclude(Set(p.slot))",
                "val rows = st.poss",
            )],
        ),
        (
            "shrink-drops-named",
            "NamedIsPossible",
            published(),
            &[(
                "poss: if (shrink) Set(p.slot) else st.poss",
                "poss: if (shrink) Set() else st.poss",
            )],
        ),
        (
            "tomb-keeps-head",
            "Support",
            evicted(),
            &[(
                "nextW: t + 1, lsn: st.lsn + 1,",
                "nextW: t + 1, lsn: st.lsn,",
            )],
        ),
        (
            "cold-keeps-named",
            "DroppedStaysOut",
            [published(), fallback().into_iter().take(4).collect()].concat(),
            KEEPS_NAMED,
        ),
        (
            "cold-keeps-named-loads-warm",
            "coldLoadsNothing",
            [published(), fallback()].concat(),
            KEEPS_NAMED,
        ),
        (
            "fallback-keeps-cold-cut",
            "coldFreesEveryUnit",
            journal_fallback(),
            &[("cuts: st.cuts.set(-1, { lsn: st.lsn, ws: Set() }), ", "")],
        ),
    ]
}

fn mutant_extra(name: &str) -> &'static str {
    match name {
        "cold-keeps-named-loads-warm" => {
            "  val coldLoadsNothing = ev == \"recover\" implies st.recovered == Set()\n"
        }
        "fallback-keeps-cold-cut" => {
            "  val coldFreesEveryUnit = ev == \"recover\" implies st.free == UNITS\n"
        }
        _ => "",
    }
}

fn fallback_cases(cases: &mut Vec<Case>) -> Result<(), Refusal> {
    let root = fallback_root();
    let bound = root.len() + FALLBACK_TURNS;
    let common = CaseFields {
        step: Some("prefixed".into()),
        settings: bounded(bound),
        extra: prefixed(&root, Some("step")),
        ..named("preserve-fallback-safety".into())
    };
    cases.push(Case::try_from(CaseFields {
        invariant: Some("safety".into()),
        depth: Some(Depth::after(&Integer::from(bound))),
        ..common.clone()
    })?);
    for witness in FALLBACK_WITNESSES {
        cases.push(Case::try_from(CaseFields {
            name: format!("preserve-fallback-reach-{witness}"),
            invariant: Some("unreached".into()),
            expected: Expected::Violation,
            after: Some(Integer::from(root.len() + 1)),
            extra: format!("{}  val unreached = not({witness})\n", common.extra),
            ..common.clone()
        })?);
    }
    Ok(())
}

fn named(name: String) -> CaseFields {
    forms::declaration("preserve", name)
}

fn bounded(bound: impl ToString) -> Settings {
    let mut settings = Settings::default();
    settings.insert("BOUND".into(), bound.to_string());
    settings
}

fn changes(mutations: Changes) -> Vec<(String, String)> {
    mutations
        .iter()
        .map(|&(old, new)| (old.into(), new.into()))
        .collect()
}

fn reach(witness: &str, f: CaseFields) -> Result<Case, Refusal> {
    Case::try_from(CaseFields {
        name: format!("preserve-reach-{witness}"),
        invariant: Some("unreached".into()),
        expected: Expected::Violation,
        extra: format!("  val unreached = not({witness})\n"),
        ..f
    })
}

fn clauses(run: &Run) -> String {
    run.checks
        .iter()
        .map(|(at, check)| format!(" and (turn == {at} implies ({check}))"))
        .collect()
}

fn directed(
    run: &Run,
    name: String,
    invariant: &str,
    head: &str,
    mutations: Changes,
) -> Result<Case, Refusal> {
    let len = run.recipe.len();
    Case::try_from(CaseFields {
        invariant: Some(invariant.into()),
        recipe: run.recipe.clone(),
        settings: bounded(len),
        mutations: changes(mutations),
        extra: format!(
            "  val {invariant} = {head} and (turn == {len} implies ({})){}\n",
            run.outcome,
            clauses(run)
        ),
        ..named(name)
    })
}

fn cases_with(runs: &[Run]) -> Result<Vec<Case>, Refusal> {
    let damage = || CaseFields {
        settings: bounded(DAMAGE_BOUND),
        step: Some("damageStep".into()),
        ..named(String::new())
    };
    let mut cases = vec![
        forms::typecheck("preserve")?,
        forms::safety("preserve")?,
        Case::try_from(CaseFields {
            name: "preserve-safety-damage".into(),
            invariant: Some("safety".into()),
            ..damage()
        })?,
    ];
    for &witness in WITNESSES {
        let guard: Changes = if witness == "witnessStaleLanding" {
            LAND_GUARD
        } else {
            &[]
        };
        cases.push(reach(
            witness,
            CaseFields {
                mutations: changes(guard),
                ..named(String::new())
            },
        )?);
    }
    for &witness in DAMAGE_WITNESSES {
        cases.push(reach(witness, damage())?);
    }
    for (at, run) in runs.iter().enumerate() {
        let name = format!("preserve-run-{}", run.name);
        if runs[..at].iter().any(|earlier| earlier.name == run.name) {
            return Err(Refusal(format!("{name}: two runs share its name")));
        }
        let len = i64::try_from(run.recipe.len()).unwrap_or(i64::MAX);
        if run.checks.keys().any(|&at| !(0 < at && at <= len)) {
            return Err(Refusal(format!(
                "{name}: a check names a turn outside its recipe"
            )));
        }
        cases.push(directed(run, name, "runSafety", "safety", &[])?);
    }
    for &(name, properties) in NO_END_RUNS {
        let case = format!("preserve-run-{name}-no-end");
        let run = runs
            .iter()
            .find(|run| run.name == name)
            .ok_or_else(|| Refusal(format!("{case}: no run is named {name}")))?;
        let head = format!("{properties} and RecoveredInstalled");
        cases.push(directed(run, case, "runNoEnd", &head, NO_END)?);
    }
    let both: Vec<String> = both_hit().into_iter().take(BOTH_HIT_STEP).collect();
    cases.push(Case::try_from(CaseFields {
        invariant: Some("notBothHit".into()),
        expected: Expected::Violation,
        settings: bounded(both.len()),
        recipe: both,
        mutations: changes(NO_END),
        trace: Some((BOTH_HIT_STEP + 1).into()),
        extra: format!(
            "  val notBothHit = not(turn == {BOTH_HIT_STEP} and st.img.get(rowUnit(0, 0)) == 2 and st.img.get(rowUnit(1, 0)) == 5)\n"
        ),
        ..named("preserve-mutant-both-copies-no-end".into())
    })?);
    let landing = [published(), steps(&["landId(5)"])].concat();
    cases.push(Case::try_from(CaseFields {
        invariant: Some("noEndedLanding".into()),
        expected: Expected::Violation,
        settings: bounded(landing.len()),
        trace: Some((landing.len() + 1).into()),
        recipe: landing,
        mutations: changes(LAND_ID_GUARD),
        extra: "  val noEndedLanding = ev != \"landEnded\"\n".into(),
        ..named("preserve-mutant-land-unissued-id".into())
    })?);
    fallback_cases(&mut cases)?;
    for (name, property, recipe, mutations) in mutants() {
        cases.push(Case::try_from(CaseFields {
            invariant: Some(property.into()),
            expected: Expected::Violation,
            settings: bounded(recipe.len()),
            trace: Some((recipe.len() + 1).into()),
            recipe,
            mutations: changes(mutations),
            extra: mutant_extra(name).into(),
            ..named(format!("preserve-mutant-{name}"))
        })?);
    }
    cases.push(Case::try_from(CaseFields {
        command: Command::Replay,
        family: "preserve".into(),
        ..CaseFields::new("preserve-replay")
    })?);
    Ok(cases)
}

/// Each replayed run's name and recipe, in the order of [`REPLAYED`], whose names are all names of [`runs`]. It panics
/// on another name, which no input gives.
fn replayed() -> Vec<(&'static str, Vec<String>)> {
    let runs = runs();
    let recipe = |name: &'static str| {
        let run = runs.iter().find(|run| run.name == name);
        let run = run.unwrap_or_else(|| panic!("no run is named {name}"));
        (name, run.recipe.clone())
    };
    REPLAYED.map(recipe).into()
}

pub(crate) fn writer_traces() -> Vec<fixtures::Trace> {
    let trace = |(name, recipe): (&str, Vec<String>)| {
        let actions: Vec<&str> = recipe.iter().map(String::as_str).collect();
        let case = case_text("preserve", actions.len(), Some(&actions));
        fixtures::Trace::directed(name.into(), REPLAY_SEED, recipe, case, Vec::new())
    };
    replayed().into_iter().map(trace).collect()
}

/// The leading actions of `recipe` that the replay drives.
fn driven(recipe: &[String]) -> usize {
    let action = |entry: &&String| DRIVEN.contains(&entry.split('(').next().unwrap_or_default());
    recipe.iter().take_while(action).count()
}

/// Each committed trace binds by its recipe, its count of steps and the model's digest, and declares the steps the
/// replay drives of it.
fn declaration() -> Result<Declaration, Refusal> {
    let traces = replayed().into_iter().map(|(name, recipe)| {
        let actions = recipe
            .iter()
            .map(|action| Value::String(action.as_str().into()));
        let mut metadata = Object::new();
        metadata.insert("recipe", Value::Array(actions.collect()));
        metadata.insert("steps", Value::Integer(Integer::from(recipe.len())));
        Trace::new(name, "preserve.qnt", metadata)?.driven(driven(&recipe))
    });
    Declaration::new(FIXTURES, "preserve", traces.collect::<Result<_, _>>()?)
}

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    cases_with(&runs())
}

fn inputs(case: &Case, source: &Path) -> Result<InputTexts, Refusal> {
    forms::instance(case, source, "preserve", BOUND, grouped)
}

fn argv(
    case: &Case,
    quint: &OsStr,
    directory: &Path,
    port: Option<u16>,
    _model: Option<&str>,
) -> Result<Vec<OsString>, Refusal> {
    let f = case.fields();
    if f.command == Command::Replay {
        return Ok(forms::replay_argv(REPLAY_TEST));
    }
    let step = if f.recipe.is_empty() {
        f.step.as_deref().filter(|step| !step.is_empty())
    } else {
        Some("recipe")
    };
    framed_argv(case, quint, directory, port, "preserve", step)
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
