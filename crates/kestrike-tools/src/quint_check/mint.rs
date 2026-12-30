//! Each mint model line beginning with `  val witness<word> =` contributes one reach case, in file order, where a
//! word character is one of Python 3.9's `\w` over Unicode 13.0.

use super::dispatch::{Family, Module, WitnessModel};
use super::{Case, CaseFields, Depth, Expected, Refusal, Settings, Traces, forms};
use crate::fixtures::case::turned;
use crate::json::Integer;

#[cfg(test)]
#[path = "mint_tests.rs"]
mod tests;

const BOUND: &str = "28";
const CONSTANTS: &[(&str, &str)] = &[("BOUND", BOUND), ("STARTS", "Set(0, 1)")];

pub(super) const FAMILY: Family = Family {
    constants: CONSTANTS,
    module: &Module {
        witness_model: Some(WitnessModel {
            file: "mint.qnt",
            bare_names: false,
        }),
        cases: |model| cases_with(model, MUTANTS),
    },
    inputs: |case, source| {
        let bindings = forms::bindings(CONSTANTS, case);
        forms::framed(case, source, "mint", &bindings, turned)
    },
    argv: |case, quint, directory, port, _| {
        forms::instance_argv(case, quint, directory, port, "mint")
    },
    binds_traces: Traces::None,
};

/// `outcome` must hold after the last action in `recipe` when the run begins from `starts`.
struct Run {
    name: &'static str,
    recipe: &'static [&'static str],
    outcome: &'static str,
    starts: &'static str,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Search<'a> {
    /// `after` must be in `1..=BOUND`.
    Free { after: u64 },
    /// `recipe` must hold one action or more, each nonempty, and `start` must be 0 or 1.
    Directed { recipe: &'a [&'a str], start: u64 },
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Mutant<'a> {
    pub(super) name: &'a str,
    pub(super) invariant: &'a str,
    pub(super) mutation: (&'a str, &'a str),
    pub(super) search: Search<'a>,
}

#[rustfmt::skip]
const RUNS: &[Run] = &[
    Run {
        name: "mint-run-three-runs",
        recipe: &["read(1)", "ready(1)", "issue(1)", "stop(1)", "read(2)", "ready(2)", "decide(1)", "issue(2)",
                  "decide(2)", "deliver(2, 2)", "read(3)", "ready(3)", "issue(3)", "decide(3)", "deliver(3, 3)",
                  "mint(3)", "crossing(3)"],
        outcome: concat!(r#"st.rec == {e: 3, ver: 2, bind: 3} and st.incs.get(1).end == "Unknown" and "#,
                         r#"st.incs.get(2).end == "Refused" and st.commits == Set((1, 1), (3, 2)) and "#,
                         "st.acks == Set((3, 2)) and st.mints == Set((3, 6)) and st.crossings == Set((3, 6)) and ",
                         "st.quit == Set(1, 2) and st.incs.get(1).sent == 0"),
        starts: "Set(1)",
    },
    Run {
        name: "mint-run-three-runs-fresh",
        recipe: &["read(1)", "issue(1)", "stop(1)", "read(2)", "decide(1)", "issue(2)", "decide(2)", "deliver(2, 2)",
                  "read(3)", "ready(3)", "issue(3)", "decide(3)", "deliver(3, 3)", "mint(3)", "crossing(3)"],
        outcome: concat!(r#"st.rec == {e: 2, ver: 2, bind: 3} and st.incs.get(1).end == "Unknown" and "#,
                         r#"st.incs.get(2).end == "Refused" and st.commits == Set((1, 0), (3, 1)) and "#,
                         "st.acks == Set((3, 1)) and st.mints == Set((3, 4)) and st.crossings == Set((3, 4)) and ",
                         "st.quit == Set(1, 2) and st.incs.get(1).sent == 0"),
        starts: "Set(0)",
    },
    Run {
        name: "mint-run-stray-then-second-delivery",
        recipe: &["read(1)", "read(2)", "ready(1)", "ready(2)", "issue(1)", "issue(2)", "decide(1)", "decide(2)",
                  "deliver(1, 2)", "deliver(1, 1)", "deliver(2, 3)", "deliver(2, 2)"],
        outcome: concat!(
            r#"st.incs.get(1) == {phase: "issued", e: 1, ver: 0, ready: true, end: "", bump: "committed", sent: 2} and "#,
            r#"st.incs.get(2) == {phase: "issued", e: 1, ver: 0, ready: true, end: "", bump: "refused", sent: 2} and "#,
            r#"st.incs.get(3) == {phase: "idle", e: 0, ver: 0, ready: false, end: "", bump: "none", sent: 0} and "#,
            "st.rec == {e: 2, ver: 1, bind: 1} and not(st.wrote) and st.commits == Set((1, 1)) and ",
            "st.acks == Set() and st.quit == Set() and st.mints == Set() and st.crossings == Set()"),
        starts: "Set(1)",
    },
];

#[rustfmt::skip]
const ADOPTION: &[&str] = &["read(1)", "read(2)", "ready(1)", "ready(2)", "issue(1)", "issue(2)", "decide(1)",
                            "deliver(1, 1)", "mint(1)", "crossing(1)", "decide(2)", "stop(2)", "mint(2)", "crossing(2)"];
#[rustfmt::skip]
const REFUSAL: &[&str] = &["read(1)", "read(2)", "ready(1)", "ready(2)", "issue(1)", "issue(2)", "decide(1)",
                           "decide(2)", "deliver(2, 2)", "mint(2)"];
#[rustfmt::skip]
const LONE: &[&str] = &["read(1)", "ready(1)", "issue(1)", "decide(1)", "deliver(1, 1)", "mint(1)"];
#[rustfmt::skip]
const LONE_CROSSING: &[&str] = &["read(1)", "ready(1)", "issue(1)", "decide(1)", "deliver(1, 1)", "mint(1)", "crossing(1)"];
#[rustfmt::skip]
const LATER_MINT: &[&str] = &["read(1)", "ready(1)", "issue(1)", "decide(1)", "deliver(1, 1)", "mint(1)", "read(2)",
                              "ready(2)", "issue(2)", "decide(2)", "deliver(2, 2)", "mint(2)", "crossing(1)"];
#[rustfmt::skip]
const FRESH_BEHIND_WRITE: &[&str] = &["read(1)", "read(2)", "issue(1)", "issue(2)", "write", "decide(1)", "decide(2)",
                                      "deliver(1, 1)", "deliver(2, 2)", "ready(1)", "ready(2)", "mint(1)", "mint(2)",
                                      "crossing(1)", "crossing(2)"];
#[rustfmt::skip]
const RESTART_BEHIND_WRITE: &[&str] = &["read(1)", "read(2)", "ready(1)", "ready(2)", "issue(1)", "issue(2)", "write",
                                        "decide(1)", "decide(2)", "deliver(1, 1)", "deliver(2, 2)", "mint(1)", "mint(2)",
                                        "crossing(1)", "crossing(2)"];
#[rustfmt::skip]
const HELD: &[&str] = &["NoEpochReuse", "MintAfterBump", "EndedMintsNothing", "CrossBehindMint", "InDomain"];
const ACCEPTED: &str = r#"val accepted = target == slot and i.phase == "issued" and i.sent == 0"#;
const CAN_MINT: &str = r#"pure def canMint(i: Inc): bool = i.phase == "acknowledged" and i.ready"#;
#[rustfmt::skip]
const LATE: (&str, &str) = (ACCEPTED,
    r#"val accepted = target == slot and (i.phase == "issued" or i.end == "Unknown") and i.sent == 0"#);
#[rustfmt::skip]
const BINDS: (&str, &str) = ("rec: {...st.rec, ver: st.rec.ver + 1}}}", "rec: {...st.rec, ver: st.rec.ver + 1, bind: 1}}}");
#[rustfmt::skip]
const SKIPS: (&str, &str) = ("rec: {...st.rec, ver: st.rec.ver + 1}}}", "rec: {...st.rec, ver: st.rec.ver + 2}}}");
const STALE: (&str, &str) = (
    "val commits = st.rec.ver == i.ver",
    "val commits = st.rec.ver == i.ver or st.wrote",
);

#[rustfmt::skip]
const fn free(name: &'static str, invariant: &'static str, after: u64, mutation: (&'static str, &'static str))
    -> Mutant<'static> { Mutant { name, invariant, mutation, search: Search::Free { after } } }

#[rustfmt::skip]
const fn directed(name: &'static str, invariant: &'static str, recipe: &'static [&'static str], start: u64,
    mutation: (&'static str, &'static str)) -> Mutant<'static> {
    Mutant { name, invariant, mutation, search: Search::Directed { recipe, start } }
}

#[rustfmt::skip]
const MUTANTS: &[Mutant<'static>] = &[
    free("mint-mutant-mint-from-the-read-phase", "MintAfterBump", 3, (CAN_MINT,
        r#"pure def canMint(i: Inc): bool = (i.phase == "acknowledged" or i.phase == "read") and i.ready"#)),
    directed("mint-mutant-lost-reply-adopts-the-record", "NoEpochReuse", ADOPTION, 1, ("held(st, slot, stopped(i))",
        r#"held(st, slot, if (i.phase == "issued" and st.rec.e > i.e) {...i, phase: "acknowledged"} else stopped(i))"#)),
    free("mint-mutant-late-reply-acknowledges", "EndedMintsNothing", 7, LATE),
    free("mint-mutant-late-reply-acknowledges-outside-the-flight", "MintAfterBump", 7,
        (ACCEPTED, "val accepted = target == slot and i.sent == 0")),
    free("mint-mutant-stopped-slot-mints", "EndedMintsNothing", 7, (CAN_MINT, concat!(
        r#"pure def canMint(i: Inc): bool = (i.phase == "acknowledged" or i.end == "Stopped") and "#,
        r#"i.bump == "committed" and i.ready"#))),
    free("mint-mutant-reply-to-another-slot-acknowledges", "MintAfterBump", 6,
        (ACCEPTED, r#"val accepted = i.phase == "issued" and i.sent == 0"#)),
    free("mint-mutant-second-copy-acknowledges", "MintAfterBump", 7,
        (ACCEPTED, r#"val accepted = target == slot and i.phase == "issued""#)),
    directed("mint-mutant-refusal-acknowledges", "MintAfterBump", REFUSAL, 1,
        (r#"st' = if (accepted and i.bump == "committed")"#, "st' = if (accepted)")),
    free("mint-mutant-store-ignores-the-version", "NoEpochReuse", 14,
        ("val commits = st.rec.ver == i.ver", "val commits = true")),
    free("mint-mutant-commit-keeps-the-binding", "InDomain", 3,
        ("ver: st.rec.ver + 1, bind: slot}", "ver: st.rec.ver + 1, bind: st.rec.bind}")),
    free("mint-mutant-commit-keeps-the-first-binding", "InDomain", 7,
        ("bind: slot}", "bind: if (st.rec.bind > NOBODY) st.rec.bind else slot}")),
    free("mint-mutant-commit-keeps-the-value", "InDomain", 3,
        ("rec: {e: i.e + 1, ver: st.rec.ver + 1, bind: slot}", "rec: {...st.rec, ver: st.rec.ver + 1}")),
    free("mint-mutant-write-skips-a-version", "InDomain", 1, SKIPS),
    directed("mint-mutant-write-skips-a-version-at-the-write", "InDomain", &["write"], 1, SKIPS),
    directed("mint-mutant-write-moves-the-binding", "InDomain", &["write"], 1, BINDS),
    directed("mint-mutant-write-moves-the-fresh-binding", "InDomain", &["write"], 0, BINDS),
    free("mint-mutant-epoch-off-the-rule", "InDomain", 6,
        ("pure def epoch(n: int): int = 2 * n + 2", "pure def epoch(n: int): int = 2 * n + 3")),
    free("mint-mutant-crossing-ahead-of-the-mint", "CrossBehindMint", 5,
        (r#"pure def canCross(i: Inc): bool = i.phase == "minted""#,
         r#"pure def canCross(i: Inc): bool = i.phase == "minted" or i.phase == "acknowledged""#)),
    free("mint-mutant-crossing-under-the-record", "CrossBehindMint", 11,
        ("crossings: st.crossings.union(Set((slot, epoch(i.e))))",
         "crossings: st.crossings.union(Set((slot, epoch(st.rec.e - 1))))")),
    free("mint-mutant-sender-adopts-the-committed-value", "MintAfterBump", 6,
        (r#"{...i, bump: "committed"}"#, r#"{...i, bump: "committed", e: i.e + 1}"#)),
    free("mint-mutant-acknowledgment-names-the-next-value", "MintAfterBump", 6,
        ("st.acks.union(Set((target, i.e)))", "st.acks.union(Set((target, i.e + 1)))")),
    directed("mint-mutant-write-replaces-the-initial-value", "InDomain", &["write"], 1,
        ("wrote: true, rec: {...st.rec, ver: st.rec.ver + 1}}}",
         "wrote: true, start: 2, rec: {...st.rec, e: 2, ver: st.rec.ver + 1}}}")),
    directed("mint-mutant-issue-skips-a-value", "InDomain", &["read(1)", "issue(1)", "decide(1)"], 0,
        (r#"{...i, phase: "issued", bump: "pending"}"#, r#"{...i, phase: "issued", bump: "pending", e: i.e + 1}"#)),
    free("mint-mutant-write-keeps-the-version", "InDomain", 1,
        ("rec: {...st.rec, ver: st.rec.ver + 1}}}", "rec: st.rec}}")),
    directed("mint-mutant-write-clears-the-binding", "InDomain", &["write"], 1,
        ("rec: {...st.rec, ver: st.rec.ver + 1}}}", "rec: {...st.rec, ver: st.rec.ver + 1, bind: NOBODY}}}")),
    directed("mint-mutant-write-binds-the-slot-nobody-numbers", "InDomain", &["write"], 0,
        ("rec: {...st.rec, ver: st.rec.ver + 1}}}",
         "rec: {...st.rec, ver: st.rec.ver + 1, bind: if (SLOTS.contains(NOBODY)) NOBODY else 1}}}")),
    directed("mint-mutant-mint-under-the-earlier-session", "InDomain", LONE, 1,
        ("mints: st.mints.union(Set((slot, epoch(i.e))))", "mints: st.mints.union(Set((slot, epoch(i.e - 1))))")),
    directed("mint-mutant-crossing-under-the-earlier-session", "InDomain", LONE_CROSSING, 1,
        ("crossings: st.crossings.union(Set((slot, epoch(i.e))))", "crossings: st.crossings.union(Set((slot, epoch(i.e - 1))))")),
    directed("mint-mutant-crossing-under-another-slots-session", "CrossBehindMint", LATER_MINT, 1,
        ("crossings: st.crossings.union(Set((slot, epoch(i.e))))", "crossings: st.crossings.union(Set((slot, epoch(i.e + 1))))")),
    directed("mint-mutant-fresh-bumps-commit-behind-the-write", "NoEpochReuse", FRESH_BEHIND_WRITE, 0, STALE),
    directed("mint-mutant-restart-bumps-commit-behind-the-write", "NoEpochReuse", RESTART_BEHIND_WRITE, 1, STALE),
];

/// Returns the typecheck, the safety check and the held invariants, `mint-bound`, one reach case for each witness
/// of `model` in file order, each directed run before its `-reached` twin, and one case for each row of `mutants`.
///
/// # Errors
///
/// Returns `Refusal` when `model` is `None`, when a row of `mutants` is outside its form (the refusal names the
/// row), or when a generated case fails its checks. The first refusal ends generation.
pub(super) fn cases_with(
    model: Option<&str>,
    mutants: &[Mutant<'_>],
) -> Result<Vec<Case>, Refusal> {
    let model =
        model.ok_or_else(|| Refusal("mint: the cases read the witnesses of mint.qnt".into()))?;
    let bound: u64 = BOUND.parse().expect("BOUND is a decimal literal");
    let depth = Depth::after(&Integer::from(bound));
    let mut cases = vec![forms::typecheck("mint")?];
    let mut safety = forms::safety("mint")?.fields().clone();
    safety.depth = Some(depth.clone());
    cases.push(Case::try_from(safety)?);
    for &name in HELD {
        cases.push(Case::try_from(CaseFields {
            invariant: Some(name.into()),
            depth: Some(depth.clone()),
            ..forms::declaration("mint", format!("mint-holds-{name}"))
        })?);
    }
    let mut settings = Settings::default();
    settings.insert("BOUND".into(), (bound + 1).to_string());
    cases.push(Case::try_from(CaseFields {
        invariant: Some("BoundCutsNoHistory".into()),
        settings,
        depth: Some(depth),
        extra: format!("  val BoundCutsNoHistory = turn <= {bound}\n"),
        ..forms::declaration("mint", "mint-bound".into())
    })?);
    for name in forms::witnesses(model) {
        let mut reach = forms::reach("mint", name)?.fields().clone();
        reach.after = Some(Integer::from(1u64));
        cases.push(Case::try_from(reach)?);
    }
    for run in RUNS {
        let len = run.recipe.len();
        let mut settings = Settings::default();
        settings.insert("STARTS".into(), run.starts.into());
        settings.insert("BOUND".into(), len.to_string());
        let [pass, reached] = forms::directed("mint", run.name, run.recipe, run.outcome)?;
        let mut pass = pass.fields().clone();
        pass.settings = settings.clone();
        cases.push(Case::try_from(pass)?);
        let mut reached = reached.fields().clone();
        reached.settings = settings;
        cases.push(Case::try_from(reached)?);
    }
    for m in mutants {
        cases.push(mutant_case(m, bound)?);
    }
    Ok(cases)
}

fn mutant_case(m: &Mutant<'_>, bound: u64) -> Result<Case, Refusal> {
    let valid = match m.search {
        Search::Free { after } => (1..=bound).contains(&after),
        Search::Directed { recipe, start } => {
            !recipe.is_empty() && recipe.iter().all(|action| !action.is_empty()) && start <= 1
        }
    };
    if !valid {
        return Err(Refusal(format!(
            "{}: a directed row holds invariant, mutation, a recipe of one action text or more and start, 0 or 1; \
             a free row holds invariant, mutation and after, 1 to {bound}",
            m.name
        )));
    }
    let (old, new) = m.mutation;
    let mut f = CaseFields {
        invariant: Some(m.invariant.into()),
        expected: Expected::Violation,
        mutations: vec![(old.into(), new.into())],
        ..forms::declaration("mint", m.name.into())
    };
    match m.search {
        Search::Free { after } => f.after = Some(Integer::from(after)),
        Search::Directed { recipe, start } => {
            f.recipe = recipe.iter().map(|&action| action.into()).collect();
            f.settings.insert("STARTS".into(), format!("Set({start})"));
            f.settings.insert("BOUND".into(), recipe.len().to_string());
        }
    }
    Case::try_from(f)
}
