//! In `quint/tenure.qnt`, the closing write behind the fence of page 0 separates a start that paused ahead of its
//! tenure from its host's next process. Each of the two is a step of its own behind the start's Report.
//!
//! Invariants:
//!
//! - Every recipe starts at the model's `init` with a first acquisition of `h1` whose bump commits and whose reply
//!   is heard, and whose fresh Report stands alone: process 1 is at its FB with no tenure, and the next process
//!   of `h1` is process 2.
//! - Each edit replaces one `val` or one guard line that the model text contains once, and the case that carries
//!   it must end in a violation of the invariant its row names.

use std::sync::LazyLock;

use super::cases::{control, scheduled};
use super::*;
use crate::quint_check::{Case, Refusal, forms};

/// The pause schedule's state graph ends at depth 36 by the instance's own limits, four processes and three bumps,
/// so a bound of 40 turns cuts no history.
pub const PAUSE_STEP: Schedule = Schedule {
    step: "pauseStep",
    settings: &[("BOUND", "40")],
};

/// The pause schedule's search reaches each of these, and the runs hold the other witnesses of a pause.
pub const PAUSE_WITNESSES: [&str; 2] = ["witnessResumeBehindBoundary", "witnessCloseGivesTenure"];

/// The wrong form: a start takes its tenure whatever the closing write's condition finds.
pub const CLOSE_COMMITS_AT_ANY_VERSION: Replacement = (
    "val asked = named and not(st.stale.contains(p))",
    "val asked = true",
);
/// The wrong form: a bump asks the fields its request names and no version, so a closing write behind its
/// attempt's read leaves it to commit.
pub const BUMP_ASKS_NO_VERSION: Replacement = (
    "val ok = holds(r, rec) and not(r.kind == \"bump\" and st.stale.contains(r.id))",
    "val ok = holds(r, rec) and not(r.kind == \"bump\" and Set().contains(r.id))",
);
/// The wrong form: a start at its FB takes a command action ahead of its tenure.
pub const COMMAND_AT_THE_BOUNDARY: Replacement = (
    "fb.keys().contains(p), q.phase == \"active\", tick(\"command\", p),",
    "fb.keys().contains(p), Set(\"active\", \"boundary\").contains(q.phase), tick(\"command\", p),",
);

/// Process 1 reaches its FB by the fresh Report alone.
const AT_THE_BOUNDARY: [&str; 4] = [
    r#"start("h1")"#,
    "decideOf(1)",
    "reply(1)",
    "freshReportAlone(1)",
];
/// Process 2, the restart of `h1`, reaches its Report #1.
const RESTART_REPORTS: [&str; 3] = [
    r#"restartRecords("h1")"#,
    "restartReady(2)",
    "restartReport1(2)",
];
/// The resume's bump commits and is acknowledged, and the resume registers its key.
const RESUME_REGISTERS: [&str; 4] = [
    "restartBump(2)",
    "decideOf(2)",
    "reply(2)",
    "restartRegister(2)",
];
/// Process 1 ends with its registration kept. Process 2 restarts on its own path and stands at its Report #2 alone.
const RESTART_AT_THE_BOUNDARY: [&str; 9] = [
    "stop(1)",
    r#"restartRecords("h1")"#,
    "restartReady(2)",
    "restartReport1(2)",
    "restartBump(2)",
    "decideOf(2)",
    "reply(2)",
    "restartPreempt(2, false)",
    "restartReport2Alone(2)",
];

const RESUMED_BEHIND_THE_BOUNDARY: &str = concat!(
    "tenured(2) and procs.get(2).resume and procs.get(1).phase == \"boundary\" and fb.keys() == Set(1, 2) ",
    "and st.paused == Set(1) and st.page == 1 and rec.e == 2 and holder == \"h1\" and writes == Set((2, 14))",
);
const HELD_AT_THE_PAGE: &str = concat!(
    "witnessResumeRefusedFenced and procs.get(2).phase == \"refusedUnheld\" and not(procs.get(2).resume) ",
    "and st.page == 1 and fb.keys() == Set(1) and not(holding) and rec.e == 1",
);
const CLOSE_LOST: &str = concat!(
    "witnessPausedCloseRefused and procs.get(1).phase == \"refused\" and tenured(2) and st.paused == Set(1) ",
    "and rec.e == 2 and decided == Map(1 -> true, 2 -> true) and holder == \"h1\" and writes == Set((1, 15))",
);
const BUMP_LOST: &str = concat!(
    "witnessBumpRefusedBehindClose and tenured(1) and decided == Map(1 -> true, 2 -> false) and rec.e == 1 ",
    "and st.stale == Set(2) and not(holding) and pending == Set()",
);
const RESTARTED_BEHIND_AN_UNHEARD_CLOSE: &str = concat!(
    "procs.get(1).phase == \"refused\" and tenured(2) and not(procs.get(2).resume) and rec.e == 2 ",
    "and holder == \"h1\" and st.paused == Set() and activations == Set((1, 0, 1), (1, 1, 2))",
);
const RESTART_CLOSED: &str = concat!(
    "witnessCloseGivesTenure and tenured(2) and not(procs.get(2).resume) and procs.get(1).phase == \"ended\" ",
    "and st.page == 1 and rec.e == 2 and st.stale == Set(1)",
);
const RESTART_LOST: &str = concat!(
    "witnessPausedCloseRefused and procs.get(2).phase == \"refused\" and tenured(3) and procs.get(3).resume ",
    "and st.paused == Set(2) and rec.e == 3 and procs.get(1).phase == \"ended\"",
);
const ACTIVATION_WRITTEN: &str = concat!(
    "writes == Set((1, 5)) and procs.get(1).phase == \"boundary\" and not(tenured(1)) and commands == Set() ",
    "and st.page == 0",
);

/// Each row gives the run's name, its recipe, the end its last state must satisfy, and the conjuncts every state
/// of the run satisfies in addition to `safety`, each written with its leading ` and `.
pub type PauseRun = (&'static str, Vec<String>, &'static str, &'static str);

#[rustfmt::skip]
pub static PAUSE_RUNS: LazyLock<[PauseRun; 8]> = LazyLock::new(|| {
    let from = |parts: &[&[&str]]| acts(&parts.concat());
    let paused = [&AT_THE_BOUNDARY[..], &["pause(1)"], &RESTART_REPORTS[..]].concat();
    [
        ("resumeFollowsAStartPausedAtItsBoundary", from(&[&paused, &RESUME_REGISTERS, &[
            "resumeReport(2)", "freshWrite(2)",
         ]]), RESUMED_BEHIND_THE_BOUNDARY, " and (turn == 8 implies witnessResumeBehindBoundary)"),
        ("resumeHoldsBehindAPausedStartsPageFence", from(&[&AT_THE_BOUNDARY, &[
            "fencePage(1)", "pause(1)",
         ], &RESTART_REPORTS]), HELD_AT_THE_PAGE, ""),
        ("pausedStartLosesItsCloseToTheResume", from(&[&paused, &["fencePage(1)"], &RESUME_REGISTERS, &[
            "resumeReport(2)", "freshWrite(1)", "close(1, true)",
         ]]), CLOSE_LOST, " and (turn == 15 implies witnessLateActivationWrite)"),
        ("pausedStartClosesAheadOfTheResumesBump", from(&[&paused, &[
            "fencePage(1)", "close(1, true)", "restartBump(2)", "decideOf(2)",
         ]]), BUMP_LOST, ""),
        ("unheardCloseEndsTheStartForItsRestart", from(&[&AT_THE_BOUNDARY, &[
            "fencePage(1)", "close(1, false)",
         ], &RESTART_REPORTS, &[
            "restartBump(2)", "decideOf(2)", "reply(2)", "restartPreempt(2, false)", "restartReport2(2)",
         ]]), RESTARTED_BEHIND_AN_UNHEARD_CLOSE, ""),
        ("restartClosesOnItsOwnBump", from(&[&AT_THE_BOUNDARY, &RESTART_AT_THE_BOUNDARY, &[
            "fencePage(2)", "close(2, true)",
         ]]), RESTART_CLOSED, ""),
        ("pausedRestartLosesItsCloseToTheResume", from(&[&AT_THE_BOUNDARY, &RESTART_AT_THE_BOUNDARY, &[
            "pause(2)", r#"restartRecords("h1")"#, "restartReady(3)", "restartReport1(3)", "restartBump(3)",
            "decideOf(3)", "reply(3)", "restartRegister(3)", "resumeReport(3)", "fencePage(2)", "close(2, true)",
         ]]), RESTART_LOST, ""),
        ("activationWriteStandsAheadOfTheTenure", from(&[&AT_THE_BOUNDARY, &["freshWrite(1)"]]),
         ACTIVATION_WRITTEN, ""),
    ]
});

/// The resume's bump follows the paused start's closing write, and the resume goes on to its Report.
pub static BUMP_BEHIND_THE_CLOSE: LazyLock<Vec<String>> = LazyLock::new(|| {
    let (_, recipe, _, _) = &PAUSE_RUNS[3];
    let on = acts(&["reply(2)", "restartRegister(2)", "resumeReport(2)"]);
    [&recipe[..], &on].concat()
});

/// Each row gives the control's suffix, the run whose recipe it takes, the invariant its last state must violate
/// and its model edit.
pub const PAUSE_CONTROLS: [(&str, &str, &str, Replacement); 2] = [
    (
        "close-commits-at-any-version",
        "pausedStartLosesItsCloseToTheResume",
        "PausedStartYieldsToSuccessor",
        CLOSE_COMMITS_AT_ANY_VERSION,
    ),
    (
        "close-commits-at-any-version",
        "pausedRestartLosesItsCloseToTheResume",
        "PausedStartYieldsToSuccessor",
        CLOSE_COMMITS_AT_ANY_VERSION,
    ),
];

pub(super) fn pause_cases() -> Result<Vec<Case>, Refusal> {
    let safety = declared(
        "tenure-pause-safety",
        "pauseSafety",
        Vec::new(),
        String::new(),
    );
    let mut cases = vec![Case::try_from(scheduled(safety, Some(PAUSE_STEP)))?];
    for witness in PAUSE_WITNESSES {
        let reach = forms::reach("tenure", witness)?.fields().clone();
        cases.push(Case::try_from(scheduled(reach, Some(PAUSE_STEP)))?);
    }
    for (name, recipe, end, beside) in &*PAUSE_RUNS {
        let safety = format!(
            "  val runSafety = pauseSafety{beside} and (turn == {} implies ({end}))\n",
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
    for (suffix, run, invariant, replacement) in PAUSE_CONTROLS {
        let case = format!("{run}-{suffix}");
        let name = format!("tenure-run-{case}");
        let (_, recipe, _, _) = found(&*PAUSE_RUNS, |row| row.0, &name, "pause runs", run)?;
        let edits = vec![edit(replacement)];
        cases.push(control(&case, invariant, recipe, edits, String::new())?);
    }
    cases.push(control(
        "pausedStartClosesAheadOfTheResumesBump-bump-asks-no-version",
        "PausedStartYieldsToSuccessor",
        &BUMP_BEHIND_THE_CLOSE,
        vec![edit(BUMP_ASKS_NO_VERSION)],
        String::new(),
    )?);
    let commands = acts(&[&AT_THE_BOUNDARY[..], &["command(1)"]].concat());
    cases.push(control(
        "activationWriteStandsAheadOfTheTenure-commands-at-the-boundary",
        "UntenuredWritesActivationOnly",
        &commands,
        vec![edit(COMMAND_AT_THE_BOUNDARY)],
        String::new(),
    )?);
    Ok(cases)
}
