//! Tenure runs use named recipes, ends, and model-text replacements.
//!
//! A recipe is the list of model actions a run's scheduler steps in order, one state per action after the run's
//! initial state: `reclaimInit` for the runs [`RECLAIM_ROOTED_RUNS`] lists, and `init` for every other run. An
//! end is a model predicate the run's last state must satisfy. A [`Replacement`] edits the model text before a check.

use std::sync::LazyLock;

use super::head::{
    CONFIRMED, OWNER_ALONE, Replacement, arm, fence, fresh_foreign_attach, mid_tenure,
};

pub const RESTART_FB: &str = "fb.keys().contains(2)";

#[rustfmt::skip]
pub static DEVICE_FAIL_RERUN: LazyLock<Vec<String>> = LazyLock::new(|| [
    "start(\"h1\")", "decideAny", "reply(1)", "freshReport(1)", "midTenure(1, \"abort\", true)",
    "restartRecords(\"h1\")", "restartDeviceFail(2)", "land", "restartRecords(\"h1\")", "restartReady(3)",
    "restartReport1(3)", "restartBump(3)", "decideAny", "reply(3)", "restartPreempt(3, false)", "restartReport2(3)",
].map(String::from).into());

pub const RETIRED_V2: &str = "retired.contains(\"v2\")";

#[rustfmt::skip]
pub static FRESH_H1: LazyLock<Vec<String>> = LazyLock::new(|| [
    "start(\"h1\")", "decideAny", "reply(1)", "freshReport(1)",
].map(String::from).into());

#[rustfmt::skip]
pub static CHAIN: LazyLock<Vec<String>> = LazyLock::new(|| [
    "nameStandby(\"h3\")", "fenceEnd(\"h2\")", "fenceMark(\"h2\")", "takeoverStart(\"h3\")", "decideAny", "reply(3)", "takeoverReport1(3)",
].map(String::from).into());

/// `h2`'s takeover behind the fence of `h1` and `h3` stops after its CAS, and a fourth host attaches, is named and
/// takes over behind the fence of `h2` through its Report #1.
#[rustfmt::skip]
pub static INTERRUPTED: LazyLock<Vec<String>> = LazyLock::new(|| [
    FRESH_H1.as_slice(),
    &fence(&["h1", "h3"]),
    &[
        "takeoverStart(\"h2\")", "decideAny", "reply(2)", "takeoverCrash(2)", "recordAttach(\"h4\")",
        "attachRequest(4, true)", "enroll(4)", "nameStandby(\"h4\")",
    ].map(String::from),
    &fence(&["h2"]),
    &["takeoverStart(\"h4\")", "decideAny", "reply(3)", "takeoverReport1(3)"].map(String::from),
].concat());

/// The interrupted takeover behind the owner's fence alone, with `h3` as the next standby: each case over it
/// carries [`OWNER_ALONE`].
#[rustfmt::skip]
pub static INTERRUPTED_ALONE: LazyLock<Vec<String>> = LazyLock::new(|| [
    FRESH_H1.as_slice(),
    &["fenceEnd(\"h1\")", "fenceMark(\"h1\")", "takeoverStart(\"h2\")", "decideAny", "reply(2)", "takeoverCrash(2)"].map(String::from),
    &CHAIN,
].concat());

#[rustfmt::skip]
pub static THREE_HOP: LazyLock<Vec<String>> = LazyLock::new(|| [
    &INTERRUPTED_ALONE[..INTERRUPTED_ALONE.len() - 1],
    &[
        "takeoverCrash(3)", "recordAttach(\"h4\")", "attachRequest(4, true)", "enroll(4)", "nameStandby(\"h4\")",
        "fenceEnd(\"h3\")", "fenceMark(\"h3\")", "takeoverStart(\"h4\")", "decideAny", "reply(4)", "takeoverReport1(4)",
    ].map(String::from),
].concat());

#[rustfmt::skip]
pub static PAUSED_SUCCESSOR: LazyLock<Vec<String>> = LazyLock::new(|| [
    FRESH_H1.as_slice(),
    &["fenceEnd(\"h1\")", "fenceMark(\"h1\")", "takeoverStart(\"h2\")", "decideAny", "reply(2)"].map(String::from),
    &CHAIN,
    &["takeoverPreempt(3)", "restartReport2(3)", "takeoverReport1(2)"].map(String::from),
].concat());

#[rustfmt::skip]
pub static REVISIT: LazyLock<Vec<String>> = LazyLock::new(|| [
    FRESH_H1.as_slice(),
    &[
        "planDrain(1)", "transferStart(1)", "decideAny", "transferReply(1)", "nameStandby(\"h3\")", "fenceEnd(\"h2\")",
        "fenceMark(\"h2\")", "takeoverStart(\"h3\")", "decideAny", "reply(2)", "recordAttach(\"h4\")", "attachRequest(4, true)",
        "enroll(4)", "nameStandby(\"h4\")", "fenceEnd(\"h3\")", "fenceMark(\"h3\")", "takeoverStart(\"h4\")", "decideAny", "reply(3)",
        "takeoverReport1(3)", "takeoverPreempt(3)", "restartReport2(3)", "takeoverReport1(2)", "nameStandby(\"h1\")",
        "fenceEnd(\"h4\")", "fenceMark(\"h4\")", "takeoverStart(\"h1\")", "decideAny", "takeoverPreempt(2)",
    ].map(String::from),
].concat());

#[rustfmt::skip]
pub static REUSED_KEY: LazyLock<Vec<String>> = LazyLock::new(|| [
    "planDrain(1)", "transferStart(1)", "decideAny", "transferReply(1)", "nameStandby(\"h3\")", "fenceEnd(\"h2\")",
    "fenceMark(\"h2\")", "takeoverStart(\"h3\")", "decideAny", "reply(2)", "takeoverReport1(2)", "nameStandby(\"h1\")",
    "fenceEnd(\"h3\")", "fenceMark(\"h3\")", "takeoverStart(\"h1\")", "decideAny", "reply(3)", "takeoverReport1(3)",
    "restartRecords(\"h1\")", "restartReady(4)", "restartReport1(4)", "restartBump(4)", "decideAny", "reply(4)",
    "restartPreempt(4, false)", "restartReport2(4)", "takeoverPreempt(2)", "restartReport2(2)",
    "statusDeposition(false)", "reportPoll",
].map(String::from).into());

/// Recipes for these runs start at `reclaimInit`.
pub const RECLAIM_ROOTED_RUNS: [&str; 2] =
    ["reusedAttachmentKey", "reusedAttachmentKeyRestartReachesFb"];

pub const EMAX_FOUR: Replacement = ("pure val EMAX = 3", "pure val EMAX = 4");
pub const EMAX_FIVE: Replacement = ("pure val EMAX = 3", "pure val EMAX = 5");
pub const HOSTS_FOUR: Replacement = (
    "pure val HOSTS = Set(\"h1\", \"h2\", \"h3\")",
    "pure val HOSTS = Set(\"h1\", \"h2\", \"h3\", \"h4\")",
);

/// Each row is a run's name and the model edits applied in order before its check.
#[rustfmt::skip]
pub const RUN_MUTATIONS: [(&str, &[Replacement]); 12] = [
    ("reusedAttachmentKey", &[EMAX_FIVE, OWNER_ALONE]),
    ("threeHopFreshHostRecovers", &[EMAX_FOUR, HOSTS_FOUR, OWNER_ALONE]),
    ("recordedRefusalRerun", &[EMAX_FOUR]),
    ("armRerunReachesFb", &[EMAX_FOUR]),
    ("armRereadRefusesMovedRecord", &[EMAX_FOUR, OWNER_ALONE]),
    ("armRegisterFailRerunReachesFb", &[EMAX_FOUR]),
    ("reusedAttachmentKeyRestartReachesFb", &[
        ("pure val EMAX = 3", "pure val EMAX = 6"),
        ("pure val REQUESTS = 4", "pure val REQUESTS = 5"),
        OWNER_ALONE,
    ]),
    ("armPausedAcrossTakeoverRefusesWrongHolder", &[
        ("pure val EMAX = 3", "pure val EMAX = 5"),
        ("pure val REQUESTS = 4", "pure val REQUESTS = 5"),
        OWNER_ALONE,
    ]),
    ("armPausedPreemptRefusesAtReport2", &[
        ("pure val EMAX = 3", "pure val EMAX = 5"),
        ("pure val REQUESTS = 4", "pure val REQUESTS = 5"),
        OWNER_ALONE,
    ]),
    ("interruptedTakeoverFreshHostRecovers", &[HOSTS_FOUR]),
    ("pausedSuccessorRefusesLaterHolder", &[OWNER_ALONE]),
    ("staleStandbyDesignation", &[HOSTS_FOUR]),
];

/// Each row is a control's name, its model edit, and the length in states of the trace that violates it.
#[rustfmt::skip]
pub static REUSED_KEY_CONTROLS: LazyLock<[(&str, Replacement, usize); 2]> = LazyLock::new(|| [
    ("reusedAttachmentKey-poll-retires",
     ("retired' = if (keeps) retired else retired.union(Set(rec.active)),",
      "retired' = if (own and keeps) retired else retired.union(Set(rec.active)),"),
     REUSED_KEY.len() + 1),
    ("reusedAttachmentKey-status-retires", ("val statusRetires = false", "val statusRetires = true"), REUSED_KEY.len()),
]);

/// `h2`'s takeover behind the fence of `set` commits with its reply lost, and `h2`'s restart takes its Report #1.
#[rustfmt::skip]
fn unknown_restart(set: &[&str]) -> Vec<String> {
    [
        FRESH_H1.as_slice(),
        &fence(set),
        &[
            "takeoverStart(\"h2\")", "decideAny", "timeout(2)", "restartRecords(\"h2\")", "restartReady(3)",
            "restartReport1(3)",
        ].map(String::from),
    ].concat()
}

pub static UNKNOWN_RESTART: LazyLock<Vec<String>> =
    LazyLock::new(|| unknown_restart(&["h1", "h3"]));
/// [`UNKNOWN_RESTART`] behind the owner's fence alone: `h3` stays attached for a later takeover, and each case
/// over it carries [`OWNER_ALONE`].
pub static UNKNOWN_RESTART_ALONE: LazyLock<Vec<String>> =
    LazyLock::new(|| unknown_restart(&["h1"]));

#[rustfmt::skip]
pub static CRASHED_RESTART: LazyLock<Vec<String>> = LazyLock::new(|| [
    FRESH_H1.as_slice(),
    &[
        "fenceEnd(\"h1\")", "fenceMark(\"h1\")", "fenceEnd(\"h3\")", "fenceMark(\"h3\")", "takeoverStart(\"h2\")", "decideAny", "reply(2)", "takeoverCrash(2)", "restartRecords(\"h2\")",
        "restartReady(3)", "restartReport1(3)",
    ].map(String::from),
].concat());

#[rustfmt::skip]
pub static REGISTERED_CRASH_RESTART: LazyLock<Vec<String>> = LazyLock::new(|| [
    FRESH_H1.as_slice(),
    &[
        "fenceEnd(\"h1\")", "fenceMark(\"h1\")", "fenceEnd(\"h3\")", "fenceMark(\"h3\")", "takeoverStart(\"h2\")", "decideAny", "reply(2)", "takeoverReport1(2)", "takeoverCrash(2)",
        "restartRecords(\"h2\")", "restartReady(3)", "restartReport1(3)",
    ].map(String::from),
].concat());

pub const REGISTER_ISSUES: &str = "val issues = not(q.registered)";
pub const REGISTERS_ALWAYS: Replacement = (REGISTER_ISSUES, "val issues = true");
pub const REGISTER_INVERTED: Replacement = (REGISTER_ISSUES, "val issues = q.registered");
pub const REGISTER_READS_TABLE: Replacement =
    (REGISTER_ISSUES, "val issues = not(rc.regs.contains(q.key))");
pub const LISTED_REGISTER_FAILS: Replacement = (
    "val commands = not(q.phase == \"bumped\" and q.registered)",
    "val commands = true",
);

#[rustfmt::skip]
pub static ARM_BUMP_UNKNOWN_RERUN: LazyLock<Vec<String>> = LazyLock::new(|| [
    UNKNOWN_RESTART.as_slice(),
    &[
        "restartBump(3)", "decideAny", "timeout(3)", "restartRecords(\"h2\")", "restartReady(4)",
        "restartReport1(4)",
    ].map(String::from),
].concat());

#[rustfmt::skip]
pub static ARM_MOVED: LazyLock<Vec<String>> = LazyLock::new(|| [
    UNKNOWN_RESTART_ALONE.as_slice(),
    &[
        "restartBump(3)", "decideAny", "reply(3)", "restartRegister(3)", "nameStandby(\"h3\")",
        "fenceEnd(\"h2\")", "fenceMark(\"h2\")", "takeoverStart(\"h3\")", "decideAny", "restartReread(3)",
    ].map(String::from),
].concat());

#[rustfmt::skip]
pub static ARM_PAUSED: LazyLock<Vec<String>> = LazyLock::new(|| [
    UNKNOWN_RESTART_ALONE.as_slice(),
    &[
        "restartBump(3)", "decideAny", "reply(3)", "restartRegister(3)", "restartReread(3)", "nameStandby(\"h3\")",
        "fenceEnd(\"h2\")", "fenceMark(\"h2\")", "takeoverStart(\"h3\")", "decideAny", "reply(4)", "takeoverReport1(4)", "restartLineagePreempt(3)",
        "takeoverPreempt(4)", "restartReport2(3)",
    ].map(String::from),
].concat());

#[rustfmt::skip]
pub static UNRECORDED_ARM: LazyLock<Vec<String>> = LazyLock::new(|| [
    FRESH_H1.as_slice(),
    &[
        "statusDeposition(true)", "fenceEnd(\"h1\")", "fenceMark(\"h1\")", "fenceEnd(\"h3\")", "fenceMark(\"h3\")", "takeoverStart(\"h2\")", "decideAny", "timeout(2)", "restartRecords(\"h2\")",
        "restartReady(3)", "restartReport1(3)", "restartBump(3)", "decideAny", "reply(3)", "restartRegister(3)",
        "restartReread(3)", "restartLineagePreempt(3)",
    ].map(String::from),
].concat());

pub static ARM_ROOT: &LazyLock<Vec<String>> = &UNKNOWN_RESTART_ALONE;
pub const ARM_TURNS: usize = 12;
pub const ARM_CONSTANTS: [Replacement; 3] = [
    ("pure val EMAX = 3", "pure val EMAX = 5"),
    ("pure val REQUESTS = 4", "pure val REQUESTS = 5"),
    OWNER_ALONE,
];
pub const ARM_WITNESSES: [&str; 4] = [
    "witnessArmFb",
    "witnessArmRereadRefused",
    "witnessArmReport2Refused",
    "witnessRerunAfterRecordedRefusal",
];
pub const SKIPS_REREAD: Replacement = ("val passes = named", "val passes = true");

pub static ARM_REPORT2_SKIPS_TENURE: LazyLock<Replacement> = LazyLock::new(|| {
    let skips = CONFIRMED
        .replace("(not(q.takeover) and q.prkey == \"\")", "not(q.takeover)")
        .replace("\n      and liveKey(q.key)", "");
    (CONFIRMED, skips.leak())
});
pub const REPORT2_SKIPS_HOLDER: Replacement = (
    "val confirmed = holding and holder == q.key",
    "val confirmed = holding",
);
pub const REPORT2_UNRECORDED: Replacement = (
    "report2s: if (arm) rc.report2s.union(Set((p, if (holding) holder else \"\", shows))) else rc.report2s },",
    "report2s: rc.report2s },",
);

#[rustfmt::skip]
pub static PAUSED_ACROSS_TAKEOVER: LazyLock<Vec<String>> = LazyLock::new(|| [
    UNKNOWN_RESTART_ALONE.as_slice(),
    &[
        "restartBump(3)", "decideAny", "reply(3)", "restartRegister(3)", "restartReread(3)", "nameStandby(\"h3\")",
        "fenceEnd(\"h2\")", "fenceMark(\"h2\")", "takeoverStart(\"h3\")", "decideAny", "timeout(4)", "restartRecords(\"h3\")", "restartReady(5)",
        "restartReport1(5)", "restartBump(5)", "decideAny", "reply(5)", "restartRegister(5)", "restartReread(5)",
        "restartLineagePreempt(3)", "restartLineagePreempt(5)",
    ].map(String::from),
].concat());

/// Each row is a mutant's name, the property its check must violate, and its model edit.
pub static ARM_ROOT_MUTANTS: LazyLock<[(&str, &str, Replacement); 2]> = LazyLock::new(|| {
    [
        ("skips-reread", "NoPreemptOfForeignKey", SKIPS_REREAD),
        (
            "report2-skips-tenure-check",
            "ArmFbConfirmed",
            *ARM_REPORT2_SKIPS_TENURE,
        ),
    ]
});
pub const RESTART_WON: &str = concat!(
    "not(fb.keys().contains(2)) and procs.get(2).phase == \"refused\" ",
    "and not(fb.keys().contains(3)) and procs.get(3).phase == \"refused\" and rc.attaches.get(1).state == \"ended\" ",
    "and rec.g == 1 and rec.active == \"v1\" and rec.owner == \"h1\" and rec.e == 2 and not(retired.contains(\"v1\"))",
);
pub const RACE_LOST: &str = concat!(
    "fb.keys().contains(3) and not(fb.keys().contains(2)) and procs.get(2).phase == \"refused\" ",
    "and rec.g == 1 and rec.active == \"v1\" and rec.owner == \"h2\" and rec.e == 2",
);

/// Each row is a run's name, its recipe, and the end its last state must satisfy.
#[rustfmt::skip]
pub static RUNS: LazyLock<[(&str, Vec<String>, &str); 38]> = LazyLock::new(|| [
    ("midTenureReset", mid_tenure("reset", false), RESTART_FB),
    ("midTenureAbort", mid_tenure("abort", false), RESTART_FB),
    ("midTenureQueueDelete", mid_tenure("queueDelete", false), RESTART_FB),
    ("midTenureResetUnregisters", mid_tenure("reset", true), concat!(
        "procs.get(2).phase == \"refused\" and not(fb.keys().contains(2)) and not(holding) ",
        "and holder == \"\" and rc.regs == Set() and preempts == Set((\"h1\", \"h1\", true)) ",
        "and queued == 0 and landed.size() == 2",
    )),
    ("freshForeignAttach", fresh_foreign_attach(false), RETIRED_V2),
    ("freshForeignAttachStale", fresh_foreign_attach(true), RETIRED_V2),
    ("SparePoll", [
        "foreignAttach(\"v2\", false)", "foreignWrite(\"v2\")", "sparePoll", "spare(\"v3\", \"h2\")", "requestFlip",
        "decideAny", "start(\"h2\")", "decideAny", "reply(2)",
    ].map(String::from).into(), RETIRED_V2),
    ("interruptedTakeoverFreshHostRecovers", [
        INTERRUPTED.as_slice(),
        &["takeoverPreempt(3)", "restartReport2(3)"].map(String::from),
    ].concat(), concat!(
        "fb.keys().contains(3) and holder == \"k4\" and preempts == Set((\"h4\", \"h1\", true)) ",
        "and rec.owner == \"h4\" and rec.standby == \"\" and rec.g == 1 ",
        "and rec.active == \"v1\" and not(retired.contains(\"v1\"))",
    )),
    ("threeHopFreshHostRecovers", [
        THREE_HOP.as_slice(),
        &["takeoverPreempt(4)", "restartReport2(4)"].map(String::from),
    ].concat(), concat!(
        "fb.keys().contains(4) and holder == \"k4\" and preempts == Set((\"h4\", \"h1\", true)) ",
        "and rec.owner == \"h4\" and rec.e == 4 and rec.active == \"v1\" ",
        "and not(retired.contains(\"v1\")) and witnessSupersededPreempt",
    )),
    ("pausedSuccessorRefusesLaterHolder", PAUSED_SUCCESSOR.clone(), concat!(
        "procs.get(2).phase == \"refused\" and holder == \"h3\" ",
        "and preempts == Set((\"h3\", \"h1\", true)) and fb.keys().contains(3)",
    )),
    ("staleStandbyDesignation", [
        FRESH_H1.as_slice(),
        &fence(&["h1", "h3"]),
        &[
            "takeoverStart(\"h2\")", "recordAttach(\"h4\")", "attachRequest(4, true)", "enroll(4)",
            "nameStandby(\"h4\")", "decideAny", "reply(2)",
        ].map(String::from),
    ].concat(), concat!(
        "procs.get(2).phase == \"refused\" and not(deviceActs.contains(2)) and rec.owner == \"h1\" ",
        "and rec.standby == \"h4\"",
    )),
    ("twoAttachedOneNamed", [
        FRESH_H1.as_slice(),
        &[
            "takeoverStart(\"h3\")", "fenceEnd(\"h1\")", "fenceMark(\"h1\")", "fenceEnd(\"h3\")", "fenceMark(\"h3\")", "takeoverStart(\"h2\")", "decideAny", "reply(3)", "takeoverReport1(3)",
            "takeoverPreempt(3)", "restartReport2(3)",
        ].map(String::from),
    ].concat(), concat!(
        "procs.get(2).phase == \"refused\" and not(deviceActs.contains(2)) and fb.keys().contains(3) ",
        "and rec.owner == \"h2\" and rec.standby == \"\"",
    )),
    ("takeoverUnknownThenRestart", UNKNOWN_RESTART.clone(), concat!(
        "decided.get(2) and procs.get(2).phase == \"refused\" and not(deviceActs.contains(2)) ",
        "and procs.get(3).phase == \"reportedHolder\" and procs.get(3).prkey == \"h1\" ",
        "and not(retired.contains(\"v1\"))",
    )),
    ("takeoverUnknownRestartReachesFb", [
        UNKNOWN_RESTART.as_slice(),
        &arm(3),
    ].concat(), concat!(
        "fb.keys().contains(3) and holder == \"h2\" and preempts == Set((\"h2\", \"h1\", true)) ",
        "and activations.contains((1, 2, 3)) and rec.owner == \"h2\" and rec.e == 3 ",
        "and rec.g == 1 and rec.active == \"v1\" and not(retired.contains(\"v1\"))",
    )),
    ("recordedRefusalRerun", ARM_BUMP_UNKNOWN_RERUN.clone(), concat!(
        "procs.get(3).phase == \"refused\" and not(fencing.contains(3)) ",
        "and procs.get(4).phase == \"reportedHolder\" and deviceActs.contains(4) ",
        "and preempts == Set() and not(retired.contains(\"v1\"))",
    )),
    ("armRerunReachesFb", [
        ARM_BUMP_UNKNOWN_RERUN.as_slice(),
        &arm(4),
    ].concat(), concat!(
        "fb.keys().contains(4) and not(fb.keys().contains(3)) and activations.contains((1, 3, 4)) ",
        "and not(activations.exists(a => a._3 == 3)) and holder == \"h2\" and rec.e == 4 ",
        "and not(retired.contains(\"v1\"))",
    )),
    ("armRereadRefusesMovedRecord", ARM_MOVED.clone(), concat!(
        "procs.get(3).phase == \"refused\" and not(preempts.exists(x => x._1 == \"h2\")) ",
        "and holder == \"h1\" and rec.owner == \"h3\" and not(retired.contains(\"v1\"))",
    )),
    ("armRegisterFailRerunReachesFb", [
        UNKNOWN_RESTART.as_slice(),
        &[
            "restartBump(3)", "decideAny", "reply(3)", "restartDeviceFail(3)", "restartRecords(\"h2\")",
            "restartReady(4)", "restartReport1(4)",
        ].map(String::from),
        &arm(4),
    ].concat(), concat!(
        "procs.get(3).phase == \"refusedDevice\" and fencing.contains(3) ",
        "and fb.keys().contains(4) and activations.contains((1, 3, 4)) and holder == \"h2\" ",
        "and not(retired.contains(\"v1\"))",
    )),
    ("armPausedPreemptRefusesAtReport2", [
        ARM_PAUSED.as_slice(),
        &["restartReport2(4)", "restartRecords(\"h3\")", "restartReady(5)", "restartReport1(5)"].map(String::from),
        &arm(5),
    ].concat(), concat!(
        "procs.get(3).phase == \"refused\" and not(fb.keys().contains(3)) ",
        "and preempts.contains((\"h2\", \"h1\", true)) and fb.keys().contains(5) ",
        "and holder == \"h3\" and rec.owner == \"h3\" and rec.e == 5 ",
        "and not(retired.contains(\"v1\"))",
    )),
    ("armPausedAcrossTakeoverRefusesWrongHolder", [
        PAUSED_ACROSS_TAKEOVER.as_slice(),
        &["restartReport2(5)"].map(String::from),
    ].concat(), concat!(
        "procs.get(5).phase == \"refused\" and not(fb.keys().contains(5)) ",
        "and holder == \"h2\" and rc.report2s == Set((5, \"h2\", true)) ",
        "and preempts == Set((\"h2\", \"h1\", true), (\"h3\", \"h1\", true)) ",
        "and rec.owner == \"h3\" and rec.e == 5 and not(retired.contains(\"v1\"))",
    )),
    ("reusedAttachmentKey", REUSED_KEY.clone(), concat!(
        "rec.owner == \"h1\" and holder == \"h3\" and procs.get(2).phase == \"refused\" and not(fb.keys().contains(2)) ",
        "and ev.act == \"reportHold\" and not(retired.contains(\"v1\")) and procs.get(4).phase == \"withdrawn\" ",
        "and handoffs.size() == 1 and deposed(\"h3\") and attachKey(\"h1\") == \"h1\"",
    )),
    ("takeoverPredecessorLanding", [
        FRESH_H1.as_slice(),
        &[
            "midTenure(1, \"abort\", true)", "fenceEnd(\"h1\")", "fenceMark(\"h1\")", "fenceEnd(\"h3\")", "fenceMark(\"h3\")", "takeoverStart(\"h2\")", "decideAny", "reply(2)", "takeoverReport1(2)",
            "takeoverPreempt(2)", "restartReport2(2)", "land",
        ].map(String::from),
    ].concat(), concat!(
        "procs.get(1).phase == \"ended\" and procs.get(2).phase == \"active\" ",
        "and fb.keys().contains(2) and landed == Set(turn) and turn > fb.get(2) ",
        "and rec.owner == \"h2\"",
    )),
    ("takeoverSuccessorLanding", [
        "start(\"h1\")", "decideAny", "reply(1)", "freshReport(1)", "fenceEnd(\"h1\")", "fenceMark(\"h1\")", "fenceEnd(\"h3\")", "fenceMark(\"h3\")", "takeoverStart(\"h2\")", "decideAny",
        "reply(2)", "takeoverReport1(2)", "takeoverPreempt(2)", "restartReport2(2)",
        "midTenure(2, \"abort\", true)", "land",
    ].map(String::from).into(), concat!(
        "fb.keys().contains(1) and fb.keys().contains(2) and procs.get(2).phase == \"ended\" ",
        "and landed.size() == 1 and rec.owner == \"h2\"",
    )),
    ("unheldTakeoverRestartHolds", [
        "start(\"h1\")", "decideAny", "reply(1)", "fenceEnd(\"h1\")", "fenceMark(\"h1\")", "fenceEnd(\"h3\")", "fenceMark(\"h3\")", "takeoverStart(\"h2\")", "decideAny", "reply(2)",
        "takeoverReport1(2)", "restartRecords(\"h2\")", "restartReady(3)", "restartReport1(3)",
    ].map(String::from).into(), concat!(
        "procs.get(2).phase == \"refused\" and procs.get(3).phase == \"refusedUnheld\" ",
        "and preempts == Set() and rec.owner == \"h2\" and not(holding) ",
        "and not(retired.contains(\"v1\"))",
    )),
    ("takeoverThenOwnRestart", CRASHED_RESTART.clone(),
     "procs.get(3).phase == \"reportedHolder\" and not(retired.contains(\"v1\"))"),
    ("takeoverCrashRestartReachesFb", [
        CRASHED_RESTART.as_slice(),
        &arm(3),
    ].concat(), concat!(
        "fb.keys().contains(3) and holder == \"h2\" and preempts == Set((\"h2\", \"h1\", true)) ",
        "and rec.owner == \"h2\" and rec.e == 3 and not(retired.contains(\"v1\"))",
    )),
    ("takeoverRegisteredCrashRestartReachesFb", [
        REGISTERED_CRASH_RESTART.as_slice(),
        &arm(3),
    ].concat(), concat!(
        "fb.keys().contains(3) and procs.get(3).registered and holder == \"h2\" ",
        "and preempts == Set((\"h2\", \"h1\", true)) and rec.owner == \"h2\" ",
        "and rec.e == 3 and not(retired.contains(\"v1\"))",
    )),
    ("armRegistersOverUnlistedKey", [
        UNKNOWN_RESTART.as_slice(),
        &["restartBump(3)", "decideAny", "reply(3)", "restartRegister(3)"].map(String::from),
    ].concat(), concat!(
        "procs.get(3).phase == \"registered\" and not(procs.get(3).registered) ",
        "and fencing.contains(3) and rc.regs == Set(\"h1\", \"h2\")",
    )),
    ("armIssuesNoRegisterOverListedKey", [
        REGISTERED_CRASH_RESTART.as_slice(),
        &[
            "restartBump(3)", "decideAny", "reply(3)", "any { restartDeviceFail(3), restartRegister(3) }",
        ].map(String::from),
    ].concat(), concat!(
        "ev.act == \"restartRegister\" and procs.get(3).phase == \"registered\" ",
        "and procs.get(3).registered and not(fencing.contains(3)) ",
        "and rc.regs == Set(\"h1\", \"h2\")",
    )),
    ("reusedAttachmentKeyRestartReachesFb", [
        REUSED_KEY.as_slice(),
        &["restartRecords(\"h1\")", "restartReady(5)", "restartReport1(5)"].map(String::from),
        &arm(5),
    ].concat(), concat!(
        "fb.keys().contains(5) and holder == \"h1\" and rec.owner == \"h1\" and rec.e == 6 ",
        "and preempts.contains((\"h1\", \"h3\", true)) and procs.get(4).phase == \"withdrawn\" ",
        "and not(retired.contains(\"v1\"))",
    )),
    ("unknownTakeoverRestartDeviceFailHolds", [
        FRESH_H1.as_slice(),
        &[
            "fenceEnd(\"h1\")", "fenceMark(\"h1\")", "fenceEnd(\"h3\")", "fenceMark(\"h3\")", "takeoverStart(\"h2\")", "decideAny", "timeout(2)", "restartRecords(\"h2\")", "restartDeviceFail(3)",
        ].map(String::from),
    ].concat(), concat!(
        "decided.get(2) and procs.get(3).phase == \"refusedDevice\" ",
        "and deviceActs.contains(3) and holder == \"h1\" ",
        "and not(retired.contains(\"v1\"))",
    )),
    ("interruptedTakeoverReport1FailHolds", [
        FRESH_H1.as_slice(),
        &[
            "fenceEnd(\"h1\")", "fenceMark(\"h1\")", "fenceEnd(\"h3\")", "fenceMark(\"h3\")", "takeoverStart(\"h2\")", "decideAny", "reply(2)", "takeoverCrash(2)", "restartRecords(\"h2\")",
            "restartReady(3)", "restartDeviceFail(3)",
        ].map(String::from),
    ].concat(), concat!(
        "procs.get(3).phase == \"refusedDevice\" and preempts == Set() ",
        "and rec.owner == \"h2\" and not(retired.contains(\"v1\"))",
    )),
    ("unheldThenDeviceFailHolds", [
        "start(\"h1\")", "decideAny", "reply(1)", "fenceEnd(\"h1\")", "fenceMark(\"h1\")", "fenceEnd(\"h3\")", "fenceMark(\"h3\")", "takeoverStart(\"h2\")", "decideAny", "reply(2)",
        "takeoverReport1(2)", "restartRecords(\"h2\")", "restartReady(3)", "restartReport1(3)",
        "restartRecords(\"h2\")", "restartDeviceFail(4)",
    ].map(String::from).into(), concat!(
        "procs.get(3).phase == \"refusedUnheld\" and procs.get(4).phase == \"refusedDevice\" ",
        "and preempts == Set() and not(retired.contains(\"v1\"))",
    )),
    ("deviceFailThenRerunReachesFb", DEVICE_FAIL_RERUN.clone(), concat!(
        "procs.get(2).phase == \"refusedDevice\" and fb.keys().contains(3) ",
        "and activations.contains((1, 1, 3)) and rec.e == 2 and not(retired.contains(\"v1\"))",
    )),
    ("postBumpFailThenRerunReachesFb", [
        "start(\"h1\")", "decideAny", "reply(1)", "freshReport(1)", "midTenure(1, \"abort\", true)",
        "restartRecords(\"h1\")", "land", "restartReady(2)", "restartReport1(2)", "restartBump(2)", "decideAny",
        "reply(2)", "restartDeviceFail(2)", "restartRecords(\"h1\")", "restartReady(3)", "restartReport1(3)",
        "restartBump(3)", "decideAny", "reply(3)", "restartPreempt(3, false)", "restartReport2(3)",
    ].map(String::from).into(), concat!(
        "procs.get(2).phase == \"refusedDevice\" and not(fb.keys().contains(2)) ",
        "and fb.keys().contains(3) and activations.contains((1, 1, 2)) ",
        "and activations.contains((1, 2, 3)) and rec.e == 3 and not(retired.contains(\"v1\"))",
    )),
    ("deviceRefusalThenTakeover", [
        FRESH_H1.as_slice(),
        &[
            "midTenure(1, \"abort\", true)", "restartRecords(\"h1\")", "restartDeviceFail(2)",
            "fenceEnd(\"h1\")", "fenceMark(\"h1\")", "fenceEnd(\"h3\")", "fenceMark(\"h3\")", "takeoverStart(\"h2\")", "decideAny", "reply(3)", "takeoverReport1(3)", "takeoverPreempt(3)",
            "restartReport2(3)",
        ].map(String::from),
    ].concat(), concat!(
        "procs.get(2).phase == \"refusedDevice\" and fb.keys().contains(3) ",
        "and rec.owner == \"h2\" and rec.g == 1 and rec.active == \"v1\" ",
        "and not(retired.contains(\"v1\"))",
    )),
    ("restartTakeoverRace", [
        "start(\"h1\")", "decideAny", "reply(1)", "freshReport(1)", "midTenure(1, \"abort\", true)",
        "restartRecords(\"h1\")", "land", "restartReady(2)", "restartReport1(2)", "fenceEnd(\"h1\")", "fenceMark(\"h1\")", "fenceEnd(\"h3\")", "fenceMark(\"h3\")", "takeoverStart(\"h2\")",
        "restartBump(2)", "decideOf(3)", "decideOf(2)", "reply(2)", "reply(3)", "takeoverReport1(3)",
        "takeoverPreempt(3)", "restartReport2(3)",
    ].map(String::from).into(), RACE_LOST),
    ("takeoverLosesToRestart", [
        "start(\"h1\")", "decideAny", "reply(1)", "freshReport(1)", "midTenure(1, \"abort\", true)",
        "restartRecords(\"h1\")", "land", "restartReady(2)", "restartReport1(2)", "fenceEnd(\"h1\")", "fenceMark(\"h1\")", "fenceEnd(\"h3\")", "fenceMark(\"h3\")", "takeoverStart(\"h2\")",
        "restartBump(2)", "decideOf(2)", "decideOf(3)", "reply(2)", "reply(3)", "restartPreempt(2, false)",
        "restartReport2(2)",
    ].map(String::from).into(), RESTART_WON),
]);
