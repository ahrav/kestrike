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
    Case, Command, InputTexts, Mutant, Projection, Refusal, Settings, Traces, forms,
    projection_cases,
};
use crate::classes;

#[cfg(test)]
#[path = "join_tests.rs"]
mod tests;

const BOUND: &str = "12";
const CONSTANTS: &[(&str, &str)] = &[("BOUND", BOUND)];

/// The searches that declare a deadline of their own, in seconds, in the place of the runner's.
const LARGER: &[(&str, u64)] = &[
    ("join-pass-publication-safety", 5400),
    ("join-coverage-replacement-safety", 5400),
    ("join-older-cut-safety", 5400),
];

/// The projections whose `turn` stands still behind the root, so that a search ends with the whole graph at no stated
/// depth. Their bound lies above their longest history and limits the length of a violation's trace alone.
const WHOLE: &[&str] = &["older-cut"];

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
const CAP_ONE: &[(&str, &str, &str)] = &[("capture.qnt", "pure val CAP = 2", "pure val CAP = 1")];

/// What `older-cut` changes of the suffix model:
/// - its actions count no turn, and the label and the state ahead of an action stand for a load alone, so equal
///   successors merge;
/// - behind a pass's Publish a start owes no member older than the cut that the image left out, since that member left
///   ahead of its visit;
/// - a load lets each entry of the journal take the place of one of the checkpoint on its key, as `Patch::fate` of
///   `storage/recovery/delta_replay.rs` does, where the model compares the two by their numbers;
/// - a replay that begins at the second block of a record finds a hole there, and that hole is damage, as
///   `Assembler::admit` of `storage/recovery/delta.rs` and `Fold::apply` of `delta_replay.rs` have it.
const OLDER_CUT: &[(&str, &str, &str)] = &[
    (
        "suffix.qnt",
        "turn < BOUND, phase != \"refused\", turn' = turn + 1,",
        "phase != \"refused\", turn' = turn,",
    ),
    (
        "suffix.qnt",
        "ev' = act, prior' = (live, held, open, lsnHead, reserved),",
        concat!(
            "ev' = if (act == \"recover\") act else \"\", prior' = if (act == \"recover\") ",
            "(live, held, open, lsnHead, reserved) else (Set(), Set(), [], 0, 0),"
        ),
    ),
    (
        "suffix.qnt",
        "liveAt' = liveAt.keys().filter(l => l >= passCut).mapBy(l => liveAt.get(l)),",
        concat!(
            "liveAt' = liveAt.keys().filter(l => l >= passCut).mapBy(l => ",
            "liveAt.get(l).filter(r => passBase.contains(r) or insAt.get(r.id) >= passCut)),"
        ),
    ),
    (
        "suffix.qnt",
        "durableLive' = if (durable > passCut) durableLive else passBase,",
        concat!(
            "durableLive' = if (durable > passCut) ",
            "durableLive.filter(r => passBase.contains(r) or insAt.get(r.id) >= passCut) else passBase,"
        ),
    ),
    (
        "suffix.qnt",
        "q._2.key != p._2.key or q._2.id <= p._2.id",
        "q._2.key != p._2.key or q._1 < p._1 or (q._1 == p._1 and q._2.id <= p._2.id)",
    ),
    (
        "suffix.qnt",
        "blockAt(l).session == sfx.session and not(blockAt(l).damaged)",
        concat!(
            "blockAt(l).session == sfx.session and not(blockAt(l).damaged) ",
            "and (blockAt(l).recs.length() > 0 or (l > sfx.start and l > cut))"
        ),
    ),
    (
        "suffix.qnt",
        "hole < sfx.certified or lsns(sfx)",
        concat!(
            "hole < sfx.certified or (lsns(sfx).contains(hole) and blockAt(hole).lsn == hole ",
            "and blockAt(hole).session == sfx.session and not(blockAt(hole).damaged)) or lsns(sfx)"
        ),
    ),
];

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
        ],
    },
    Row {
        name: "coverage-preserve",
        module: "coveragePreserve",
        sources: &["coverage.qnt", "preserve.qnt"],
        reductions: &[],
        prefix: &["fill(0)", "fill(1)", "capture", "publish", "settle"],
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
        prefix: &["fill(0)", "fill(1)", "capture", "publish", "settle"],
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
    Row {
        name: "older-cut",
        module: "olderCut",
        sources: &["suffix.qnt"],
        reductions: OLDER_CUT,
        prefix: &[
            "turnOn",
            "fill(1, false)",
            "seal",
            "blockDone",
            "fill(2, false)",
            "seal",
            "blockDone",
        ],
        step: "step",
        bound: "40",
        witnesses: &[
            "witnessEmptyImageServesEveryKey",
            "witnessSurvivorInTheImage",
            "witnessHeadWhereNoBlockServes",
        ],
        mutants: &[
            (
                "unrecorded-removal-ahead-of-the-start",
                "NamedCutGivesOneMembership",
                "witnessSurvivorInTheImage",
                &[("own.clean <= l", "true")],
            ),
            (
                "unrecorded-removal-judged-by-the-count",
                "NamedCutGivesOneMembership",
                "witnessSurvivorInTheImage",
                &[(
                    "released: running}}",
                    "released: running and r.id <= own.walk.count}}",
                )],
            ),
            (
                "cut-inside-a-record",
                "NamedCutGivesOneMembership",
                "witnessHeadWhereNoBlockServes",
                &[(
                    "def opens(l: int): bool = l != own.rest",
                    "def opens(l: int): bool = true",
                )],
            ),
            (
                "count-of-the-start",
                "ImageIsOlderThanItsCut",
                "witnessEmptyImageServesEveryKey",
                &[("if (l == S::lsnHead) now else own.counts.get(l)", "now")],
            ),
            (
                "count-of-the-block-ahead",
                "NamedCutGivesOneMembership",
                "witnessSurvivorInTheImage",
                &[(
                    "else own.counts.get(l)",
                    "else own.counts.get(if (l > 0) l - 1 else l)",
                )],
            ),
            (
                "cut-of-a-block-given-back",
                "NamedCutGivesOneMembership",
                "witnessEmptyImageServesEveryKey",
                &[(
                    "def held(l: int): bool = S::cut <= l",
                    "def held(l: int): bool = S::cut <= l or S::region.get(l % S::J).lsn > l",
                )],
            ),
            (
                "cut-below-the-record-s",
                "NamedCutGivesOneMembership",
                "witnessSurvivorInTheImage",
                &[(
                    "def held(l: int): bool = S::cut <= l",
                    concat!(
                        "def held(l: int): bool = S::intact(l) or S::pending.exists(b => b.lsn == l) ",
                        "or l == S::lsnHead"
                    ),
                )],
            ),
        ],
    },
];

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
    Ok(cases)
}

/// The cases of `row`'s projection, each search of [`LARGER`] under its own deadline and each of [`WHOLE`] with no
/// depth.
fn generated(row: &Row) -> Result<Vec<Case>, Refusal> {
    let cases = projection_cases("join", row.name, &projection(row))?;
    let cases = cases.into_iter().map(|case| {
        let mut fields = case.fields().clone();
        let larger = LARGER.iter().find(|search| search.0 == fields.name);
        fields.deadline = larger.map(|&(_, seconds)| seconds.into());
        if WHOLE.contains(&row.name) {
            fields.depth = None;
        }
        Case::try_from(fields)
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
    rows.iter()
        .find(|row| name.starts_with(&format!("join-{}-", row.name)))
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

pub(crate) fn module_text(joins: &str, module: &str) -> Result<String, Refusal> {
    let pattern = classes::compiled(&format!(
        r"(?ms)^module {} \{{\n.*?^\}}\n",
        regex::escape(module)
    ));
    pattern
        .find(joins)
        .map(|found| found.as_str().to_owned())
        .ok_or_else(|| Refusal(format!("joins.qnt declares no module {module}")))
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
    let text = text
        .replacen(
            &format!("module {} {{\n", row.module),
            "module joinCase {\n",
            1,
        )
        .replacen(
            "  const BOUND: int\n",
            &format!("  pure val BOUND = {bound}\n"),
            1,
        );
    let end = text.rfind('}').ok_or_else(|| {
        Refusal(format!(
            "{}: the mutated module holds no closing brace",
            f.name
        ))
    })?;
    texts.push((
        "case.qnt".into(),
        format!("{}{}}}\n", &text[..end], f.extra),
    ));
    Ok(texts)
}

fn inputs(case: &Case, source: &Path) -> Result<InputTexts, Refusal> {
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
    binds_traces: Traces::None,
};
