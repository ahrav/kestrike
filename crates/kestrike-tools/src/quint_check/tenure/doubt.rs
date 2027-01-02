//! In `quint/tenure.qnt`, a fence's mark is a write whose reply can be lost. The loop's write-back of the volume
//! record keeps such a write from landing behind the loop's next actuation.
//!
//! Invariants:
//!
//! - Every recipe starts at the model's `reclaimInit`, where `h1` serves, the record names `h2` standby and the
//!   listing shows the three attaches, and ends the owner's entry first.
//! - The edit replaces one `val` that the model text contains once, and the case that carries it must end in a
//!   violation of the invariant its row names.

use std::sync::LazyLock;

use super::cases::{control, scheduled};
use super::*;
use crate::quint_check::{Case, Refusal, forms};

/// The longest run of a mark in doubt, through the standby's Report #2, has fifteen turns. The schedule's graph
/// grows with each further relisting, so the bound cuts it: 24 turns leave nine behind that run.
pub const MARK_STEP: Schedule = Schedule {
    step: "markStep",
    settings: &[("BOUND", "24")],
};

pub const MARK_WITNESSES: [&str; 2] = ["witnessMarkLandsOverRelisting", "witnessMarkSettled"];

/// The wrong form: the loop goes on with no write-back, so the mark write stays out behind its next actuation.
pub const GOES_ON_WITH_NO_WRITE_BACK: Replacement = ("val settles = true", "val settles = false");

/// The owner's entry ends, the fence detaches it, the mark's reply is lost and the provider lists the owner again.
const IN_DOUBT: [&str; 4] = [
    r#"fenceEnd("h1")"#,
    r#"fenceDetach("h1")"#,
    r#"markSend("h1", false)"#,
    r#"relist("h1")"#,
];
/// The fence of `h3` with an acknowledged mark.
const OTHER_FENCED: [&str; 3] = [
    r#"fenceEnd("h3")"#,
    r#"fenceDetach("h3")"#,
    r#"markSend("h3", true)"#,
];

const SETTLED_AND_MARKED_AGAIN: &str = concat!(
    "procs.get(2).phase == \"sent\" and st.markOut == \"\" and st.markOwed == \"\" and deposed(\"h1\") ",
    "and fencedBeside(\"h2\") and listed.get(\"v1\") == Set(\"h2\")",
);
const PREEMPTED_BESIDE_THE_RELISTING: &str = concat!(
    "fb.keys().contains(2) and holder == \"h2\" and preempts.contains((\"h2\", \"h1\", true)) ",
    "and listed.get(\"v1\").contains(\"h1\") and deposed(\"h1\") and not(rc.regs.contains(\"h1\"))",
);

/// Each row gives the run's name, its recipe, the end its last state must satisfy, and the conjuncts every state
/// of the run satisfies in addition to `markSafety`, each written with its leading ` and `.
pub type MarkRun = (&'static str, Vec<String>, &'static str, &'static str);

#[rustfmt::skip]
pub static MARK_RUNS: LazyLock<[MarkRun; 2]> = LazyLock::new(|| {
    let from = |parts: &[&[&str]]| acts(&parts.concat());
    [
        ("markInDoubtSettlesAheadOfTheLoopsNextStep", from(&[&OTHER_FENCED, &IN_DOUBT, &[
            "settleMark", r#"fenceDetach("h1")"#, r#"markSend("h1", true)"#, r#"takeoverStart("h2")"#,
         ]]), SETTLED_AND_MARKED_AGAIN, " and (turn == 8 implies witnessMarkSettled)"),
        ("lateLastMarkOverARelistingMeetsTheTakeoversPreempt", from(&[&OTHER_FENCED, &IN_DOUBT, &[
            "markLand", "settleMark", r#"takeoverStart("h2")"#,
            "decideAny", "reply(2)", "takeoverReport1(2)", "takeoverPreempt(2)", "restartReport2(2)",
         ]]), PREEMPTED_BESIDE_THE_RELISTING, " and (turn == 8 implies witnessMarkLandsOverRelisting)"),
    ]
});

/// The mark write lands behind the loop's write-back, which the model refuses.
pub static LANDS_BEHIND_THE_SETTLE: LazyLock<Vec<String>> =
    LazyLock::new(|| acts(&[&OTHER_FENCED[..], &IN_DOUBT, &["settleMark", "markLand"]].concat()));

pub(super) fn doubt_cases() -> Result<Vec<Case>, Refusal> {
    let safety = declared(
        "tenure-mark-safety",
        "markSafety",
        Vec::new(),
        RECLAIM_INIT.into(),
    );
    let mut cases = vec![Case::try_from(scheduled(safety, Some(MARK_STEP)))?];
    for witness in MARK_WITNESSES {
        let mut reach = forms::reach("tenure", witness)?.fields().clone();
        reach.extra = format!("{RECLAIM_INIT}{}", reach.extra);
        cases.push(Case::try_from(scheduled(reach, Some(MARK_STEP)))?);
    }
    for (name, recipe, end, beside) in &*MARK_RUNS {
        let safety = format!(
            "{RECLAIM_INIT}  val runSafety = markSafety{beside} and (turn == {} implies ({end}))\n",
            recipe.len()
        );
        let run = declared(
            format!("tenure-run-{name}"),
            "runSafety",
            Vec::new(),
            safety,
        );
        cases.push(Case::try_from(directed(run, recipe))?);
    }
    cases.push(control(
        "markInDoubtSettlesAheadOfTheLoopsNextStep-goes-on-with-no-write-back",
        "SettledMarkNeverLands",
        &LANDS_BEHIND_THE_SETTLE,
        vec![edit(GOES_ON_WITH_NO_WRITE_BACK)],
        RECLAIM_INIT.into(),
    )?);
    Ok(cases)
}
