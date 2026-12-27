//! Handoff recipes start at `reclaimInit`, the `caseInit` that [`HANDOFF_INIT`] defines.

use std::sync::LazyLock;

use super::reclaim::position;
use super::reclaim_cases::bounded;
use super::*;
use crate::json::Integer;
use crate::quint_check::{Case, CaseFields, Depth, Expected, Refusal};

/// A run's name, its recipe, the end its last state must satisfy, and its model edits in order.
pub type HandoffRun = ReclaimRun;
/// A mutant's name, the invariant its check must violate, its recipe, and its model edits in order.
pub type HandoffMutant = ReclaimMutant;
/// A root's name, its prefix, the turns its search runs past the prefix, and its model edits in order.
pub type HandoffRoot = (&'static str, Vec<String>, usize, Vec<(String, String)>);

pub const HANDOFF_INIT: &str = RECLAIM_INIT;

pub(super) fn acts(actions: &[&str]) -> Vec<String> {
    actions.iter().map(|&action| action.into()).collect()
}

pub(super) fn edit((old, new): (&str, &str)) -> (String, String) {
    (old.into(), new.into())
}

pub static ISSUED: LazyLock<Vec<String>> =
    LazyLock::new(|| acts(&["planDrain(1)", "transferStart(1)"]));
pub static TRANSFERRED: LazyLock<Vec<String>> =
    LazyLock::new(|| [&ISSUED[..], &acts(&["decideAny", "transferReply(1)"])].concat());

/// Host h2 restarts as model process `p`.
pub fn target(p: u64) -> Vec<String> {
    let report = [
        r#"restartRecords("h2")"#.into(),
        format!("restartReady({p})"),
        format!("restartReport1({p})"),
    ];
    [report.as_slice(), &arm(p)].concat()
}

#[rustfmt::skip]
pub fn own_restart(p: u64) -> Vec<String> {
    vec![
        r#"restartRecords("h1")"#.into(), format!("restartReady({p})"), format!("restartReport1({p})"),
        format!("restartBump({p})"), "decideAny".into(), format!("reply({p})"), format!("restartPreempt({p}, false)"),
        format!("restartReport2({p})"),
    ]
}

pub static HANDOFF_FB: LazyLock<Vec<String>> =
    LazyLock::new(|| [&TRANSFERRED[..], &target(2)].concat());
#[rustfmt::skip]
pub static UNKNOWN_UNCOMMITTED: LazyLock<Vec<String>> = LazyLock::new(|| [&ISSUED[..], &acts(&[
    "transferTimeout(1)", r#"restartRecords("h1")"#, "restartReady(2)", "restartReport1(2)", "restartBump(2)",
    "decideOf(2)", "decideOf(1)", "reply(2)", "restartPreempt(2, false)", "restartReport2(2)",
])].concat());
#[rustfmt::skip]
pub static REFUSED: LazyLock<Vec<String>> = LazyLock::new(|| [
    &ISSUED[..], &acts(&[r#"nameStandby("h3")"#, "decideAny", "transferReply(1)"]), &own_restart(2),
].concat());
pub static RACE: LazyLock<Vec<String>> = LazyLock::new(|| {
    [
        &ISSUED[..],
        &fence(&["h1", "h3"]),
        &acts(&[r#"takeoverStart("h2")"#]),
    ]
    .concat()
});
#[rustfmt::skip]
pub static STALE_TAKEOVER: LazyLock<Vec<String>> = LazyLock::new(|| {
    let served = position("STALE_TAKEOVER", &REUSED_KEY, "restartReport2(4)");
    [&REUSED_KEY[..=served], &r_attach("h4", 4), &acts(&[r#"nameStandby("h4")"#])].concat()
});
#[rustfmt::skip]
pub static STALE_TAKEOVER_BY_TARGET: LazyLock<Vec<String>> = LazyLock::new(|| [&acts(&[
    r#"takeoverStart("h2")"#, "decideAny", "reply(2)", "takeoverReport1(2)", r#"nameStandby("h1")"#,
    r#"takeoverStart("h1")"#, "decideAny", "reply(3)", "takeoverReport1(3)", r#"observe(1, "laterTenure")"#,
])[..], &own_restart(4)].concat());
#[rustfmt::skip]
pub static LAST_ATTEMPT: LazyLock<Vec<String>> = LazyLock::new(|| [
    &acts(&["planDrain(1)", "planRestart(1)"])[..], &own_restart(2), &acts(&["planDrain(2)"]),
].concat());
/// The replacement drops `q.restart` from the bump's guard, so a takeover process can issue a bump from `reported`.
pub const TAKEOVER_BUMPS: Replacement = (
    r#"procs.keys().contains(p), q.restart, Set("reported", "reportedHolder")"#,
    r#"procs.keys().contains(p), Set("reported", "reportedHolder")"#,
);
#[rustfmt::skip]
pub static PENDING_REQUEST: LazyLock<Vec<String>> = LazyLock::new(|| acts(&[
    r#"fenceEnd("h1")"#, r#"fenceMark("h1")"#, r#"takeoverStart("h2")"#, "decideAny", "reply(2)", "takeoverReport1(2)", "restartBump(2)", "reply(2)",
    "takeoverReport1(2)", "takeoverPreempt(2)", "restartReport2(2)", r#"nameStandby("h3")"#, "planDrain(2)",
]));
#[rustfmt::skip]
pub static TARGET_ENDED: LazyLock<Vec<String>> = LazyLock::new(|| [
    &acts(&[r#"nameStandby("h3")"#, "endRead(2)", r#"nameStandby("h2")"#]), &ISSUED[..],
    &acts(&["endWrite(2)", "decideAny", "transferReply(1)"]),
].concat());

#[rustfmt::skip]
pub static HANDOFF_RUNS: LazyLock<[HandoffRun; 20]> = LazyLock::new(|| [
    ("handoffTargetReachesFb", HANDOFF_FB.clone(), concat!(
        r#"witnessHandoffFb and procs.get(1).phase == "transferred" and rec.owner == "h2" "#,
        r#"and rec.standby == "" and rec.e == 3 and rec.g == 1 and rec.active == "v1" "#,
        r#"and holder == "h2" and activations == Set((1, 0, 1), (1, 2, 2)) "#,
        r#"and not(retired.contains("v1"))"#,
    ), Vec::new()),
    ("handoffUnknownCommittedExits", [
        &ISSUED[..], &acts(&["decideAny", "transferTimeout(1)"]), &target(2),
    ].concat(), r#"witnessTransferUnknownCommitted and rec.owner == "h2" and rec.e == 3"#, Vec::new()),
    ("handoffUnknownUncommittedRestarts", UNKNOWN_UNCOMMITTED.clone(), concat!(
        r#"witnessTransferUnknownThenRestart and not(decided.get(1)) and rec.owner == "h1" "#,
        r#"and rec.standby == "h2" and rec.e == 2 and fb.keys().contains(2)"#,
    ), Vec::new()),
    ("handoffRefusedRestarts", REFUSED.clone(), concat!(
        r#"witnessTransferRefusedThenRestart and handoffs == Set() and rec.owner == "h1" "#,
        r#"and rec.standby == "h3" and rec.e == 2"#,
    ), Vec::new()),
    ("handoffRacesTakeoverTransferWins", [
        &RACE[..], &acts(&["decideOf(1)", "decideOf(2)", "transferReply(1)", "reply(2)"]), &target(3),
    ].concat(), concat!(
        r#"witnessHandoffFb and procs.get(2).phase == "refused" and not(deviceActs.contains(2)) "#,
        r#"and fb.keys().contains(3) and rec.e == 3"#,
    ), Vec::new()),
    ("handoffRacesTakeoverTakeoverWins", [&RACE[..], &acts(&[
        "decideOf(2)", "decideOf(1)", "reply(2)", "transferReply(1)", "takeoverReport1(2)", "takeoverPreempt(2)",
        "restartReport2(2)",
    ])].concat(), concat!(
        r#"procs.get(1).phase == "transferRefused" and handoffs == Set() "#,
        r#"and fb.keys().contains(2) and rec.owner == "h2" and holder == "h2" "#,
        r#"and procs.keys().forall(r => procs.get(r).host != "h1" or r == 1)"#,
    ), Vec::new()),
    ("handoffTargetBumpUnknownRerun", [&TRANSFERRED[..], &acts(&[
        r#"restartRecords("h2")"#, "restartReady(2)", "restartReport1(2)", "restartBump(2)", "decideAny", "timeout(2)",
    ]), &target(3)].concat(), concat!(
        r#"witnessHandoffFb and not(activations.exists(a => a._3 == 2)) "#,
        r#"and activations.contains((1, 3, 3)) and rec.e == 4"#,
    ), vec![edit(EMAX_FOUR)]),
    ("handoffTargetRegisterFailRerun", [&TRANSFERRED[..], &acts(&[
        r#"restartRecords("h2")"#, "restartReady(2)", "restartReport1(2)", "restartBump(2)", "decideAny", "reply(2)",
        "restartDeviceFail(2)",
    ]), &target(3)].concat(), concat!(
        r#"procs.get(2).phase == "refusedDevice" and fencing.contains(2) "#,
        r#"and fb.keys().contains(3) and holder == "h2" and rec.e == 4 "#,
        r#"and not(retired.contains("v1"))"#,
    ), vec![edit(EMAX_FOUR)]),
    ("handoffTargetLostFreshHostRecovers", [
        &TRANSFERRED[..], &acts(&[r#"nameStandby("h3")"#]), &r_fenced_takeover(&["h2", "h1"], "h3", 2),
    ].concat(), concat!(
        r#"fb.keys().contains(2) and holder == "h3" and preempts == Set(("h3", "h1", true)) "#,
        r#"and rec.owner == "h3" and rec.g == 1 and rec.active == "v1" "#,
        r#"and not(retired.contains("v1"))"#,
    ), Vec::new()),
    ("handoffPlannedRestart", [&acts(&["planDrain(1)", "planRestart(1)"])[..], &own_restart(2)].concat(), concat!(
        r#"fb.keys().contains(2) and rec.owner == "h1" and rec.standby == "h2" and rec.e == 2 "#,
        r#"and transfers == Set()"#,
    ), Vec::new()),
    ("handoffResumeBeforeWithdraw", acts(&["planDrain(1)", "planResume(1)", "command(1)"]),
     r#"commands.size() == 1 and rec.e == 1 and procs.get(1).phase == "active""#, Vec::new()),
    ("handoffTransferAdmitsNoTargetPreempt", TRANSFERRED.clone(),
     r#"not(preemptAdmitted("h2", "h1")) and rec.owner == "h2" and rec.e == 2"#, Vec::new()),
    ("handoffOlderAttemptCommandsAfterTransfer", [
        r_fenced_takeover(&["h1"], "h2", 2).as_slice(),
        &acts(&[r#"nameStandby("h3")"#, "planDrain(2)", "transferStart(2)", "decideAny", "command(1)"]),
    ].concat(), concat!(
        r#"commands.exists(c => c._1 == 1) and procs.get(2).phase == "transferring" "#,
        r#"and handoffs.exists(h => h.by == 2) and rec.owner == "h3" and rec.e == 3"#,
    ), [vec![constant("EMAX", 3, 5)], owner_alone()].concat()),
    ("handoffStalePreemptAfterTransfer", [&STALE_TAKEOVER[..], &acts(&[
        "planDrain(4)", "transferStart(4)", "decideAny", "takeoverPreempt(2)",
    ])].concat(), r#"holder == "h3" and rec.owner == "h4" and rec.e == 6 and handoffs.size() == 2"#,
     [vec![constant("EMAX", 3, 7), hosts(4)], owner_alone()].concat()),
    ("handoffStalePreemptAfterTargetBump", [&STALE_TAKEOVER[..], &acts(&[
        "planDrain(4)", "transferStart(4)", "decideAny", r#"restartRecords("h4")"#,
        "restartReady(5)", "restartReport1(5)", "restartBump(5)", "decideAny", "reply(5)", "takeoverPreempt(2)",
    ])].concat(), concat!(
        r#"holder == "h3" and rec.owner == "h4" and rec.e == 7 and handoffs.size() == 2 "#,
        r#"and procs.get(5).phase == "bumped" and activations.contains((1, 6, 5))"#,
    ), [vec![constant("EMAX", 3, 8), constant("REQUESTS", 4, 5), hosts(4)], owner_alone()].concat()),
    ("handoffLastAttemptRestarts", [&LAST_ATTEMPT[..], &acts(&["any { transferStart(2), planRestart(2) }"])].concat(),
     concat!(
        r#"ev.act == "planRestart" and transfers == Set() and rec.owner == "h1" "#,
        r#"and rec.standby == "h2" and rec.e == 2 and procs.get(2).phase == "withdrawn""#,
    ), Vec::new()),
    ("handoffStalePreemptByTarget", [&STALE_TAKEOVER_BY_TARGET[..], &acts(&[
        "planDrain(4)", r#"nameStandby("h2")"#, "transferStart(4)", "decideAny", "takeoverPreempt(2)",
    ])].concat(), concat!(
        r#"holder == "h2" and rec.owner == "h2" and rec.e == 5 and handoffs.size() == 1 "#,
        r#"and not(activations.exists(a => a._2 == 4))"#,
    ), [vec![constant("EMAX", 3, 6)], unfenced()].concat()),
    ("handoffTargetAttachEndsBeforeCommit", [
        &TARGET_ENDED[..], &acts(&[r#"any { restartRecords("h2"), nameStandby("h3") }"#]),
    ].concat(), concat!(
        r#"ev.act == "nameStandby" and rec.owner == "h2" and rec.e == 2 "#,
        r#"and rec.standby == "h3" and handoffs.size() == 1 "#,
        r#"and procs.get(1).phase == "transferred" and procs.keys() == Set(1) "#,
        r#"and rc.attaches.get(2).state == "ended" and rc.attaches.get(2).pair "#,
        r#"and fb.keys() == Set(1) and fencing == Set(1) and preempts == Set() "#,
        r#"and holding and holder == "h1" and not(retired.contains("v1"))"#,
    ), Vec::new()),
    ("handoffEndedTargetFreshHostRecovers", [
        &TARGET_ENDED[..], &acts(&[r#"nameStandby("h3")"#, r#"fenceMark("h2")"#]), &fence(&["h1"]), &r_takeover("h3", 2),
    ].concat(), concat!(
        r#"fb.keys() == Set(1, 2) and procs.keys() == Set(1, 2) "#,
        r#"and procs.get(2).host == "h3" and holder == "h3" "#,
        r#"and preempts == Set(("h3", "h1", true)) and rec.owner == "h3" "#,
        r#"and rec.e == 3 and rec.g == 1 and rec.active == "v1" "#,
        r#"and rc.attaches.get(2).state == "ended" and not(retired.contains("v1"))"#,
    ), Vec::new()),
    ("handoffTargetArmWaitsForHolderMark", [&TRANSFERRED[..], &acts(&[
        r#"nameStandby("h3")"#, r#"fenceEnd("h1")"#, r#"restartRecords("h2")"#, "restartReady(2)", "restartReport1(2)",
        r#"fenceMark("h1")"#,
    ]), &target(3)].concat(), concat!(
        r#"procs.get(2).phase == "refusedUnfenced" and procs.get(2).prkey == "" and not(fencing.contains(2)) "#,
        r#"and fb.keys().contains(3) and preempts == Set(("h2", "h1", true)) and holder == "h2" "#,
        r#"and rec.owner == "h2" and rec.e == 3 and not(retired.contains("v1"))"#,
    ), Vec::new()),
]);

/// The replacement lets h2's restart pass `restartReread` under the transfer tenure, before its bump advances `E`.
pub const ON_READ: Replacement = (
    "val named = rec.g == q.g and rec.owner == q.host and rec.e == q.n + 1 and liveKey(q.key)",
    "val named = rec.g == q.g and rec.owner == q.host and rec.e == q.n and liveKey(q.key)",
);
#[rustfmt::skip]
pub static TARGET_ON_READ: LazyLock<Vec<String>> = LazyLock::new(|| [&TRANSFERRED[..], &acts(&[
    r#"restartRecords("h2")"#, "restartReady(2)", "restartReport1(2)", "restartRegister(2)", "restartReread(2)",
    "restartLineagePreempt(2)", "restartReport2(2)",
])].concat());
pub const TRANSFER_APPLIED: &str =
    r#"else if (r.kind == "transfer") { ...s, owner: r.to, e: r.e + 1, standby: "" }"#;

pub(super) fn but_last(recipe: &[String]) -> &[String] {
    &recipe[..recipe.len().saturating_sub(1)]
}

#[rustfmt::skip]
pub static HANDOFF_MUTANTS: LazyLock<[HandoffMutant; 19]> = LazyLock::new(|| {
    let applied = |new: &str| vec![(TRANSFER_APPLIED.to_owned(), new.to_owned())];
    let decided = || [&ISSUED[..], &acts(&["decideAny"])].concat();
    let transfer_holds = "pure def transferHolds(r: Req, s: Shard): bool = s.standby == r.to and bumpHolds(r, s)";
    // The crate's constant tables must contain a matching row for each lookup below; a missing one stops the
    // table build with a panic.
    let on_read = MUTANTS.iter().find(|m| m.name() == "target-activates-on-read");
    let on_read = on_read.expect("handoff-target-preempts-on-read: the model mutants hold no target-activates-on-read");
    let ignores_e = position("transfer-ignores-e", &UNKNOWN_UNCOMMITTED, "decideOf(1)");
    [
    ("transfer-keeps-e", "TransferNamesStandby", decided(),
     applied(r#"else if (r.kind == "transfer") { ...s, owner: r.to, e: r.e, standby: "" }"#)),
    ("transfer-ignores-standby", "TransferNamesStandby",
     [&ISSUED[..], &acts(&[r#"nameStandby("h3")"#, "decideAny"])].concat(),
     vec![edit((transfer_holds, "pure def transferHolds(r: Req, s: Shard): bool = bumpHolds(r, s)"))]),
    ("transfer-mints-session", "TransferNamesStandby", TRANSFERRED.clone(), vec![edit((
        concat!(r#""transferred" else "transferRefused" }),"#, "\n      activations' = activations,"),
        concat!(
            r#""transferred" else "transferRefused" }),"#, "\n",
            "      activations' = if (decided.get(p)) activations.union(Set((q.g, q.n + 1, p))) else activations,",
        ),
    ))]),
    ("emit-after-transfer", "NoEmissionAfterTransfer", [&ISSUED[..], &acts(&["command(1)"])].concat(), vec![edit((
        r#"fb.keys().contains(p), q.phase == "active", tick("command", p),"#,
        r#"fb.keys().contains(p), Set("active", "transferring").contains(q.phase), tick("command", p),"#,
    ))]),
    ("unknown-transfer-resumes", "NoEmissionAfterTransfer",
     [&ISSUED[..], &acts(&["transferTimeout(1)", "planResume(1)", "command(1)"])].concat(), vec![edit((
        r#"val resumable = q.phase == "draining""#,
        r#"val resumable = Set("draining", "transferUnknown").contains(q.phase)"#,
    ))]),
    ("release-by-predecessor", "TransferRetainsVolume", decided(), vec![edit((
        "      handoffs' = handoffs, unchangedRestart, listed' = listed,",
        concat!(
            "      handoffs' = handoffs, holding' = false, holder' = \"\", preempts' = preempts, held' = held,\n",
            "      queued' = queued, landed' = landed, fb' = fb, recordsRead' = recordsRead, deviceActs' = deviceActs,\n",
            "      fencing' = fencing, writes' = writes, listed' = listed,",
        ),
    ))]),
    ("transfer-ignores-e", "TransferNamesStandby", UNKNOWN_UNCOMMITTED[..=ignores_e].to_vec(), vec![edit((
        transfer_holds,
        concat!(
            "pure def transferHolds(r: Req, s: Shard): bool = s.standby == r.to and r.g == s.g ",
            "and r.active == s.active and r.owner == s.owner",
        ),
    ))]),
    ("transfer-to-no-standby", "TransferNamesStandby",
     [&HANDOFF_FB[..], &acts(&["planDrain(2)", "transferStart(2)", "decideAny"])].concat(),
     vec![constant("EMAX", 3, 5), edit((
        r#"q.n + 1 == rec.e, rec.e + 1 < EMAX, rec.standby != "", not("#,
        "q.n + 1 == rec.e, rec.e + 1 < EMAX, not(",
    ))]),
    ("transfer-names-new-standby", "TransferNamesStandby", decided(),
     applied(r#"else if (r.kind == "transfer") { ...s, owner: r.to, e: r.e + 1, standby: "h3" }"#)),
    ("handoff-target-retires-recorded-holder", "TransferRetainsVolume", [&TRANSFERRED[..], &acts(&[
        r#"restartRecords("h2")"#, "restartReady(2)", "restartReport1(2)", "restartRetire(2)",
    ])].concat(), vec![edit(RECORDED_HOLDER_RETIRES)]),
    ("transfer-keeps-owner", "TransferNamesStandby", decided(),
     applied(r#"else if (r.kind == "transfer") { ...s, e: r.e + 1, standby: "" }"#)),
    ("transfer-leaves-no-lineage", "NoPreemptOfForeignKey", [
        &TRANSFERRED[..], &acts(&[r#"nameStandby("h3")"#]), but_last(&r_fenced_takeover(&["h2", "h1"], "h3", 2)),
    ].concat(), vec![edit((
        concat!(
            r#"else if (ok and r.kind == "transfer") lineage.union(Set((r.to, r.owner, rec.standby, "#,
            "r.id, r.e, attachKey(r.to), procs.get(r.id).key)))",
        ),
        r#"else if (ok and r.kind == "transfer") lineage"#,
    ))]),
    ("transfer-by-deposed-owner", "TransferByOwnTenure", acts(&[
        "planDrain(1)", r#"fenceEnd("h1")"#, r#"fenceMark("h1")"#, r#"takeoverStart("h2")"#, "decideAny", r#"nameStandby("h3")"#,
        "transferStart(1)", "decideAny",
    ]), [vec![edit(EMAX_FOUR), edit((
        "fb.keys().contains(p), q.host == rec.owner, q.g == rec.g,\n      q.n + 1 == rec.e, rec.e + 1 < EMAX,",
        "fb.keys().contains(p), rec.e + 1 < EMAX,",
    ))], owner_alone()].concat()),
    ("transfer-spends-last-attempt", "TransferLeavesBump",
     [&LAST_ATTEMPT[..], &acts(&["transferStart(2)", "decideAny"])].concat(), vec![edit((
        r#"q.n + 1 == rec.e, rec.e + 1 < EMAX, rec.standby != """#,
        r#"q.n + 1 == rec.e, rec.e < EMAX, rec.standby != """#,
    ))]),
    ("transfer-reply-before-decision", "TransferAckMatchesCommit",
     [&ISSUED[..], &acts(&["transferReply(1)"])].concat(), vec![edit((
        concat!(
            r#"q.phase == "transferring", not(pending.exists(r => r.id == p)),"#, "\n",
            r#"      decided.keys().contains(p), tick("transferReply", p),"#,
        ),
        concat!(
            r#"q.phase == "transferring","#, "\n",
            r#"      decided.keys().contains(p), tick("transferReply", p),"#,
        ),
    ))]),
    ("handoff-target-preempt-releases", "TransferRetainsVolume", but_last(&HANDOFF_FB).to_vec(), vec![edit((
        concat!(
            "holder' = if (issuerRegistered and holder == q.prkey) q.key else holder,\n",
            "      preempts' = if (issuerRegistered) preempts.union(Set((q.host, q.prkey, rc.rereads",
        ),
        concat!(
            "holder' = if (issuerRegistered and holder == q.prkey) \"\" else holder,\n",
            "      preempts' = if (issuerRegistered) preempts.union(Set((q.host, q.prkey, rc.rereads",
        ),
    ))]),
    ("transfer-flips", "TransferRetainsVolume", decided(), applied(concat!(
        r#"else if (r.kind == "transfer") { g: r.g + 1, active: "v3", owner: r.to, e: 0, spare: "", "#,
        r#"spareHost: "", standby: "" }"#,
    ))),
    ("transfer-over-pending-request", "TransferAckMatchesCommit", [&PENDING_REQUEST[..], &acts(&[
        "transferStart(2)", "decideOf(2)", "decideOf(2)", "transferReply(2)",
    ])].concat(), [vec![edit(EMAX_FOUR), edit(TAKEOVER_BUMPS), edit((
        r#"not(pending.exists(r => r.id == p)), tick("transferStart", p),"#,
        r#"tick("transferStart", p),"#,
    ))], owner_alone()].concat()),
    ("handoff-target-preempts-on-read", "TransferRetainsVolume", but_last(&TARGET_ON_READ).to_vec(),
     vec![edit(on_read.replacements()[0]), edit(ON_READ)]),
    ]
});

/// The roots after the transfer's commit raise `EMAX` to 4.
#[rustfmt::skip]
pub static HANDOFF_ROOTS: LazyLock<[HandoffRoot; 5]> = LazyLock::new(|| [
    ("serving", Vec::new(), 9, Vec::new()),
    ("draining", acts(&["planDrain(1)"]), 9, Vec::new()),
    ("issued", ISSUED.clone(), 11, Vec::new()),
    ("transferred", TRANSFERRED.clone(), 12, vec![edit(EMAX_FOUR)]),
    ("targetBumped", [&TRANSFERRED[..], &acts(&[
        r#"restartRecords("h2")"#, "restartReady(2)", "restartReport1(2)", "restartBump(2)", "decideAny", "reply(2)",
    ])].concat(), 11, vec![edit(EMAX_FOUR)]),
]);
/// Each pair names a root of [`HANDOFF_ROOTS`] and the witness its search reaches past that root's prefix.
#[rustfmt::skip]
pub const HANDOFF_REACHES: [(&str, &str); 8] = [
    ("issued", "witnessHandoffFb"), ("targetBumped", "witnessTakeoverOverTargetBump"),
    ("issued", "witnessTransferUnknownThenRestart"), ("issued", "witnessTransferRefusedThenRestart"),
    ("issued", "witnessLaterAttemptCommands"), ("transferred", "witnessTargetCommands"),
    ("transferred", "witnessArmRereadRefused"), ("targetBumped", "witnessArmReport2Refused"),
];

pub(super) fn declared(
    name: impl Into<String>,
    invariant: &str,
    mutations: Vec<(String, String)>,
    extra: String,
) -> CaseFields {
    CaseFields {
        family: "tenure".into(),
        invariant: Some(invariant.into()),
        mutations,
        extra,
        ..CaseFields::new(name)
    }
}

pub(super) fn directed(mut f: CaseFields, recipe: &[String]) -> CaseFields {
    f.recipe = recipe.to_vec();
    f.settings.insert("BOUND".into(), recipe.len().to_string());
    f
}

pub(super) fn violated(mut f: CaseFields, trace: usize) -> Result<Case, Refusal> {
    f.expected = Expected::Violation;
    f.trace = Some(Integer::from(trace));
    Case::try_from(f)
}

pub(super) fn found<'t, T>(
    rows: &'t [T],
    key: impl Fn(&T) -> &str,
    case: &str,
    what: &str,
    name: &str,
) -> Result<&'t T, Refusal> {
    let row = rows.iter().find(|row| key(row) == name);
    row.ok_or_else(|| Refusal(format!("{case}: the {what} hold no row {name}")))
}

/// `first_edit` returns the refusal of [`found`] when `mutants` hold no row named `name`.
/// `first_edit` returns the refusal `<case>: the model mutant <name> holds no replacement` when that row's replacement list is empty.
pub(super) fn first_edit(
    mutants: &[ModelMutant],
    case: &str,
    name: &str,
) -> Result<(String, String), Refusal> {
    let mutant = found(mutants, |mutant| mutant.name(), case, "model mutants", name)?;
    let refusal = || {
        Refusal(format!(
            "{case}: the model mutant {name} holds no replacement"
        ))
    };
    let first = mutant.replacements().first().copied();
    first.map(edit).ok_or_else(refusal)
}

fn searched(
    root: &HandoffRoot,
    case: String,
    invariant: &str,
    suffix: String,
) -> Result<(CaseFields, usize), Refusal> {
    let (_, prefix, turns, mutations) = root;
    let bound = bounded(&case, prefix.len(), *turns)?;
    let extra = format!(
        "{HANDOFF_INIT}{}{suffix}",
        prefixed(prefix, Some("handoffStep"))
    );
    let mut f = declared(case, invariant, mutations.clone(), extra);
    f.step = Some("prefixed".into());
    f.settings.insert("BOUND".into(), bound.to_string());
    Ok((f, bound))
}

/// If a named row is missing, `handoff_cases` returns a `Refusal` naming the case, table, and row.
/// `handoff_cases` returns the refusal of [`first_edit`] when the model mutant `target-activates-on-read` holds no replacement.
pub fn handoff_cases(
    roots: &[HandoffRoot],
    reaches: &[(&str, &str)],
    runs: &[HandoffRun],
    mutants: &[HandoffMutant],
    reclaim_mutants: &[ReclaimMutant],
    model_mutants: &[ModelMutant],
) -> Result<Vec<Case>, Refusal> {
    let mut cases = Vec::new();
    for root in roots {
        let case = format!("tenure-handoff-{}", root.0);
        let (mut f, bound) = searched(root, case, "safety", String::new())?;
        f.depth = Some(Depth::after(&Integer::from(bound)));
        cases.push(Case::try_from(f)?);
    }
    for &(root_name, witness) in reaches {
        let case = format!("tenure-handoff-reach-{witness}");
        let root = found(roots, |row| row.0, &case, "handoff roots", root_name)?;
        let unreached = format!("  val unreached = not({witness})\n");
        let (mut f, _) = searched(root, case, "unreached", unreached)?;
        f.expected = Expected::Violation;
        f.after = Some(Integer::from(root.1.len() + 1));
        cases.push(Case::try_from(f)?);
    }
    for (name, recipe, end, mutations) in runs {
        let len = recipe.len();
        let safety =
            format!("{HANDOFF_INIT}  val runSafety = safety and (turn == {len} implies ({end}))\n");
        let run = declared(
            format!("tenure-run-{name}"),
            "runSafety",
            mutations.clone(),
            safety,
        );
        cases.push(Case::try_from(directed(run, recipe))?);
        let witness = format!("{HANDOFF_INIT}  val runWitness = not(turn == {len} and ({end}))\n");
        let reached = declared(
            format!("tenure-run-{name}-reached"),
            "runWitness",
            mutations.clone(),
            witness,
        );
        cases.push(violated(directed(reached, recipe), len + 1)?);
    }
    let control_case = "tenure-run-handoffTargetAttachEndsBeforeCommit-skips-own-attach";
    let ended_run = "handoffTargetAttachEndsBeforeCommit";
    let (_, recipe, end, _) = found(runs, |row| row.0, control_case, "handoff runs", ended_run)?;
    let reads = "reclaim-restart-reads-ended-own-attach";
    let (.., edits) = found(
        reclaim_mutants,
        |row| row.0,
        control_case,
        "reclaim mutants",
        reads,
    )?;
    let len = recipe.len();
    let extra = format!("{HANDOFF_INIT}  val targetEnd = turn == {len} implies ({end})\n");
    let control = declared(control_case, "targetEnd", edits.clone(), extra);
    cases.push(violated(directed(control, recipe), len + 1)?);
    for (name, invariant, recipe, mutations) in mutants {
        let f = declared(
            format!("tenure-mutant-{name}"),
            invariant,
            mutations.clone(),
            HANDOFF_INIT.into(),
        );
        cases.push(violated(directed(f, recipe), recipe.len() + 1)?);
    }
    let serves_case = "tenure-mutant-handoff-target-serves-on-read";
    let on_read = first_edit(model_mutants, serves_case, "target-activates-on-read")?;
    let confirmed = CONFIRMED.replace("rec.e == q.n + 1))\n", "rec.e == q.n))\n");
    let mutations = vec![on_read, edit(ON_READ), (CONFIRMED.into(), confirmed)];
    let f = declared(
        serves_case,
        "OwnBumpBeforeFB",
        mutations,
        HANDOFF_INIT.into(),
    );
    cases.push(violated(
        directed(f, &TARGET_ON_READ),
        TARGET_ON_READ.len() + 1,
    )?);
    Ok(cases)
}
