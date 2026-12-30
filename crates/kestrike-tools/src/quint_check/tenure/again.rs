use std::sync::LazyLock;

use super::cases::control;
use super::*;
use crate::quint_check::{Case, Refusal};

/// The wrong form: between two asks the restart reads the record, takes an `E` one above its own read for its bump
/// and goes on.
pub const AGAIN_GOES_ON: Replacement = ("val goesOn = false", "val goesOn = rec.e == q.n + 1");

const FIRST_ASK_REFUSED: &str = concat!(
    "activations == Set((1, 1, 2)) and fb.keys() == Set(2) and writes == Set((2, 14)) and rec.e == 2 ",
    "and decided == Map(1 -> true, 2 -> true, 3 -> false) and procs.get(3).phase == \"refused\"",
);
const FIRST_ASK_COMMITTED: &str = concat!(
    "activations == Set((1, 2, 4)) and rec.e == 3 and decided == Map(1 -> true, 2 -> false, 3 -> true, 4 -> true) ",
    "and procs.get(2).phase == \"refused\" and procs.get(4).phase == \"bumped\"",
);
const TWIN_COMMITTED: &str = concat!(
    "activations == Set((1, 0, 1), (1, 1, 3)) and rec.e == 2 ",
    "and decided == Map(1 -> true, 2 -> false, 3 -> true, 4 -> false) and procs.get(2).phase == \"refused\"",
);

/// The first bump commits with its reply lost, and restart 2 reads `E = 1` and sends its bump.
const RESTART_SENDS: [&str; 7] = [
    r#"start("h1")"#,
    "decideOf(1)",
    "timeout(1)",
    r#"restartRecords("h1")"#,
    "restartReady(2)",
    "restartReport1(2)",
    "restartBump(2)",
];
/// Attempt 1 activates, attempts 2 and 3 of its host read `E = 1`, and the bump of attempt 3 commits.
const TWIN_COMMITS: [&str; 7] = [
    r#"start("h1")"#,
    "decideOf(1)",
    "reply(1)",
    r#"start("h1")"#,
    r#"start("h1")"#,
    "decideOf(3)",
    "reply(3)",
];

#[rustfmt::skip]
pub static AGAIN_RUNS: LazyLock<[(&'static str, Vec<String>, &'static str); 3]> = LazyLock::new(|| [
    ("againCommitsAheadOfTheFirstAsk", acts(&[&RESTART_SENDS[..], &[
        "again(2)", "decideOf(2)", "reply(2)", "restartRegister(2)", "resumeReport(2)", "decideOf(3)", "freshWrite(2)",
     ]].concat()), FIRST_ASK_REFUSED),
    ("againRefusesBehindItsOwnFirstAsk", acts(&[&RESTART_SENDS[..], &[
        "decideOf(2)", "again(2)", "decideOf(2)", "reply(2)", r#"restartRecords("h1")"#, "restartReady(4)",
        "restartReport1(4)", "restartBump(4)", "decideOf(4)", "reply(4)",
     ]].concat()), FIRST_ASK_COMMITTED),
    ("againRefusesBesideAPausedTwin", acts(&[&TWIN_COMMITS[..], &[
        "again(2)", "decideOf(2)", "reply(2)", "decideOf(4)",
     ]].concat()), TWIN_COMMITTED),
]);

pub(super) fn again_cases() -> Result<Vec<Case>, Refusal> {
    let mut cases = Vec::new();
    for (name, recipe, end) in &*AGAIN_RUNS {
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
    cases.push(control(
        "againRefusesBesideAPausedTwin-goes-on-by-a-read",
        "NoEpochReuse",
        &acts(&[&TWIN_COMMITS[..], &["again(2)"]].concat()),
        vec![edit(AGAIN_GOES_ON)],
        String::new(),
    )?);
    Ok(cases)
}
