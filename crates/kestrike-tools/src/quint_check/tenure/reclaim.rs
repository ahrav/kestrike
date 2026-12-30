//! A reclaim recipe lists model actions in execution order from `reclaimInit`.

use std::sync::LazyLock;

use super::handoff::edit;
use super::head::{OWNER_ALONE, Replacement, TAKEOVER_HOLDER, arm, fence};
use super::runs::REUSED_KEY;

pub const TAKEOVER_IGNORES_E: Replacement = (
    "bumpHolds(r, s) and s.standby == r.to",
    "r.g == s.g and r.active == s.active and r.owner == s.owner and s.standby == r.to",
);
pub const HOSTS_LINE: &str = "pure val HOSTS = Set(\"h1\", \"h2\", \"h3\")";

/// `hosts(3)` gives the model's own host set, so its edit leaves the text unchanged.
pub fn hosts(n: u64) -> (String, String) {
    let names: Vec<String> = (1..=n).map(|i| format!("\"h{i}\"")).collect();
    (
        HOSTS_LINE.to_owned(),
        format!("pure val HOSTS = Set({})", names.join(", ")),
    )
}

pub fn constant(name: &str, old: u64, new: u64) -> (String, String) {
    (
        format!("pure val {name} = {old}"),
        format!("pure val {name} = {new}"),
    )
}

pub const RECLAIM_INIT: &str = "  action caseInit = reclaimInit\n";
#[rustfmt::skip]
pub const RECLAIM_INVARIANTS: [&str; 10] = [
    "safety", "EndedAttachNeverRetires", "EndedGrantsNothing", "EndedPreemptSparesLiveAttach", "EndOrder",
    "EndedHoldsNoRole", "HistoryBound", "AttachAfterGone", "EndedOwnerServesNothing", "EndedOwnerKeepsNothing",
];

/// The definition of `reclaimSafety`, the conjunction of [`RECLAIM_INVARIANTS`], for a case's `extra`.
pub fn reclaim_safety() -> String {
    format!(
        "  val reclaimSafety = {}\n",
        RECLAIM_INVARIANTS.join(" and ")
    )
}

/// `p` is the process number of host `h`'s takeover.
#[rustfmt::skip]
pub fn r_takeover(h: &str, p: u64) -> Vec<String> {
    vec![
        format!("takeoverStart(\"{h}\")"), "decideAny".into(), format!("reply({p})"), format!("takeoverReport1({p})"),
        format!("takeoverPreempt({p})"), format!("restartReport2({p})"),
    ]
}

/// `p` is the process number of host `h`'s takeover.
#[rustfmt::skip]
pub fn r_cas(h: &str, p: u64) -> Vec<String> {
    vec![format!("takeoverStart(\"{h}\")"), "decideAny".into(), format!("reply({p})")]
}

pub fn r_fenced_takeover(set: &[&str], h: &str, p: u64) -> Vec<String> {
    [fence(set), r_takeover(h, p)].concat()
}

pub fn r_fenced_cas(set: &[&str], h: &str, p: u64) -> Vec<String> {
    [fence(set), r_cas(h, p)].concat()
}

/// `i` is the number of an attach entry.
pub fn r_end(i: u64) -> Vec<String> {
    vec![format!("endRead({i})"), format!("endWrite({i})")]
}

/// `i` is the number of an attach entry.
#[rustfmt::skip]
pub fn r_attach(h: &str, i: u64) -> Vec<String> {
    vec![format!("recordAttach(\"{h}\")"), format!("attachRequest({i}, true)"), format!("enroll({i})")]
}

/// `i` is the number of an attach entry.
#[rustfmt::skip]
pub fn r_reclaim(i: u64) -> Vec<String> {
    vec![
        "reportPoll".into(), format!("dropPair({i})"), format!("detachRequest({i})"), format!("detachDone({i})"),
        format!("markGone({i})"),
    ]
}

#[rustfmt::skip]
pub fn r_reclaim_deposed(i: u64) -> Vec<String> {
    vec!["reportPoll".into(), format!("dropPair({i})"), format!("markGone({i})")]
}

/// `action` must occur in `recipe`; a failed lookup panics with `name` and `action`.
pub(super) fn position(name: &str, recipe: &[String], action: &str) -> usize {
    let found = recipe.iter().position(|a| a == action);
    found.unwrap_or_else(|| panic!("{name}: its recipe holds no action {action}"))
}

pub static FOUR: LazyLock<Vec<(String, String)>> = LazyLock::new(|| vec![hosts(4)]);
#[rustfmt::skip]
pub static RECLAIM_ROOTS_PAUSED: LazyLock<Vec<String>> = LazyLock::new(|| [
    r_fenced_cas(&["h1"], "h2", 2).as_slice(), &["nameStandby(\"h3\")"].map(String::from), &r_fenced_takeover(&["h2"], "h3", 3),
].concat());
#[rustfmt::skip]
pub static PAUSED_ENDED: LazyLock<Vec<String>> = LazyLock::new(|| RECLAIM_ROOTS_PAUSED.clone());
#[rustfmt::skip]
pub static LATE_REGISTER: LazyLock<Vec<String>> = LazyLock::new(|| [
    PAUSED_ENDED.as_slice(), &["reportPoll", "dropPair(2)", "takeoverReport1(2)", "reportPoll"].map(String::from),
].concat());
#[rustfmt::skip]
pub static REGISTERED_ENDED: LazyLock<Vec<String>> = LazyLock::new(|| [
    r_fenced_cas(&["h1"], "h2", 2).as_slice(), &["takeoverReport1(2)", "nameStandby(\"h3\")"].map(String::from), &r_fenced_takeover(&["h2"], "h3", 3),
].concat());
#[rustfmt::skip]
pub static REATTACHED: LazyLock<Vec<String>> = LazyLock::new(|| [
    PAUSED_ENDED.as_slice(),
    &[
        "takeoverReport1(2)", "reportPoll", "endedPreempt(\"h2\")", "endedPreemptLands(true)", "endedPreempt(\"h2\")",
    ].map(String::from),
    &r_reclaim_deposed(2), &r_attach("h2", 4), &["nameStandby(\"h2\")"].map(String::from), &r_fenced_takeover(&["h3"], "h2", 4),
].concat());
#[rustfmt::skip]
pub static ENDED_PREDECESSOR: LazyLock<Vec<String>> = LazyLock::new(|| [
    r_fenced_cas(&["h1", "h3"], "h2", 2).as_slice(), &["takeoverCrash(2)"].map(String::from),
].concat());
#[rustfmt::skip]
pub static RACED: LazyLock<Vec<String>> = LazyLock::new(|| [
    "endRead(3)", "nameStandby(\"h3\")", "endWrite(3)",
].map(String::from).into());
/// Both takeover starts of `h2` read the same record. The store commits request 2, and `dropPair(1)` drops the pair
/// of `h1` while request 3 stays outstanding.
#[rustfmt::skip]
pub static SECOND_START_OUTLIVES_MARK: LazyLock<Vec<String>> = LazyLock::new(|| [
    fence(&["h1", "h3"]).as_slice(),
    &["takeoverStart(\"h2\")", "takeoverStart(\"h2\")", "decideOf(2)"].map(String::from), &r_takeover("h2", 2)[2..],
    &["reportPoll", "dropPair(1)"].map(String::from),
].concat());
/// The reply of request 2 times out ahead of the second start. The store commits request 3, and `dropPair(1)` drops
/// the pair of `h1` while request 2 stays outstanding.
#[rustfmt::skip]
pub static TIMED_OUT_START_OUTLIVES_MARK: LazyLock<Vec<String>> = LazyLock::new(|| [
    fence(&["h1", "h3"]).as_slice(),
    &["takeoverStart(\"h2\")", "timeout(2)", "takeoverStart(\"h2\")", "decideOf(3)"].map(String::from),
    &r_takeover("h2", 3)[2..], &["reportPoll", "dropPair(1)"].map(String::from),
].concat());
#[rustfmt::skip]
pub static RESTART_ENDED_BEFORE_REPORT_1: LazyLock<Vec<String>> = LazyLock::new(|| [
    fence(&["h1"]).as_slice(),
    &[
        "takeoverStart(\"h2\")", "decideAny", "timeout(2)", "restartRecords(\"h2\")", "restartReady(3)",
        "nameStandby(\"h3\")", "fenceEnd(\"h2\")", "restartReport1(3)",
    ].map(String::from),
].concat());
#[rustfmt::skip]
pub static TAKEOVER_ENDED_BEFORE_REPORT_1: LazyLock<Vec<String>> = LazyLock::new(|| [
    r_fenced_cas(&["h1"], "h2", 2).as_slice(), &["nameStandby(\"h3\")", "fenceEnd(\"h2\")", "takeoverReport1(2)"].map(String::from),
].concat());
/// `h2`'s takeover behind the fence of `set` stands outstanding while the end of `h2`'s first attach lands, the
/// attach is reclaimed and `h2` attaches again; the CAS then commits over the unenrolled new attach.
#[rustfmt::skip]
pub fn stale_cas(set: &[&str]) -> Vec<String> {
    [
        ["nameStandby(\"h3\")", "endRead(2)", "nameStandby(\"h2\")"].map(String::from).as_slice(),
        &fence(set),
        &["takeoverStart(\"h2\")", "endWrite(2)"].map(String::from),
        &r_reclaim(2),
        &[
            "recordAttach(\"h2\")", "attachRequest(4, true)", "decideAny", "reply(2)", "takeoverReport1(2)",
        ].map(String::from),
    ].concat()
}
pub static STALE_CAS: LazyLock<Vec<String>> = LazyLock::new(|| stale_cas(&["h1", "h3"]));
#[rustfmt::skip]
pub static FAILED_LATE: LazyLock<Vec<String>> = LazyLock::new(|| [
    r_end(3).as_slice(), &["recordAttach(\"h4\")", "attachRequest(4, false)"].map(String::from), &r_end(4),
    &["lateLand(4)", "readListing", "pollEntries", "enroll(4)"].map(String::from),
].concat());
#[rustfmt::skip]
pub static STALE_CAS_RECOVERY: LazyLock<Vec<String>> = LazyLock::new(|| {
    let stale = stale_cas(&["h1"]);
    let commit = position("STALE_CAS_RECOVERY", &stale, "decideAny");
    [
        &stale[..commit], &["enroll(4)".to_owned()], &stale[commit..], &["nameStandby(\"h3\")".to_owned()],
        &r_fenced_takeover(&["h2"], "h3", 3),
    ].concat()
});
/// `h2`'s takeover behind the fence of `set` commits with its reply lost after `h2` attached again, and `h2`'s
/// restart under the new attach takes the lineage arm through its reread.
#[rustfmt::skip]
pub fn rekeyed(set: &[&str]) -> Vec<String> {
    let stale = stale_cas(set);
    [
        &stale[..position("REKEYED", &stale, "decideAny")],
        &[
            "enroll(4)", "decideAny", "timeout(2)", "restartRecords(\"h2\")", "restartReady(3)", "restartReport1(3)",
            "restartBump(3)", "decideAny", "reply(3)", "restartRegister(3)", "restartReread(3)",
        ].map(String::from),
    ].concat()
}
pub static REKEYED: LazyLock<Vec<String>> = LazyLock::new(|| rekeyed(&["h1", "h3"]));
/// [`REKEYED`] behind the owner's fence alone: `h3` stays attached for its later takeover, and each case over it
/// carries [`OWNER_ALONE`].
pub static REKEYED_ALONE: LazyLock<Vec<String>> = LazyLock::new(|| rekeyed(&["h1"]));
#[rustfmt::skip]
pub static REKEYED_POLL: LazyLock<Vec<String>> = LazyLock::new(|| [
    REKEYED.as_slice(),
    &["restartLineagePreempt(3)", "readListing", "pollEntries", "restartReport2(3)"].map(String::from),
].concat());
#[rustfmt::skip]
pub static REKEYED_SUCCESSOR: LazyLock<Vec<String>> = LazyLock::new(|| [
    REKEYED_ALONE.as_slice(), &["restartLineagePreempt(3)", "nameStandby(\"h3\")"].map(String::from), &r_fenced_takeover(&["h2"], "h3", 4),
].concat());
#[rustfmt::skip]
pub static REKEYED_OLDER: LazyLock<Vec<String>> = LazyLock::new(|| [
    REKEYED_ALONE.as_slice(), &["nameStandby(\"h3\")"].map(String::from), &r_fenced_takeover(&["h2"], "h3", 4),
].concat());
pub const TENURE_KEY_REKEYS: &str =
    "\n      .union(rc.rekeys.filter(x => x._1 == h).map(x => (x._2, x._4)))";
pub const DEPOSED_REKEYS: &str = concat!(
    "\n        .union(rc.rekeys.filter(x => reached.exists(r => x._2 == r._1 and x._4 < r._2))",
    ".map(x => (x._3, x._4)))",
);
#[rustfmt::skip]
pub static REATTACHED_UNENROLLED: LazyLock<Vec<String>> = LazyLock::new(|| [
    RACED.as_slice(), &["reportPoll"].map(String::from), &r_reclaim(3)[1..],
    &["recordAttach(\"h3\")", "attachRequest(4, true)", "takeoverStart(\"h3\")"].map(String::from),
].concat());
#[rustfmt::skip]
pub static UNREGISTERED_PREEMPT: LazyLock<Vec<String>> = LazyLock::new(|| [
    r_fenced_cas(&["h1"], "h2", 2).as_slice(), &["takeoverReport1(2)", "nameStandby(\"h3\")"].map(String::from), &r_fenced_takeover(&["h2"], "h3", 3),
    &["reportPoll", "endedPreempt(\"h2\")", "endedPreemptLands(true)", "takeoverPreempt(2)"].map(String::from),
].concat());
#[rustfmt::skip]
pub static ENDED_ARM: LazyLock<Vec<String>> = LazyLock::new(|| [
    "nameStandby(\"h3\")", "endRead(2)", "nameStandby(\"h2\")", "fenceEnd(\"h1\")", "fenceMark(\"h1\")", "fenceEnd(\"h3\")", "fenceMark(\"h3\")",
    "takeoverStart(\"h2\")", "decideAny", "timeout(2)",
    "restartRecords(\"h2\")", "restartReady(3)", "restartReport1(3)", "restartBump(3)", "decideAny", "reply(3)",
    "restartRegister(3)", "endWrite(2)", "restartReread(3)",
].map(String::from).into());
#[rustfmt::skip]
pub static UNREGISTERED_ARM: LazyLock<Vec<String>> = LazyLock::new(|| [
    r_takeover("h2", 2).as_slice(), &["nameStandby(\"h3\")"].map(String::from), &r_cas("h3", 3),
    &["takeoverReport1(3)", "nameStandby(\"h1\")"].map(String::from), &r_cas("h1", 4),
    &[
        "takeoverReport1(4)", "takeoverPreempt(4)", "nameStandby(\"h2\")", "takeoverStart(\"h2\")", "decideAny",
        "timeout(5)", "observe(2, \"laterTenure\")", "restartRecords(\"h2\")", "restartReady(6)", "restartReport1(6)",
        "restartBump(6)", "decideAny", "reply(6)", "restartRegister(6)", "restartReread(6)", "takeoverPreempt(3)",
        "restartLineagePreempt(6)",
    ].map(String::from),
].concat());
#[rustfmt::skip]
pub static PAIR_DROPPED_ARM: LazyLock<Vec<String>> = LazyLock::new(|| [
    [
        "fenceEnd(\"h1\")", "fenceMark(\"h1\")", "takeoverStart(\"h2\")", "decideAny", "timeout(2)", "restartRecords(\"h2\")", "restartReady(3)",
        "restartReport1(3)", "restartBump(3)", "decideAny", "reply(3)", "restartRegister(3)", "restartReread(3)",
        "nameStandby(\"h3\")",
    ].map(String::from).as_slice(),
    &r_fenced_takeover(&["h2"], "h3", 4),
    &["reportPoll", "dropPair(1)", "restartLineagePreempt(3)", "restartReport2(3)"].map(String::from),
].concat());
pub const UNREGISTERED_ARM_END: &str = concat!(
    "procs.get(6).phase == \"refused\" and fencing.contains(6) and holder == \"h1\" ",
    "and not(rc.regs.contains(\"h2\")) and preempts.contains((\"h3\", \"h2\", true)) ",
    "and not(retired.contains(\"v1\"))",
);
#[rustfmt::skip]
pub static LISTED_KEY_REMOVED_ARM: LazyLock<Vec<String>> = LazyLock::new(|| [
    r_takeover("h2", 2).as_slice(), &["nameStandby(\"h3\")"].map(String::from), &r_cas("h3", 3),
    &["takeoverReport1(3)", "nameStandby(\"h1\")"].map(String::from), &r_cas("h1", 4),
    &["takeoverReport1(4)", "takeoverPreempt(4)", "nameStandby(\"h2\")"].map(String::from), &r_cas("h2", 5),
    &[
        "takeoverReport1(5)", "takeoverCrash(5)", "observe(2, \"laterTenure\")", "restartRecords(\"h2\")",
        "restartReady(6)", "restartReport1(6)", "restartBump(6)", "decideAny", "reply(6)", "takeoverPreempt(3)",
        "restartRegister(6)", "restartReread(6)", "restartLineagePreempt(6)",
    ].map(String::from),
].concat());
pub const LISTED_KEY_REMOVED_END: &str = concat!(
    "procs.get(6).phase == \"refused\" and procs.get(6).registered and holder == \"h1\" ",
    "and not(rc.regs.contains(\"h2\")) and rc.rereads == Set((6, true)) ",
    "and preempts.contains((\"h3\", \"h2\", true)) and not(retired.contains(\"v1\"))",
);
pub const UNREGISTERED_END: &str = concat!(
    "procs.get(2).phase == \"refused\" and not(preempts.exists(x => x._1 == \"h2\")) and holder == \"h3\" ",
    "and not(retired.contains(\"v1\"))",
);
#[rustfmt::skip]
pub static MISSING_OWNER: LazyLock<Vec<String>> = LazyLock::new(|| [
    [
        "nameStandby(\"h3\")", "endRead(2)", "nameStandby(\"h2\")", "fenceEnd(\"h1\")", "fenceMark(\"h1\")", "fenceEnd(\"h3\")", "fenceMark(\"h3\")",
        "takeoverStart(\"h2\")", "endWrite(2)",
    ].map(String::from).as_slice(),
    &r_reclaim(2)[..4], &["decideAny", "reply(2)", "readListing", "pollEntries"].map(String::from),
].concat());
#[rustfmt::skip]
pub static ENDED_BEFORE_REPORT_2: LazyLock<Vec<String>> = LazyLock::new(|| [
    ["endRead(3)", "nameStandby(\"h3\")"].map(String::from).as_slice(), &r_fenced_cas(&["h1", "h2"], "h3", 2),
    &["takeoverReport1(2)", "takeoverPreempt(2)", "endWrite(3)", "restartReport2(2)"].map(String::from),
].concat());
#[rustfmt::skip]
pub static OWNER_ENDED: LazyLock<Vec<String>> = LazyLock::new(|| [
    ["endRead(3)", "nameStandby(\"h3\")"].map(String::from).as_slice(), &r_fenced_takeover(&["h1", "h2"], "h3", 2),
    &["endWrite(3)", "readListing", "pollEntries"].map(String::from),
].concat());
#[rustfmt::skip]
pub static FOREIGN_POLL: LazyLock<Vec<String>> = LazyLock::new(|| [
    "foreignAttach(\"v1\", false)", "readListing", "pollEntries",
].map(String::from).into());
pub static DEPOSED_SERVING: LazyLock<Vec<String>> = LazyLock::new(|| {
    let last = position("DEPOSED_SERVING", &REUSED_KEY, "restartReport2(2)");
    REUSED_KEY[..=last].to_vec()
});
#[rustfmt::skip]
pub static SUPERSEDED_POLL: LazyLock<Vec<String>> = LazyLock::new(|| [
    ["readListing", "planDrain(1)", "transferStart(1)", "decideAny", "transferReply(1)", "nameStandby(\"h1\")"]
        .map(String::from).as_slice(),
    &r_fenced_cas(&["h2", "h3"], "h1", 2), &["any { pollEntries, pollSuperseded }"].map(String::from),
].concat());
pub static RECLAIMED_3: LazyLock<Vec<String>> = LazyLock::new(|| [r_end(3), r_reclaim(3)].concat());
#[rustfmt::skip]
pub static RACING_POLL: LazyLock<Vec<String>> = LazyLock::new(|| [
    r_end(3).as_slice(),
    &["readListing", "recordAttach(\"h4\")", "attachRequest(4, true)", "pollEntries"].map(String::from),
].concat());

pub fn processes(n: u64) -> Vec<(String, String)> {
    vec![constant("EMAX", 3, n), constant("REQUESTS", 4, n)]
}

#[rustfmt::skip]
pub static DROPPED_KEY_HOLDER: LazyLock<Vec<String>> = LazyLock::new(|| [
    r_cas("h2", 2).as_slice(), &["takeoverReport1(2)", "nameStandby(\"h3\")"].map(String::from), &r_takeover("h3", 3),
    &["nameStandby(\"h2\")"].map(String::from), &r_cas("h2", 4), &["nameStandby(\"h1\")"].map(String::from),
    &r_takeover("h1", 5), &r_end(2),
    &[
        "endedPreempt(\"h2\")", "endedPreemptLands(true)", "reportPoll", "dropPair(2)", "takeoverReport1(4)",
        "takeoverPreempt(2)",
    ].map(String::from),
].concat());
#[rustfmt::skip]
pub static DROPPED_KEY_RESTART: LazyLock<Vec<String>> = LazyLock::new(|| [
    DROPPED_KEY_HOLDER.as_slice(),
    &[
        "reportPoll", "observe(1, \"laterTenure\")", "restartRecords(\"h1\")", "restartReady(6)", "restartReport1(6)",
    ].map(String::from),
].concat());
#[rustfmt::skip]
pub static ENDED_PREEMPT_MOVES: LazyLock<Vec<String>> = LazyLock::new(|| [
    r_cas("h2", 2).as_slice(), &["takeoverReport1(2)", "nameStandby(\"h1\")"].map(String::from), &r_cas("h1", 3),
    &["nameStandby(\"h3\")"].map(String::from), &r_takeover("h3", 4), &["nameStandby(\"h1\")"].map(String::from),
    &r_takeover("h1", 5), &r_end(2),
    &["endedPreempt(\"h2\")", "takeoverPreempt(2)", "takeoverReport1(3)", "endedPreemptLands(true)"].map(String::from),
].concat());
pub static REJUDGED_HOLDER: LazyLock<Vec<String>> = LazyLock::new(|| {
    let moves = ENDED_PREEMPT_MOVES.as_slice();
    let cut = position("REJUDGED_HOLDER", moves, "takeoverPreempt(2)") + 1;
    let (head, tail) = moves.split_at(cut);
    let status = ["statusDeposition(false)".to_owned()];
    [head, &status, tail, &["reportPoll".to_owned()]].concat()
});
pub const REJUDGED_HOLDER_END: &str = concat!(
    "ev.act == \"reportPoll\" and rc.absent == Set() and procs.get(5).phase == \"withdrawn\" ",
    "and holder == \"h1\" and observations.exists(o => o._1 == 5 and o._2 == \"judged\") ",
    "and not(retired.contains(\"v1\"))",
);
pub const RECORDED: &str = "val recorded = if (own and owning.size() > 0)";
#[rustfmt::skip]
pub static DRAINING_OWNER_ENDED: LazyLock<Vec<String>> = LazyLock::new(|| [
    ["endRead(3)", "nameStandby(\"h3\")"].map(String::from).as_slice(), &r_fenced_takeover(&["h1", "h2"], "h3", 2),
    &["planDrain(2)", "endWrite(3)", "readListing", "pollEntries"].map(String::from),
].concat());
#[rustfmt::skip]
pub static DRAIN_LOSS: LazyLock<Vec<String>> = LazyLock::new(|| [
    DEPOSED_SERVING.as_slice(), &["planDrain(4)", "reportPoll"].map(String::from),
].concat());
#[rustfmt::skip]
pub static DRAIN_STATUS: LazyLock<Vec<String>> = LazyLock::new(|| [
    "planDrain(1)", "statusDeposition(true)",
].map(String::from).into());
#[rustfmt::skip]
pub static DRAIN_OBSERVE: LazyLock<Vec<String>> = LazyLock::new(|| [
    "planDrain(1)", "observe(1, \"newerFence\")",
].map(String::from).into());
pub static OWN_KEY_ENDED: LazyLock<Vec<String>> = LazyLock::new(|| {
    let serving = DEPOSED_SERVING.as_slice();
    let read = position("OWN_KEY_ENDED", serving, "takeoverReport1(2)") + 1;
    let write = position("OWN_KEY_ENDED", serving, "restartReport2(4)") + 1;
    let (end_read, end_write) = (["endRead(1)".to_owned()], ["endWrite(1)".to_owned()]);
    let parts = [
        &serving[..read],
        &end_read,
        &serving[read..write],
        &end_write,
        &serving[write..],
    ];
    parts.concat()
});
#[rustfmt::skip]
pub static SELF_PREEMPT_UNREGISTERED: LazyLock<Vec<String>> = LazyLock::new(|| [
    [
        "midTenure(1, \"reset\", true)", "restartRecords(\"h1\")", "land", "restartReady(2)", "restartReport1(2)",
        "restartBump(2)", "decideAny", "reply(2)",
    ].map(String::from).as_slice(),
    &r_fenced_takeover(&["h1", "h3"], "h2", 3), &["restartPreempt(2, false)"].map(String::from),
].concat());
pub const SELF_PREEMPT_END: &str = concat!(
    "procs.get(2).phase == \"refused\" and fencing.contains(2) and queued == 1 ",
    "and preempts == Set((\"h2\", \"h1\", true)) and holder == \"h2\" and fb.keys().contains(3) ",
    "and not(retired.contains(\"v1\"))",
);
#[rustfmt::skip]
pub static SELF_PREEMPT_NON_HOLDER: LazyLock<Vec<String>> = LazyLock::new(|| [
    [
        "midTenure(1, \"reset\", true)", "restartRecords(\"h1\")", "land", "restartReady(2)", "restartReport1(2)",
        "restartBump(2)", "decideAny", "reply(2)",
    ].map(String::from).as_slice(),
    &r_takeover("h2", 3), &["nameStandby(\"h1\")"].map(String::from), &r_cas("h1", 4),
    &["takeoverReport1(4)"].map(String::from),
].concat());
pub const NON_HOLDER_PREEMPT_END: &str = concat!(
    "procs.get(2).phase == \"refused\" and not(fb.keys().contains(2)) and rc.regs == Set(\"h2\") ",
    "and holder == \"h2\" and queued == 0 ",
    "and preempts == Set((\"h2\", \"h1\", true), (\"h1\", \"h1\", true)) ",
    "and procs.get(4).phase == \"reported\" and not(retired.contains(\"v1\"))",
);
pub const SELF_PREEMPT_UNREGISTERS: &str =
    "rc' = if (issuerKept and (unregisters or holder != q.key))";
pub const NON_HOLDER_UNREGISTERS_END: &str = concat!(
    "procs.get(2).phase == \"preempted\" and rc.regs == Set(\"h2\") and holding ",
    "and holder == \"h2\" and queued == 1 ",
    "and preempts == Set((\"h2\", \"h1\", true), (\"h1\", \"h1\", true)) ",
    "and procs.get(4).phase == \"reported\" and not(retired.contains(\"v1\"))",
);
pub const SELF_PREEMPT_RELEASES: &str =
    "val releases = issuerKept and unregisters and holder == q.key";
#[rustfmt::skip]
pub static ABSENT_THEN_TAKEOVER: LazyLock<Vec<String>> = LazyLock::new(|| [
    r_end(3).as_slice(), &["reportPoll"].map(String::from), &fence(&["h1"]),
    &["fenceMark(\"h3\")"].map(String::from), &r_takeover("h2", 2),
].concat());
#[rustfmt::skip]
pub static PAUSED_ABSENT_REGISTERED: LazyLock<Vec<String>> = LazyLock::new(|| [
    RECLAIM_ROOTS_PAUSED.as_slice(), &["reportPoll", "takeoverReport1(2)"].map(String::from),
].concat());

/// The model's initial state holds the attach entry of `h3`, so the loop's hops write attach actions from `h4`
/// onward.
pub fn chain(depth: u32) -> Vec<String> {
    let mut recipe = [
        r_fenced_cas(&["h1"], "h2", 2),
        vec!["takeoverCrash(2)".into()],
    ]
    .concat();
    for k in 3..=depth {
        let (host, k) = (format!("h{k}"), u64::from(k));
        if k > 3 {
            recipe.extend(r_attach(&host, k));
        }
        recipe.push(format!("nameStandby(\"{host}\")"));
        recipe.extend(r_fenced_cas(&[&format!("h{}", k - 1)], &host, k));
        recipe.push(format!("takeoverCrash({k})"));
    }
    let last = u64::from(depth) + 1;
    let host = format!("h{last}");
    recipe.extend(r_attach(&host, last));
    recipe.push(format!("nameStandby(\"{host}\")"));
    recipe.extend(r_fenced_takeover(&[&format!("h{depth}")], &host, last));
    recipe
}

/// Each hop of `chain(depth)` needs a host beyond `h1`, an attempt beyond the fresh attempt and a request beyond the
/// fresh request. An edit whose new text equals its old text stays in the list.
pub fn chain_settings(depth: u32) -> Vec<(String, String)> {
    let depth = u64::from(depth);
    vec![
        hosts(depth + 1),
        constant("EMAX", 3, depth + 2),
        constant("REQUESTS", 4, depth + 2),
        constant("MAX_EVENTS", 4, depth + 1),
        edit(OWNER_ALONE),
    ]
}

#[rustfmt::skip]
pub static REPLACED: LazyLock<Vec<String>> = LazyLock::new(|| [
    ["nameStandby(\"h3\")"].map(String::from).as_slice(), &r_end(2), &r_reclaim(2), &r_attach("h4", 4),
    &["nameStandby(\"h4\")"].map(String::from), &r_end(3), &r_reclaim(3), &r_attach("h2", 5),
    &["nameStandby(\"h2\")"].map(String::from), &r_end(4), &r_reclaim(4), &r_fenced_takeover(&["h1"], "h2", 2),
].concat());
#[rustfmt::skip]
pub static TRANSFERRED_REATTACH: LazyLock<Vec<String>> = LazyLock::new(|| [
    r_fenced_takeover(&["h1"], "h2", 2).as_slice(), &["nameStandby(\"h3\")"].map(String::from), &r_fenced_takeover(&["h2"], "h3", 3),
    &r_reclaim_deposed(2), &r_attach("h2", 4),
    &["nameStandby(\"h2\")", "planDrain(3)", "transferStart(3)", "decideAny", "transferReply(3)"].map(String::from),
].concat());
#[rustfmt::skip]
pub static KEY_MAP_SPENT: LazyLock<Vec<String>> = LazyLock::new(|| {
    let spent = [4, 5, 6].into_iter().flat_map(|i| [
        "recordAttach(\"h3\")".to_owned(), format!("endRead({i})"), format!("endWrite({i})"),
        format!("detachRequest({i})"), format!("detachDone({i})"), format!("markGone({i})"),
    ]);
    [r_end(3), r_reclaim(3), spent.collect(), vec!["recordAttach(\"h3\")".into()]].concat()
});
#[rustfmt::skip]
pub static DRAIN_DECIDED_PREEMPT: LazyLock<Vec<String>> = LazyLock::new(|| [
    REGISTERED_ENDED.as_slice(), &["planDrain(3)", "endedPreempt(\"h2\")"].map(String::from),
].concat());
#[rustfmt::skip]
pub static DRAIN_DECIDED_PREEMPT_TRANSFERRED: LazyLock<Vec<String>> = LazyLock::new(|| [
    r_cas("h2", 2).as_slice(), &["takeoverReport1(2)", "nameStandby(\"h3\")"].map(String::from), &r_takeover("h3", 3),
    &r_end(2),
    &[
        "nameStandby(\"h1\")", "planDrain(3)", "endedPreempt(\"h2\")", "transferStart(3)", "decideAny",
        "transferReply(3)", "observe(1, \"laterTenure\")", "restartRecords(\"h1\")", "restartReady(4)",
        "restartReport1(4)",
    ].map(String::from),
    &arm(4),
].concat());
pub const ACTIVE_ALONE: Replacement = (
    concat!(
        "def servingPastFb(h: str): bool = procs.keys().exists(p => Set(\"active\", \"draining\").contains(",
        "procs.get(p).phase)",
    ),
    "def servingPastFb(h: str): bool = procs.keys().exists(p => procs.get(p).phase == \"active\"",
);
pub const ISSUABLE: &str = concat!(
    "val issuable = endedKey(k) and k != attachKey(rec.owner) and servingPastFb(rec.owner) ",
    "and not(holding and holder == k)",
);
pub const ENDABLE: &str =
    "val endable = rec.e > 0 and a.host != rec.owner and a.host != rec.standby";
pub const NAME_GUARD: &str =
    "HOSTS.contains(h), h != rec.owner, rec.standby != h, live(h), paired(attachKey(h)),";
pub const NO_END: Replacement = (ENDABLE, "val endable = false");
pub const TAKEOVER_REGISTER: &str = "rc' = if (liveKey(q.key)) takeoverRegister(q.key, p) else rc,";
pub const STALE_REGISTER: [Replacement; 2] = [
    (TAKEOVER_REGISTER, "rc' = withRegister(q.key),"),
    (
        "fencing' = if (liveKey(q.key)) fencing.union(Set(p)) else fencing",
        "fencing' = fencing.union(Set(p))",
    ),
];
pub const UNFENCED: [Replacement; 2] = [
    (
        "def deposed(h: str): bool = newest(h) > 0 and",
        "def deposed(h: str): bool = true or newest(h) > 0 and",
    ),
    (
        "def fenced(h: str): bool = newest(h) > 0 and",
        "def fenced(h: str): bool = true or newest(h) > 0 and",
    ),
];
pub fn stale_register() -> Vec<(String, String)> {
    STALE_REGISTER.map(edit).to_vec()
}
pub fn unfenced() -> Vec<(String, String)> {
    UNFENCED.map(edit).to_vec()
}
/// [`OWNER_ALONE`] as a row's list of model edits.
pub fn owner_alone() -> Vec<(String, String)> {
    vec![edit(OWNER_ALONE)]
}
pub const FENCEABLE: &str = "def fenceable: bool = rec.e > 0 and";
pub const FENCEABLE_STANDBY: &str =
    "live(rec.standby) and paired(attachKey(rec.standby))\n    and not(";
pub const NO_FENCE: Replacement = (FENCEABLE, "def fenceable: bool = false and rec.e > 0 and");
pub static REFUSES_ENDED_HOLDER: LazyLock<Replacement> = LazyLock::new(|| {
    let refuses = format!("{TAKEOVER_HOLDER} and not(endedKey(holder))");
    (TAKEOVER_HOLDER, refuses.leak())
});
/// The roots whose prefix holds a second successor among three hosts: each of their searches carries
/// [`OWNER_ALONE`].
pub const ALONE_ROOTS: [&str; 1] = ["paused"];
/// Each root is its name, its prefix of actions from `reclaimInit`, and the turns allowed past the prefix.
#[rustfmt::skip]
pub static RECLAIM_ROOTS: LazyLock<[(&str, Vec<String>, usize); 4]> = LazyLock::new(|| [
    ("serving", Vec::new(), 10),
    ("takenOver", r_fenced_takeover(&["h1", "h3"], "h2", 2), 10),
    ("ended", [r_fenced_takeover(&["h1", "h3"], "h2", 2), vec!["reportPoll".into(), "dropPair(1)".into()]].concat(), 10),
    ("paused", RECLAIM_ROOTS_PAUSED.clone(), 10),
]);
