//! Standbys prefix roots use these tables. Every map keeps its insertion
//! order; an overlay updates existing names in place and appends new names.

use std::sync::LazyLock;

use crate::quint_check::{Case, Mutant, Projection, Refusal, Settings, projection_cases};

pub fn overlay(base: &Settings, bindings: &[(&str, &str)]) -> Settings {
    let mut settings = base.clone();
    for (name, text) in bindings {
        settings.insert((*name).into(), (*text).into());
    }
    settings
}

fn instance(bindings: &[(&str, &str)]) -> Settings {
    overlay(&Settings::default(), bindings)
}

#[rustfmt::skip]
pub const CONSTANT_BINDINGS: &[(&str, &str)] = &[
    ("BOUND", "7"), ("SHARDS", "Set(1, 2)"), ("HOSTS", "Set(1, 2, 3)"), ("CAP", "1"),
    ("OWNER", "Map(1 -> 1, 2 -> 2)"), ("STANDBY", "Map(1 -> 0, 2 -> 0)"),
    ("PAIRED", "Map(1 -> Set(1, 2, 3), 2 -> Set(2, 3))"), ("LOST", "Set()"), ("ATTACH", "9"),
    ("USED", "Map(1 -> 0, 2 -> 0, 3 -> 0)"), ("ROLES", "9"), ("LOSSES", "1"),
    ("SUSPECTS", "1"), ("OCCUPY", "0"), ("GMAX", "2"),
];
pub static CONSTANTS: LazyLock<Settings> = LazyLock::new(|| instance(CONSTANT_BINDINGS));
#[rustfmt::skip]
pub static S2H: LazyLock<Settings> = LazyLock::new(|| instance(&[
    ("CAP", "2"), ("STANDBY", "Map(1 -> 2, 2 -> 1)"), ("PAIRED", "Map(1 -> Set(1, 2), 2 -> Set(2, 1))"),
    ("ATTACH", "3"), ("USED", "Map(1 -> 0, 2 -> 0, 3 -> 2)"), ("ROLES", "2"), ("LOSSES", "1"), ("SUSPECTS", "0"),
    ("OCCUPY", "1"), ("GMAX", "1"),
]));
#[rustfmt::skip]
pub static S4: LazyLock<Settings> = LazyLock::new(|| instance(&[
    ("HOSTS", "Set(1, 2, 3, 4)"), ("USED", "Map(1 -> 0, 2 -> 0, 3 -> 0, 4 -> 0)"),
]));
#[rustfmt::skip]
pub static S3: LazyLock<Settings> = LazyLock::new(|| instance(&[
    ("SHARDS", "Set(1, 2, 3)"), ("HOSTS", "Set(1, 2, 3, 4)"), ("CAP", "2"), ("OWNER", "Map(1 -> 1, 2 -> 1, 3 -> 3)"),
    ("STANDBY", "Map(1 -> 2, 2 -> 0, 3 -> 1)"), ("PAIRED", "Map(1 -> Set(1, 2), 2 -> Set(1), 3 -> Set(3, 1))"),
    ("LOST", "Set(1)"), ("ATTACH", "3"), ("USED", "Map(1 -> 0, 2 -> 0, 3 -> 0, 4 -> 1)"), ("ROLES", "2"),
    ("LOSSES", "0"), ("SUSPECTS", "0"), ("OCCUPY", "0"), ("GMAX", "1"),
]));
#[rustfmt::skip]
pub static S2E: LazyLock<Settings> = LazyLock::new(|| overlay(&S2H, &[
    ("STANDBY", "Map(1 -> 0, 2 -> 0)"), ("PAIRED", "Map(1 -> Set(1), 2 -> Set(2))"),
    ("USED", "Map(1 -> 0, 2 -> 0, 3 -> 0)"), ("LOSSES", "0"), ("OCCUPY", "0"),
]));

pub(super) fn acts(texts: &[&str]) -> Vec<String> {
    texts.iter().map(|text| (*text).into()).collect()
}

pub(super) fn chain(parts: &[&[String]]) -> Vec<String> {
    parts.concat()
}

pub(super) fn times(texts: &[&str], count: usize) -> Vec<String> {
    vec![acts(texts); count].concat()
}

/// `op` returns the begin action for reconciler `r`'s operation `name` on
/// shard `s` and host `h`, followed by `requests` request actions of `r`.
pub fn op(r: u32, name: &str, s: u32, h: u32, requests: usize) -> Vec<String> {
    let mut actions = vec![format!(r#"begin({r}, "{name}", {s}, {h})"#)];
    actions.extend(std::iter::repeat_n(format!("request({r})"), requests));
    actions
}

pub fn reserve(r: u32, s: u32, h: u32) -> Vec<String> {
    op(r, "reserve", s, h, 3)
}

pub fn designate(r: u32, s: u32, h: u32) -> Vec<String> {
    op(r, "designate", s, h, 3)
}

pub fn release(r: u32, s: u32) -> Vec<String> {
    op(r, "release", s, 1, 3)
}

pub fn attach(r: u32, s: u32, h: u32) -> Vec<String> {
    chain(&[
        &op(r, "record", s, h, 3),
        &[format!("attachEnds({s}, {h}, true)")],
        &op(r, "enroll", s, h, 3),
    ])
}

pub fn both_reserve(s: u32) -> Vec<String> {
    chain(&[
        &acts(&[r#"begin(0, "reserve", 1, 2)"#]),
        &[format!(r#"begin(1, "reserve", {s}, 3)"#)],
        &times(&["request(0)", "request(1)"], 3),
    ])
}

type Pairs = &'static [(&'static str, &'static str)];

pub const FULL_LINE: &str =
    "    else if (not(p.had.on) and p.count >= capOf(r)) ended(p, \"full\")\n";
pub const CURRENT_LINE: &str = "    else if (sameTarget(p.rec, p.had)) ended(p, \"keptCurrent\")\n";
pub const STANDBY_LINE: &str = "    else if (p.rec.standby != 0) ended(p, \"keptStandby\")\n";
pub const TAKEN_LINE: &str = "    else if (incumbent != 0 and incumbent != p.h and not(lost.contains(incumbent))) ended(p, \"taken\")\n";
pub const CENSUS_VERSION: &str = r#"if (w.key == "census") s.census.get(w.z).ver == w.expect"#;
pub const IGNORES_CENSUS_VERSION: Pairs = &[(CENSUS_VERSION, r#"if (w.key == "census") true"#)];
pub const LIVE_LINE: &str = "    else if (p.had.host != p.rec.owner and p.live and not(lost.contains(p.had.host))) ended(p, \"keptLive\")\n";
pub const STALE_CHECK: &str = r#"not(sameTarget(q.rec, q.slot))) ended(q, "stale")"#;
#[rustfmt::skip]
pub const SKIPS_STALE: Pairs = &[(
    "    if (q.op == \"designate\" and k == \"shard\" and not(sameTarget(q.rec, q.slot))) ended(q, \"stale\")\n    else if",
    "    if",
)];
pub const DESIGNATE_ORDER: &str = r#"["volume", "shard", "census", "write"]"#;
pub const RESERVE_ORDER: &str = r#"if (op == "reserve") ["census", "shard", "volume", "write"]"#;
pub const RELEASE_ORDER: &str =
    r#"else if (op == "release") ["census", "shard", "volume", "write"]"#;
pub const CENSUS_FIRST: Pairs = &[(DESIGNATE_ORDER, r#"["volume", "census", "shard", "write"]"#)];
pub const SKIPS_CENSUS: Pairs = &[(DESIGNATE_ORDER, r#"["volume", "shard", "write"]"#)];
pub const UNENROLLED_LINE: &str = "    else if (not(p.enrolled)) ended(p, \"unenrolled\")\n";
pub const UNATTACHED_LINE: &str = "    else if (not(p.live)) ended(p, \"unattached\")\n";
#[rustfmt::skip]
pub const STALE_REPORT: Pairs = &[("pure def reported(s: State, h: int): int = used(s, h)",
                                   "pure def reported(s: State, h: int): int = USED.get(h) + attachments(s, h)")];
#[rustfmt::skip]
pub const PENDING_UNCOUNTED: Pairs =
    &[("val room = reported(s, p.h) + pend < ATTACH", "val room = reported(s, p.h) < ATTACH")];
#[rustfmt::skip]
pub const OCCUPY_IGNORES_OWED: Pairs = &[("    used(st, h) + owed(st, h) < ATTACH,\n", "    used(st, h) < ATTACH,\n")];
#[rustfmt::skip]
pub const OCCUPY_HELD: (&str, &str) =
    ("    not(st.held.on and st.held.key == \"census\" and st.held.entry.host == h),\n", "");
#[rustfmt::skip]
pub const OCCUPY_DURING_RESERVATION: Pairs = &[
    ("    RECS.forall(r => not(procs.get(r).op == \"reserve\" and procs.get(r).h == h and keyOf(procs.get(r)) == \"write\")),\n",
     ""),
    OCCUPY_HELD,
];
#[rustfmt::skip]
pub const IGNORES_RECORDING: Pairs =
    &[(r#"RECS.exists(x => ps.get(x).op == "record" and ps.get(x).s == shard and ps.get(x).h == h)"#, "false")];
#[rustfmt::skip]
pub const IGNORES_HELD_RECORD: Pairs =
    &[(r#"(s.held.on and s.held.op == "record" and s.held.s == shard and s.held.host == h)"#, "false")];
pub const DROP_GUARD: &str =
    "      op == \"record\" implies not(dropping(st, procs, s, p.slot)),\n";
pub const HELD_DROP: &str =
    r#" or (s.held.on and s.held.op == "release" and s.held.s == shard and s.held.host == x.host)"#;
#[rustfmt::skip]
pub const STUCK_BOUND: Pairs = &[("    else if (recording) ended(p, \"keptRecording\")\n", ""), (DROP_GUARD, "")];
#[rustfmt::skip]
pub const ENROLL_BEFORE_ATTACH: Pairs = &[(
    "(st.attached.contains((s, h)) and not(st.volumes.get(s).enrolled.contains(h)))",
    "not(st.volumes.get(s).enrolled.contains(h))",
)];
pub const RECORD_GUARD: &str =
    "      op == \"record\" implies (p.ss == s and p.slot.host == h and e == p.slot),\n";
#[rustfmt::skip]
pub const IGNORES_LISTING: Pairs =
    &[(RECORD_GUARD, "      op == \"record\" implies (p.ss == s and p.slot.host == h),\n")];
#[rustfmt::skip]
pub const FAILED_ATTACH_COMPLETES: Pairs = &[(" not(st.attached.contains((s, h))), not(st.failed.contains((s, h))),\n",
                                              " not(st.attached.contains((s, h))),\n")];
#[rustfmt::skip]
pub const ATTACH_BEFORE_RECORD: Pairs = &[("    st.volumes.get(s).live.contains(h), not(st.attached.contains((s, h))),",
                                           "    not(st.attached.contains((s, h))),")];
#[rustfmt::skip]
pub const ENDED_ATTACH_COMPLETES: Pairs = &[(
    "    st.volumes.get(s).live.contains(h), not(st.attached.contains((s, h))),",
    "    (st.volumes.get(s).live.contains(h) or en.ended.contains((s, h))), not(st.attached.contains((s, h))),",
)];
#[rustfmt::skip]
pub const CAPS_DISAGREE: Pairs =
    &[("pure def capOf(r: int): int = CAP", "pure def capOf(r: int): int = if (r == 1) CAP + 1 else CAP")];
#[rustfmt::skip]
pub const ROLES_UNFILTERED: Pairs =
    &[(r#"val excluded = op == "reserve" and gains and roles(st, h) >= ROLES"#, "val excluded = false")];
#[rustfmt::skip]
pub const RETRY_WITHOUT_REPLAN: Pairs = &[(r#"else if (ok) acknowledged(p) else ended(p, "condition")"#,
    r#"else if (ok) acknowledged(p) else if (p.op == "reserve") {...p, pc: 0} else ended(p, "condition")"#)];
#[rustfmt::skip]
pub const RELEASE_FIRST: Pairs =
    &[(RELEASE_ORDER, r#"else if (op == "release") ["shard", "census", "volume", "write"]"#)];

#[rustfmt::skip]
pub const WITNESSES: [&str; 7] = [
    "witnessCensusCreated", "witnessIneligible", "witnessUnknownCommitted", "witnessUnknownLost", "witnessHeld",
    "witnessHeldDelivered", "witnessReleaseAbsent",
];

type Recipe = LazyLock<Vec<String>>;

pub static RESERVED: Recipe = LazyLock::new(|| reserve(0, 1, 2));
pub static DESIGNATED: Recipe = LazyLock::new(|| chain(&[&RESERVED, &designate(0, 1, 2)]));
pub static DESIGNATING: Recipe =
    LazyLock::new(|| chain(&[&RESERVED, &op(0, "designate", 1, 2, 2)]));
pub static ENDING_DESIGNATION: Recipe = LazyLock::new(|| {
    chain(&[
        &acts(&["endRead(1, 2)"]),
        &RESERVED,
        &op(0, "designate", 1, 2, 0),
    ])
});
pub static NAMED_ENDED: Recipe = LazyLock::new(|| {
    chain(&[
        &ENDING_DESIGNATION,
        &acts(&["endWrite(1, 2)"]),
        &times(&["request(0)"], 3),
    ])
});
pub static MOVE: Recipe = LazyLock::new(|| chain(&[&acts(&["suspect(1, 2)"]), &reserve(1, 1, 3)]));
pub static RACING: Recipe =
    LazyLock::new(|| chain(&[&RESERVED, &op(0, "designate", 1, 2, 1), &MOVE]));
#[rustfmt::skip]
pub static RENEWED: Recipe = LazyLock::new(|| {
    chain(&[&op(1, "release", 1, 1, 0), &acts(&["bump(1)"]), &reserve(0, 1, 2), &designate(0, 1, 2)])
});
#[rustfmt::skip]
pub static BUMPED: Recipe =
    LazyLock::new(|| chain(&[&op(0, "reserve", 1, 2, 1), &acts(&["bump(1)"]), &op(1, "reserve", 1, 2, 2)]));
pub static LOST_1: Recipe = LazyLock::new(|| acts(&["lose(1)", "learn(0, 1)", "learn(1, 1)"]));
pub static CLAIMED: Recipe =
    LazyLock::new(|| chain(&[&LOST_1, &acts(&["takeover(1)"]), &reserve(0, 1, 3)]));
#[rustfmt::skip]
pub static CROSS_BOTH: LazyLock<Settings> = LazyLock::new(|| overlay(&S2H, &[
    ("STANDBY", "Map(1 -> 3, 2 -> 1)"), ("PAIRED", "Map(1 -> Set(1, 3), 2 -> Set(2, 1))"),
    ("USED", "Map(1 -> 0, 2 -> 0, 3 -> 1)"), ("OCCUPY", "0"),
]));
pub static DOUBLE: LazyLock<Settings> =
    LazyLock::new(|| overlay(&S2H, &[("LOSSES", "2"), ("OCCUPY", "0")]));
pub static DOUBLE_LOSS: Recipe =
    LazyLock::new(|| acts(&["lose(1)", "lose(2)", "learn(0, 1)", "learn(0, 2)"]));
#[rustfmt::skip]
pub static CROSS_END: LazyLock<Settings> = LazyLock::new(|| {
    overlay(&S2H, &[("PAIRED", "Map(1 -> Set(1, 2, 3), 2 -> Set(2, 1))"), ("OCCUPY", "0")])
});
#[rustfmt::skip]
pub const END_STANDBY: (&str, &str) =
    ("      r.standby != h, r.e > 0, en.ending == Set(),", "      r.e > 0, en.ending == Set(),");
#[rustfmt::skip]
pub static DEPOSED: Recipe = LazyLock::new(|| chain(&[
    &acts(&["endRead(1, 2)"]), &DESIGNATED, &acts(&["takeover(1)"]), &reserve(0, 1, 3), &designate(0, 1, 3),
    &acts(&["endWrite(1, 2)", "takeover(1)"]),
]));
/// [`DEPOSED`] ahead of its last takeover: owner 2's attach ended, and the record names the enrolled standby 3.
pub static ENDED_OWNER: Recipe = LazyLock::new(|| DEPOSED[..DEPOSED.len() - 1].to_vec());
pub static STORM: Recipe = LazyLock::new(|| acts(&["learn(0, 1)", "learn(1, 1)"]));
pub static STORM_TAKEOVER: Recipe = LazyLock::new(|| chain(&[&STORM, &acts(&["takeover(1)"])]));
pub static STORM_FREED: Recipe = LazyLock::new(|| chain(&[&STORM_TAKEOVER, &release(0, 1)]));
pub static STORM_CLAIMED: Recipe = LazyLock::new(|| chain(&[&STORM_TAKEOVER, &reserve(0, 1, 3)]));
#[rustfmt::skip]
pub static STORM_RACING: Recipe = LazyLock::new(|| chain(&[
    &STORM_FREED, &acts(&[r#"begin(0, "reserve", 2, 2)"#, r#"begin(1, "reserve", 3, 2)"#]),
    &times(&["request(0)", "request(1)"], 2),
]));
#[rustfmt::skip]
pub static OVERTAKEN: Recipe =
    LazyLock::new(|| chain(&[&acts(&["suspect(1, 2)"]), &release(1, 1), &acts(&["request(0)"])]));
pub static UNCOVERED: Recipe = LazyLock::new(|| chain(&[&DESIGNATING, &OVERTAKEN]));

/// A `MutantRow` holds a mutant's name, property, witness and the ordered
/// `(old, new)` replacements of the model's text.
pub type MutantRow<'a> = (&'a str, &'a str, &'a str, &'a [(&'a str, &'a str)]);

/// `root` returns a root's projection. Its `BOUND` is the prefix's length
/// plus `steps`, which defaults to 6; `settings` defaults to an empty map.
/// `root` updates `BOUND` in place if `settings` contains it; otherwise,
/// `root` appends `BOUND`.
pub fn root(
    prefix: Vec<String>,
    witnesses: &[&str],
    mutants: &[MutantRow],
    settings: Option<&Settings>,
    steps: Option<usize>,
) -> Projection {
    let bound = prefix.len() as u128 + steps.unwrap_or(6) as u128;
    Projection {
        settings: settings
            .cloned()
            .unwrap_or_default()
            .with_bound(bound.to_string()),
        prefix,
        step: "step".into(),
        witnesses: acts(witnesses),
        mutants: mutants
            .iter()
            .map(|(name, property, witness, mutations)| Mutant {
                name: (*name).into(),
                property: (*property).into(),
                witness: (*witness).into(),
                mutations: mutations
                    .iter()
                    .map(|(old, new)| ((*old).into(), (*new).into()))
                    .collect(),
            })
            .collect(),
    }
}

#[rustfmt::skip]
pub static PROJECTIONS: LazyLock<Vec<(&str, Projection)>> = LazyLock::new(|| vec![
    ("reserved", root(RESERVED.clone(), &[
        "witnessTaken", "witnessFull", "witnessDesignated", "witnessStale", "witnessKeptCurrent", "witnessKeptLive",
        "witnessReleased", "witnessMovedOnSuspicion", "witnessMovedOnLoss", "witnessListed", "witnessReleaseUnlisted",
        "witnessTransferred",
    ], &[
        ("reserve-moves-live-incumbent", "SlotMovesOnlyOnEvidence", "witnessTaken", &[(TAKEN_LINE, "")]),
        ("release-ignores-live", "SlotMovesOnlyOnEvidence", "witnessKeptLive", &[(LIVE_LINE, "")]),
    ], None, None)),
    ("designated", root(DESIGNATED.clone(), &[
        "witnessAsIs", "witnessKeptStandby", "witnessMovedFromOwner", "witnessStale", "witnessTransferred",
    ], &[
        ("designate-skips-stale", "FeasibleSlot", "witnessStale", SKIPS_STALE),
    ], None, None)),
    ("transferred", root(chain(&[&DESIGNATED, &acts(&["transfer(1)"])]), &["witnessMovedFromOwner"], &[], None,
                         Some(5))),
    ("redesignating", root(chain(&[&DESIGNATED, &acts(&["transfer(1)"]), &reserve(0, 1, 3)]),
                           &["witnessRedesignatedOverNewOwner"], &[], None, Some(5))),
    ("designating", root(DESIGNATING.clone(), &[
        "witnessDesignated", "witnessKeptCurrent", "witnessDesignationConditionLost", "witnessTransferred",
    ], &[
        ("release-at-current-target", "StandbyCovered", "witnessKeptCurrent", &[(CURRENT_LINE, "")]),
    ], None, None)),
    ("racing", root(RACING.clone(), &["witnessDesignated", "witnessConflict", "witnessTransferred"], &[
        ("designate-reads-census-first", "NewerDesignationStands", "witnessConflict", CENSUS_FIRST),
    ], None, None)),
    ("replacing", root(chain(&[&RESERVED, &MOVE, &op(1, "designate", 1, 3, 1)]),
                       &["witnessDesignated", "witnessConflict", "witnessTransferred"], &[
        ("designate-skips-census", "NewerDesignationStands", "witnessDesignated", SKIPS_CENSUS),
    ], None, None)),
    ("releasing", root(chain(&[&RESERVED, &RENEWED]), &["witnessKeptStandby"], &[
        ("release-reads-shard-first", "StandbyCovered", "witnessKeptStandby", RELEASE_FIRST),
    ], None, None)),
    ("moved", root(chain(&[&DESIGNATED, &MOVE]), &["witnessReplaced", "witnessConflict", "witnessTransferred"], &[
        ("end-ignores-standby", "DesignatedIsEnrolled", "witnessReplaced", &[END_STANDBY]),
    ], None, None)),
    ("unenrolled", root(reserve(0, 2, 1), &["witnessUnenrolled"], &[
        ("designate-unenrolled", "DesignatedIsEnrolled", "witnessUnenrolled", &[(UNENROLLED_LINE, "")]),
    ], None, None)),
    ("crashed", root(chain(&[&RESERVED, &acts(&["crash(0)"]), &op(1, "reserve", 1, 2, 2)]),
                     &["witnessCrashConverges", "witnessTransferred"], &[], None, None)),
    ("begun", root(acts(&[r#"begin(0, "reserve", 1, 2)"#, r#"begin(1, "reserve", 2, 3)"#]), &["witnessConditionLost"],
                   &[], None, None)),
    ("bumped", root(BUMPED.clone(), &["witnessEarlierTenurePending"], &[
        ("census-write-ignores-version", "EntryTargetAdvances", "witnessEarlierTenurePending", IGNORES_CENSUS_VERSION),
    ], None, None)),
    ("cross", root(LOST_1.clone(), &[
        "witnessOneHostForBoth", "witnessHeadroom", "witnessOccupied", "witnessTransferred",
    ], &[
        ("stale-report", "HostAttachmentsWithinLimit", "witnessHeadroom", STALE_REPORT),
        ("occupy-ignores-owed", "HostAttachmentsWithinLimit", "witnessOccupied", OCCUPY_IGNORES_OWED),
        ("occupy-during-reservation", "HostAttachmentsWithinLimit", "witnessOccupied", OCCUPY_DURING_RESERVATION),
    ], Some(&S2H), Some(12))),
    ("cross-bumped", root(chain(&[&CLAIMED, &acts(&["bump(1)"])]), &["witnessKeptRecording", "witnessTransferred"], &[
        ("release-before-stuck-bound", "HostAttachmentsWithinLimit", "witnessKeptRecording", STUCK_BOUND),
    ], Some(&S2H), Some(11))),
    ("cross-fresh", root(chain(&[&DOUBLE_LOSS, &reserve(0, 1, 3), &attach(0, 1, 3)]), &["witnessFreshDesignated"], &[],
                         Some(&DOUBLE), None)),
    ("cross-both", root(chain(&[&LOST_1, &reserve(1, 2, 3), &attach(1, 2, 3), &op(1, "designate", 2, 3, 2)]),
                        &["witnessStandsByBoth", "witnessTransferred"], &[], Some(&CROSS_BOTH), None)),
    ("storm", root(STORM.clone(), &["witnessFullNoAttach", "witnessTransferred"], &[
        ("attach-before-reservation", "AttachFollowsReservation", "witnessFullNoAttach", &[(RECORD_GUARD, "")]),
        ("caps-disagree", "CensusUnderCap", "witnessFullNoAttach", CAPS_DISAGREE),
    ], Some(&S3), Some(11))),
    ("storm-taken", root(STORM_FREED.clone(), &[
        "witnessSlotTakenAfterTakeover", "witnessReservationFullAfterTakeover", "witnessTransferred",
    ], &[], Some(&S3), Some(7))),
    ("storm-racing", root(STORM_RACING.clone(), &["witnessExcluded", "witnessConditionLost", "witnessTransferred"], &[
        ("census-write-ignores-version", "CensusUnderCap", "witnessConditionLost", IGNORES_CENSUS_VERSION),
        ("census-write-ignores-version-roles", "StandbyRolesWithinHostLimit", "witnessConditionLost",
         IGNORES_CENSUS_VERSION),
        ("retry-without-replan", "StandbyRolesWithinHostLimit", "witnessConditionLost", RETRY_WITHOUT_REPLAN),
    ], Some(&S3), None)),
    ("storm-shared", root(chain(&[&STORM_FREED, &reserve(0, 2, 2)]), &[
        "witnessExcluded", "witnessListedAtLimit", "witnessTransferred",
    ], &[
        ("roles-unfiltered", "StandbyRolesWithinHostLimit", "witnessExcluded", ROLES_UNFILTERED),
    ], Some(&S3), None)),
    ("storm-recorded", root(chain(&[&STORM_CLAIMED, &op(0, "record", 1, 3, 3)]), &[
        "witnessAttachFailed", "witnessClosed", "witnessReenrolled", "witnessTransferred",
    ], &[], Some(&S3), None)),
    ("storm-designating", root(chain(&[&STORM_CLAIMED, &attach(0, 1, 3)]), &["witnessDesignated", "witnessTransferred"],
                               &[], Some(&S3), Some(8))),
    ("failed", root(chain(&[&reserve(0, 1, 2), &op(0, "record", 1, 2, 3), &acts(&["attachEnds(1, 2, false)"])]),
                    &["witnessMovedOnFailedAttach", "witnessUnenrolled"], &[
        ("designate-unenrolled", "DesignatedIsEnrolled", "witnessUnenrolled", &[(UNENROLLED_LINE, "")]),
    ], Some(&S2E), None)),
    ("ending", root(chain(&[&acts(&["endRead(1, 2)"]), &RESERVED]), &[
        "witnessReleasedAfterEnd", "witnessNamedEnded", "witnessTransferred",
    ], &[], None, None)),
    ("endingDesignation", root(ENDING_DESIGNATION.clone(),
                               &["witnessNamedEnded", "witnessTransferred"], &[], None, Some(6))),
    ("endingCross", root(chain(&[&LOST_1, &acts(&["endRead(1, 3)"])]), &[
        "witnessHeadroom", "witnessMovedOnLoss", "witnessTransferred",
    ], &[], Some(&CROSS_END), Some(12))),
]);

/// `root_cases` returns the cases of every root of [`PROJECTIONS`] in table
/// order.
///
/// # Errors
///
/// `root_cases` returns the first error from [`projection_cases`] and
/// discards any cases collected so far.
pub fn root_cases() -> Result<Vec<Case>, Refusal> {
    let mut cases = Vec::new();
    for (name, root) in PROJECTIONS.iter() {
        cases.extend(projection_cases("standbys", name, root)?);
    }
    Ok(cases)
}

/// The cases of the root of the takeover fence's step, which the family holds behind those of [`root_cases`].
///
/// # Errors
///
/// The error of [`projection_cases`].
pub fn fenced_cases() -> Result<Vec<Case>, Refusal> {
    let witnesses = ["witnessOwnerFenced"];
    let fenced = root(ENDED_OWNER.clone(), &witnesses, &[], None, None);
    projection_cases("standbys", "fenced", &fenced)
}
