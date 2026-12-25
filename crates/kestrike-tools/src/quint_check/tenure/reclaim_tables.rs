//! Each table builds its recipes and model edits on first access.

use std::sync::LazyLock;

use super::head::{ARMED, CONFIRMED, FENCE_GUARD, NAMED, TENURE_CHECK, arm, fence};
use super::reclaim::*;
use super::runs::{EMAX_FIVE, EMAX_FOUR, HOSTS_FOUR};

/// A run's name, its recipe, the end its last state must satisfy, and its model edits in order.
pub type ReclaimRun = (
    &'static str,
    Vec<String>,
    &'static str,
    Vec<(String, String)>,
);
/// A mutant's name, the invariant its check must violate, its recipe, and its model edits in order.
pub type ReclaimMutant = (
    &'static str,
    &'static str,
    Vec<String>,
    Vec<(String, String)>,
);

#[rustfmt::skip]
pub static RECLAIM_RUNS: LazyLock<[ReclaimRun; 57]> = LazyLock::new(|| [
    ("fourthAttachTakesOver", [
        r_fenced_takeover(&["h1", "h3"], "h2", 2).as_slice(), &r_attach("h4", 4), &["nameStandby(\"h4\")"].map(String::from),
        &r_fenced_takeover(&["h2"], "h4", 3),
    ].concat(), concat!(
        "witnessFourthAttach and HistoryBound and rec.owner == \"h4\" and holder == \"k4\" ",
        "and preempts.contains((\"h4\", \"h2\", true)) and not(retired.contains(\"v1\"))",
    ), FOUR.clone()),
    ("endedPredecessorFreshHostRecovers", [
        r_fenced_cas(&["h1"], "h2", 2).as_slice(), &["takeoverCrash(2)", "nameStandby(\"h3\")"].map(String::from),
        &r_fenced_takeover(&["h2"], "h3", 3),
    ].concat(), concat!(
        "fb.keys().contains(3) and holder == \"h3\" and preempts == Set((\"h3\", \"h1\", true)) ",
        "and rc.attaches.get(1).state == \"ended\" and not(retired.contains(\"v1\"))",
    ), owner_alone()),
    ("lateRegisterAfterDrop", [
        LATE_REGISTER.as_slice(),
        &["endedPreempt(\"h2\")", "endedPreemptLands(true)", "reportPoll"].map(String::from),
    ].concat(), concat!(
        "rc.regs == Set(\"h3\") and preempts.contains((\"h3\", \"h2\", true)) and not(rc.attaches.get(2).pair) ",
        "and procs.get(2).phase == \"refused\" and ev.act == \"reportPoll\" and not(retired.contains(\"v1\"))",
    ), [stale_register(), owner_alone()].concat()),
    ("failedAttachLandsLate", FAILED_LATE.clone(), concat!(
        "ev.act == \"enrollRefused\" and listed.get(\"v1\").contains(\"h4\") and not(rc.attaches.get(4).pair) ",
        "and kept.size() == 1 and not(retired.contains(\"v1\"))",
    ), FOUR.clone()),
    ("pausedOwnerEndedPreemptAfterReattach", [
        REATTACHED.as_slice(), &["endedPreemptLands(true)"].map(String::from),
    ].concat(), concat!(
        "holder == \"k4\" and rc.regs.contains(\"k4\") and fb.keys().contains(4) ",
        "and rc.spared == Set((\"h2\", false, false)) and rec.owner == \"h2\"",
    ), [vec![(EMAX_FOUR.0.into(), EMAX_FOUR.1.into())], owner_alone()].concat()),
    ("designationRacesEnd", [
        RACED.as_slice(), &["takeoverStart(\"h3\")", "nameStandby(\"h2\")"].map(String::from), &fence(&["h1"]),
        &["fenceMark(\"h3\")"].map(String::from), &r_takeover("h2", 3),
    ].concat(), concat!(
        "procs.get(2).phase == \"refused\" and not(deviceActs.contains(2)) and pending.forall(r => r.id != 2) ",
        "and fb.keys().contains(3) and rec.owner == \"h2\" and not(retired.contains(\"v1\"))",
    ), Vec::new()),
    ("designationRacesEndAfterCas", [
        ["endRead(3)", "nameStandby(\"h3\")"].map(String::from).as_slice(), &r_fenced_cas(&["h1"], "h3", 2),
        &["endWrite(3)", "takeoverReport1(2)", "nameStandby(\"h2\")", "fenceMark(\"h3\")"].map(String::from), &r_takeover("h2", 3),
    ].concat(), concat!(
        "procs.get(2).phase == \"refused\" and not(preempts.exists(x => x._1 == \"h3\")) ",
        "and fb.keys().contains(3) and rec.owner == \"h2\" and not(retired.contains(\"v1\"))",
    ), owner_alone()),
    ("endedPreemptIsNoTakeoverPreempt", [
        r_end(3).as_slice(), &["endedPreempt(\"h3\")"].map(String::from),
    ].concat(), concat!(
        "preempts == Set((\"h1\", \"h3\", true)) and lineage == Set() ",
        "and not(witnessSupersededPreempt)",
    ), Vec::new()),
    ("endedPreemptNoEffectKeepsPair", [
        REGISTERED_ENDED.as_slice(),
        &["reportPoll", "endedPreempt(\"h2\")", "endedPreemptLands(false)", "reportPoll"].map(String::from),
    ].concat(), concat!(
        "rc.regs.contains(\"h2\") and rc.attaches.get(2).pair and rc.detaches == Set() ",
        "and not(rc.absent.exists(x => x._1 == 2)) and ev.act == \"reportPoll\"",
    ), owner_alone()),
    ("standbyReplacedThreeTimes", REPLACED.clone(), concat!(
        "fb.keys().contains(2) and holder == \"k5\" and rec.owner == \"h2\" and rec.g == 1 ",
        "and HistoryBound and rc.attaches.get(2).state == \"gone\" and not(retired.contains(\"v1\"))",
    ), FOUR.clone()),
    ("ownerLostTwiceThenStandbyLost", chain(4), concat!(
        "fb.keys().contains(5) and preempts == Set((\"h5\", \"h1\", true)) and rec.g == 1 ",
        "and liveCount <= MAX_ATTACHED and not(retired.contains(\"v1\"))",
    ), chain_settings(4)),
    ("staleCasAfterReattach", STALE_CAS.clone(), concat!(
        "procs.get(2).phase == \"refused\" and not(fb.keys().contains(2)) and holder == \"h1\" ",
        "and rec.owner == \"h2\" and not(retired.contains(\"v1\"))",
    ), Vec::new()),
    ("staleCasThenFreshHostRecovers", STALE_CAS_RECOVERY.clone(), concat!(
        "fb.keys().contains(3) and preempts.contains((\"h3\", \"h1\", true)) and holder == \"h3\" ",
        "and not(retired.contains(\"v1\"))",
    ), owner_alone()),
    ("reattachedUnenrolledRefuses", REATTACHED_UNENROLLED.clone(), concat!(
        "procs.get(2).phase == \"refused\" and pending == Set() and not(deviceActs.contains(2)) ",
        "and rec.standby == \"h3\" and rec.owner == \"h1\"",
    ), Vec::new()),
    ("preemptAfterOwnKeyRemovedRefuses", UNREGISTERED_PREEMPT.clone(), UNREGISTERED_END, owner_alone()),
    ("missingOwnerPollWithdraws", MISSING_OWNER.clone(), concat!(
        "ev.act == \"pollWithdrawn\" and kept == Set() and not(retired.contains(\"v1\")) ",
        "and rec.owner == \"h2\" and rc.endedPolls == Set((\"h2\", 1, 2)) ",
        "and procs.get(2).phase == \"withdrawn\"",
    ), Vec::new()),
    ("pollSupersededAtLaterE", SUPERSEDED_POLL.clone(), concat!(
        "ev.act == \"pollSuperseded\" and kept == Set() and not(retired.contains(\"v1\")) ",
        "and rec.owner == \"h1\" and rec.e == 3 and rc.poller == \"\"",
    ), Vec::new()),
    ("endedHolderRestartHolds", [
        ENDED_PREDECESSOR.as_slice(),
        &["restartRecords(\"h2\")", "restartReady(3)", "restartReport1(3)"].map(String::from),
    ].concat(), concat!(
        "procs.get(3).phase == \"reportedHolder\" and procs.get(3).prkey == \"h1\" ",
        "and not(retired.contains(\"v1\"))",
    ), Vec::new()),
    ("endedHolderRestartReachesFb", [
        ENDED_PREDECESSOR.as_slice(),
        &["restartRecords(\"h2\")", "restartReady(3)", "restartReport1(3)"].map(String::from), &arm(3),
    ].concat(), concat!(
        "fb.keys().contains(3) and holder == \"h2\" and preempts == Set((\"h2\", \"h1\", true)) ",
        "and rc.attaches.get(1).state == \"ended\" and not(retired.contains(\"v1\"))",
    ), Vec::new()),
    ("endedHolderReportHolds", [
        DEPOSED_SERVING.as_slice(), &["reportPoll"].map(String::from),
    ].concat(), concat!(
        "ev.act == \"reportHold\" and holder == \"h3\" and rc.attaches.get(3).state == \"ended\" ",
        "and procs.get(4).phase == \"withdrawn\" and not(retired.contains(\"v1\"))",
    ), [vec![(EMAX_FIVE.0.into(), EMAX_FIVE.1.into())], owner_alone()].concat()),
    ("foreignAttachPollRetires", FOREIGN_POLL.clone(), concat!(
        "ev.act == \"pollRetired\" and rc.retiredOn == Set(UNRECORDED) and retired.contains(\"v1\") ",
        "and procs.get(1).phase == \"withdrawn\" and kept == Set()",
    ), Vec::new()),
    ("unrecordedHolderReportRetires", ["statusDeposition(true)", "reportPoll"].map(String::from).into(), concat!(
        "ev.act == \"reportRetired\" and rc.retiredOn == Set(UNRECORDED) ",
        "and retired.contains(\"v1\") and holder == UNRECORDED",
    ), Vec::new()),
    ("endLandsBeforeReport2Refuses", ENDED_BEFORE_REPORT_2.clone(), concat!(
        "procs.get(2).phase == \"refused\" and not(fb.keys().contains(2)) and holder == \"h3\" ",
        "and rc.attaches.get(3).state == \"ended\" and preempts == Set((\"h3\", \"h1\", true)) ",
        "and not(retired.contains(\"v1\"))",
    ), Vec::new()),
    ("rekeyedRestartPollKeepsServing", REKEYED_POLL.clone(), concat!(
        "fb.keys().contains(3) and procs.get(3).phase == \"active\" and ev.act == \"restartReport2\" ",
        "and rc.endedPolls == Set() and rc.rekeys == Set((\"h2\", \"k4\", \"h2\", 2)) ",
        "and holder == \"k4\" and kept.size() == 1 and not(retired.contains(\"v1\"))",
    ), Vec::new()),
    ("rekeyedRestartSuccessorPreemptsNewKey", REKEYED_SUCCESSOR.clone(), concat!(
        "fb.keys().contains(4) and preempts.contains((\"h3\", \"k4\", true)) ",
        "and holder == \"h3\" and rec.owner == \"h3\" and rec.e == 4 ",
        "and not(retired.contains(\"v1\"))",
    ), [vec![(EMAX_FOUR.0.into(), EMAX_FOUR.1.into())], owner_alone()].concat()),
    ("rekeyedRestartSuccessorPreemptsOlderHolder", REKEYED_OLDER.clone(), concat!(
        "fb.keys().contains(4) and preempts == Set((\"h3\", \"h1\", true)) ",
        "and holder == \"h3\" and rec.owner == \"h3\" and rec.e == 4 ",
        "and rc.rekeys == Set((\"h2\", \"k4\", \"h2\", 2)) ",
        "and not(retired.contains(\"v1\"))",
    ), [vec![(EMAX_FOUR.0.into(), EMAX_FOUR.1.into())], owner_alone()].concat()),
    ("armRereadRefusesEndedAttach", ENDED_ARM.clone(), concat!(
        "procs.get(3).phase == \"refused\" and rc.rereads == Set((3, false)) ",
        "and preempts == Set() and holder == \"h1\" and rc.attaches.get(2).state == \"ended\" ",
        "and rec.owner == \"h2\" and not(retired.contains(\"v1\"))",
    ), Vec::new()),
    ("armPreemptAfterOwnKeyRemovedRefuses", UNREGISTERED_ARM.clone(), UNREGISTERED_ARM_END, [vec![
        constant("EMAX", 3, 6), constant("REQUESTS", 4, 6),
    ], unfenced()].concat()),
    ("armOwnKeyRemovedAfterReport1Refuses", LISTED_KEY_REMOVED_ARM.clone(), LISTED_KEY_REMOVED_END, [vec![
        constant("EMAX", 3, 6), constant("REQUESTS", 4, 6),
    ], unfenced()].concat()),
    ("armPreemptAfterHolderPairDropped", PAIR_DROPPED_ARM.clone(), concat!(
        "procs.get(3).phase == \"refused\" and not(fb.keys().contains(3)) ",
        "and preempts == Set((\"h3\", \"h1\", true), (\"h2\", \"h1\", true)) ",
        "and not(paired(\"h1\")) and rc.attaches.get(1).state == \"ended\" ",
        "and holder == \"h3\" and fb.keys().contains(4) and not(retired.contains(\"v1\"))",
    ), [vec![constant("EMAX", 3, 4)], owner_alone()].concat()),
    ("takeoverChainDepthFive", chain(5), concat!(
        "fb.keys().contains(6) and preempts == Set((\"h6\", \"h1\", true)) and rec.g == 1 ",
        "and liveCount <= MAX_ATTACHED and not(retired.contains(\"v1\"))",
    ), chain_settings(5)),
    ("droppedKeyHolderReportHolds", [
        DROPPED_KEY_HOLDER.as_slice(), &["reportPoll"].map(String::from),
    ].concat(), concat!(
        "ev.act == \"reportHold\" and holder == \"h2\" and endedKey(\"h2\") and not(paired(\"h2\")) ",
        "and procs.get(5).phase == \"withdrawn\" and not(retired.contains(\"v1\"))",
    ), [processes(5), unfenced(), stale_register()].concat()),
    ("droppedKeyHolderRestartHolds", DROPPED_KEY_RESTART.clone(), concat!(
        "procs.get(6).phase == \"refusedRecorded\" and holder == \"h2\" and not(paired(\"h2\")) ",
        "and not(retired.contains(\"v1\"))",
    ), [processes(6), unfenced(), stale_register()].concat()),
    ("drainingOwnerEndedPollWithdraws", DRAINING_OWNER_ENDED.clone(), concat!(
        "ev.act == \"pollWithdrawn\" and procs.get(2).phase == \"withdrawn\" ",
        "and rc.endedPolls == Set((\"h3\", 1, 2)) and not(retired.contains(\"v1\"))",
    ), Vec::new()),
    ("drainLossRefusesResume", [
        DRAIN_LOSS.as_slice(), &["any { planResume(4), recordAttach(\"h4\") }"].map(String::from),
    ].concat(), concat!(
        "ev.act == \"recordAttach\" and procs.get(4).phase == \"withdrawn\" ",
        "and observations.exists(o => o._1 == 4 and o._2 == \"trigger\") and holder == \"h3\" ",
        "and not(retired.contains(\"v1\"))",
    ), [vec![(EMAX_FIVE.0.into(), EMAX_FIVE.1.into()), (HOSTS_FOUR.0.into(), HOSTS_FOUR.1.into())], owner_alone()].concat()),
    ("drainingStatusDepositionWithdraws", [
        DRAIN_STATUS.as_slice(), &["any { planResume(1), reportPoll }"].map(String::from),
    ].concat(), concat!(
        "ev.act == \"reportRetired\" and procs.get(1).phase == \"withdrawn\" ",
        "and observations.contains((1, \"status\", 2)) ",
        "and rc.retiredOn == Set(UNRECORDED) and retired.contains(\"v1\")",
    ), Vec::new()),
    ("drainingObserveWithdraws", [
        DRAIN_OBSERVE.as_slice(), &["any { planResume(1), nameStandby(\"h3\") }"].map(String::from),
    ].concat(), concat!(
        "ev.act == \"nameStandby\" and procs.get(1).phase == \"withdrawn\" ",
        "and observations == Set((1, \"newerFence\", 2)) and commands == Set() ",
        "and not(retired.contains(\"v1\"))",
    ), Vec::new()),
    ("endedOwnerNamesNoOwnKey", [
        OWN_KEY_ENDED.as_slice(), &["any { endedPreempt(\"h1\"), recordAttach(\"h4\") }"].map(String::from),
    ].concat(), concat!(
        "ev.act == \"recordAttach\" and rc.due == \"\" and holder == \"h3\" and servingPastFb(\"h1\") ",
        "and rc.attaches.get(1).state == \"ended\"",
    ), [vec![(EMAX_FIVE.0.into(), EMAX_FIVE.1.into()), (HOSTS_FOUR.0.into(), HOSTS_FOUR.1.into())], owner_alone()].concat()),
    ("selfPreemptAfterOwnKeyRemovedRefuses", SELF_PREEMPT_UNREGISTERED.clone(), SELF_PREEMPT_END, Vec::new()),
    ("nonHolderSelfPreemptEndsOwnRegistration", [
        SELF_PREEMPT_NON_HOLDER.as_slice(), &["restartPreempt(2, false)", "restartReport2(2)"].map(String::from),
    ].concat(), NON_HOLDER_PREEMPT_END, [vec![(EMAX_FOUR.0.into(), EMAX_FOUR.1.into())], unfenced()].concat()),
    ("unregisteringSelfPreemptAfterOwnKeyRemovedRefuses", [
        &SELF_PREEMPT_UNREGISTERED[..SELF_PREEMPT_UNREGISTERED.len() - 1],
        &["restartPreempt(2, true)"].map(String::from),
    ].concat(), SELF_PREEMPT_END, Vec::new()),
    ("unregisteringSelfPreemptByNonHolderKeepsHolder", [
        SELF_PREEMPT_NON_HOLDER.as_slice(), &["restartPreempt(2, true)"].map(String::from),
    ].concat(), NON_HOLDER_UNREGISTERS_END, [vec![(EMAX_FOUR.0.into(), EMAX_FOUR.1.into())], unfenced()].concat()),
    ("absenceStaysWithItsTenure", [
        ABSENT_THEN_TAKEOVER.as_slice(), &["any { dropPair(3), reportPoll }"].map(String::from),
    ].concat(), concat!(
        "ev.act == \"reportPoll\" and rc.attaches.get(3).pair and rc.drops == Set() ",
        "and rec.owner == \"h2\"",
    ), Vec::new()),
    ("absenceOfOwnReportDrops", [
        ABSENT_THEN_TAKEOVER.as_slice(), &["reportPoll", "dropPair(3)"].map(String::from),
    ].concat(), "not(rc.attaches.get(3).pair) and rc.drops == Set((3, true)) and rec.owner == \"h2\"", Vec::new()),
    ("registerVoidsAbsence", [
        PAUSED_ABSENT_REGISTERED.as_slice(), &["any { dropPair(2), reportPoll }"].map(String::from),
    ].concat(), concat!(
        "ev.act == \"reportPoll\" and rc.attaches.get(2).pair and rc.regs.contains(\"h2\") ",
        "and rc.drops == Set()",
    ), [stale_register(), owner_alone()].concat()),
    ("transferredReattachAdmitsNoTakeoverPreempt", TRANSFERRED_REATTACH.clone(), concat!(
        "rec.owner == \"h2\" and attachKey(\"h2\") == \"k4\" and handoffs.size() == 1 ",
        "and not(preemptAdmitted(\"h2\", \"h1\"))",
    ), [vec![constant("EMAX", 3, 5)], owner_alone()].concat()),
    ("attachClosedPastKeyMap", [
        KEY_MAP_SPENT.as_slice(), &["recordAttach(\"h4\")"].map(String::from),
    ].concat(), concat!(
        "ev.act == \"attachClosed\" and rc.next == 8 and liveCount == MAX_ATTACHED ",
        "and not(rc.attaches.keys().contains(8))",
    ), FOUR.clone()),
    ("noopLandingRemovesNothing", [
        r_end(3).as_slice(), &["endedPreempt(\"h3\")", "endedPreemptLands(false)"].map(String::from),
    ].concat(), "ev.act == \"endedPreemptLands\" and rc.regs == Set(\"h1\") and not(witnessEndedPreemptRemoves)",
        Vec::new()),
    ("keptAfterDetachSeesNoEnded", [
        ["readListing", "pollEntries"].map(String::from).as_slice(), &r_end(3), &r_reclaim(3)[..4],
        &["readListing", "pollEntries"].map(String::from),
    ].concat(), concat!(
        "ev.act == \"poll\" and rc.attaches.get(3).state == \"ended\" ",
        "and not(listed.get(\"v1\").contains(\"h3\")) and not(witnessKeptBesideEnded)",
    ), Vec::new()),
    ("drainingReportRecordsAbsence", [
        r_end(3).as_slice(), &["planDrain(1)", "reportPoll"].map(String::from),
    ].concat(), concat!(
        "ev.act == \"reportPoll\" and rc.absent == Set((3, \"h1\", 1, 1)) ",
        "and rc.unshown == Set() and procs.get(1).phase == \"draining\" ",
        "and not(retired.contains(\"v1\"))",
    ), Vec::new()),
    ("drainingOwnerDropsPair", [
        r_end(3).as_slice(), &["reportPoll", "planDrain(1)", "dropPair(3)"].map(String::from),
    ].concat(), concat!(
        "ev.act == \"dropPair\" and not(rc.attaches.get(3).pair) and rc.drops == Set((3, true)) ",
        "and procs.get(1).phase == \"draining\" and not(retired.contains(\"v1\"))",
    ), Vec::new()),
    ("drainingOwnerReclaimsEndedPair", [
        REGISTERED_ENDED.as_slice(),
        &[
            "planDrain(3)", "endedPreempt(\"h2\")", "endedPreemptLands(true)", "reportPoll", "dropPair(2)",
        ].map(String::from),
    ].concat(), concat!(
        "ev.act == \"dropPair\" and not(rc.attaches.get(2).pair) ",
        "and rc.drops == Set((2, true)) and rc.regs == Set(\"h3\") ",
        "and preempts == Set((\"h3\", \"h1\", true), (\"h3\", \"h2\", true)) ",
        "and rc.spared == Set((\"h2\", false, false)) and rc.unshown == Set() ",
        "and procs.get(3).phase == \"draining\" and holder == \"h3\" ",
        "and not(retired.contains(\"v1\"))",
    ), owner_alone()),
    ("drainDecidedPreemptLandsAfterPlannedRestart", [
        DRAIN_DECIDED_PREEMPT.as_slice(), &["planRestart(3)", "endedPreemptLands(true)"].map(String::from),
    ].concat(), concat!(
        "ev.act == \"endedPreemptLands\" and ev.id == 1 and rc.due == \"\" ",
        "and rc.regs == Set(\"h3\") and holder == \"h3\" ",
        "and preempts == Set((\"h3\", \"h1\", true), (\"h3\", \"h2\", true)) ",
        "and rc.spared == Set((\"h2\", false, false)) ",
        "and procs.get(3).phase == \"withdrawn\" ",
        "and observations.exists(o => o._1 == 3 and o._2 == \"planned\") ",
        "and rc.attaches.get(2).pair and not(retired.contains(\"v1\"))",
    ), owner_alone()),
    ("drainDecidedPreemptLandsAfterTargetArm", [
        DRAIN_DECIDED_PREEMPT_TRANSFERRED.as_slice(), &["endedPreemptLands(true)"].map(String::from),
    ].concat(), concat!(
        "ev.act == \"endedPreemptLands\" and ev.id == 0 and rc.due == \"\" ",
        "and rc.regs == Set(\"h1\", \"h2\") and holder == \"h1\" ",
        "and rc.spared == Set((\"h2\", false, false)) ",
        "and preempts.contains((\"h3\", \"h2\", true)) ",
        "and preempts.contains((\"h1\", \"h3\", true)) ",
        "and procs.get(3).phase == \"transferred\" and fb.keys().contains(4) ",
        "and rec.owner == \"h1\" and handoffs.size() == 1 ",
        "and rc.attaches.get(2).pair and not(retired.contains(\"v1\"))",
    ), [processes(5), unfenced()].concat()),
    ("secondTakeoverRequestOutlivesMark", SECOND_START_OUTLIVES_MARK.clone(), concat!(
        "pending.exists(r => r.id == 3 and r.kind == \"takeover\" and r.owner == \"h1\" and r.e == 1) ",
        "and rec.owner == \"h2\" and rec.e == 2 and fb.keys().contains(2) and holder == \"h2\" ",
        "and rc.attaches.get(1).state == \"ended\" and not(rc.attaches.get(1).pair) ",
        "and rc.attaches.get(1).req == \"deposed\" and not(deposed(\"h1\"))",
    ), Vec::new()),
    ("timedOutTakeoverRequestOutlivesMark", TIMED_OUT_START_OUTLIVES_MARK.clone(), concat!(
        "pending.exists(r => r.id == 2 and r.kind == \"takeover\" and r.owner == \"h1\" and r.e == 1) ",
        "and procs.get(2).phase == \"refused\" and rec.owner == \"h2\" and rec.e == 2 ",
        "and fb.keys().contains(3) and holder == \"h2\" and rc.attaches.get(1).state == \"ended\" ",
        "and not(rc.attaches.get(1).pair) and rc.attaches.get(1).req == \"deposed\" and not(deposed(\"h1\"))",
    ), Vec::new()),
    ("goneHostAttachesBehindOutstandingTakeover", [
        RECLAIMED_3.as_slice(), &fence(&["h1"]), &["takeoverStart(\"h2\")", "recordAttach(\"h3\")"].map(String::from),
    ].concat(), concat!(
        "pending.exists(r => r.id == 2 and r.kind == \"takeover\" and r.owner == \"h1\" and r.e == 1) ",
        "and ev.act == \"recordAttach\" and live(\"h3\") and not(fencedBeside(\"h2\")) ",
        "and rec.owner == \"h1\" and rec.e == 1",
    ), Vec::new()),
]);

#[rustfmt::skip]
pub static RECLAIM_MUTANTS: LazyLock<[ReclaimMutant; 72]> = LazyLock::new(|| [
    ("reclaim-end-drops-pair", "EndOrder", r_end(3), vec![
        (
            "    val written = { ...a, state: \"ended\" }\n".into(),
            "    val written = { ...a, state: \"ended\", pair: false }\n".into(),
        ),
    ]),
    ("reclaim-judges-ignore-ended-key", "EndedAttachNeverRetires", LATE_REGISTER.clone(), [stale_register(), vec![
        ("and not(paired(k)) and not(endedKey(k)))".into(), "and not(paired(k)))".into()),
    ], owner_alone()].concat()),
    ("reclaim-remove-while-listed", "EndedAttachNeverRetires", [
        r_end(3).as_slice(), &["markGone(3)", "readListing", "pollEntries"].map(String::from),
    ].concat(), vec![
        (
            concat!(
                "val clean = a.req == \"detached\" and not(listed.get(rec.active).contains(a.host)) ",
                "and not(rc.pollRead.contains(a.host))",
            ).into(),
            "val clean = true".into(),
        ),
    ]),
    ("reclaim-report-retires-ended-holder", "EndedAttachNeverRetires", [
        DEPOSED_SERVING.as_slice(), &["reportPoll"].map(String::from),
    ].concat(), [vec![
        (EMAX_FIVE.0.into(), EMAX_FIVE.1.into()),
        (
            "val recordedHolder = holding and holder != ownKey and recordedKey(holder)\n".into(),
            concat!(
                "val recordedHolder = holding and holder != ownKey and recordedKey(holder) ",
                "and liveKey(holder)\n",
            ).into(),
        ),
    ], owner_alone()].concat()),
    ("reclaim-report-retires-dropped-key-holder", "EndedAttachNeverRetires", [
        DROPPED_KEY_HOLDER.as_slice(), &["reportPoll"].map(String::from),
    ].concat(), [
        processes(5),
        unfenced(),
        stale_register(),
        vec![
            (
                "val recordedHolder = holding and holder != ownKey and recordedKey(holder)\n".into(),
                "val recordedHolder = holding and holder != ownKey and paired(holder)\n".into(),
            ),
        ],
    ].concat()),
    ("reclaim-restart-retires-dropped-key-holder", "EndedAttachNeverRetires", [
        DROPPED_KEY_RESTART.as_slice(), &["restartRetire(6)"].map(String::from),
    ].concat(), [
        processes(6),
        unfenced(),
        stale_register(),
        vec![
            (
                "else if (recordedKey(holder)) \"refusedRecorded\"".into(),
                "else if (paired(holder)) \"refusedRecorded\"".into(),
            ),
        ],
    ].concat()),
    ("reclaim-report-ignores-recorded-pair", "EndedAttachNeverRetires", [
        r_cas("h2", 2).as_slice(), &["nameStandby(\"h3\")"].map(String::from), &r_takeover("h3", 3),
        &["takeoverReport1(2)", "reportPoll"].map(String::from),
    ].concat(), [unfenced(), vec![
        ("and not(paired(k)) and not(endedKey(k)))".into(), "and not(endedKey(k)))".into()),
    ]].concat()),
    ("reclaim-late-land-after-detach", "EndedAttachNeverRetires", [
        RECLAIMED_3.as_slice(), &["lateLand(3)", "readListing", "pollEntries"].map(String::from),
    ].concat(), vec![
        (
            "rc.attaches.keys().contains(i), a.req == \"failed\", advance(\"lateLand\", i)".into(),
            concat!(
                "rc.attaches.keys().contains(i), Set(\"failed\", \"detached\").contains(a.req), ",
                "advance(\"lateLand\", i)",
            ).into(),
        ),
    ]),
    ("reclaim-poll-ignores-listing", "AttachOutsideDesiredStateRetires", FOREIGN_POLL.clone(), vec![
        ("    val outside = not(listing.subseteq(admitted))\n".into(), "    val outside = false\n".into()),
        ("val admits = listing.contains(rec.owner) and listing.subseteq(admitted)".into(), "val admits = true".into()),
    ]),
    ("reclaim-poll-never-retires", "AttachOutsideDesiredStateRetires", FOREIGN_POLL.clone(), vec![
        (
            "retired' = if (not(outside)) retired else retired.union(Set(rec.active)),".into(),
            "retired' = retired,".into(),
        ),
    ]),
    ("reclaim-poll-retires-kept", "AttachOutsideDesiredStateRetires", [
        "readListing", "pollEntries",
    ].map(String::from).into(), vec![
        (
            "retired' = if (not(outside)) retired else retired.union(Set(rec.active)),".into(),
            "retired' = retired.union(Set(rec.active)),".into(),
        ),
    ]),
    ("reclaim-poll-outside-unobserved", "EndedAttachNeverRetires", FOREIGN_POLL.clone(), vec![
        ("    val outside = not(listing.subseteq(admitted))\n".into(), "    val outside = false\n".into()),
    ]),
    ("reclaim-report-retires-kept", "EndedAttachNeverRetires", ["reportPoll"].map(String::from).into(), vec![
        (
            "retired' = if (keeps) retired else retired.union(Set(rec.active)),".into(),
            "retired' = retired.union(Set(rec.active)),".into(),
        ),
    ]),
    ("reclaim-poll-keeps-attempt", "DetectedLossWithdraws", [
        FOREIGN_POLL.as_slice(), &["command(1)"].map(String::from),
    ].concat(), vec![
        (
            "procs' = if (not(withdraws)) procs else procs.keys().mapBy(".into(),
            "procs' = if (true) procs else procs.keys().mapBy(".into(),
        ),
    ]),
    ("reclaim-poll-serves-ended-owner", "EndedOwnerServesNothing", OWNER_ENDED.clone(), vec![
        ("    val withdraws = outside or ownEnded\n".into(), "    val withdraws = outside\n".into()),
    ]),
    ("reclaim-ended-preempt-live-key", "NoPreemptOfForeignKey", [
        "endedPreempt(\"h2\")",
    ].map(String::from).into(), vec![("val issuable = endedKey(k) and".into(), "val issuable = true and".into())]),
    ("reclaim-ended-preempt-holder-key", "NoPreemptOfForeignKey", [
        DEPOSED_SERVING.as_slice(), &["endedPreempt(\"h3\")"].map(String::from),
    ].concat(), [vec![
        (EMAX_FIVE.0.into(), EMAX_FIVE.1.into()),
        (ISSUABLE.into(), ISSUABLE.replace(" and not(holding and holder == k)", "")),
    ], owner_alone()].concat()),
    ("reclaim-ended-preempt-before-fb", "NoPreemptOfForeignKey", [
        r_fenced_cas(&["h1", "h3"], "h2", 2).as_slice(), &["endedPreempt(\"h3\")"].map(String::from),
    ].concat(), vec![(ISSUABLE.into(), ISSUABLE.replace(" and servingPastFb(rec.owner)", ""))]),
    ("reclaim-key-reused-across-attaches", "EndedPreemptSparesLiveAttach", [
        &REATTACHED[..position("reclaim-key-reused-across-attaches", &REATTACHED, "takeoverPreempt(4)")],
        &["endedPreemptLands(true)"].map(String::from),
    ].concat(), [vec![
        (EMAX_FOUR.0.into(), EMAX_FOUR.1.into()),
        (
            "key: KEYS.get(rc.next), state".into(),
            concat!(
                "key: if (newest(h) == 0) KEYS.get(rc.next) ",
                "else rc.attaches.get(newest(h)).key, state",
            ).into(),
        ),
    ], owner_alone()].concat()),
    ("reclaim-restart-reads-ended-own-attach", "RecordsBeforeDevice", [
        &STALE_CAS[..=position("reclaim-restart-reads-ended-own-attach", &STALE_CAS, "endWrite(2)")],
        &["decideAny", "reply(2)", "takeoverCrash(2)", "restartRecords(\"h2\")", "restartReady(3)"].map(String::from),
    ].concat(), vec![("rec.e < EMAX, ownAttach, not(".into(), "rec.e < EMAX, not(".into())]),
    ("reclaim-ended-preempt-moves-holder", "EndedPreemptSparesLiveAttach", [
        DEPOSED_SERVING.as_slice(), &["endedPreempt(\"h3\")", "endedPreemptLands(true)"].map(String::from),
    ].concat(), [vec![
        (EMAX_FIVE.0.into(), EMAX_FIVE.1.into()),
        (ISSUABLE.into(), ISSUABLE.replace(" and not(holding and holder == k)", "")),
        ("    val takes = effect and rc.regs.contains(rc.dueBy)\n".into(), "    val takes = effect\n".into()),
    ], owner_alone()].concat()),
    ("reclaim-arm-reread-ignores-ended-attach", "NoPreemptOfForeignKey", [
        ENDED_ARM.as_slice(), &["restartLineagePreempt(3)"].map(String::from),
    ].concat(), vec![
        ("val passes = named".into(), "val passes = rec.g == q.g and rec.owner == q.host and rec.e == q.n + 1".into()),
    ]),
    ("reclaim-ended-attach-takes-over", "EndedGrantsNothing", [
        &RACED[..2], &fence(&["h1", "h2"]), &RACED[2..], &["takeoverStart(\"h3\")"].map(String::from),
    ].concat(), vec![(NAMED.into(), "val named = rec.standby == h and paired(attachKey(h))".into())]),
    ("reclaim-detach-before-drop", "EndOrder", [
        r_end(3).as_slice(), &["detachRequest(3)"].map(String::from),
    ].concat(), vec![("    val unpaired = not(a.pair)\n".into(), "    val unpaired = true\n".into())]),
    ("reclaim-detach-before-end", "EndOrder", [
        r_end(3).as_slice(), &["recordAttach(\"h4\")", "detachRequest(4)"].map(String::from),
    ].concat(), vec![
        (
            "rc.attaches.keys().contains(i), a.state == \"ended\", unpaired,".into(),
            "rc.attaches.keys().contains(i), unpaired,".into(),
        ),
        hosts(4),
    ]),
    ("reclaim-drop-without-report", "EndOrder", [
        REGISTERED_ENDED.as_slice(), &["dropPair(2)"].map(String::from),
    ].concat(), [vec![
        (
            "    val reported = rc.absent.contains((i, rec.owner, rec.g, rec.e))\n".into(),
            "    val reported = true\n".into(),
        ),
    ], owner_alone()].concat()),
    ("reclaim-report-absent-lists-key", "EndOrder", [
        REGISTERED_ENDED.as_slice(), &["reportPoll"].map(String::from),
    ].concat(), [vec![
        (
            concat!(
                "and rc.attaches.get(i).pair\n",
                "      and not(rc.regs.contains(rc.attaches.get(i).key)))",
            ).into(),
            "and rc.attaches.get(i).pair)".into(),
        ),
    ], owner_alone()].concat()),
    ("reclaim-hold-report-records-absence", "EndOrder", [
        DEPOSED_SERVING.as_slice(), &["reportPoll"].map(String::from),
    ].concat(), [vec![
        (EMAX_FIVE.0.into(), EMAX_FIVE.1.into()), (RECORDED.into(), "val recorded = if (owning.size() > 0)".into()),
    ], owner_alone()].concat()),
    ("reclaim-drop-not-serving", "EndOrder", [
        r_end(3).as_slice(), &["reportPoll", "planDrain(1)", "planRestart(1)", "dropPair(3)"].map(String::from),
    ].concat(), vec![
        (
            "a.state == \"ended\", a.pair, servingPastFb(rec.owner), reported,".into(),
            "a.state == \"ended\", a.pair, reported,".into(),
        ),
    ]),
    ("reclaim-draining-owner-not-serving", "EndOrder", [
        r_end(3).as_slice(), &["planDrain(1)", "reportPoll"].map(String::from),
    ].concat(), vec![(ACTIVE_ALONE.0.into(), ACTIVE_ALONE.1.into())]),
    ("reclaim-rejudge-report-records-absence", "EndOrder", REJUDGED_HOLDER.clone(), [
        processes(5), unfenced(), vec![(RECORDED.into(), "val recorded = if (own)".into())],
    ].concat()),
    ("reclaim-reattach-resumes-epoch", "NoEpochReuse",
        REATTACHED[..=position("reclaim-reattach-resumes-epoch", &REATTACHED, "reply(4)")].to_vec(), [vec![
        (EMAX_FOUR.0.into(), EMAX_FOUR.1.into()),
        (
            "phase: if (named) \"sent\" else \"refused\", g: rec.g, n: rec.e,".into(),
            concat!(
                "phase: if (named) \"sent\" else \"refused\", g: rec.g, ",
                "n: if (entriesOf(h).size() > 1) rec.e - 1 else rec.e,",
            ).into(),
        ),
    ], owner_alone()].concat()),
    ("attach-before-binding", "RecordedAttachRetiresNothing", RACING_POLL.clone(), vec![
        ("pollRead: listed.get(rec.active), poller".into(), "pollRead: reclaimAdmitted, poller".into()),
        ("    val listing = rc.pollRead\n".into(), "    val listing = listed.get(rec.active)\n".into()),
        ("    val admitted = reclaimAdmitted\n".into(), "    val admitted = rc.pollRead\n".into()), hosts(4),
    ]),
    ("reclaim-reread-judges-newest-attach", "EndedGrantsNothing", [
        STALE_CAS.as_slice(), &["takeoverPreempt(2)", "restartReport2(2)"].map(String::from),
    ].concat(), vec![
        (TENURE_CHECK.into(), TENURE_CHECK.replace("liveKey(q.key)", "live(q.host)")),
        (TAKEOVER_REGISTER.into(), "rc' = if (live(q.host)) withRegister(q.key) else rc,".into()),
        ("fencing' = if (liveKey(q.key)) fencing.union(Set(p)) else fencing".into(),
         "fencing' = if (live(q.host)) fencing.union(Set(p)) else fencing".into()),
        (CONFIRMED.into(), CONFIRMED.replace("liveKey(q.key)", "live(q.host)")),
    ]),
    ("reclaim-gone-ignores-open-poll", "EndedAttachNeverRetires", [
        r_end(3).as_slice(),
        &[
            "reportPoll", "dropPair(3)", "detachRequest(3)", "readListing", "detachDone(3)", "markGone(3)",
            "pollEntries",
        ].map(String::from),
    ].concat(), vec![(" and not(rc.pollRead.contains(a.host))".into(), "".into())]),
    ("reclaim-gone-key-not-ended", "EndedAttachNeverRetires", [
        RECLAIM_ROOTS_PAUSED.as_slice(), &r_reclaim_deposed(2),
        &["takeoverReport1(2)", "reportPoll"].map(String::from),
    ].concat(), [stale_register(), vec![
        (
            "Set(\"ended\", \"gone\").contains(rc.attaches.get(i).state)".into(),
            "rc.attaches.get(i).state == \"ended\"".into(),
        ),
    ], owner_alone()].concat()),
    ("reclaim-reattach-before-gone", "AttachAfterGone", [
        r_end(3).as_slice(), &r_reclaim(3)[..4], &["recordAttach(\"h3\")"].map(String::from),
    ].concat(), vec![
        (
            "rec.e > 0, not(retired.contains(rec.active)), afterGone(h),".into(),
            "rec.e > 0, not(retired.contains(rec.active)), not(live(h)),".into(),
        ),
    ]),
    ("reclaim-enroll-admits-ended", "EndedGrantsNothing", FAILED_LATE.clone(), vec![
        ("    val admitted = a.state == \"live\"\n".into(), "    val admitted = true\n".into()), hosts(4),
    ]),
    ("reclaim-takeover-ignores-enrollment", "EndedGrantsNothing", [
        &REATTACHED_UNENROLLED[..REATTACHED_UNENROLLED.len() - 1], &fence(&["h1", "h2"]),
        &REATTACHED_UNENROLLED[REATTACHED_UNENROLLED.len() - 1..],
    ].concat(), vec![
        (NAMED.into(), "val named = rec.standby == h and live(h)".into()),
        (FENCEABLE_STANDBY.into(), "live(rec.standby)\n    and not(".into()),
    ]),
    ("reclaim-tenure-key-ignores-bump-successor", "NoPreemptOfForeignKey",
        REKEYED_SUCCESSOR[..REKEYED_SUCCESSOR.len() - 1].to_vec(), [vec![
        (EMAX_FOUR.0.into(), EMAX_FOUR.1.into()), (TENURE_KEY_REKEYS.into(), "".into()),
    ], owner_alone()].concat()),
    ("reclaim-chain-ignores-rekey", "NoPreemptOfForeignKey", REKEYED_OLDER[..REKEYED_OLDER.len() - 1].to_vec(), [vec![
        (EMAX_FOUR.0.into(), EMAX_FOUR.1.into()), (DEPOSED_REKEYS.into(), "".into()),
    ], owner_alone()].concat()),
    ("reclaim-arm-failed-preempt-after-ended-attach", "NoPreemptOfForeignKey", [
        ENDED_ARM.as_slice(), &["restartDeviceFail(3)"].map(String::from),
    ].concat(), vec![
        ("val passes = named".into(), "val passes = rec.g == q.g and rec.owner == q.host and rec.e == q.n + 1".into()),
    ]),
    ("reclaim-lineage-newest-key", "NoPreemptOfForeignKey",
        STALE_CAS_RECOVERY[..STALE_CAS_RECOVERY.len() - 1].to_vec(), [vec![
        ("procs.get(r.id).key, tenureKey(r.owner))))".into(), "procs.get(r.id).key, attachKey(r.owner))))".into()),
    ], owner_alone()].concat()),
    ("reclaim-enroll-before-landed", "EndedGrantsNothing", [
        r_end(3).as_slice(), &["recordAttach(\"h4\")", "enroll(4)"].map(String::from),
    ].concat(), vec![
        (
            "rc.attaches.keys().contains(i), a.req == \"landed\", not(a.pair), a.host != rec.owner,".into(),
            "rc.attaches.keys().contains(i), not(a.pair), a.host != rec.owner,".into(),
        ),
        hosts(4),
    ]),
    ("reclaim-designation-names-ended", "EndedGrantsNothing", [
        ["nameStandby(\"h3\")"].map(String::from).as_slice(), &r_end(2), &["nameStandby(\"h2\")"].map(String::from),
    ].concat(), vec![(NAME_GUARD.into(), NAME_GUARD.replace(" live(h),", ""))]),
    ("reclaim-designation-names-unenrolled", "EndedGrantsNothing", [
        RECLAIMED_3.as_slice(),
        &["recordAttach(\"h3\")", "attachRequest(4, true)", "nameStandby(\"h3\")"].map(String::from),
    ].concat(), vec![(NAME_GUARD.into(), NAME_GUARD.replace(" paired(attachKey(h)),", ""))]),
    ("reclaim-end-ignores-owner", "EndedHoldsNoRole", ["endRead(1)"].map(String::from).into(), vec![
        (ENDABLE.into(), "val endable = rec.e > 0 and a.host != rec.standby".into()),
    ]),
    ("reclaim-end-ignores-standby", "EndedHoldsNoRole", ["endRead(2)"].map(String::from).into(), vec![
        (ENDABLE.into(), "val endable = rec.e > 0 and a.host != rec.owner".into()),
    ]),
    ("reclaim-report2-skips-reread", "EndedGrantsNothing", ENDED_BEFORE_REPORT_2.clone(), vec![
        (CONFIRMED.into(), CONFIRMED.replace("\n      and liveKey(q.key)", "")),
    ]),
    ("reclaim-attach-past-events-bound", "HistoryBound", [
        r_end(3).as_slice(), &["recordAttach(\"h4\")", "attachRequest(4, true)"].map(String::from), &r_end(4),
        &["recordAttach(\"h5\")"].map(String::from),
    ].concat(), vec![
        (
            "    val open = liveCount < MAX_ATTACHED and retainedCount < MAX_EVENTS\n".into(),
            "    val open = liveCount < MAX_ATTACHED\n".into(),
        ),
        hosts(5),
    ]),
    ("reclaim-poll-judges-newest-attach", "EndedOwnerKeepsNothing", [
        STALE_CAS.as_slice(), &["readListing", "pollEntries"].map(String::from),
    ].concat(), vec![
        ("val ownEnded = not(liveKey(tenureKey(rec.owner)))".into(), "val ownEnded = not(live(rec.owner))".into()),
    ]),
    ("reclaim-poll-spares-draining", "EndedOwnerServesNothing", DRAINING_OWNER_ENDED.clone(), vec![
        (
            concat!(
                "    val owning = procs.keys().filter(p => UNENDED.contains(procs.get(p).phase)\n",
                "      and procs.get(p).host == rec.owner and procs.get(p).g == rec.g)\n    all {\n",
                "      rc.poller",
            ).into(),
            concat!(
                "    val owning = procs.keys().filter(p => Set(\"active\", \"sent\").contains(",
                "procs.get(p).phase)\n      and procs.get(p).host == rec.owner and procs.get(p).g == ",
                "rec.g)\n    all {\n      rc.poller",
            ).into(),
        ),
    ]),
    ("reclaim-drain-resumes-after-withdraw", "DetectedLossWithdraws", [
        DRAIN_LOSS.as_slice(), &["planResume(4)", "command(4)"].map(String::from),
    ].concat(), [vec![
        (EMAX_FIVE.0.into(), EMAX_FIVE.1.into()),
        (
            "val resumable = q.phase == \"draining\"".into(),
            "val resumable = Set(\"draining\", \"withdrawn\").contains(q.phase)".into(),
        ),
    ], owner_alone()].concat()),
    ("reclaim-status-spares-draining", "DetectedLossWithdraws", [
        DRAIN_STATUS.as_slice(), &["planResume(1)", "command(1)"].map(String::from),
    ].concat(), vec![
        (
            concat!(
                "if (owning.contains(p)) { ...procs.get(p), phase: \"withdrawn\" } else ",
                "procs.get(p)),\n      observations' = observations.union(owning.map(p => ",
                "(p, \"status\", turn + 1))),",
            ).into(),
            concat!(
                "if (owning.contains(p) and procs.get(p).phase == \"active\") ",
                "{ ...procs.get(p), phase: \"withdrawn\" } else procs.get(p)),\n",
                "      observations' = observations.union(owning.map(p => ",
                "(p, \"status\", turn + 1))),",
            ).into(),
        ),
    ]),
    ("reclaim-observe-spares-draining", "DetectedLossWithdraws", [
        DRAIN_OBSERVE.as_slice(), &["planResume(1)", "command(1)"].map(String::from),
    ].concat(), vec![
        (
            "phase: if (withdraws) \"withdrawn\" else q.phase".into(),
            "phase: if (withdraws and q.phase == \"active\") \"withdrawn\" else q.phase".into(),
        ),
    ]),
    ("reclaim-ended-preempt-own-key", "NoPreemptOfForeignKey", [
        OWN_KEY_ENDED.as_slice(), &["endedPreempt(\"h1\")"].map(String::from),
    ].concat(), [vec![
        (EMAX_FIVE.0.into(), EMAX_FIVE.1.into()),
        (ISSUABLE.into(), ISSUABLE.replace(" and k != attachKey(rec.owner)", "")),
    ], owner_alone()].concat()),
    ("reclaim-drop-ignores-tenure", "EndOrder", [
        ABSENT_THEN_TAKEOVER.as_slice(), &["dropPair(3)"].map(String::from),
    ].concat(), vec![
        (
            "    val reported = rc.absent.contains((i, rec.owner, rec.g, rec.e))\n".into(),
            "    val reported = rc.absent.exists(x => x._1 == i)\n".into(),
        ),
    ]),
    ("reclaim-register-keeps-absence", "EndOrder", [
        PAUSED_ABSENT_REGISTERED.as_slice(), &["dropPair(2)"].map(String::from),
    ].concat(), [stale_register(), vec![
        ("absent: rc.absent.filter(x => rc.attaches.get(x._1).key != k)".into(), "absent: rc.absent".into()),
    ], owner_alone()].concat()),
    ("attach-before-binding-after-takeover", "RecordedAttachRetiresNothing", [
        r_fenced_takeover(&["h1", "h3"], "h2", 2).as_slice(), &RACING_POLL[2..],
    ].concat(), vec![
        ("pollRead: listed.get(rec.active), poller".into(), "pollRead: reclaimAdmitted, poller".into()),
        ("    val listing = rc.pollRead\n".into(), "    val listing = listed.get(rec.active)\n".into()),
        ("    val admitted = reclaimAdmitted\n".into(), "    val admitted = rc.pollRead\n".into()), hosts(4),
    ]),
    ("reclaim-poll-admits-owner-alone", "RecordedAttachRetiresNothing", [
        "readListing", "foreignAttach(\"v1\", false)", "pollEntries",
    ].map(String::from).into(), vec![
        ("    val admitted = reclaimAdmitted\n".into(), "    val admitted = Set(rec.owner)\n".into()),
    ]),
    ("reclaim-report-keeps-unrecorded-holder", "EndedAttachNeverRetires", [
        "statusDeposition(true)", "reportPoll",
    ].map(String::from).into(), vec![
        ("    val keeps = (own or recordedHolder) and foreignRegs == Set()\n".into(), "    val keeps = true\n".into()),
    ]),
    ("reclaim-report-holder-ignores-key", "EndedAttachNeverRetires", [
        "statusDeposition(true)", "reportPoll",
    ].map(String::from).into(), vec![
        (
            "val recordedHolder = holding and holder != ownKey and recordedKey(holder)\n".into(),
            "val recordedHolder = holding and holder != ownKey\n".into(),
        ),
    ]),
    ("reclaim-ended-form-widened", "NoPreemptOfForeignKey", [
        OWN_KEY_ENDED.as_slice(), &["endedPreempt(\"h1\")"].map(String::from),
    ].concat(), [vec![
        (EMAX_FIVE.0.into(), EMAX_FIVE.1.into()),
        (ISSUABLE.into(), ISSUABLE.replace(" and k != attachKey(rec.owner)", "")),
        (
            "h == rec.owner and k != attachKey(h) and servingPastFb(h) and endedKey(k)".into(),
            "h == rec.owner and servingPastFb(h) and endedKey(k)".into(),
        ),
    ], owner_alone()].concat()),
    ("reclaim-admits-first-use-key", "NoPreemptOfForeignKey", [
        "fenceEnd(\"h1\")", "fenceMark(\"h1\")", "fenceEnd(\"h3\")", "fenceMark(\"h3\")", "takeoverStart(\"h2\")", "decideAny",
    ].map(String::from).into(), vec![
        (
            "    val ownKey = k == attachKey(h)\n".into(),
            concat!(
                "    val ownKey = k == attachKey(h) or (HOSTS.contains(k) and newest(k) == 0 ",
                "and rec.e > 1)\n",
            ).into(),
        ),
        hosts(4),
    ]),
    ("reclaim-attach-past-bound", "HistoryBound", ["recordAttach(\"h4\")"].map(String::from).into(), vec![
        (
            "    val open = liveCount < MAX_ATTACHED and retainedCount < MAX_EVENTS\n".into(),
            "    val open = true\n".into(),
        ),
        hosts(4),
    ]),
    ("reclaim-fence-marks-live-entry", "MarkFollowsEnd", ["fenceMark(\"h1\")"].map(String::from).into(), vec![
        ("a.state == \"ended\", a.pair, a.req != \"deposed\",".into(), "a.pair, a.req != \"deposed\",".into()),
    ]),
    ("reclaim-fence-ignores-standby-attach", "FenceUnderEnrolledStandby", [
        RACED.as_slice(), &["fenceEnd(\"h1\")"].map(String::from),
    ].concat(), vec![(FENCEABLE_STANDBY.into(), "true\n    and not(".into())]),
    ("reclaim-restart-report1-ignores-ended-entry", "EndedRestartRefusesAtReport1",
        RESTART_ENDED_BEFORE_REPORT_1.clone(), [vec![
        (
            "val dest = if (not(liveKey(q.key))) \"refused\" else if (holding".into(),
            "val dest = if (holding".into(),
        ),
    ], owner_alone()].concat()),
    ("reclaim-takeover-registers-ended-key", "EndedGrantsNothing", TAKEOVER_ENDED_BEFORE_REPORT_1.clone(), [vec![
        (TAKEOVER_REGISTER.into(), "rc' = takeoverRegister(q.key, p),".into()),
    ], owner_alone()].concat()),
    ("reclaim-takeover-skips-fence", "TakeoverBehindFence", ["takeoverStart(\"h2\")"].map(String::from).into(), vec![
        (FENCE_GUARD.into(), "advance(\"takeoverStart\", nextId),".into()),
    ]),
    ("reclaim-takeover-fences-owner-alone", "TakeoverBehindFence", [
        fence(&["h1"]).as_slice(), &["takeoverStart(\"h2\")"].map(String::from),
    ].concat(), vec![
        (FENCE_GUARD.into(), "not(named) or deposed(rec.owner), advance(\"takeoverStart\", nextId),".into()),
    ]),
    ("reclaim-arm-takes-unmarked-holder", "ArmCapturesLiveOrMarked", [
        "planDrain(1)", "transferStart(1)", "decideAny", "transferReply(1)", "nameStandby(\"h3\")", "fenceEnd(\"h1\")",
        "restartRecords(\"h2\")", "restartReady(2)", "restartReport1(2)",
    ].map(String::from).into(), vec![(ARMED.into(), "val armed = lineageHolder".into())]),
]);
