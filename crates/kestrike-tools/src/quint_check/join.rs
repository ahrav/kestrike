//! This module defines the composed projections of `joins.qnt`.

use std::ffi::{OsStr, OsString};
use std::path::Path;
#[cfg(target_os = "linux")]
use std::sync::LazyLock;

use super::coverage::{read, steps, verify};
use super::dispatch::{Family, Module};
use super::forms::setting;
#[cfg(target_os = "linux")]
use super::stepped::Stepped;
use super::{
    Case, CaseFields, Command, Declaration, InputTexts, Mutant, Projection, Refusal, Settings,
    Source, Traces, forms, projection_cases,
};
use crate::classes;
use crate::fixtures;
use crate::fixtures::case::turned;
use crate::json::{Object, Value};

#[cfg(test)]
#[path = "join_tests.rs"]
mod tests;

const BOUND: &str = "12";
const CONSTANTS: &[(&str, &str)] = &[("BOUND", BOUND)];

/// The searches that declare a deadline of their own, in seconds, in the place of the runner's.
const LARGER: &[(&str, u64)] = &[
    ("join-pass-publication-safety", 5400),
    ("join-coverage-replacement-safety", 5400),
];

type Changes = &'static [(&'static str, &'static str)];

struct Row {
    name: &'static str,
    module: &'static str,
    sources: &'static [&'static str],
    reductions: &'static [(&'static str, &'static str, &'static str)],
    prefix: &'static [&'static str],
    step: &'static str,
    bound: &'static str,
    witnesses: &'static [&'static str],
    mutants: &'static [(&'static str, &'static str, &'static str, Changes)],
}

/// The root and the reduction that `capture-suffix` and `pass-publication` share: two published entries whose INSERT
/// blocks are durable, under a capture whose walk saves one removed entry at most.
const TWO_PUBLISHED: &[&str] = &[
    "bind(0, 1)",
    "publish(0)",
    "seal",
    "blockDone",
    "bind(1, 2)",
    "publish(1)",
    "seal",
    "blockDone",
];
/// The state of [`TWO_PUBLISHED`] with the entry of slot 1 published first, so the storage's hand evicts that entry first. Its
/// unit borders the free ones: the run index of three slots holds one run, the longest, so a bind takes a returned unit
/// again only where the unit joins that run.
const SLOT_1_FIRST: &[&str] = &[
    "bind(0, 1)",
    "bind(1, 2)",
    "publish(1)",
    "seal",
    "blockDone",
    "publish(0)",
    "seal",
    "blockDone",
];
const CAP_ONE: &[(&str, &str, &str)] = &[("capture.qnt", "pure val CAP = 2", "pure val CAP = 1")];
/// The root of the projections over `coverage.qnt`: two live entries that a settled Publish names.
const SETTLED: &[&str] = &["fill(0)", "fill(1)", "capture", "publish", "settle"];

const PROJECTIONS: &[Row] = &[
    Row {
        name: "capture-suffix",
        module: "captureSuffix",
        sources: &["capture.qnt", "suffix.qnt"],
        reductions: CAP_ONE,
        prefix: TWO_PUBLISHED,
        step: "step",
        bound: "24",
        witnesses: &[
            "witnessSavedExcluded",
            "witnessSavedKept",
            "witnessReuseAfterDurable",
            "witnessLostMidPass",
            "witnessAbandonedRecovered",
            "witnessRefusedInPass",
        ],
        mutants: &[
            (
                "release-ignores-hold",
                "AllocatorHonorsHold",
                "witnessReuseAfterDurable",
                &[(
                    "first, C::st.retiring.filter(e => e.slot == s).forall(e => not(S::held.contains(e.unit))),",
                    "first,",
                )],
            ),
            (
                "pass-published-at-completion",
                "CutIsCapture",
                "witnessSavedExcluded",
                &[
                    (
                        "C::start, S::startPass, idOf' = idOf",
                        "C::start, keepS, idOf' = idOf",
                    ),
                    ("C::complete, S::publishPass,", "C::complete, S::publish,"),
                ],
            ),
            (
                "pass-published-at-completion-loses-a-saved-entry",
                "CheckpointRecovered",
                "witnessSavedKept",
                &[
                    (
                        "C::start, S::startPass, idOf' = idOf",
                        "C::start, keepS, idOf' = idOf",
                    ),
                    ("C::complete, S::publishPass,", "C::complete, S::publish,"),
                ],
            ),
            (
                "remove-without-its-record",
                "LiveAgrees",
                "witnessSavedExcluded",
                &[(
                    "joint(\"remove\"), C::remove(s), S::evict(r), keepGhost",
                    "joint(\"remove\"), C::remove(s), keepS, keepGhost",
                )],
            ),
        ],
    },
    Row {
        name: "coverage-preserve",
        module: "coveragePreserve",
        sources: &["coverage.qnt", "preserve.qnt"],
        reductions: &[],
        prefix: SETTLED,
        step: "step",
        bound: "19",
        witnesses: &[
            "witnessAckedExcludedRetained",
            "witnessSuccessorRefusesAcked",
            "witnessFailedCasRetained",
            "witnessLostReplyExcluded",
            "witnessFallbackKeepsAcked",
        ],
        mutants: &[
            (
                "recover-before-page-fence",
                "ExclusionCovered",
                "witnessAckedExcludedRetained",
                &[(
                    "action recover = all { C::fenced.get(P::st.ten) == C::PAGES, joint(",
                    "action recover = all { joint(",
                )],
            ),
            (
                "exclusion-at-submission",
                "ExclusionCovered",
                "witnessFailedCasRetained",
                &[
                    (
                        "joint(\"invalidate\"), C::invalidate(P::st.srv, k + 1, 1), keepP,",
                        "joint(\"invalidate\"), C::invalidate(P::st.srv, k + 1, 1), P::drop(k, \"invalidate\"),",
                    ),
                    (
                        concat!(
                            "all { host(r.t), acked, P::st.live.get(r.k - 1) != 0, joint(\"ack\"), C::replyId(i), ",
                            "P::drop(r.k - 1, \"invalidate\") },"
                        ),
                        "all { host(r.t), acked, joint(\"ack\"), C::replyId(i), keepP },",
                    ),
                ],
            ),
            (
                "fallback-before-page-fence",
                "DropCovered",
                "witnessFallbackKeepsAcked",
                &[(
                    "action fallback = all { C::fenced.get(P::st.ten) == C::PAGES, joint(",
                    "action fallback = all { joint(",
                )],
            ),
            (
                "acknowledged-entry-stays-live",
                "InvalidationNotReinstated",
                "witnessAckedExcludedRetained",
                &[(
                    "P::drop(r.k - 1, \"invalidate\")",
                    concat!(
                        "P::issuing, P::tick(\"invalidate\"), ",
                        "P::st' = { ...P::st, acked: P::st.acked.union(Set(P::st.live.get(r.k - 1))) }"
                    ),
                )],
            ),
            (
                "recover-reads-acks-alone",
                "CoveredExcluded",
                "witnessLostReplyExcluded",
                &[("P::cover(r.k - 1)", "keepP")],
            ),
            (
                "acknowledgment-drops-as-expiry",
                "AcksAgree",
                "witnessAckedExcludedRetained",
                &[(
                    "P::drop(r.k - 1, \"invalidate\")",
                    "P::drop(r.k - 1, \"expire\")",
                )],
            ),
            (
                "cover-at-submission",
                "ExclusionCovered",
                "witnessFailedCasRetained",
                &[(
                    "joint(\"invalidate\"), C::invalidate(P::st.srv, k + 1, 1), keepP,",
                    "joint(\"invalidate\"), C::invalidate(P::st.srv, k + 1, 1), P::cover(k),",
                )],
            ),
        ],
    },
    Row {
        name: "prefix-saturation",
        module: "prefixSaturation",
        sources: &["prefix.qnt", "saturation.qnt"],
        reductions: &[],
        prefix: &[],
        step: "step",
        bound: "11",
        witnesses: &[
            "witnessReuseAfterSettle",
            "witnessConfirmSettles",
            "witnessPendingKeepsFloor",
            "witnessUnknownNamedRecovered",
        ],
        mutants: &[
            (
                "floor-on-unknown-outcome",
                "ReachableHistoryIntact",
                "witnessUnknownNamedRecovered",
                &[(
                    "P::unresolved(p), keepS, keepGhost } }",
                    "P::unresolved(p), S::publish(cutOf.get(p.capture)), keepGhost } }",
                )],
            ),
            (
                "floor-at-capture",
                "ReachableHistoryIntact",
                "witnessReuseAfterSettle",
                &[(
                    "P::capture(1), keepS, took' = took,",
                    "P::capture(1), S::publish(S::log.head), took' = took,",
                )],
            ),
            (
                "floor-at-capture-passes-a-reachable-cut",
                "FloorBelowReachable",
                "witnessReuseAfterSettle",
                &[(
                    "P::capture(1), keepS, took' = took,",
                    "P::capture(1), S::publish(S::log.head), took' = took,",
                )],
            ),
        ],
    },
    Row {
        name: "coverage-replacement",
        module: "coverageReplacement",
        sources: &["coverage.qnt", "preserve.qnt"],
        // The projection drives its own step and reads its own witnesses. Its copies of the coverage
        // and the preservation model hold each model's two steps and its witnesses as comments: with
        // them the case compiles to more than the 20,000,000 characters that Apalache's reader takes.
        reductions: &[
            (
                "coverage.qnt",
                "pure val REQUESTS = 6",
                "pure val REQUESTS = 13",
            ),
            (
                "coverage.qnt",
                "  action step = any {\n",
                "  /* action step = any {\n",
            ),
            (
                "coverage.qnt",
                "    any { fill(t, WIDE, v), answer(t, WIDE, v) },\n  }\n",
                "    any { fill(t, WIDE, v), answer(t, WIDE, v) },\n  } */\n",
            ),
            (
                "coverage.qnt",
                "  val witnessFencedAll = ",
                "  /* val witnessFencedAll = ",
            ),
            (
                "coverage.qnt",
                "  val witnessSaturated = PAGES.exists(p => pages.get(p).sat)\n",
                "  val witnessSaturated = PAGES.exists(p => pages.get(p).sat) */\n",
            ),
            (
                "preserve.qnt",
                "  action step = any {\n",
                "  /* action step = any {\n",
            ),
            (
                "preserve.qnt",
                "    corrupt(u),\n  }\n",
                "    corrupt(u),\n  } */\n",
            ),
            (
                "preserve.qnt",
                "  val witnessWarm = ",
                "  /* val witnessWarm = ",
            ),
            (
                "preserve.qnt",
                "    and KEYS.exists(k => st.live.get(k) != 0)\n",
                "    and KEYS.exists(k => st.live.get(k) != 0) */\n",
            ),
        ],
        prefix: SETTLED,
        step: "step",
        bound: "51",
        witnesses: &[
            "witnessOldDiskReopened",
            "witnessNewDiskReopened",
            "witnessReturnThenServes",
            "witnessReturnBehindLabel",
            "witnessLateReply",
            "witnessLateReplyBehindReturn",
            "witnessUnknownCommit",
        ],
        mutants: &[
            (
                "generation-write-clears-the-pages",
                "NoCoveredBytes",
                "witnessReturnThenServes",
                &[(
                    "keepC, base' = P::st.ten,",
                    concat!(
                        "keepRequests, C::pages' = C::PAGES.mapBy(p => ",
                        "{ ...C::pages.get(p), entries: Set(), sat: false }), base' = P::st.ten,"
                    ),
                )],
            ),
            (
                "warm-load-keeps-covered-entries",
                "NoCoveredBytes",
                "witnessOldDiskReopened",
                &[(
                    "acked: P::st.acked.union(omitted(P::st, C::extend(C::cov.get(r.t), r.page, r.value))) }",
                    "acked: P::st.acked }",
                )],
            ),
            (
                "refused-write-acknowledged",
                "NoCoveredBytes",
                "witnessLateReply",
                &[(
                    "all { due(r), joined, C::replyId(i),",
                    concat!(
                        "all { due(r), joint, keepRecord, away' = away, C::replyId(i), ",
                        "observed' = if (r.kind == \"cover\") observed.union(Set((r.t, r.k, r.v))) else observed,"
                    ),
                )],
            ),
            (
                "generation-write-keeps-the-label",
                "OldDiskStaysClosed",
                "witnessReturnThenServes",
                &[("label' = 0, disk' = 2,", "label' = label, disk' = 2,")],
            ),
            (
                "label-compare-admits-any-disk",
                "OldDiskStaysClosed",
                "witnessReturnBehindLabel",
                &[("label == d or (label == 0 and d == 2)", "true")],
            ),
            (
                "displaced-fill-ignores-coverage",
                "NoCoveredBytes",
                "witnessLateReply",
                &[(
                    "not(C::covered(C::cov.get(away.srv), k + 1, 1)), joint,",
                    "joint,",
                )],
            ),
            (
                "invalidate-keeps-the-entry",
                "NoCoveredBytesOnceAdopted",
                "witnessLateReply",
                &[(
                    "C::invalidate(P::st.ten, 1, 1),\n    P::tick(\"invalidate\"), P::st' = { ...P::st, live: P::st.live.set(0, 0) },",
                    "C::invalidate(P::st.ten, 1, 1),\n    P::tick(\"invalidate\"), P::st' = P::st,",
                )],
            ),
            (
                "refused-write-observed",
                "ObservedIsAdopted",
                "witnessLateReply",
                &[(
                    "all { due(r), joined, C::replyId(i),",
                    concat!(
                        "all { due(r), joint, keepRecord, away' = away, C::replyId(i), ",
                        "observed' = if (r.kind == \"cover\") observed.union(Set((r.t, r.k, r.v))) else observed,"
                    ),
                )],
            ),
            (
                "moved-record-spends-the-requests",
                "RequestsSuffice",
                "witnessLateReply",
                &[(
                    "C::nextId' = C::nextId,",
                    "C::nextId' = if (base > 0) C::REQUESTS + 1 else C::nextId,",
                )],
            ),
        ],
    },
    Row {
        name: "pass-publication",
        module: "passPublication",
        sources: &["capture.qnt", "suffix.qnt", "prefix.qnt"],
        reductions: CAP_ONE,
        prefix: TWO_PUBLISHED,
        step: "step",
        bound: "27",
        witnesses: &[
            "witnessLostBeforeCommit",
            "witnessUnknownPublishRecovered",
            "witnessLostAfterCommit",
            "witnessAppliedBehindLoss",
        ],
        mutants: &[
            (
                "publish-before-read-back",
                "NamedCutGivesOneMembership",
                "witnessLostAfterCommit",
                &[(
                    "pub == 0, back == STAGE, joint(\"submit\"),",
                    "pub == 0, joint(\"submit\"),",
                )],
            ),
            (
                "replay-from-earlier-cut",
                "NamedCutGivesOneMembership",
                "witnessLostAfterCommit",
                &[(
                    "if (not(commits)) keepS else if (waits) S::publishPass else S::landAsked,",
                    "keepS,",
                )],
            ),
        ],
    },
];

/// The committed traces of a projection: each is a directed run of the projection's module over the unchanged text of
/// `joins.qnt` and of each source, for one of its witnesses.
pub(crate) struct Replay {
    /// The [`Row::name`] of the projection.
    projection: &'static str,
    fixtures: &'static str,
    test: &'static str,
    /// The projection's sources. Each trace pins them, with `joins.qnt`, by their whole files.
    pub(crate) sources: &'static [Source],
    /// The projection's own `step` with its choice domains, as the recipes were read against it: a recipe calls the
    /// actions themselves, so Quint does not ask whether the scheduler offers each one.
    scheduler: &'static str,
    /// Each witness with its recipe: the steps that make the members, and the steps behind them, whose last one brings the
    /// first state at which the witness holds.
    witnesses: &'static [(
        &'static str,
        &'static [&'static str],
        &'static [&'static str],
    )],
    /// The name of each trace that is another run of a witness, with that witness: the trace's case text gives the name the
    /// witness's value.
    again: &'static [(&'static str, &'static str)],
}

/// The seed of every replay trace. A recipe leaves each pick one member, so the seed selects nothing.
const REPLAY_SEED: u64 = 0x1015;
/// The model of a replay trace as the writer names it: the stem of its file and the key of the trace's record.
pub(crate) const MODEL: &str = "joins";
/// The line of a projection's module that its bound takes the place of.
const PARAMETER: &str = "  const BOUND: int";
/// The module of a replay trace's case text, which the writer names by the model.
const REPLAY_MODULE: &str = "joinsCase";

pub(crate) const CAPTURE_SUFFIX: Replay = Replay {
    projection: "capture-suffix",
    fixtures: "crates/kestrike/src/storage/join_replay_fixtures",
    test: "storage::join_replay_tests::generated_join_traces_replay",
    sources: &[
        Source {
            file: "capture.qnt",
            member: "capture_sha256",
        },
        Source {
            file: "suffix.qnt",
            member: "suffix_sha256",
        },
    ],
    scheduler: "  action step = any {
    nondet s = Set(0, 1).oneOf()
    nondet u = Set(1, 2).oneOf()
    any { bind(s, u), publish(s), remove(s), release(s) },
    start, scan, complete, seal, land, blockDone, certify, extend, lose, recover,
  }
",
    witnesses: &[
        (
            "witnessSavedExcluded",
            TWO_PUBLISHED,
            &[
                "start",
                "remove(0)",
                "seal",
                "scan",
                "scan",
                "scan",
                "complete",
                "land",
                "lose",
                "recover",
            ],
        ),
        (
            "witnessSavedKept",
            TWO_PUBLISHED,
            &[
                "start",
                "remove(0)",
                "scan",
                "scan",
                "scan",
                "complete",
                "lose",
                "recover",
            ],
        ),
        // The storage returns a removed entry's unit only below the certified end that the store acknowledged, so a
        // `certify` stands ahead of the reuse. The model admits the reuse without it.
        (
            "witnessReuseAfterDurable",
            SLOT_1_FIRST,
            &[
                "start",
                "remove(1)",
                "seal",
                "blockDone",
                "certify",
                "scan",
                "scan",
                "scan",
                "complete",
                "release(1)",
                "bind(1, 2)",
                "extend",
                "publish(1)",
                "seal",
                "land",
                "lose",
                "recover",
            ],
        ),
        (
            "witnessLostMidPass",
            TWO_PUBLISHED,
            &["start", "lose", "recover"],
        ),
        (
            "witnessRefusedInPass",
            TWO_PUBLISHED,
            &["start", "remove(0)", "seal", "remove(1)"],
        ),
    ],
    again: &[],
};

/// The successor's page fences stand in the order of the code, which reads both pages ahead of its two writes.
pub(crate) const COVERAGE_PRESERVE: Replay = Replay {
    projection: "coverage-preserve",
    fixtures: "crates/kestrike/src/net/takeover_history_tests/join_replay_fixtures",
    test: "net::takeover_history_tests::join_replay::generated_join_traces_replay",
    sources: &[
        Source {
            file: "coverage.qnt",
            member: "coverage_sha256",
        },
        Source {
            file: "preserve.qnt",
            member: "preserve_sha256",
        },
    ],
    scheduler: "  action step = any {
    nondet k = P::KEYS.oneOf()
    fill(k),
    invalidate(0),
    nondet i = 1.to(C::REQUESTS).oneOf()
    any { apply(i), timeout(i), reply(i) },
    nondet p = C::PAGES.oneOf()
    any { pageFence(p), reread(p) },
    capture, publish, settle, lose, takeover, fence, recover, fallback,
  }
",
    witnesses: &[
        (
            "witnessAckedExcludedRetained",
            SETTLED,
            &[
                "invalidate(0)",
                "apply(3)",
                "reply(3)",
                "lose",
                "takeover",
                "fence",
                "pageFence(0)",
                "pageFence(1)",
                "apply(4)",
                "apply(5)",
                "reply(4)",
                "reply(5)",
                "recover",
            ],
        ),
        (
            "witnessSuccessorRefusesAcked",
            SETTLED,
            &[
                "invalidate(0)",
                "apply(3)",
                "reply(3)",
                "lose",
                "takeover",
                "fence",
                "pageFence(0)",
                "pageFence(1)",
                "apply(4)",
                "apply(5)",
                "reply(4)",
                "reply(5)",
                "recover",
                "fill(0)",
            ],
        ),
        (
            "witnessFailedCasRetained",
            SETTLED,
            &[
                "invalidate(0)",
                "lose",
                "takeover",
                "fence",
                "pageFence(0)",
                "pageFence(1)",
                "apply(4)",
                "apply(3)",
                "apply(5)",
                "reply(4)",
                "reply(5)",
                "recover",
            ],
        ),
        (
            "witnessLostReplyExcluded",
            SETTLED,
            &[
                "invalidate(0)",
                "apply(3)",
                "timeout(3)",
                "lose",
                "takeover",
                "fence",
                "pageFence(0)",
                "pageFence(1)",
                "apply(4)",
                "apply(5)",
                "reply(4)",
                "reply(5)",
                "recover",
            ],
        ),
    ],
    again: &[],
};

/// Each recipe but the last writes a unit of the pass and reads it back ahead of the next one's write. The last writes both
/// units ahead of either read-back, as the owner's pass can send the write of its next run of units beside the read-back of
/// the run before it. The model takes no `unresolved` of a committed Publish, so the two runs that never learn of the commit
/// give the reply up ahead of it.
pub(crate) const PASS_PUBLICATION: Replay = Replay {
    projection: "pass-publication",
    fixtures: "crates/kestrike/src/storage/join_pass_replay_fixtures",
    test: "storage::join_replay_tests::pass::generated_pass_traces_replay",
    sources: &[
        Source {
            file: "capture.qnt",
            member: "capture_sha256",
        },
        Source {
            file: "suffix.qnt",
            member: "suffix_sha256",
        },
        Source {
            file: "prefix.qnt",
            member: "prefix_sha256",
        },
    ],
    scheduler: "  action step = any {
    nondet s = Set(0, 1).oneOf()
    nondet u = Set(1, 2).oneOf()
    any { bind(s, u), publish(s), remove(s), release(s) },
    nondet u = STAGE.oneOf()
    any { writeUnit(u), readBack(u) },
    nondet i = 1.to(P::CAPTURES).oneOf()
    any { apply(i), succeed(i), unresolved(i) },
    start, scan, place, submit, read, confirm, seal, land, blockDone, certify, extend, lose, recover,
  }
",
    witnesses: &[
        (
            "witnessLostBeforeCommit",
            TWO_PUBLISHED,
            &[
                "start",
                "scan",
                "scan",
                "scan",
                "place",
                "writeUnit(0)",
                "readBack(0)",
                "writeUnit(1)",
                "readBack(1)",
                "lose",
                "recover",
            ],
        ),
        (
            "witnessUnknownPublishRecovered",
            TWO_PUBLISHED,
            &[
                "start",
                "scan",
                "scan",
                "scan",
                "place",
                "writeUnit(0)",
                "readBack(0)",
                "writeUnit(1)",
                "readBack(1)",
                "submit",
                "unresolved(1)",
                "apply(1)",
                "lose",
                "recover",
            ],
        ),
        (
            "witnessLostAfterCommit",
            TWO_PUBLISHED,
            &[
                "start",
                "remove(0)",
                "seal",
                "blockDone",
                "scan",
                "scan",
                "scan",
                "place",
                "writeUnit(0)",
                "readBack(0)",
                "writeUnit(1)",
                "readBack(1)",
                "submit",
                "apply(1)",
                "succeed(1)",
                "lose",
                "recover",
            ],
        ),
        (
            "witnessAppliedBehindLoss",
            TWO_PUBLISHED,
            &[
                "start",
                "scan",
                "scan",
                "scan",
                "place",
                "writeUnit(0)",
                "readBack(0)",
                "writeUnit(1)",
                "readBack(1)",
                "submit",
                "unresolved(1)",
                "lose",
                "apply(1)",
                "recover",
            ],
        ),
        (
            "witnessLostBeforeCommitPaired",
            TWO_PUBLISHED,
            &[
                "start",
                "scan",
                "scan",
                "scan",
                "place",
                "writeUnit(0)",
                "writeUnit(1)",
                "readBack(0)",
                "readBack(1)",
                "lose",
                "recover",
            ],
        ),
    ],
    again: &[("witnessLostBeforeCommitPaired", "witnessLostBeforeCommit")],
};

const REPLAYS: &[&Replay] = &[&CAPTURE_SUFFIX, &COVERAGE_PRESERVE, &PASS_PUBLICATION];

impl Replay {
    /// The name of the lane case. It opens with no case family of the acceptance record, which binds the searches of a
    /// projection as evidence on the models, where a replay is evidence on the code.
    fn case(&self) -> String {
        format!("join-replay-{}", self.projection)
    }

    fn row(&self) -> &'static Row {
        let row = PROJECTIONS.iter().find(|row| row.name == self.projection);
        row.expect("a replay names a projection of the family")
    }

    /// Each witness with its whole recipe.
    fn recipes(&self) -> impl Iterator<Item = (&'static str, Vec<&'static str>)> {
        let recipes = self.witnesses.iter();
        recipes.map(|&(witness, members, behind)| (witness, [members, behind].concat()))
    }

    /// The writer's traces over `joins`, the text of `joins.qnt`: the projection's module under the recipe's length as
    /// its bound, with the recipe behind it.
    pub(crate) fn writer_traces(&self, joins: &str) -> Result<Vec<fixtures::Trace>, String> {
        let row = self.row();
        let module = module_text(joins, row.module).map_err(|refusal| refusal.0)?;
        if module.lines().filter(|line| *line == PARAMETER).count() != 1 {
            return Err(format!(
                "joins.qnt gives {} no single parameter BOUND",
                row.module
            ));
        }
        if !self.scheduled(&module) {
            return Err(format!(
                "{}: replay recipes have not been checked against this scheduler",
                row.module
            ));
        }
        let trace = |(witness, recipe): (&str, Vec<&str>)| {
            let bound = recipe.len().to_string();
            let of = self.again.iter().find(|(name, _)| *name == witness);
            let alias = of.map_or(String::new(), |(name, of)| format!("  val {name} = {of}\n"));
            let extra = alias + &turned(Some(&recipe));
            let case = instance(&module, row, REPLAY_MODULE, &bound, &extra);
            let case = case.ok_or("the projection's module holds no closing brace")?;
            let (name, recipe) = (witness.to_owned(), steps(&recipe));
            Ok(fixtures::Trace::directed(
                name,
                REPLAY_SEED,
                recipe,
                case,
                Vec::new(),
            ))
        };
        self.recipes().map(trace).collect()
    }

    /// Whether `module` holds one `step` outside its comments, whose text up to the next declaration is the one that the
    /// recipes were read against.
    fn scheduled(&self, module: &str) -> bool {
        const NEXT: &str = r"(?m)^\s*(?:pure\s+)?(?:val|def|action|temporal|run|const|var|type|import|export|assume)\b";
        let live = forms::quint_code(module);
        let step = classes::compiled(r"\baction\s+step\b");
        let mut steps = step.find_iter(&live);
        let (Some(step), None) = (steps.next(), steps.next()) else {
            return false;
        };
        let next = classes::compiled(NEXT).find_at(&live, step.end());
        let end = next.map_or(live.len(), |next| next.start());
        live[step.start()..end].trim_end() == self.scheduler.trim()
    }

    /// What Quint checks in every state of the run of `trace`, one of [`writer_traces`](Self::writer_traces): the model's
    /// safety, that the run's bound is the trace's length, and that the witness the trace is named for holds at the last
    /// state and at no earlier one.
    pub(crate) fn reached(trace: &fixtures::Trace) -> String {
        let steps = trace.recipe().map_or(0, <[String]>::len);
        let witness = trace.name();
        format!("safety and (BOUND == {steps}) and ({witness} iff turn == {steps})")
    }

    fn declaration(&self) -> Result<Declaration, Refusal> {
        let model = format!("{MODEL}.qnt");
        let declared = forms::recipe_traces((self.fixtures, MODEL, &model), self.recipes())?;
        Ok(declared.beside(self.sources))
    }
}

fn replay_of(case: &Case) -> Result<&'static Replay, Refusal> {
    let name = &case.fields().name;
    let replay = REPLAYS.iter().find(|replay| *name == replay.case());
    let replay = replay.copied();
    replay.ok_or_else(|| Refusal(format!("{name}: names no replay of a projection")))
}

/// The bound that each trace of `declared` ran under, by its name: the writer sets it to the recipe's length.
pub(super) fn trace_bounds(declared: &Declaration) -> Object {
    let mut bounds = Object::new();
    for trace in declared.traces() {
        let mut own = Object::new();
        own.insert("BOUND", Value::Integer(trace.steps().clone()));
        bounds.insert(trace.name(), Value::Object(own));
    }
    bounds
}

fn projection(row: &Row) -> Projection {
    Projection {
        settings: Settings::default().with_bound(row.bound.into()),
        prefix: steps(row.prefix),
        step: row.step.into(),
        witnesses: steps(row.witnesses),
        mutants: row
            .mutants
            .iter()
            .map(|&(name, property, witness, mutations)| Mutant {
                name: name.into(),
                property: property.into(),
                witness: witness.into(),
                mutations: mutations
                    .iter()
                    .map(|&(old, new)| (old.into(), new.into()))
                    .collect(),
            })
            .collect(),
    }
}

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = Vec::new();
    for row in PROJECTIONS {
        cases.extend(generated(row)?);
    }
    for replay in REPLAYS {
        cases.push(Case::try_from(CaseFields {
            command: Command::Replay,
            ..forms::declaration("join", replay.case())
        })?);
    }
    Ok(cases)
}

/// The cases of `row`'s projection, each search of [`LARGER`] under its own deadline.
fn generated(row: &Row) -> Result<Vec<Case>, Refusal> {
    let cases = projection_cases("join", row.name, &projection(row))?;
    let cases = cases.into_iter().map(|case| {
        let name = &case.fields().name;
        let Some(&(_, seconds)) = LARGER.iter().find(|search| search.0 == name) else {
            return Ok(case);
        };
        Case::try_from(CaseFields {
            deadline: Some(seconds.into()),
            ..case.fields().clone()
        })
    });
    cases.collect()
}

fn sources(rows: &[Row]) -> Vec<&'static str> {
    let mut names: Vec<_> = rows.iter().flat_map(|row| row.sources).copied().collect();
    names.sort_unstable();
    names.dedup();
    names
}

fn row_of<'a>(case: &Case, rows: &'a [Row]) -> Result<&'a Row, Refusal> {
    let name = &case.fields().name;
    let replay = match case.fields().command {
        Command::Replay => Some(replay_of(case)?),
        _ => None,
    };
    rows.iter()
        .find(|row| match replay {
            Some(replay) => row.name == replay.projection,
            None => name.starts_with(&format!("join-{}-", row.name)),
        })
        .ok_or_else(|| Refusal(format!("{name}: names no projection")))
}

#[cfg(target_os = "linux")]
pub(crate) fn projection_module(case: &Case) -> Result<&'static str, Refusal> {
    row_of(case, PROJECTIONS).map(|row| row.module)
}

/// The cases each row's projection generates, under the row's name, generated once a process;
/// a row whose projection is refused holds none, so that [`stepped`] states nothing of it.
#[cfg(target_os = "linux")]
static GENERATED: LazyLock<Vec<(&str, Vec<Case>)>> = LazyLock::new(|| {
    let named = |row: &'static Row| (row.name, generated(row).unwrap_or_default());
    PROJECTIONS.iter().map(named).collect()
});

/// `stepped` states what the projection of the search `case` scripts, from the row whose
/// sources and reductions [`texts`] gives the case: the step the command passes is the case's
/// own, the turns are the row's prefix, behind which the row's step runs from the projection's
/// own `init`, and the inputs are reduced where the row rewrites a definition of a source, which
/// the case's `mutations` do not name. A case that the row's projection does not generate
/// states nothing, whatever its name.
#[cfg(target_os = "linux")]
pub(super) fn stepped(case: &Case) -> Option<Stepped> {
    let row = row_of(case, PROJECTIONS).ok()?;
    let (_, generated) = GENERATED.iter().find(|(name, _)| *name == row.name)?;
    if !generated.contains(case) {
        return None;
    }
    Some(Stepped {
        step: case.fields().step.clone()?,
        turns: steps(row.prefix),
        action: row.step.into(),
        model_init: true,
        reduced: !row.reductions.is_empty(),
    })
}

/// The text of `module` in `joins`, whose header stands once in the whole text, comments included and whatever white space
/// stands between its parts, and once as the line `module <name> {` outside the comments.
pub(crate) fn module_text(joins: &str, module: &str) -> Result<String, Refusal> {
    let refused = |what: String| Err(Refusal(format!("joins.qnt {what}")));
    let name = regex::escape(module);
    let headers = classes::compiled(&format!(r"\bmodule\s+{name}\s*\{{"));
    if headers.find_iter(joins).count() > 1 {
        return refused(format!("opens the module {module} more than once"));
    }
    let pattern = classes::compiled(&format!(r"(?ms)^module {name} \{{\n.*?^\}}\n"));
    let Some(found) = pattern.find(joins) else {
        return refused(format!("declares no module {module}"));
    };
    let opening = format!("module {module} {{");
    if !forms::quint_code(joins).lines().any(|line| line == opening) {
        return refused(format!("opens the module {module} in a comment alone"));
    }
    Ok(found.as_str().to_owned())
}

/// The text of `module`, the module of `row`, as the module `main` with its bound set and `extra` ahead of its closing
/// brace; `None` where no brace closes it.
fn instance(module: &str, row: &Row, main: &str, bound: &str, extra: &str) -> Option<String> {
    let text = module
        .replacen(
            &format!("module {} {{\n", row.module),
            &format!("module {main} {{\n"),
            1,
        )
        .replacen(
            &format!("{PARAMETER}\n"),
            &format!("  pure val BOUND = {bound}\n"),
            1,
        );
    let end = text.rfind('}')?;
    Some(format!("{}{extra}}}\n", &text[..end]))
}

fn texts(
    case: &Case,
    rows: &[Row],
    read: impl Fn(&str) -> Result<String, Refusal>,
) -> Result<InputTexts, Refusal> {
    let f = case.fields();
    let joins = read("joins.qnt")?;
    let source = |name: &str| {
        read(name).map(|mut text| {
            text.truncate(forms::opening_end(text.as_bytes()));
            text
        })
    };
    if f.command == Command::Typecheck {
        let mut texts = vec![("joins.qnt".into(), joins)];
        for name in sources(rows) {
            texts.push((name.into(), source(name)?));
        }
        return Ok(texts);
    }
    let row = row_of(case, rows)?;
    let mut texts = Vec::new();
    for &name in row.sources {
        texts.push((name.to_owned(), source(name)?));
    }
    for &(file, old, new) in row.reductions {
        let Some((_, text)) = texts.iter_mut().find(|(name, _)| name == file) else {
            return Err(Refusal(format!(
                "{}: a reduction names {file}, which is no source of its projection",
                f.name
            )));
        };
        if text.matches(old).count() != 1 {
            return Err(Refusal(format!(
                "{}: reduction target in {file} is not unique",
                f.name
            )));
        }
        *text = text.replace(old, new);
    }
    let text = forms::mutate(case, module_text(&joins, row.module)?)?;
    let bound = setting(case, "BOUND", BOUND);
    let text = instance(&text, row, "joinCase", bound, &f.extra).ok_or_else(|| {
        Refusal(format!(
            "{}: the mutated module holds no closing brace",
            f.name
        ))
    })?;
    texts.push(("case.qnt".into(), text));
    Ok(texts)
}

/// The files that the traces of `replay` pin, each whole and as it stands.
fn pinned(replay: &Replay, source: &Path) -> Result<InputTexts, Refusal> {
    let sources = replay.sources.iter().map(|source| source.file.to_owned());
    let text = |file: String| {
        let path = forms::pure_joined(source, &file);
        let text = String::from_utf8(super::traces::read(&path)?);
        let text = text.map_err(|error| Refusal(format!("{}: {error}", path.display())))?;
        Ok((file, text))
    };
    let model = std::iter::once(format!("{MODEL}.qnt"));
    model.chain(sources).map(text).collect()
}

fn inputs(case: &Case, source: &Path) -> Result<InputTexts, Refusal> {
    if case.fields().command == Command::Replay {
        return pinned(replay_of(case)?, source);
    }
    texts(case, PROJECTIONS, |name| read(source, name))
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
        return replay_of(case).map(|replay| forms::replay_argv(replay.test));
    }
    if f.command == Command::Typecheck {
        return Ok(forms::typecheck_argv(quint, "joins.qnt"));
    }
    if f.command == Command::Tlc && !f.recipe.is_empty() {
        return Err(Refusal(format!(
            "{}: the join command drops the case's recipe",
            f.name
        )));
    }
    let argv = verify(case, quint, directory, port, "joinCase", f.step.as_deref())?;
    if f.step.is_none() {
        return Err(Refusal(format!(
            "{}: the join command names no step",
            f.name
        )));
    }
    Ok(argv)
}

pub(super) const FAMILY: Family = Family {
    constants: CONSTANTS,
    module: &Module {
        witness_model: None,
        cases,
    },
    inputs,
    argv,
    binds_traces: Traces::Bound(|case| replay_of(case)?.declaration()),
};
