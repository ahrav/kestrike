//! READY-COVERS-RECLAIM tests three waits on the host that issued a decided ended-key preempt: the restart's ready
//! step, the takeover's Register and the lineage arm's Register. Each wait has a run whose last step offers the
//! waiting step beside the landing and takes the landing, and a control whose edit removes the wait. The arm's
//! Register waits as it is taken and as it fails, so its run offers both forms, and each form has a control.

use std::sync::LazyLock;

use super::*;

pub const PREEMPT_STANDS: Replacement = (
    concat!(
        "def preemptStands(h: str): bool = (rc.due != \"\" and keyHost(rc.dueBy) == h)\n",
        "    or st.beside.exists(d => keyHost(d._2) == h)",
    ),
    "def preemptStands(h: str): bool = false",
);
pub const READY_WAITS: Replacement = (
    "procs.keys().contains(p), not(preemptStands(procs.get(p).host)),",
    "procs.keys().contains(p),",
);
pub const TAKEOVER_REGISTER_WAITS: Replacement = (
    "    val waits = preemptStands(q.host)\n",
    "    val waits = false\n",
);
pub const ARM_REGISTER_WAITS: Replacement = (
    "val waits = issues and preemptStands(q.host)",
    "val waits = false",
);
pub const ARM_FAILED_REGISTER_WAITS: Replacement = (
    "val waits = registers and preemptStands(q.host)",
    "val waits = false",
);
pub const LANDING_ISSUER: Replacement = (
    "    val takes = effect and rc.regs.contains(rc.dueBy)\n",
    "    val takes = effect\n",
);

/// The landing records the move and leaves the reservation with the key it names.
pub const LANDING_LEAVES_HOLDER: Replacement = (
    "holder' = if (moves) rc.dueBy else holder",
    "holder' = holder",
);
/// The landing moves the reservation and records no move.
pub const LANDING_MOVES_UNRECORDED: Replacement = (
    ".state == \"live\"), moves))) },",
    ".state == \"live\"), false))) },",
);

pub fn unfenced_processes(n: u64) -> Vec<(String, String)> {
    [processes(n), unfenced()].concat()
}

pub fn takeover_unwaited() -> Vec<(String, String)> {
    [unfenced_processes(5), vec![edit(TAKEOVER_REGISTER_WAITS)]].concat()
}

/// `h2`'s takeover captures `h1`'s key at Report #1 and stops. `h1` takes the record back, `h1`'s restart serves,
/// `h2`'s entry ends and `h1` decides the preempt of `h2`'s key. Each host holds one unended process at every
/// step.
#[rustfmt::skip]
pub static DECIDED_PREEMPT: LazyLock<Vec<String>> = LazyLock::new(|| [
    r_cas("h2", 2), acts(&["takeoverReport1(2)", "observe(1, \"laterTenure\")", "nameStandby(\"h1\")"]),
    r_cas("h1", 3),
    acts(&[
        "takeoverReport1(3)", "restartRecords(\"h1\")", "restartReady(4)", "restartReport1(4)", "restartBump(4)",
        "decideAny", "reply(4)", "restartPreempt(4, false)", "restartReport2(4)", "nameStandby(\"h3\")",
    ]),
    fence(&["h2"]), acts(&["endedPreempt(\"h2\")"]),
].concat());
#[rustfmt::skip]
pub static DECIDED_ON_OWN_FENCE: LazyLock<Vec<String>> = LazyLock::new(|| [
    acts(&[
        "planDrain(1)", "transferStart(1)", "decideAny", "transferReply(1)", "restartRecords(\"h2\")",
        "restartReady(2)", "restartReport1(2)", "restartBump(2)", "decideAny", "reply(2)", "restartRegister(2)",
        "restartReread(2)", "nameStandby(\"h1\")",
    ]),
    r_fenced_cas(&["h2", "h3"], "h1", 3),
    acts(&[
        "takeoverReport1(3)", "restartRecords(\"h1\")", "restartReady(4)", "restartReport1(4)", "restartBump(4)",
        "decideAny", "reply(4)", "restartPreempt(4, false)", "restartReport2(4)", "endedPreempt(\"h2\")",
    ]),
].concat());
/// `h2`'s lineage preempt of `h1`'s key lands and unseats `h1`. The deposing status withdraws `h1`'s attempt, and
/// restart 5 reads the records while the decided preempt stands.
#[rustfmt::skip]
pub static RESTART_BEHIND_DECISION: LazyLock<Vec<String>> = LazyLock::new(|| [
    DECIDED_ON_OWN_FENCE.clone(),
    acts(&["restartLineagePreempt(2)", "statusDeposition(false)", "restartRecords(\"h1\")"]),
].concat());
pub const TO_ARM_REGISTER: [&str; 6] = [
    "restartReady(5)",
    "restartReport1(5)",
    "restartBump(5)",
    "decideAny",
    "reply(5)",
    "restartRegister(5)",
];
/// The trace follows [`ENDED_PREEMPT_MOVES`] through `h2`'s stale preempt. Takeover 3 of `h1` stands at the
/// Register step while the preempt that `h1`'s serving takeover decided stands.
pub static TAKEOVER_BEHIND_DECISION: LazyLock<Vec<String>> = LazyLock::new(|| {
    let moves = ENDED_PREEMPT_MOVES.as_slice();
    let cut = position("TAKEOVER_BEHIND_DECISION", moves, "takeoverPreempt(2)");
    moves[..=cut].to_vec()
});
#[rustfmt::skip]
pub static ARM_BEHIND_DECISION: LazyLock<Vec<String>> = LazyLock::new(|| [
    r_cas("h2", 2), acts(&["takeoverReport1(2)", "nameStandby(\"h3\")"]), r_cas("h3", 3),
    acts(&["takeoverReport1(3)", "takeoverPreempt(3)", "observe(1, \"laterTenure\")", "nameStandby(\"h1\")"]),
    r_cas("h1", 4),
    acts(&[
        "takeoverCrash(4)", "restartRecords(\"h1\")", "restartReady(5)", "restartReport1(5)", "restartBump(5)",
        "decideAny", "reply(5)", "nameStandby(\"h3\")",
    ]),
    r_cas("h3", 6), acts(&["takeoverReport1(6)", "nameStandby(\"h1\")"]), r_takeover("h1", 7), r_end(2),
    acts(&["endedPreempt(\"h2\")", "takeoverPreempt(2)"]),
].concat());
#[rustfmt::skip]
pub static REGISTER_AHEAD_OF_DECISION: LazyLock<Vec<String>> = LazyLock::new(|| [
    acts(&["nameStandby(\"h3\")"]), r_cas("h3", 2), acts(&["takeoverReport1(2)", "nameStandby(\"h1\")"]),
    r_cas("h1", 3), acts(&["nameStandby(\"h3\")"]), r_cas("h3", 4),
    acts(&["takeoverReport1(4)", "takeoverPreempt(4)", "nameStandby(\"h2\")"]), r_cas("h2", 5),
    acts(&["takeoverReport1(5)", "nameStandby(\"h3\")"]), r_cas("h3", 6), acts(&["nameStandby(\"h1\")"]),
    r_takeover("h1", 7), acts(&["takeoverReport1(6)", "takeoverPreempt(2)", "takeoverReport1(3)"]), r_end(2),
    acts(&["endedPreempt(\"h2\")", "takeoverPreempt(5)", "endedPreemptLands(true)"]),
].concat());

/// The landing of the preempt of `rc.due` ends the wait on the one beside it too.
pub const FIRST_LANDING_ENDS_BOTH: Replacement = (
    "    or st.beside.exists(d => keyHost(d._2) == h)\n",
    "    or (rc.due != \"\" and st.beside.exists(d => keyHost(d._2) == h))\n",
);
/// The landing of the preempt beside ends the wait on the one of `rc.due` too.
pub const BESIDE_LANDING_ENDS_BOTH: Replacement = (
    "= (rc.due != \"\" and keyHost(rc.dueBy) == h)\n",
    "= (rc.due != \"\" and st.beside != Set() and keyHost(rc.dueBy) == h)\n",
);
/// `h3` decided the preempt of `h2`'s key and transferred the record to `h1`, whose restart serves and decides its
/// own preempt of that key. Neither has landed.
#[rustfmt::skip]
pub static TWO_ISSUERS: LazyLock<Vec<String>> = LazyLock::new(|| [
    DRAIN_DECIDED_PREEMPT_TRANSFERRED.clone(), acts(&["endedPreemptBeside(\"h2\")"]),
].concat());
/// `h3`'s preempt lands first, and `h1`'s next restart stands ahead of its ready step.
#[rustfmt::skip]
pub static FIRST_LANDED: LazyLock<Vec<String>> = LazyLock::new(|| [
    TWO_ISSUERS.clone(),
    acts(&["planDrain(4)", "planRestart(4)", "restartRecords(\"h1\")", "endedPreemptLands(true)"]),
].concat());
/// `h1`'s preempt lands first, and `h3`'s takeover stands ahead of its Register.
#[rustfmt::skip]
pub static BESIDE_LANDED: LazyLock<Vec<String>> = LazyLock::new(|| [
    TWO_ISSUERS.clone(), acts(&["nameStandby(\"h3\")"]), r_cas("h3", 5), acts(&["besideLands(true)"]),
].concat());
/// The same boundary on the model's own fence: `h1` decided the preempt of `h3`'s ended key and transferred the
/// record to `h2`, whose restart serves and decides its own.
#[rustfmt::skip]
pub static TWO_ISSUERS_ON_OWN_FENCE: LazyLock<Vec<String>> = LazyLock::new(|| [
    r_end(3),
    acts(&[
        "planDrain(1)", "endedPreempt(\"h3\")", "transferStart(1)", "decideAny", "transferReply(1)",
        "restartRecords(\"h2\")", "restartReady(2)", "restartReport1(2)",
    ]),
    arm(2), acts(&["endedPreemptBeside(\"h3\")"]),
].concat());
/// The turns of `besideStep` past [`TWO_ISSUERS_ON_OWN_FENCE`]: `h1`'s takeover behind the fence of `h2` and `h3`
/// stands at its Register on the eighth.
pub const BESIDE_TURNS: usize = 11;
/// READY-COVERS-RECLAIM over every issuer: no ready step and no Register goes out while a preempt that the host
/// decided stands, read from the preempts themselves.
pub const ISSUERS_WAIT: &str = concat!(
    "  val IssuersWait = (Set(\"restartReady\", \"takeoverReport1\").contains(ev.act)\n",
    "      or (ev.act == \"restartRegister\" and not(procs.get(ev.id).registered)))\n",
    "    implies not(st.beside.union(Set((rc.due, rc.dueBy))).exists(d => d._1 != \"\"\n",
    "      and keyHost(d._2) == procs.get(ev.id).host))\n",
    "  val issuerSafety = reclaimSafety and IssuersWait\n",
);

/// The landing consumes the offered turn; process `p` remains in `phase`.
pub fn waited(p: u64, phase: &str) -> String {
    format!(
        "ev.act == \"endedPreemptLands\" and ev.id == 0 and procs.get({p}).phase == \"{phase}\" \
         and rc.due == \"\" and rc.spared == Set((\"h2\", false, false)) and holder == \"h2\" \
         and rc.regs == Set(\"h2\") and not(retired.contains(\"v1\"))"
    )
}

pub fn offered(recipe: &[String], waiting: &str) -> Vec<String> {
    let offer = format!("any {{ {waiting}, endedPreemptLands(true) }}");
    [recipe, &[offer]].concat()
}

/// Ten turns of `reclaimStep` past [`DECIDED_PREEMPT`] carry the model with the waits removed to the move: `h2`'s
/// stale preempt, the Report that withdraws `h1`, the seven steps of `h1`'s restart through the arm's Register,
/// and the landing.
pub const SEARCH_TURNS: usize = 10;

pub const UNDOCUMENTED: [&str; 2] = [
    "tenure-reclaim-afterDecidedPreempt",
    "tenure-reclaim-afterDecidedPreempt-mutant-no-wait-on-decided-preempt",
];
