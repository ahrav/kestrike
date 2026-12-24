//! Tenure family tables.

use std::sync::LazyLock;

/// A model edit: the original model text first and its replacement second.
pub type Replacement = (&'static str, &'static str);

pub const CONSTANTS: &[(&str, &str)] = &[("BOUND", "9")];

pub const INVARIANTS: [&str; 15] = [
    "OneActiveVolumePerShard",
    "NoEpochReuse",
    "NoBumpAfterFlip",
    "OneFlipPerGeneration",
    "ReplacedSpareNeverActive",
    "AttachOutsideDesiredStateRetires",
    "RecordedAttachRetiresNothing",
    "FreshIsEmpty",
    "NoPreemptOfForeignKey",
    "DetectedLossWithdraws",
    "RecordsBeforeDevice",
    "BumpAtOwnGeneration",
    "NoPredecessorEffectAfterFB",
    "NoWriteBeforeFB",
    "OwnBumpBeforeFB",
];

pub const TAKEOVER_INVARIANTS: [&str; 13] = [
    "NoEpochReuse",
    "OwnBumpBeforeFB",
    "RecordsBeforeDevice",
    "NoPreemptOfForeignKey",
    "InterruptedTakeoverRetainsVolume",
    "StalePreemptRetainsVolume",
    "NamedStandbyTakesOver",
    "TakeoverCasBeforeDevice",
    "RestartRetiresOnlyOnObservation",
    "DeviceFailureRetainsVolume",
    "OwnBumpBeforePreempt",
    "TakeoverBehindFence",
    "ArmFbConfirmed",
];

pub const WITNESSES: [&str; 31] = [
    "witnessFlip",
    "witnessActivated",
    "witnessSecondGeneration",
    "witnessCommittedTimeout",
    "witnessStaleBumpRefused",
    "witnessFlipRaceLost",
    "witnessSpareReplaced",
    "witnessPollRetired",
    "witnessKeptBesideStandby",
    "witnessKeptBeforeStandbyListed",
    "witnessPollRetiresUnbound",
    "witnessSpareRetired",
    "witnessFreshRefused",
    "witnessFreshAfterRefusal",
    "witnessPreempt",
    "witnessDeposedObserved",
    "witnessCommandThenLoss",
    "witnessRestartDevice",
    "witnessFreshFb",
    "witnessFreshWrite",
    "witnessTakeoverFb",
    "witnessTakeoverChain",
    "witnessSupersededPreempt",
    "witnessLandAfterTakeoverFb",
    "witnessStatusRetires",
    "witnessUnnamedRefused",
    "witnessStaleStandbyRefused",
    "witnessUnknownThenRestart",
    "witnessRerunAfterForeignRefusal",
    "witnessRerunAfterUnheldRefusal",
    "witnessRerunAfterDeviceRefusal",
];

pub const FLIP_CONDITION: &str = concat!(
    "s.spare == r.spare and s.spareHost == r.spareHost and s.g == r.g and s.active == r.active ",
    "and s.owner == r.owner and s.e == r.e",
);

pub const DEVICE_FAILURE_RETIRES: Replacement = (
    "q.phase == \"refusedForeign\", rec.owner == q.host",
    "Set(\"refusedForeign\", \"refusedDevice\").contains(q.phase), rec.owner == q.host",
);
pub const DEVICE_FAILURE_TARGET: Replacement = (
    "rec.g == q.g, rec.e == q.n, advance(\"restartRetire\", p)",
    concat!(
        "rec.g == q.g, (rec.e == q.n or (q.phase == \"refusedDevice\" and rec.e == q.n + 1)), ",
        "advance(\"restartRetire\", p)",
    ),
);
pub const RECORDED_HOLDER_RETIRES: Replacement = (
    "else if (armed) \"reportedHolder\"",
    "else if (armed) \"refusedForeign\"",
);
pub const CONFIRMED: &str = concat!(
    "val confirmed = holding and holder == q.key\n",
    "      and ((not(q.takeover) and q.prkey == \"\") or (rec.owner == q.host and rec.e == q.n + 1))\n",
    "      and liveKey(q.key)",
);
pub const TAKEOVER_HOLDER: &str = "val recordedHolder = holding and holder != q.key and paired(holder) and keyHost(holder) != q.host";
pub const ARMED: &str = "val armed = lineageHolder and preemptable(holder)";
pub const NAMED: &str = "val named = rec.standby == h and live(h) and paired(attachKey(h))";
pub const FENCE_GUARD: &str =
    "not(named) or (deposed(rec.owner) and fencedBeside(h)), advance(\"takeoverStart\", nextId),";
pub const TENURE_CHECK: &str =
    "val current = rec.g == q.g and rec.owner == q.host and rec.e == q.n + 1 and liveKey(q.key)";
pub const BIND_WITHOUT_EVENT: Replacement = (
    concat!(
        "not(retired.contains(rec.active)), events.get(rec.active).contains(h),\n",
        "    not(bound.contains((rec.active, h)))",
    ),
    "not(retired.contains(rec.active)),\n    not(bound.contains((rec.active, h)))",
);

/// [`MUTANTS`] requires at least one replacement per mutant at compile time.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ModelMutant {
    name: &'static str,
    invariant: &'static str,
    replacements: &'static [Replacement],
}

impl ModelMutant {
    pub const fn name(&self) -> &'static str {
        self.name
    }

    pub const fn invariant(&self) -> &'static str {
        self.invariant
    }

    pub const fn replacements(&self) -> &'static [Replacement] {
        self.replacements
    }
}

pub(super) const fn mutant(
    name: &'static str,
    invariant: &'static str,
    replacements: &'static [Replacement],
) -> ModelMutant {
    ModelMutant {
        name,
        invariant,
        replacements,
    }
}

pub(super) const fn every_row_replaces(rows: &[ModelMutant]) -> bool {
    let mut at = 0;
    while at < rows.len() {
        if rows[at].replacements.is_empty() {
            return false;
        }
        at += 1;
    }
    true
}

const _: () = assert!(
    every_row_replaces(&MUTANTS),
    "a model mutant needs a replacement"
);

#[rustfmt::skip]
pub const MUTANTS: [ModelMutant; 53] = [
    mutant("flip-without-condition", "OneActiveVolumePerShard", &[(FLIP_CONDITION, "true")]),
    mutant("bump-on-counter-alone", "NoBumpAfterFlip", &[
        ("r.g == s.g and r.active == s.active and r.owner == s.owner and r.e == s.e", "r.e == s.e"),
    ]),
    mutant("reread-after-timeout", "NoEpochReuse", &[("val reread = false", "val reread = true")]),
    mutant("idempotent-flip-commits", "OneFlipPerGeneration", &[
        ("if (r.kind == \"flip\") flipHolds(r, s)",
         "if (r.kind == \"flip\") (flipHolds(r, s) or applied(r, s) == s)"),
    ]),
    mutant("flip-ignores-spare", "ReplacedSpareNeverActive", &[
        ("s.spare == r.spare and s.spareHost == r.spareHost and s.g == r.g", "s.g == r.g"),
    ]),
    mutant("fresh-reads-events", "FreshIsEmpty", &[
        ("val fresh = rec.e > 0 or listed.get(rec.active) == Set(h)",
         "val fresh = rec.e > 0 or events.get(rec.active) == Set(h)"),
    ]),
    mutant("poll-ignores-listing", "AttachOutsideDesiredStateRetires", &[
        ("val inside = listing.contains(rec.owner) and listing.subseteq(admittedSet(rec.active))",
         "val inside = true"),
    ]),
    mutant("poll-never-retires", "AttachOutsideDesiredStateRetires", &[
        ("retired' = if (inside) retired else retired.union(Set(rec.active)),", "retired' = retired,"),
    ]),
    mutant("poll-retires-kept", "AttachOutsideDesiredStateRetires", &[
        ("retired' = if (inside) retired else retired.union(Set(rec.active)),",
         "retired' = retired.union(Set(rec.active)),"),
    ]),
    mutant("poll-filters-listing", "AttachOutsideDesiredStateRetires", &[
        ("  action poll = {\n    val listing = listed.get(rec.active)",
         "  action poll = {\n    val listing = listed.get(rec.active).intersect(events.get(rec.active))"),
    ]),
    mutant("poll-admits-unbound-attach", "AttachOutsideDesiredStateRetires", &[
        ("listing.subseteq(admittedSet(rec.active))",
         "listing.subseteq(Set(rec.owner).union(events.get(rec.active)))"),
    ]),
    mutant("admitted-set-ignores-binding", "AttachOutsideDesiredStateRetires", &[
        ("Set(rec.owner).union(events.get(v).filter(h => bound.contains((v, h))))",
         "Set(rec.owner).union(events.get(v))"),
    ]),
    mutant("admitted-set-ignores-events", "AttachOutsideDesiredStateRetires", &[
        BIND_WITHOUT_EVENT,
        ("Set(rec.owner).union(events.get(v).filter(h => bound.contains((v, h))))",
         "Set(rec.owner).union(boundHosts(v))"),
    ]),
    mutant("bind-without-attach-event", "RecordedAttachRetiresNothing", &[BIND_WITHOUT_EVENT]),
    mutant("poll-requires-every-standby", "RecordedAttachRetiresNothing", &[
        ("listing.subseteq(admittedSet(rec.active))", "listing == admittedSet(rec.active)"),
    ]),
    mutant("poll-judges-recorded-events", "RecordedAttachRetiresNothing", &[
        ("listing.subseteq(admittedSet(rec.active))",
         concat!("listing.subseteq(admittedSet(rec.active)) and events.get(rec.active).forall(",
                 "h => h == rec.owner or bound.contains((rec.active, h)))")),
    ]),
    mutant("attach-request-before-record", "RecordedAttachRetiresNothing", &[
        ("val ordered = bound.contains((rec.active, h))", "val ordered = true"),
    ]),
    mutant("attach-before-caller-binding", "RecordedAttachRetiresNothing", &[
        ("val ordered = bound.contains((rec.active, h))", "val ordered = events.get(rec.active).contains(h)"),
    ]),
    mutant("foreign-detach", "FreshIsEmpty", &[("pure val FOREIGN_DETACH = false", "pure val FOREIGN_DETACH = true")]),
    mutant("cross-host-preempt", "NoPreemptOfForeignKey", &[
        ("val admitted = h == rec.owner", "val admitted = true"),
        ("val ownKey = k == attachKey(h)", "val ownKey = k == attachKey(rec.owner)"),
    ]),
    mutant("foreign-key-preempt", "NoPreemptOfForeignKey", &[("val ownKey = k == attachKey(h)", "val ownKey = true")]),
    mutant("withdraw-fixed-list", "DetectedLossWithdraws", &[
        ("val withdraws = LOSSES.contains(c)", "val withdraws = Set(\"flipped\", \"newerFence\").contains(c)"),
    ]),
    mutant("command-after-withdraw", "DetectedLossWithdraws", &[
        ("q.phase == \"active\", tick(\"command\", p)",
         "(q.phase == \"active\" or q.phase == \"withdrawn\"), tick(\"command\", p)"),
    ]),
    mutant("poll-keeps-attempt", "DetectedLossWithdraws", &[
        ("procs' = if (inside) procs else procs.keys().mapBy(", "procs' = if (true) procs else procs.keys().mapBy("),
    ]),
    mutant("restart-skips-records", "RecordsBeforeDevice", &[
        ("val admitted = q.phase == from", "val admitted = q.phase == from or q.phase == \"ended\""),
    ]),
    mutant("restart-ignores-fresh", "RecordsBeforeDevice", &[
        ("nextId <= REQUESTS, rec.owner == h, rec.e > 0, rec.e < EMAX",
         "nextId <= REQUESTS, rec.owner == h, rec.e < EMAX"),
    ]),
    mutant("restart-bump-rereads", "BumpAtOwnGeneration", &[
        ("val request = { id: p, kind: \"bump\", g: q.g, active: q.vol, owner: q.host, e: q.n,",
         "val request = { id: p, kind: \"bump\", g: rec.g, active: rec.active, owner: rec.owner, e: rec.e,"),
    ]),
    mutant("restart-drops-report-2", "NoPredecessorEffectAfterFB", &[(CONFIRMED, "val confirmed = true")]),
    mutant("restart-ready-ignores-held", "NoPredecessorEffectAfterFB", &[
        ("held == 0 or (skipsDrainAfterHold", "true or (skipsDrainAfterHold"),
    ]),
    mutant("restart-reread-after-timeout", "NoEpochReuse", &[("val reread = false", "val reread = q.restart")]),
    mutant("fresh-report-before-bump", "OwnBumpBeforeFB", &[
        ("deviceStep(p, \"active\", \"active\", \"\", true),", "deviceStep(p, \"sent\", \"active\", \"\", true),"),
    ]),
    mutant("fresh-writes-before-bump", "NoWriteBeforeFB", &[
        ("val fenced = q.phase == \"active\" and fb.keys().contains(p)",
         "val fenced = q.phase == \"sent\" or (q.phase == \"active\" and fb.keys().contains(p))"),
    ]),
    mutant("takeover-reread-after-timeout", "NoEpochReuse", &[("val reread = false", "val reread = q.takeover")]),
    mutant("takeover-report-before-cas", "OwnBumpBeforeFB", &[
        ("deviceStep(p, \"reported\", if (registered)", "deviceStep(p, \"sent\", if (registered)"),
    ]),
    mutant("takeover-device-before-cas", "TakeoverCasBeforeDevice", &[
        ("q.phase == \"bumped\", advance(\"takeoverReport1\", p)",
         "(q.phase == \"bumped\" or q.phase == \"sent\"), advance(\"takeoverReport1\", p)"),
    ]),
    mutant("takeover-skips-fence", "TakeoverBehindFence", &[(FENCE_GUARD, "advance(\"takeoverStart\", nextId),")]),
    mutant("takeover-fence-on-end-alone", "TakeoverBehindFence", &[
        (FENCE_GUARD, concat!(
            "not(named) or (newest(rec.owner) > 0 and rc.attaches.get(newest(rec.owner)).state == \"ended\"), ",
            "advance(\"takeoverStart\", nextId),",
        )),
    ]),
    mutant("takeover-unnamed-standby", "NamedStandbyTakesOver", &[
        (NAMED, "val named = true"),
        ("bumpHolds(r, s) and s.standby == r.to", "bumpHolds(r, s)"),
    ]),
    mutant("takeover-preempts-unrecorded-holder", "NoPreemptOfForeignKey", &[
        (TAKEOVER_HOLDER, "val recordedHolder = holding and holder != q.key"),
    ]),
    mutant("takeover-unnamed-reaches-device", "RecordsBeforeDevice", &[
        ("pending' = if (named) pending.union(Set(request)) else pending", "pending' = pending.union(Set(request))"),
        ("phase: if (named) \"sent\" else \"refused\"", "phase: \"sent\""),
        ("bumpHolds(r, s) and s.standby == r.to", "bumpHolds(r, s)"),
    ]),
    mutant("takeover-flips", "InterruptedTakeoverRetainsVolume", &[
        ("else if (r.kind == \"takeover\") { ...s, owner: r.to, e: r.e + 1, standby: \"\" }",
         concat!("else if (r.kind == \"takeover\") { g: r.g + 1, active: \"v3\", owner: r.to, e: 0, spare: \"\", ",
                 "spareHost: \"\", standby: \"\" }")),
    ]),
    mutant("interrupted-takeover-retires", "InterruptedTakeoverRetainsVolume", &[
        ("val interruptedRetires = false", "val interruptedRetires = true"),
    ]),
    mutant("takeover-preempt-any-key", "NoPreemptOfForeignKey", &[
        ("admitted and (ownKey or succeeded(h, k) or endedForm(h, k) or bumpedForm(h, k)) and rec.e > 0",
         "admitted and rec.e > 0"),
    ]),
    mutant("restart-retires-recorded-holder", "InterruptedTakeoverRetainsVolume", &[RECORDED_HOLDER_RETIRES]),
    mutant("restart-retires-recorded-holder-observation", "RestartRetiresOnlyOnObservation", &[RECORDED_HOLDER_RETIRES]),
    mutant("restart-retires-unheld", "InterruptedTakeoverRetainsVolume", &[
        ("else if (not(holding)) \"refusedUnheld\"", "else if (not(holding)) \"refusedForeign\""),
    ]),
    mutant("restart-retires-unheld-observation", "RestartRetiresOnlyOnObservation", &[
        ("else if (not(holding)) \"refusedUnheld\"", "else if (not(holding)) \"refusedForeign\""),
    ]),
    mutant("restart-retires-device-failure", "InterruptedTakeoverRetainsVolume", &[
        DEVICE_FAILURE_RETIRES,
        DEVICE_FAILURE_TARGET,
    ]),
    mutant("restart-retires-device-failure-observation", "RestartRetiresOnlyOnObservation", &[
        DEVICE_FAILURE_RETIRES,
        DEVICE_FAILURE_TARGET,
    ]),
    mutant("restart-retires-device-failure-retains", "DeviceFailureRetainsVolume", &[
        DEVICE_FAILURE_RETIRES,
        DEVICE_FAILURE_TARGET,
    ]),
    mutant("restart-device-failure-serves", "OwnBumpBeforeFB", &[
        ("val deviceFailureServes = false", "val deviceFailureServes = true"),
    ]),
    mutant("restart-rerun-reuses-bump", "NoEpochReuse", &[("val adoptsHeldBump = false", "val adoptsHeldBump = true")]),
    mutant("target-activates-on-read", "OwnBumpBeforePreempt", &[
        ("val bumped = q.phase == \"bumped\"", "val bumped = Set(\"bumped\", \"reportedHolder\").contains(q.phase)"),
    ]),
];

/// Each listed invariant's own case steps under [`RESTART_STEP`].
pub const RESTART_ONLY: [&str; 5] = [
    "RecordsBeforeDevice",
    "BumpAtOwnGeneration",
    "NoPredecessorEffectAfterFB",
    "NoWriteBeforeFB",
    "OwnBumpBeforeFB",
];
/// Each listed invariant takes a restart case under [`RESTART_STEP`] beside its free case.
pub const RESTART_ALSO: [&str; 1] = ["NoEpochReuse"];

/// The takeover fence's actions for each host of `hosts`, in order: its end, then its detach and mark.
pub fn fence(hosts: &[&str]) -> Vec<String> {
    let both = |h: &&str| [format!("fenceEnd(\"{h}\")"), format!("fenceMark(\"{h}\")")];
    hosts.iter().flat_map(both).collect()
}

/// The model edit under which `fenced` reads true of every host, so `takeoverStart` asks the owner's mark alone.
/// A case whose scenario needs a second successor among three hosts carries it: its recipe fences each owner, and
/// the hosts beside the owner stay attached for the later takeover.
pub const OWNER_ALONE: Replacement = (
    "def fenced(h: str): bool = newest(h) > 0 and",
    "def fenced(h: str): bool = true or newest(h) > 0 and",
);

/// `step` names the action a case steps under; `settings` assigns its constants.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Schedule {
    pub step: &'static str,
    pub settings: &'static [(&'static str, &'static str)],
}

pub const RESTART_STEP: Schedule = Schedule {
    step: "restartStep",
    settings: &[("BOUND", "15")],
};
pub const TAKEOVER_STEP: Schedule = Schedule {
    step: "takeoverStep",
    settings: &[("BOUND", "14")],
};
/// The tuple names the witness and sets its post-prefix turn limit.
///
/// The case for `FENCED_REACH.0` uses `prefixed` to run `takeoverStep` after the prefix, at a bound of the prefix's
/// length plus the limit.
pub const FENCED_REACH: (&str, usize) = ("witnessSupersededPreempt", 12);
/// The mutant that admits an unnamed standby, with its recipe from `reclaimInit`: the end of `h3` that `endRead`
/// decided lands behind `h3`'s designation, the fence takes `h1` and `h2`, `h3`'s entry reaches gone, and `h2`,
/// which the record does not name, submits its CAS behind the fence of both other hosts.
#[rustfmt::skip]
pub const UNNAMED_STANDBY: (&str, [&str; 14]) = ("takeover-unnamed-standby", [
    "endRead(3)", "nameStandby(\"h3\")", "fenceEnd(\"h1\")", "fenceMark(\"h1\")", "fenceEnd(\"h2\")",
    "fenceMark(\"h2\")", "endWrite(3)", "reportPoll", "dropPair(3)", "detachRequest(3)", "detachDone(3)",
    "markGone(3)", "takeoverStart(\"h2\")", "decideAny",
]);
/// The mutants whose violation lies past the takeover schedule's bound once the fence takes both other hosts. Each
/// searches `takeoverStep` for [`FENCED_TURNS`] turns behind the fresh owner's activation and the fence of `h1`
/// and `h3`.
pub const FENCED_MUTANTS: [&str; 4] = [
    "takeover-report-before-cas",
    "restart-retires-recorded-holder",
    "restart-retires-recorded-holder-observation",
    "target-activates-on-read",
];
pub const FENCED_TURNS: usize = 8;
/// Each row names a witness, the checked run whose recipe reaches it, and the action that reaches it at or behind
/// the row's earlier action.
///
/// The takeover schedule holds no attach of a further host, and every takeover fences both other hosts, so the
/// schedule's search reaches no second takeover; a landing behind a takeover's FB lies past its bound.
pub const RUN_REACHES: [(&str, &str, &str, &str); 3] = [
    (
        "witnessTakeoverChain",
        "interruptedTakeoverFreshHostRecovers",
        "takeoverStart(\"h4\")",
        "decideAny",
    ),
    (
        "witnessLandAfterTakeoverFb",
        "takeoverPredecessorLanding",
        "restartReport2(2)",
        "land",
    ),
    (
        "witnessStaleStandbyRefused",
        "staleStandbyDesignation",
        "nameStandby(\"h4\")",
        "decideAny",
    ),
];

pub static RESTART_CASES: LazyLock<Vec<&str>> = LazyLock::new(|| {
    let named = [
        "witnessRestartDevice",
        "witnessFreshWrite",
        "witnessRerunAfterDeviceRefusal",
        "fresh-writes-before-bump",
        "fresh-report-before-bump",
    ];
    with_mutants(&named, "restart-")
});

pub static TAKEOVER_CASES: LazyLock<Vec<&str>> = LazyLock::new(|| {
    let named = [
        "witnessTakeoverFb",
        "witnessSupersededPreempt",
        "witnessStatusRetires",
        "witnessUnnamedRefused",
        "witnessUnknownThenRestart",
        "witnessRerunAfterForeignRefusal",
        "witnessRerunAfterUnheldRefusal",
        "interrupted-takeover-retires",
        "restart-retires-recorded-holder",
        "restart-retires-unheld",
        "restart-retires-recorded-holder-observation",
        "restart-retires-unheld-observation",
        "restart-retires-device-failure",
        "restart-retires-device-failure-observation",
        "restart-retires-device-failure-retains",
        "target-activates-on-read",
    ];
    with_mutants(&named, "takeover-")
});

fn with_mutants(named: &[&'static str], prefix: &str) -> Vec<&'static str> {
    let mutants = MUTANTS.iter().map(ModelMutant::name);
    named
        .iter()
        .copied()
        .chain(mutants.filter(|name| name.starts_with(prefix)))
        .collect()
}

/// A name in both case lists takes [`TAKEOVER_STEP`].
pub fn schedule(name: &str) -> Option<Schedule> {
    if TAKEOVER_CASES.contains(&name) {
        Some(TAKEOVER_STEP)
    } else if RESTART_CASES.contains(&name) {
        Some(RESTART_STEP)
    } else {
        None
    }
}

pub fn fresh_foreign_attach(stale: bool) -> Vec<String> {
    vec![
        "requestFlip".into(),
        "decideAny".into(),
        format!("foreignAttach(\"v2\", {stale})"),
        "foreignWrite(\"v2\")".into(),
        "freshRefuse(\"h2\")".into(),
        "spare(\"v3\", \"h3\")".into(),
        "requestFlip".into(),
        "decideAny".into(),
        "start(\"h3\")".into(),
        "decideAny".into(),
        "reply(3)".into(),
    ]
}

pub fn mid_tenure(event: &str, unregisters: bool) -> Vec<String> {
    let mut actions = vec![
        "start(\"h1\")".into(),
        "decideAny".into(),
        "reply(1)".into(),
        "freshReport(1)".into(),
        format!("midTenure(1, \"{event}\", true)"),
        "restartRecords(\"h1\")".into(),
        "land".into(),
        "restartReady(2)".into(),
        "restartReport1(2)".into(),
        "restartBump(2)".into(),
        "decideAny".into(),
        "reply(2)".into(),
        format!("restartPreempt(2, {unregisters})"),
        "restartReport2(2)".into(),
    ];
    if unregisters {
        actions.push("landQueued".into());
    }
    actions
}

/// The suffix of restart `p`'s lineage arm that follows its Report #1.
pub fn arm(p: u64) -> Vec<String> {
    vec![
        format!("restartBump({p})"),
        "decideAny".into(),
        format!("reply({p})"),
        format!("restartRegister({p})"),
        format!("restartReread({p})"),
        format!("restartLineagePreempt({p})"),
        format!("restartReport2({p})"),
    ]
}
