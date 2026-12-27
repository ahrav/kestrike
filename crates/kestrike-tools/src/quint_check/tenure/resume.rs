//! These cases check how `quint/tenure.qnt` resumes a first acquisition (RESUME-UNFENCED).
//!
//! Invariants:
//!
//! - Every recipe starts at the model's `init` with a first acquisition of `h1` whose bump commits and whose reply
//!   is lost. The shard record then reads `E = 1` with nobody holding, and the restart of `h1` is process 2.
//! - Each edit replaces one `val` that the model text contains once, and the case that carries it must end in a
//!   violation of the invariant its row names.

use std::sync::LazyLock;

use super::cases::{control, scheduled};
use super::*;
use crate::quint_check::{Case, Expected, Refusal, forms};

/// The restart schedule's step includes every action of the resume, so each witness takes a reach case under
/// that schedule.
pub const RESUME_WITNESSES: [&str; 3] = [
    "witnessResumeFb",
    "witnessResumeWrite",
    "witnessResumeRefusedFenced",
];

pub const RESUME_UNFENCED: &str =
    "val unfenced = not(fb.keys().exists(f => procs.get(f).g == q.g))";
/// Disabling `unfenced` as a guard admits the resume after an earlier attempt has served. That attempt's
/// outstanding write then lands after the resume's FB.
pub const RESUME_IGNORES_PAGE_FENCE: Replacement = (RESUME_UNFENCED, "val unfenced = true");
/// Requiring an empty `fb` refuses the resume behind an FB of an earlier generation.
pub const RESUME_IGNORES_GENERATION: Replacement =
    (RESUME_UNFENCED, "val unfenced = fb.keys() == Set()");
pub const RESUME_SOLE: &str =
    "val sole = listed.get(q.vol) == Set(q.host) and events.get(q.vol) == Set(q.host)";
/// Disabling `sole` as a guard admits the resume while the listing and the volume record show a foreign
/// attachment that wrote the volume.
pub const RESUME_IGNORES_ATTACHMENTS: Replacement = (RESUME_SOLE, "val sole = true");
/// Checking only `events` admits the resume when `listed` includes `UNRECORDED` and `events` contains only
/// `q.host`.
pub const RESUME_IGNORES_LISTING: Replacement =
    (RESUME_SOLE, "val sole = events.get(q.vol) == Set(q.host)");
/// Disabling `reread` as a guard lets the resume reach its FB on an attach entry that the takeover fence ended.
pub const RESUME_SKIPS_REREAD: Replacement = ("val reread = liveKey(q.key)", "val reread = true");
/// Disabling `acquires` as a guard lets the resume's Acquire take a reservation that another key holds.
pub const RESUME_ACQUIRES: Replacement = (
    "val acquires = not(holding) or holder == q.key",
    "val acquires = true",
);

#[rustfmt::skip]
pub static RESUME_ADMITTED: LazyLock<Vec<String>> = LazyLock::new(|| acts(&[
    r#"start("h1")"#, "decideAny", "timeout(1)", r#"restartRecords("h1")"#, "restartReady(2)", "restartReport1(2)",
]));

pub static RESUME_REGISTERED: LazyLock<Vec<String>> = LazyLock::new(|| {
    let bumped = acts(&[
        "restartBump(2)",
        "decideAny",
        "reply(2)",
        "restartRegister(2)",
    ]);
    [&RESUME_ADMITTED[..], &bumped].concat()
});

/// The model records a stale foreign attachment's event at attach time, so the restart sees the attachment in
/// both `listed` and `events`. An unrecorded one enters `listed` alone.
pub fn resume_attached(stale: bool) -> Vec<String> {
    let attach = format!(r#"foreignAttach("v1", {stale})"#);
    #[rustfmt::skip]
    let recipe = [
        r#"start("h1")"#, "decideAny", "timeout(1)", attach.as_str(), r#"foreignWrite("v1")"#,
        r#"restartRecords("h1")"#, "restartReady(2)", "restartReport1(2)",
    ];
    acts(&recipe)
}

/// Process 2's Acquire fails after its Register took effect, so the Report #1 of process 3 lists the registration
/// of `h1`.
#[rustfmt::skip]
pub const RESUME_RERUN: [&str; 8] = [
    "resumeFail(2)", r#"restartRecords("h1")"#, "restartReady(3)", "restartReport1(3)", "restartBump(3)",
    "decideAny", "reply(3)", "restartRegister(3)",
];

#[rustfmt::skip]
pub static RESUME_SECOND_GENERATION: LazyLock<Vec<String>> = LazyLock::new(|| acts(&[
    r#"start("h1")"#, "decideAny", "reply(1)", "freshReport(1)", r#"midTenure(1, "reset", false)"#, "land",
    "landQueued", r#"spare("v3", "h2")"#, "requestFlip", "decideAny", r#"start("h2")"#, "decideAny", "timeout(3)",
    r#"restartRecords("h2")"#, "restartReady(4)", "restartReport1(4)",
]));

pub const RESUME_FB: &str = concat!(
    "witnessResumeFb and fb.keys().contains(2) and procs.get(2).resume and not(procs.get(2).registered) ",
    "and holder == \"h1\" and rc.regs == Set(\"h1\") and activations == Set((1, 1, 2)) and rec.e == 2 ",
    "and preempts == Set() and writes == Set((2, 12)) and freshChecks == Set((\"v1\", true))",
);
pub const RESUME_RERUN_FB: &str = concat!(
    "procs.get(2).phase == \"refused\" and not(fb.keys().contains(2)) and procs.get(3).resume ",
    "and procs.get(3).registered and fb.keys().contains(3) and activations.contains((1, 2, 3)) ",
    "and rec.e == 3 and holder == \"h1\" and rc.regs == Set(\"h1\") and preempts == Set()",
);
/// `fencing` holds each process that issued a Register, a preempt or an Acquire. Process 2 issued its Register
/// and its failed Acquire, so `fencing` is `Set(2)` when the Register step of process 3 ends.
pub const RESUME_RERUN_REGISTERED: &str = concat!(
    "procs.get(3).phase == \"registered\" and procs.get(3).resume and procs.get(3).registered ",
    "and fencing == Set(2) and rc.regs == Set(\"h1\") and rec.e == 3",
);
pub const RESUME_REREAD_REFUSED: &str = concat!(
    "procs.get(2).phase == \"refused\" and not(fb.keys().contains(2)) and holding and holder == \"h1\" ",
    "and rc.attaches.get(1).state == \"ended\" and rc.grants == Set() and writes == Set()",
);
pub const RESUME_ATTACHED_REFUSED: &str = concat!(
    "witnessResumeRefusedAttached and foreignWritten == Set(\"v1\") and freshChecks == Set((\"v1\", true)) ",
    "and not(retired.contains(\"v1\"))",
);
pub const RESUME_UNRECORDED_REFUSED: &str = concat!(
    "procs.get(2).phase == \"refusedUnheld\" and not(procs.get(2).resume) and not(holding) ",
    "and listed.get(\"v1\") == Set(\"h1\", UNRECORDED) and events.get(\"v1\") == Set(\"h1\") ",
    "and foreignWritten == Set(\"v1\") and freshChecks == Set((\"v1\", true)) and not(retired.contains(\"v1\"))",
);
pub const RESUME_SECOND_GENERATION_ADMITTED: &str = concat!(
    "procs.get(4).phase == \"reportedUnheld\" and procs.get(4).resume and procs.get(4).g == 2 ",
    "and procs.get(4).vol == \"v3\" and fb.keys() == Set(1) and procs.get(1).g == 1 and rec.g == 2 ",
    "and rec.e == 1 and not(holding) and landed.size() == 2",
);
pub const RESUME_HOLDER_REFUSED: &str = concat!(
    "witnessResumeRefusedHolder and holder == \"x\" and rc.regs == Set(\"h1\", \"x\") ",
    "and activations == Set((1, 1, 2))",
);

/// Each row gives the run's name, its recipe, the end its last state must satisfy, and the conjuncts every state
/// of the run satisfies in addition to `safety`, each written with its leading ` and `.
pub type ResumeRun = (&'static str, Vec<String>, &'static str, &'static str);

#[rustfmt::skip]
pub static RESUME_RUNS: LazyLock<[ResumeRun; 8]> = LazyLock::new(|| {
    let then = |actions: &[&str]| [&RESUME_REGISTERED[..], &acts(actions)].concat();
    [
        ("resumeReachesFb", then(&["resumeReport(2)", "freshWrite(2)"]), RESUME_FB, ""),
        ("resumeRerunIssuesNoRegister", then(&[&RESUME_RERUN[..], &["resumeReport(3)"]].concat()),
         RESUME_RERUN_FB, ""),
        ("resumeRerunRegisterIssuesNothing", then(&RESUME_RERUN), RESUME_RERUN_REGISTERED, ""),
        ("resumeRereadRefusesBehindFence", then(&[r#"fenceEnd("h1")"#, "resumeReport(2)"]),
         RESUME_REREAD_REFUSED, " and EndedGrantsNothing"),
        ("resumeRefusesBehindSecondAttach", resume_attached(true), RESUME_ATTACHED_REFUSED, ""),
        ("resumeRefusesBehindUnrecordedAttach", resume_attached(false), RESUME_UNRECORDED_REFUSED, ""),
        ("resumeAdmitsBehindEarlierGeneration", RESUME_SECOND_GENERATION.clone(),
         RESUME_SECOND_GENERATION_ADMITTED, ""),
        ("resumeAcquireRefusesBehindHolder", then(&[
            r#"foreignAttach("v1", false)"#, "foreignAcquire", "resumeReport(2)",
        ]), RESUME_HOLDER_REFUSED, ""),
    ]
});

/// Each row gives the control's suffix, the run whose recipe it takes, the invariant its last state must violate,
/// its model edit, and whether that invariant is the run's end. When it is, the control defines the end under the
/// invariant's name.
pub type ResumeControl = (&'static str, &'static str, &'static str, Replacement, bool);

pub const RESUME_CONTROLS: [ResumeControl; 6] = [
    (
        "skips-reread",
        "resumeRereadRefusesBehindFence",
        "EndedGrantsNothing",
        RESUME_SKIPS_REREAD,
        false,
    ),
    (
        "ignores-attachments",
        "resumeRefusesBehindSecondAttach",
        "FreshIsEmpty",
        RESUME_IGNORES_ATTACHMENTS,
        false,
    ),
    (
        "ignores-listing",
        "resumeRefusesBehindUnrecordedAttach",
        "FreshIsEmpty",
        RESUME_IGNORES_LISTING,
        false,
    ),
    (
        "ignores-generation",
        "resumeAdmitsBehindEarlierGeneration",
        "admitEnd",
        RESUME_IGNORES_GENERATION,
        true,
    ),
    (
        "registers",
        "resumeRerunRegisterIssuesNothing",
        "registerEnd",
        REGISTERS_ALWAYS,
        true,
    ),
    (
        "acquires",
        "resumeAcquireRefusesBehindHolder",
        "acquireEnd",
        RESUME_ACQUIRES,
        true,
    ),
];

/// If `runs` lacks a control's run, the resulting `Refusal` names the control.
pub(super) fn resume_cases(
    runs: &[ResumeRun],
    controls: &[ResumeControl],
) -> Result<Vec<Case>, Refusal> {
    let restart = |name: String, invariant: &str| {
        scheduled(
            declared(name, invariant, Vec::new(), String::new()),
            Some(RESTART_STEP),
        )
    };
    let mut cases = Vec::new();
    for witness in RESUME_WITNESSES {
        let reach = forms::reach("tenure", witness)?.fields().clone();
        cases.push(Case::try_from(scheduled(reach, Some(RESTART_STEP)))?);
    }
    let mut plant = restart(
        "tenure-mutant-resume-ignores-page-fence".into(),
        "NoPredecessorEffectAfterFB",
    );
    plant.mutations = vec![edit(RESUME_IGNORES_PAGE_FENCE)];
    plant.expected = Expected::Violation;
    cases.push(Case::try_from(plant)?);
    for (name, recipe, end, beside) in runs {
        let safety = format!(
            "  val runSafety = safety{beside} and (turn == {} implies ({end}))\n",
            recipe.len()
        );
        let f = declared(
            format!("tenure-run-{name}"),
            "runSafety",
            Vec::new(),
            safety,
        );
        cases.push(Case::try_from(directed(f, recipe))?);
    }
    for &(suffix, run, invariant, replacement, ends) in controls {
        let case = format!("{run}-{suffix}");
        let name = format!("tenure-run-{case}");
        let (_, recipe, end, _) = found(runs, |row| row.0, &name, "resume runs", run)?;
        let extra = if ends {
            format!(
                "  val {invariant} = turn == {} implies ({end})\n",
                recipe.len()
            )
        } else {
            String::new()
        };
        cases.push(control(
            &case,
            invariant,
            recipe,
            vec![edit(replacement)],
            extra,
        )?);
    }
    Ok(cases)
}
