use std::sync::LazyLock;

use super::cases::scheduled;
use super::*;
use crate::quint_check::{Case, Expected, Refusal};

pub const SETTLE_ADOPTS: Replacement = ("val adopts = false", "val adopts = true");

const LATE_COPY_REFUSED: &str = concat!(
    "activations == Set((1, 0, 2)) and fb.keys() == Set(2) and writes == Set((2, 6)) and rec.e == 1 ",
    "and decided == Map(1 -> false, 2 -> true) and procs.get(1).phase == \"refused\"",
);
const LATE_COPY_COMMITS: &str = concat!(
    "activations == Set() and deviceActs == Set() and rec.e == 1 and decided == Map(1 -> true, 2 -> false) ",
    "and procs.get(1).phase == \"refused\" and procs.get(2).phase == \"refused\"",
);
const PAUSED_TWIN_SERVES: &str = concat!(
    "activations == Set((1, 0, 2)) and fb.keys() == Set(2) and deviceActs == Set(2) and rec.e == 1 ",
    "and decided == Map(1 -> false, 2 -> true, 3 -> false) and procs.get(2).phase == \"active\" ",
    "and procs.get(3).phase == \"refused\"",
);

#[rustfmt::skip]
pub static SETTLE_RUNS: LazyLock<[(&'static str, Vec<String>, &'static str); 3]> = LazyLock::new(|| [
    ("settleReachesFbAheadOfTheLateCopy", acts(&[
        r#"start("h1")"#, "settle(1)", "decideOf(2)", "reply(2)", "freshReport(2)", "freshWrite(2)", "decideOf(1)",
     ]), LATE_COPY_REFUSED),
    ("settleRefusesBehindTheLateCopy", acts(&[
        r#"start("h1")"#, "settle(1)", "decideOf(1)", "decideOf(2)", "reply(2)",
     ]), LATE_COPY_COMMITS),
    ("settleRefusesBesideAPausedTwin", acts(&[
        r#"start("h1")"#, r#"start("h1")"#, "settle(1)", "decideOf(2)", "reply(2)", "freshReport(2)", "decideOf(3)",
        "reply(3)", "decideOf(1)",
     ]), PAUSED_TWIN_SERVES),
]);

pub(super) fn settle_cases() -> Result<Vec<Case>, Refusal> {
    let mut adopts = declared(
        "tenure-mutant-settle-adopts-record",
        "NoEpochReuse",
        vec![edit(SETTLE_ADOPTS)],
        String::new(),
    );
    adopts.expected = Expected::Violation;
    let mut cases = vec![Case::try_from(scheduled(adopts, Some(RESTART_STEP)))?];
    for (name, recipe, end) in &*SETTLE_RUNS {
        let safety = format!(
            "  val runSafety = safety and (turn == {} implies ({end}))\n",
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
    Ok(cases)
}
