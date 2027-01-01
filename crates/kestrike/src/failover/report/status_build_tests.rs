use super::*;
use crate::failover::bounds::Bounds;
use crate::failover::loss::{Health, Receipt, refused};
use crate::failover::records::{EventKind, Host, Reach, Record, ShardRecord, VolumeRecord};
use crate::failover::report::status::{
    ATTACHES, AttachOutcome, CLASSES, CREATES, Class, Create, DECISIONS, Decided, ENROLLMENTS,
    Enrollment, RECLAIMS, REFUSED, RESERVATIONS, Reclaim, Refused, Reservation, STANDBYS,
    STEP_ERRORS, Standby, StepError, ZonePart,
};
use crate::failover::report::tests::bare;
use crate::failover::report::{
    Ended, Gauge, Hold, HostReport, Members, Metadata, Phase, REFUSALS, RecordedRole, Refusal,
    ReportError, VolumeEntry,
};
use crate::failover::serving::{Denial, State};
use crate::failover::sim::host;
use crate::failover::standbys::tests::report_of;
use crate::failover::standbys::{Closed, Need, Zone};
use crate::failover::zone_loop::evidence::{HostEvidence, VolumeJudgement};
use crate::failover::zone_loop::observe::{Completeness, HostView, ShardRecords, Source};
use crate::failover::zone_loop::status::{
    Blocker, EnrollPhase, Holds, ShardState, ShardStatus, VerdictCounts, ZoneStatus,
};
use crate::failover::zone_loop::tests::directory::entry;
use crate::net::ownership::{ActivatedEpoch, Shard};
use crate::storage::AuthorityRefusal;
use crate::storage::store::{Alarm, StoreError, Tally};
use crate::storage::store_tests::{instance_reach, record};

const VOLUME_V3: &[u8] = include_bytes!("../fixtures/volume-v3.rec");

fn shard(number: u32) -> Shard {
    Shard::new(number).unwrap()
}

fn known(used: u64, limit: u64) -> Members {
    Members::Known { used, limit }
}

fn at_code<T: PartialEq>(table: &[T], value: T) -> usize {
    table.iter().position(|listed| *listed == value).unwrap()
}

pub(crate) fn zone_status(shards: Vec<ShardStatus>) -> ZoneStatus {
    ZoneStatus {
        shards,
        census: Some(3),
        cap: 64,
        cap_below: None,
        inflight: Some(0),
        holders: Some(Vec::new()),
        holds: Holds::default(),
        verdicts: Some(VerdictCounts::default()),
        complete: Completeness {
            reports: true,
            instances: true,
            volumes: true,
            store: true,
        },
        unnamed: Some(0),
        unjudged: 0,
        gate: None,
        owed: 0,
        tick: 1,
        started_us: 0,
    }
}

fn row(number: u32, state: ShardState, exposure_us: Option<u64>) -> ShardStatus {
    ShardStatus {
        shard: shard(number),
        state,
        blocker: None,
        limit: None,
        target: None,
        closed: None,
        exposure_us,
        overdue: false,
        unserved: None,
        moved: None,
    }
}

fn host_view(number: u64, verdict: HostEvidence, report: Option<HostReport>) -> HostView {
    HostView {
        entry: entry(number, 0),
        verdict,
        answered: true,
        read: true,
        report: report.map(std::sync::Arc::new),
        advanced_us: None,
        preceded_us: None,
        unhealthy: 0,
        down: verdict == HostEvidence::Lost,
        held_us: 0,
        gap_us: None,
        over_us: 0,
        stated: None,
        last_stated: None,
    }
}

fn reported(number: u64, entries: Vec<VolumeEntry>) -> HostReport {
    let mut report = report_of(host(number), Gauge::Unavailable, Gauge::Unavailable);
    report.entries = entries;
    report
}

/// The records of shard `number`, owned by host 11 at `E = 1` on `active`, with `entries` as the accepted entries at
/// the record's tenure.
fn records(number: u32, active: VolumeRecord, entries: Vec<(Host, VolumeEntry)>) -> ShardRecords {
    ShardRecords {
        receipt_version: None,
        record: ShardRecord {
            shard: shard(number),
            owner: host(11),
            attempts: 1,
            spare: None,
            standby: None,
            ..record()
        },
        active,
        spare: None,
        receipt: None::<Receipt>,
        replacement: None,
        page_zero: None,
        entries,
        held: false,
        unsent: false,
        unformatted: false,
        judgement: VolumeJudgement {
            health: Some(Health::Available),
            others: 0,
            complete: true,
            streak: 0,
            confirmed: false,
        },
    }
}

/// Host 11's serving entry for shard `number` at `(g, 2)`, changed by `change`.
fn owner_entry(number: u32, change: impl FnOnce(&mut VolumeEntry)) -> (Host, VolumeEntry) {
    let mut entry = VolumeEntry {
        shard: shard(number),
        tenure: Some((record().generation, ActivatedEpoch::new(2).unwrap())),
        serving: Some(State::Serving),
        phase: Some(Phase::Serving),
        ..bare("vol-0a", RecordedRole::Owner)
    };
    change(&mut entry);
    (host(11), entry)
}

/// The stored format-3 volume fixture: live attaches of hosts 12 and 15, host 12's enrolled pair, host 13's ended
/// entry that its pair pins, and host 14's gone entry.
fn v3() -> VolumeRecord {
    <VolumeRecord as Record>::decode(VOLUME_V3).unwrap()
}

/// The fresh window the builder tests run under.
const FRESH_US: u64 = 1_000;
/// The attach stuck bound the builder tests run under: an enrolling shard counts past it once its exposure exceeds it.
const STUCK_US: u64 = 1_000;

fn build(
    hosts: &[HostView],
    shards: &[(ShardStatus, Option<ShardRecords>)],
    memory: &mut Memory,
    bounds: &Bounds,
    now_us: u64,
) -> ZonePart {
    let fed: Vec<(&HostView, bool)> = hosts.iter().map(|view| (view, false)).collect();
    build_fed(&fed, shards, memory, bounds, now_us)
}

/// Builds one part from `hosts`, each beside whether its report is silent, and `shards`, none of whose
/// reservations the plan admitted.
fn build_fed(
    hosts: &[(&HostView, bool)],
    shards: &[(ShardStatus, Option<ShardRecords>)],
    memory: &mut Memory,
    bounds: &Bounds,
    now_us: u64,
) -> ZonePart {
    build_classed(hosts, shards, none(), memory, bounds, now_us).0
}

fn none() -> PageReads {
    PageReads::default()
}

/// The part [`build_fed`] builds, beside the class `Builder::shard` returned for each of `shards`, in their order.
fn build_classed(
    hosts: &[(&HostView, bool)],
    shards: &[(ShardStatus, Option<ShardRecords>)],
    page_zero: PageReads,
    memory: &mut Memory,
    bounds: &Bounds,
    now_us: u64,
) -> (ZonePart, Vec<Class>) {
    let mut status = zone_status(shards.iter().map(|(row, _)| *row).collect());
    let views: Vec<HostView> = hosts.iter().map(|(view, _)| (*view).clone()).collect();
    status.verdicts = Some(VerdictCounts::of(&views));
    let tally = Tally::default();
    let store = (Alarm::Clear, &tally);
    let clock = Clock {
        now_us,
        fresh_us: FRESH_US,
        stuck_us: STUCK_US,
    };
    let fed = hosts.iter().copied();
    let mut builder = Builder::new((Zone(1), &status), fed, memory, bounds, store, clock);
    builder.page_zero(page_zero);
    let classes = (shards.iter())
        .map(|(row, records)| builder.shard(row, records.as_ref(), false))
        .collect();
    (builder.finish(), classes)
}

fn wide() -> Bounds {
    Bounds::new(8, 2, 100, 10, 20, 5).unwrap()
}

/// A survey state of shard 1 and its owner's accepted entries, beside the class they give.
type ServingClass = (ShardState, Vec<(Host, VolumeEntry)>, Class);

/// The table of serving classes, under a live owner whose report is fresh. The final entry of a bring-up held on a
/// `collided` or a `metadata-failed` load reads `blocked`, as every entry of a held phase does: a builder that read
/// it as no entry of its process would class the shard `silent`.
fn serving_classes() -> [ServingClass; 9] {
    use crate::failover::report::tests::held_unrefused;
    let withdrawn = owner_entry(1, |e| e.serving = Some(State::Withdrawn));
    let recovering = owner_entry(1, |e| {
        e.serving = None;
        e.phase = Some(Phase::Recovering);
    });
    let held = owner_entry(1, |e| e.phase = Some(Phase::Held));
    let unrefused = |ending: Metadata| {
        let (host, serving) = owner_entry(1, |_| {});
        (host, held_unrefused(&serving, ending))
    };
    let (collided, failed) = (
        unrefused(Metadata::Collided),
        unrefused(Metadata::MetadataFailed),
    );
    let serving = owner_entry(1, |_| {});
    [
        (ShardState::Protected, vec![withdrawn], Class::Withdrawn),
        (ShardState::Protected, vec![recovering], Class::Recovering),
        (ShardState::Protected, vec![held], Class::Blocked),
        (ShardState::Protected, vec![collided], Class::Blocked),
        (ShardState::Protected, vec![failed], Class::Blocked),
        (ShardState::Protected, vec![], Class::Silent),
        (ShardState::Initial, vec![], Class::Fresh),
        (ShardState::ReplacementHeld, vec![], Class::Cold),
        (ShardState::VolumeImpaired, vec![serving], Class::Blocked),
    ]
}

/// ONE-CLASSIFICATION: each survey state and owner entry gives its class. An owner entry that reads `unloadable`
/// is `blocked`, counted once and named by an exception row; its clean twin, a serving entry, is `served` with no
/// row.
#[test]
fn the_survey_and_the_owner_entry_give_each_serving_class() {
    let hosts = [host_view(
        11,
        HostEvidence::Live,
        Some(reported(11, vec![])),
    )];
    let class = |state: ShardState, entries: Vec<(Host, VolumeEntry)>| {
        let shards = [(row(1, state, None), Some(records(1, v3(), entries)))];
        let part = build(&hosts, &shards, &mut Memory::default(), &wide(), 5);
        assert_eq!(part.classes.iter().sum::<u32>(), 1);
        let at = part.classes.iter().position(|&n| n == 1).unwrap();
        let rows: Vec<Shard> = part.rows.iter().map(|row| row.shard).collect();
        (CLASSES[at], rows)
    };
    let unloadable = owner_entry(1, |e| e.metadata = Some(Metadata::Unloadable));
    assert_eq!(
        class(ShardState::Protected, vec![unloadable]),
        (Class::Blocked, vec![shard(1)])
    );
    assert_eq!(
        class(ShardState::Protected, vec![owner_entry(1, |_| {})]),
        (Class::Served, vec![])
    );
    for (state, entries, expected) in serving_classes() {
        assert_eq!(class(state, entries).0, expected, "{state:?}");
    }
    let unread = ShardState::Unobserved(Source::Store(StoreError::Unavailable));
    let shards = [(row(1, unread, None), None)];
    let part = build(&hosts, &shards, &mut Memory::default(), &wide(), 5);
    assert_eq!(part.classes[at_code(CLASSES, Class::Silent)], 1);
    let lost = [host_view(11, HostEvidence::Lost, None)];
    let shards = [(
        row(1, ShardState::NoCandidate, Some(0)),
        Some(records(1, v3(), vec![])),
    )];
    let part = build(&lost, &shards, &mut Memory::default(), &wide(), 5);
    assert_eq!(part.classes[at_code(CLASSES, Class::Fresh)], 1);
    assert_eq!(part.needs, [0, 1], "a lost owner needs a fresh host");
    let held_tenure = owner_entry(1, |e| {
        e.serving = Some(State::Withdrawn);
        e.phase = None;
        e.hold = Some(Hold::Held);
    });
    let released = owner_entry(1, |e| {
        e.serving = Some(State::Withdrawn);
        e.phase = None;
        e.hold = Some(Hold::Clear);
    });
    for (entries, expected) in [
        (vec![held_tenure], Class::Blocked),
        (vec![released], Class::Withdrawn),
    ] {
        assert_eq!(class(ShardState::Protected, entries).0, expected);
    }
}

/// The class `Builder::shard` returns for a row is the class it counted for the row into the part's `classes`: over
/// the table of serving classes and a served row, which the builder reads with their records, and for two rows
/// with no records, which return ahead of the record counts: an unread row, and a shard with no record, whose
/// class `Fresh` differs from the class a shard without records falls back to.
#[test]
fn the_class_a_shard_returns_is_the_class_the_part_counts_for_it() {
    let host = host_view(11, HostEvidence::Live, Some(reported(11, vec![])));
    let served = (
        ShardState::Protected,
        vec![owner_entry(1, |_| {})],
        Class::Served,
    );
    let unread = ShardState::Unobserved(Source::Store(StoreError::Unavailable));
    let table = (serving_classes().into_iter().chain([served]))
        .map(|(state, entries, class)| (state, Some(records(1, v3(), entries)), class))
        .chain([
            (unread, None, Class::Silent),
            (ShardState::Initial, None, Class::Fresh),
        ]);
    for (state, records, expected) in table {
        let read = records.is_some();
        let shards = [(row(1, state, None), records)];
        let fed = [(&host, false)];
        let (part, returned) =
            build_classed(&fed, &shards, none(), &mut Memory::default(), &wide(), 5);
        let mut counted = [0; CLASSES.len()];
        counted[at_code(CLASSES, expected)] = 1;
        assert_eq!(part.classes, counted, "{state:?}, records read: {read}");
        assert_eq!(returned, [expected], "{state:?}, records read: {read}");
    }
}

/// The class a shard returns is the one counted on the same tick, whatever class the memory holds for the shard
/// from the tick before. Over one memory the owner's entry reads withdrawn, then held, and then the tick cannot read
/// the shard: each build returns and counts its own class, `Withdrawn`, `Blocked` and `Silent`, at the tail return
/// and at the early one. Each build lists the shard's exception row, and the memory keeps the class of a shard that
/// takes one, for the row's age on the next tick, so a builder that returned the class its memory holds would return
/// the tick before's on the second and the third build.
#[test]
fn the_class_a_shard_returns_is_its_own_tick_s_under_a_memory_that_holds_another() {
    let host = host_view(11, HostEvidence::Live, Some(reported(11, vec![])));
    let withdrawn = owner_entry(1, |e| e.serving = Some(State::Withdrawn));
    let held = owner_entry(1, |e| e.phase = Some(Phase::Held));
    let unread = ShardState::Unobserved(Source::Store(StoreError::Unavailable));
    let ticks = [
        (
            ShardState::Protected,
            Some(vec![withdrawn]),
            Class::Withdrawn,
        ),
        (ShardState::Protected, Some(vec![held]), Class::Blocked),
        (unread, None, Class::Silent),
    ];
    let mut memory = Memory::default();
    for ((state, entries, expected), now_us) in ticks.into_iter().zip(5..) {
        let records = entries.map(|entries| records(1, v3(), entries));
        let shards = [(row(1, state, None), records)];
        let fed = [(&host, false)];
        let (part, returned) = build_classed(&fed, &shards, none(), &mut memory, &wide(), now_us);
        let mut counted = [0; CLASSES.len()];
        counted[at_code(CLASSES, expected)] = 1;
        assert_eq!(part.classes, counted, "{state:?} at {now_us}");
        let rows: Vec<_> = (part.rows.iter().map(|row| (row.shard, row.class))).collect();
        assert_eq!(rows, [(shard(1), expected)], "the row the memory keeps");
        assert_eq!(returned, [expected], "{state:?} at {now_us}");
    }
}

/// Each shard of one build returns its own class, in the order the builder was fed, whatever the shard before it
/// returned. Five shards in one build: a held owner, a served shard, an unread shard, a second served shard and a
/// shard with no record return `Blocked`, `Served`, `Silent`, `Served` and `Fresh`, and the part counts the same
/// five. The two served shards take no exception row and the unread shard returns ahead of the record counts, so a
/// return that carried the last row's class or the last tail's would repeat a neighbour's class there.
#[test]
fn each_shard_of_one_build_returns_the_class_the_part_counts_for_it() {
    let host = host_view(11, HostEvidence::Live, Some(reported(11, vec![])));
    let read = |number, state, entries| {
        (
            row(number, state, None),
            Some(records(number, v3(), entries)),
        )
    };
    let unread = ShardState::Unobserved(Source::Store(StoreError::Unavailable));
    let held = owner_entry(1, |e| e.phase = Some(Phase::Held));
    let shards = [
        read(1, ShardState::Protected, vec![held]),
        read(2, ShardState::Protected, vec![owner_entry(2, |_| {})]),
        (row(3, unread, None), None),
        read(4, ShardState::Protected, vec![owner_entry(4, |_| {})]),
        (row(5, ShardState::Initial, None), None),
    ];
    let fed = [(&host, false)];
    let (part, returned) = build_classed(&fed, &shards, none(), &mut Memory::default(), &wide(), 5);
    let expected = [
        Class::Blocked,
        Class::Served,
        Class::Silent,
        Class::Served,
        Class::Fresh,
    ];
    assert_eq!(returned, expected);
    let listed: Vec<u32> = part.rows.iter().map(|row| row.shard.get()).collect();
    assert_eq!(listed, [1, 3, 5], "a served shard takes no row");
    let mut counted = [0; CLASSES.len()];
    for class in expected {
        counted[at_code(CLASSES, class)] += 1;
    }
    assert_eq!(part.classes, counted);
}

/// RECORD-LOSS in the need counts: the part counts the need the plan schedules, which `plan::need_of` judges
/// over the active volume's record. With hosts 12, 13 and 15 live, an owner whose attach ended needs a fresh host
/// and a named standby whose attach ended needs a standby; with both attaches live and the standby's pair enrolled
/// the shard counts in neither slot; a named standby whose live attach holds no enrolled pair counts as a lost one,
/// so its shard needs a standby under a live owner and a fresh host under an owner whose attach ended; and a record
/// of another volume leaves the count to the hosts' verdicts.
#[test]
fn an_ended_attach_of_the_active_volume_counts_as_the_need_the_plan_schedules() {
    let live = |number| host_view(number, HostEvidence::Live, Some(reported(number, vec![])));
    let hosts = [live(12), live(13), live(15)];
    let needs = |owner: u64, standby: Option<u64>, active: VolumeRecord| {
        let mut held = records(1, active, vec![]);
        held.record.owner = host(owner);
        held.record.standby = standby.map(host);
        let shards = [(row(1, ShardState::Protected, None), Some(held))];
        build(&hosts, &shards, &mut Memory::default(), &wide(), 5).needs
    };
    let active = || VolumeRecord {
        volume: record().active,
        ..v3()
    };
    let enrolled = |standby: u64| {
        let volume = active();
        let pair = crate::failover::evidence::Pair {
            key: volume.attach_key(host(standby)).unwrap(),
            ..crate::failover::evidence_tests::pair(9, 9, 9)
        };
        volume
            .enroll(host(standby), pair, &wide())
            .unwrap()
            .unwrap()
    };
    assert!(active().live(host(15)).is_some() && active().enrolled(host(15)).is_none());
    assert_eq!(
        needs(12, Some(15), enrolled(15)),
        [0, 0],
        "both attaches live"
    );
    assert_eq!(needs(12, Some(13), active()), [1, 0], "the standby's ended");
    assert_eq!(needs(13, None, active()), [0, 1], "the owner's ended");
    assert_eq!(
        needs(13, Some(15), enrolled(15)),
        [0, 0],
        "a live enrolled standby covers"
    );
    assert_eq!(
        needs(13, Some(15), active()),
        [0, 1],
        "a live standby with no enrolled pair covers no ended owner"
    );
    assert_eq!(
        needs(12, Some(15), active()),
        [1, 0],
        "a live owner beside a standby with no enrolled pair"
    );
    assert_ne!(v3().volume, record().active);
    assert_eq!(needs(13, None, v3()), [1, 0], "another volume's record");
}

/// A lost owner outranks its cached serving entry and reads `fresh`; an owner whose report is silent reads `silent`
/// beside its cached serving entry; the same entry from a fresh report reads `served`, with the owner's verdict
/// unknown, as a failed instance listing leaves it.
#[test]
fn an_owner_entry_decides_only_while_the_owner_report_is_fresh() {
    let class = |verdict: HostEvidence, silent: bool| {
        let owner = host_view(11, verdict, Some(reported(11, vec![])));
        let records = records(1, v3(), vec![owner_entry(1, |_| {})]);
        let shards = [(row(1, ShardState::Protected, None), Some(records))];
        let part = build_fed(
            &[(&owner, silent)],
            &shards,
            &mut Memory::default(),
            &wide(),
            5,
        );
        let at = part.classes.iter().position(|&n| n == 1).unwrap();
        let rows: Vec<Class> = part.rows.iter().map(|row| row.class).collect();
        (CLASSES[at], rows)
    };
    assert_eq!(
        class(HostEvidence::Lost, false),
        (Class::Fresh, vec![Class::Fresh])
    );
    assert_eq!(
        class(HostEvidence::Live, true),
        (Class::Silent, vec![Class::Silent])
    );
    assert_eq!(class(HostEvidence::Live, false), (Class::Served, vec![]));
    assert_eq!(class(HostEvidence::Unknown, false), (Class::Served, vec![]));
}

/// A held restart's diagnostic entry in the owner's fresh report reads `blocked` at the record's tenure and one
/// attempt above the read, with the owner live, in conflict or unknown, as a failed instance listing leaves it; the
/// survey's match, which needs a live owner, is absent in the last two. A silent report reads `silent`, a lost owner
/// `fresh`, and an entry two attempts below the record, for another volume or for another shard decides nothing.
#[test]
fn a_held_restart_entry_in_the_owner_s_fresh_report_reads_blocked_under_each_verdict_but_lost() {
    let read = records(1, v3(), vec![]).record;
    let entry = crate::host::agent::tests::held_final(&read, crate::host::link::tests::run(7))
        .entry
        .unwrap();
    assert!(entry.held_restart());
    let class = |verdict: HostEvidence, silent: bool, bumps: u32, entry: VolumeEntry| {
        let owner = host_view(11, verdict, Some(reported(11, vec![entry])));
        let mut records = records(1, v3(), vec![]);
        records.record.attempts += bumps;
        let matched = verdict == HostEvidence::Live
            && bumps < 2
            && entry.volume == read.active
            && entry.shard == read.shard;
        records.held = matched;
        let shards = [(row(1, ShardState::Protected, None), Some(records))];
        let fed = [(&owner, silent)];
        let part = build_fed(&fed, &shards, &mut Memory::default(), &wide(), 5);
        CLASSES[part.classes.iter().position(|&n| n == 1).unwrap()]
    };
    for verdict in [
        HostEvidence::Live,
        HostEvidence::Conflict,
        HostEvidence::Unknown,
    ] {
        for bumps in [0, 1] {
            assert_eq!(
                class(verdict, false, bumps, entry),
                Class::Blocked,
                "{verdict:?}, {bumps} bumps"
            );
        }
        assert_eq!(class(verdict, true, 0, entry), Class::Silent, "{verdict:?}");
        assert_eq!(
            class(verdict, false, 2, entry),
            Class::Silent,
            "{verdict:?}"
        );
        let elsewhere = VolumeEntry {
            volume: v3().volume,
            ..entry
        };
        assert_ne!(elsewhere.volume, read.active);
        assert_eq!(
            class(verdict, false, 0, elsewhere),
            Class::Silent,
            "{verdict:?}"
        );
        let other = VolumeEntry {
            shard: shard(2),
            ..entry
        };
        assert_ne!(other.shard, read.shard);
        assert_eq!(
            class(verdict, false, 0, other),
            Class::Silent,
            "another shard, {verdict:?}"
        );
    }
    assert_eq!(class(HostEvidence::Lost, false, 0, entry), Class::Fresh);
}

/// Every survey state that fixes a class gives it, and every other state leaves the class to the owner's entry.
#[test]
fn each_survey_state_fixes_its_class_or_defers_to_the_entry() {
    use crate::failover::loss::Phase as ReceiptPhase;
    let enrolling = ShardState::Enrolling {
        need: Need::Standby,
        phase: EnrollPhase::Reserved,
        host: host(12),
    };
    let unread = ShardState::Unobserved(Source::Store(StoreError::Unavailable));
    for (state, class) in [
        (ShardState::Protected, None),
        (ShardState::Initial, Some(Class::Fresh)),
        (enrolling, None),
        (ShardState::NoCandidate, None),
        (ShardState::Closed, None),
        (ShardState::StandbyUnknown, None),
        (ShardState::StandbySilent, None),
        (ShardState::StandbyUnhealthy, None),
        (ShardState::OwnerUnknown, None),
        (ShardState::VolumeImpaired, Some(Class::Blocked)),
        (ShardState::LossUnconfirmed, Some(Class::Blocked)),
        (
            ShardState::Replacing {
                phase: ReceiptPhase::Open,
            },
            Some(Class::Cold),
        ),
        (ShardState::ReplacementHeld, Some(Class::Cold)),
        (ShardState::ReplacementExhausted, Some(Class::Cold)),
        (ShardState::RetirementRequested, Some(Class::Blocked)),
        (unread, Some(Class::Silent)),
    ] {
        assert_eq!(state.class(), class, "{state:?}");
    }
}

#[test]
fn a_replacement_that_no_disk_fits_reads_blocked_and_every_other_one_cold() {
    use crate::failover::loss::Phase as ReceiptPhase;
    let hosts = [host_view(11, HostEvidence::Lost, None)];
    let replacing = |phase| ShardState::Replacing { phase };
    let (open, issued) = (
        replacing(ReceiptPhase::Open),
        replacing(ReceiptPhase::Issued),
    );
    let fits_none = Some(Blocker::NoEligibleHost);
    for (state, blocker, class) in [
        (open, fits_none, Class::Blocked),
        (issued, fits_none, Class::Blocked),
        (open, None, Class::Cold),
        (issued, Some(Blocker::ForeignVolume), Class::Cold),
        (ShardState::ReplacementHeld, fits_none, Class::Cold),
        (ShardState::NoCandidate, fits_none, Class::Fresh),
    ] {
        let status = ShardStatus {
            blocker,
            ..row(1, state, None)
        };
        let shards = [(status, Some(records(1, v3(), vec![])))];
        let part = build(&hosts, &shards, &mut Memory::default(), &wide(), 5);
        let mut counted = [0; CLASSES.len()];
        counted[at_code(CLASSES, class)] = 1;
        assert_eq!(part.classes, counted, "{state:?} {blocker:?}");
        let rows: Vec<(Shard, Class)> = (part.rows.iter())
            .map(|row| (row.shard, row.class))
            .collect();
        assert_eq!(rows, [(shard(1), class)], "{state:?} {blocker:?}");
    }
    let counts = |state, blocker| {
        let status = ShardStatus {
            blocker,
            ..row(1, state, None)
        };
        let mut read = records(1, v3(), vec![]);
        read.record.attempts = 0;
        let shards = [(status, Some(read))];
        build(&hosts, &shards, &mut Memory::default(), &wide(), 5).owners_lost_unfenced
    };
    assert_eq!(counts(ShardState::Initial, None), 1);
    assert_eq!(counts(open, fits_none), 0);
    assert_eq!(counts(issued, fits_none), 0);
}

fn silent_shards(
    numbers: core::ops::RangeInclusive<u32>,
) -> Vec<(ShardStatus, Option<ShardRecords>)> {
    let silent = |n| {
        let records = records(n, v3(), vec![]);
        (row(n, ShardState::Protected, None), Some(records))
    };
    numbers.map(silent).collect()
}

/// Forty shards outside the served class in one zone keep thirty-two rows, oldest first and then by shard, and
/// count eight omitted; a row's age counts from the first tick that observed the shard in its class and restarts
/// when the class changes.
#[test]
fn forty_shards_outside_the_served_class_keep_thirty_two_rows_oldest_first() {
    let hosts = [host_view(
        11,
        HostEvidence::Live,
        Some(reported(11, vec![])),
    )];
    let mut memory = Memory::default();
    build(&hosts, &silent_shards(1..=20), &mut memory, &wide(), 100);
    let all = silent_shards(1..=40);
    let part = build(&hosts, &all, &mut memory, &wide(), 300);
    assert_eq!((part.rows.len(), part.omitted), (MAX_ROWS, 8));
    assert_eq!(part.classes[at_code(CLASSES, Class::Silent)], 40);
    let order: Vec<(u64, u32)> = (part.rows.iter())
        .map(|row| (row.age_us, row.shard.get()))
        .collect();
    let expected: Vec<(u64, u32)> = (1..=20)
        .map(|n| (200, n))
        .chain((21..=32).map(|n| (0, n)))
        .collect();
    assert_eq!(order, expected);
    let mut changed = all;
    let held = owner_entry(1, |e| e.phase = Some(Phase::Held));
    changed[0].1 = Some(records(1, v3(), vec![held]));
    let part = build(&hosts, &changed, &mut memory, &wide(), 400);
    let blocked = part.rows.iter().find(|row| row.shard == shard(1));
    assert_eq!(blocked, None, "a new class restarts the age");
    assert_eq!(part.classes[at_code(CLASSES, Class::Blocked)], 1);
    assert_eq!(part.omitted, 8);
}

/// The volume-record gauges, a reclaim outcome and a `Closed` cause each count once under their own name: the v3
/// fixture's ended entry that a pair pins and its gone entry, the same record with that pair dropped (an end
/// awaiting its detach), a `detach-unknown` reclaim step, and a closed shard's cause. The builder counts the cause
/// the survey's row carries and keeps the record and bounds fixed: over the v3 fixture under wide bounds a closed row
/// counts `own-entry` or `key-taken` as the row names it; a closed row with no cause, over the record at the pair
/// cap, counts in no cell; and a row in another state counts its cause in no cell. Each row's `attach-closed`
/// blocker counts once beside it.
#[test]
fn volume_gauges_reclaim_outcomes_and_closed_causes_count_once_each() {
    let hosts: Vec<HostView> = (11..=15)
        .map(|n| host_view(n, HostEvidence::Live, None))
        .collect();
    let mut unpaired = v3();
    unpaired.pairs.retain(|held| held.host != host(13));
    let mut memory = Memory::default();
    memory.events.reclaimed(Reclaim::DetachUnknown);
    let narrow = Bounds::new(2, 2, 100, 10, 20, 5).unwrap();
    let closed = ShardStatus {
        closed: Some(Closed::PairCap),
        blocker: Some(Blocker::AttachClosed),
        ..row(2, ShardState::Closed, Some(0))
    };
    let shards = [
        (
            row(1, ShardState::Protected, None),
            Some(records(1, v3(), vec![])),
        ),
        (closed, Some(records(2, unpaired, vec![]))),
    ];
    let part = build(&hosts, &shards, &mut memory, &narrow, 5);
    let a = part.attaches;
    assert_eq!(
        (a.live, a.ended_paired, a.ended_unpaired, a.gone),
        (4, 1, 1, 2)
    );
    assert_eq!(a.pairs, known(3, 4));
    assert_eq!(a.closed, [0, 0, 1, 0, 0]);
    assert_eq!(part.blockers[Blocker::AttachClosed.position()], 1);
    let reclaims = part.events.reclaims;
    assert_eq!(reclaims[at_code(RECLAIMS, Reclaim::DetachUnknown)], 1);
    assert_eq!(reclaims.iter().sum::<u32>(), 1);
    let mut at_cap = v3();
    at_cap.pairs.retain(|held| held.host != host(13));
    for (state, cause, volume, bounds, cells) in [
        (
            ShardState::Closed,
            Some(Closed::OwnEntry),
            v3(),
            wide(),
            [0, 0, 0, 1, 0],
        ),
        (
            ShardState::Closed,
            Some(Closed::KeyTaken),
            v3(),
            wide(),
            [0, 0, 0, 0, 1],
        ),
        (ShardState::Closed, None, at_cap, narrow, [0; 5]),
        (
            ShardState::NoCandidate,
            Some(Closed::OwnEntry),
            v3(),
            wide(),
            [0; 5],
        ),
    ] {
        let fed = ShardStatus {
            state,
            closed: cause,
            ..closed
        };
        let shards = [(fed, Some(records(2, volume, vec![])))];
        let part = build(&hosts, &shards, &mut memory, &bounds, 5);
        assert_eq!(part.attaches.closed, cells, "{state:?} {cause:?}");
        assert_eq!(
            part.blockers[Blocker::AttachClosed.position()],
            1,
            "{state:?} {cause:?}"
        );
    }
    let mut detached = v3();
    detached.push(EventKind::Detach, host(12), 0).unwrap();
    let shards = [(
        row(1, ShardState::Protected, None),
        Some(records(1, detached, vec![])),
    )];
    let part = build(&hosts, &shards, &mut Memory::default(), &wide(), 5);
    assert_eq!(
        part.attaches.ended_paired, 1,
        "a pair pinning an attach that a detach ended is no ended entry"
    );
    // Host 13 attaches again and that attach ends: its pair still pins the earlier ended entry, and the later one
    // awaits its detach. The counts are independent of which hosts `build` receives.
    let mut again = v3();
    again.push(EventKind::Attach, host(13), 0).unwrap();
    again.push(EventKind::Ended, host(13), 0).unwrap();
    let shards = [(
        row(1, ShardState::Protected, None),
        Some(records(1, again, vec![])),
    )];
    let listed = build(&hosts, &shards, &mut Memory::default(), &wide(), 5).attaches;
    let others: Vec<HostView> = (hosts.iter().filter(|view| view.entry.host != host(13)))
        .cloned()
        .collect();
    let paired = build(&others, &shards, &mut Memory::default(), &wide(), 5).attaches;
    let unlisted = build(&[], &shards, &mut Memory::default(), &wide(), 5).attaches;
    for (fed, attaches) in [(5, listed), (4, paired), (0, unlisted)] {
        assert_eq!(
            (
                attaches.ended_paired,
                attaches.ended_unpaired,
                attaches.gone
            ),
            (1, 1, 1),
            "{fed} hosts fed"
        );
    }
}

#[test]
fn a_marked_host_counts_under_the_entry_behind_its_mark() {
    let counted = |volume: &VolumeRecord| {
        let shards = [(
            row(1, ShardState::Protected, None),
            Some(records(1, volume.clone(), vec![])),
        )];
        let a = build(&[], &shards, &mut Memory::default(), &wide(), 5).attaches;
        (a.ended_paired, a.ended_unpaired, a.gone)
    };
    let mut held = v3();
    held.push(EventKind::Detach, host(13), 0).unwrap();
    assert!(held.deposed(host(13)).is_some(), "premise: 13 is marked");
    assert_eq!(counted(&held), (1, 0, 1), "marked beside its pair");
    held.pairs.retain(|pair| pair.host != host(13));
    assert_eq!(counted(&held), (0, 1, 1), "marked with its pair dropped");
    let mut events = held.events.iter_mut();
    let entry = events.find(|event| event.host == host(13) && event.kind == EventKind::Ended);
    entry.unwrap().kind = EventKind::Gone;
    assert_eq!(counted(&held), (0, 0, 2), "marked with its entry gone");
}

/// A volume holding more recorded pairs than the pair cap reads its pairs beside the cap, and the part seals and
/// accepts with both values unchanged.
#[test]
fn pairs_above_the_pair_cap_read_beside_the_cap() {
    let hosts = [host_view(11, HostEvidence::Live, None)];
    let tight = Bounds::new(1, 2, 100, 10, 20, 5).unwrap();
    let shards = [(
        row(1, ShardState::Protected, None),
        Some(records(1, v3(), vec![])),
    )];
    let part = build(&hosts, &shards, &mut Memory::default(), &tight, 5);
    let cap = tight.pair_cap() as u64;
    assert_eq!(part.attaches.pairs, known(2, cap));
    assert!(cap < 2, "the fixture's two pairs exceed the cap");
    let bytes = crate::failover::report::status::tests::sealed(std::slice::from_ref(&part));
    let accepted = crate::failover::report::status::StatusReader::default()
        .accept(&bytes, crate::failover::report::status::tests::key_of)
        .unwrap();
    assert_eq!(accepted.zones[0].attaches.pairs, known(2, cap));
}

/// STALE-SERVING: a fresh entry of host 12 that reads serving at `(g, 2)` while the shard record stands at `(g, 4)`
/// is stale from the first tick and counts once it has been stale for longer than the fresh window, its age growing
/// across ticks, whatever the host's verdict. Its clean twins count nothing: the same entry withdrawn, the same entry
/// from a silent report, the same entry at the record's own tenure, and an entry of another shard.
#[test]
fn a_serving_entry_below_the_record_s_tenure_reads_stale() {
    let stale =
        |change: fn(&mut VolumeEntry), verdict: HostEvidence, silent: bool, attempts: u32| {
            let (_, entry) = owner_entry(1, change);
            let owner = host_view(11, HostEvidence::Live, Some(reported(11, vec![])));
            let other = host_view(12, verdict, Some(reported(12, vec![entry])));
            let mut records = records(1, v3(), vec![]);
            records.record.attempts = attempts;
            let shards = [(row(1, ShardState::Protected, None), Some(records))];
            let mut memory = Memory::default();
            let fed = [(&owner, false), (&other, silent)];
            let first = build_fed(&fed, &shards, &mut memory, &wide(), 1_000);
            let at_window = build_fed(&fed, &shards, &mut memory, &wide(), 1_000 + FRESH_US);
            let later = build_fed(&fed, &shards, &mut memory, &wide(), 4_000);
            let counts = [
                first.stale_serving,
                at_window.stale_serving,
                later.stale_serving,
            ];
            (counts, later.stale_oldest_us)
        };
    let live = HostEvidence::Live;
    assert_eq!(stale(|_| {}, live, false, 2), ([0, 0, 1], Some(3_000)));
    for verdict in [HostEvidence::Conflict, HostEvidence::Unknown] {
        assert_eq!(
            stale(|_| {}, verdict, false, 2),
            ([0, 0, 1], Some(3_000)),
            "{verdict:?}"
        );
    }
    let withdrawn: fn(&mut VolumeEntry) = |e| e.serving = Some(State::Withdrawn);
    assert_eq!(stale(withdrawn, live, false, 2), ([0; 3], None));
    assert_eq!(
        stale(|_| {}, live, true, 2),
        ([0; 3], None),
        "a silent report"
    );
    assert_eq!(
        stale(|_| {}, live, false, 1),
        ([0; 3], None),
        "the record's own tenure"
    );
    let other_shard: fn(&mut VolumeEntry) = |e| e.shard = Shard::new(2).unwrap();
    assert_eq!(
        stale(other_shard, live, false, 2),
        ([0; 3], None),
        "another shard"
    );
}

/// What a tick reads of host 12: a fresh report with the stale claim, a fresh report without it, a report past the
/// fresh window under the given verdict, or a directory that omits the host.
#[derive(Clone, Copy)]
enum Heard {
    Claim,
    Clear,
    Silent(HostEvidence),
    Omitted,
}

/// The stale count and the oldest dwell on each tick of `ticks`. A tick names what it reads of host 12, whether it
/// reads shard 1, and the loop time in microseconds.
fn stale_over(ticks: &[(Heard, bool, u64)]) -> Vec<(u32, Option<u64>)> {
    let (_, claim) = owner_entry(1, |_| {});
    let owner = host_view(11, HostEvidence::Live, Some(reported(11, vec![])));
    let mut held = records(1, v3(), vec![]);
    held.record.attempts = 2;
    let read = [(row(1, ShardState::Protected, None), Some(held))];
    let unread = ShardState::Unobserved(Source::Store(StoreError::Unavailable));
    let gap = [(row(1, unread, None), None)];
    let mut memory = Memory::default();
    let tick = |&(heard, reads, now): &(Heard, bool, u64)| {
        let (verdict, entries, silent) = match heard {
            Heard::Claim => (HostEvidence::Live, vec![claim], false),
            Heard::Clear | Heard::Omitted => (HostEvidence::Live, vec![], false),
            Heard::Silent(verdict) => (verdict, vec![claim], true),
        };
        let other = host_view(12, verdict, Some(reported(12, entries)));
        let mut fed = vec![(&owner, false)];
        if !matches!(heard, Heard::Omitted) {
            fed.push((&other, silent));
        }
        let shards = if reads { &read } else { &gap };
        let part = build_fed(&fed, shards, &mut memory, &wide(), now);
        (part.stale_serving, part.stale_oldest_us)
    };
    ticks.iter().map(tick).collect()
}

/// The first fresh report starts the dwell; the second counts the claim with a dwell of 1,500.
const COUNTED: [(Heard, bool, u64); 2] = [(Heard::Claim, true, 1_000), (Heard::Claim, true, 2_500)];

/// After [`COUNTED`], `stale_behind_counted` returns the stale count and oldest dwell for each tick of `later`.
fn stale_behind_counted(later: &[(Heard, bool, u64)]) -> Vec<(u32, Option<u64>)> {
    stale_over(&[&COUNTED[..], later].concat())[COUNTED.len()..].to_vec()
}

#[test]
fn a_stale_claim_whose_reports_stop_inside_its_first_fresh_window_counts_nothing() {
    let quiet = Heard::Silent(HostEvidence::Unknown);
    let dwelling = [
        (Heard::Claim, true, 1_000),
        (quiet, true, 1_500),
        (quiet, true, 2_500),
        (quiet, true, 9_000),
        (Heard::Claim, true, 10_000),
        (Heard::Claim, true, 11_500),
    ];
    let mut counts = [(0, None); 6];
    counts[5] = (1, Some(1_500));
    assert_eq!(stale_over(&dwelling), counts);
}

#[test]
fn a_counted_stale_claim_keeps_its_count_while_its_host_is_silent_and_short_of_lost() {
    let stands = (1, Some(1_500));
    for verdict in [HostEvidence::Unknown, HostEvidence::Conflict] {
        let silent = Heard::Silent(verdict);
        for reads in [true, false] {
            assert_eq!(
                stale_behind_counted(&[(silent, reads, 3_000), (silent, reads, 9_000)]),
                [stands, stands],
                "{verdict:?}, the shard read: {reads}"
            );
        }
    }
}

#[test]
fn a_counted_stale_claim_continues_its_dwell_when_the_report_returns_with_it() {
    let quiet = Heard::Silent(HostEvidence::Unknown);
    let returned = [
        (quiet, true, 3_000),
        (quiet, true, 4_000),
        (Heard::Claim, true, 5_000),
    ];
    let stands = (1, Some(1_500));
    assert_eq!(
        stale_behind_counted(&returned),
        [stands, stands, (1, Some(4_000))]
    );
}

#[test]
fn a_counted_stale_claim_falls_with_a_lost_verdict_a_clear_report_or_an_omitted_host() {
    let quiet = Heard::Silent(HostEvidence::Unknown);
    let lost = Heard::Silent(HostEvidence::Lost);
    assert_eq!(stale_behind_counted(&[(lost, true, 3_000)]), [(0, None)]);
    let stands = (1, Some(1_500));
    for (ends, case) in [
        (Heard::Clear, "a fresh report without the claim"),
        (Heard::Omitted, "a directory that omits the host"),
    ] {
        assert_eq!(
            stale_behind_counted(&[(quiet, true, 3_000), (ends, true, 3_500)]),
            [stands, (0, None)],
            "{case}"
        );
    }
}

/// A shard the tick could not read reads `silent` and keeps the class and first-observed time it held when last read,
/// so its row's age resumes when a later tick reads it in that class. Its stale entry keeps its first-observed time.
/// A tick fed the entry's host and its fresh claim extends the entry's dwell to that tick. A tick fed zero hosts
/// keeps the dwell of the last tick that saw the claim: an entry below the fresh window stays uncounted, and a
/// counted entry stays counted.
#[test]
fn an_unread_shard_keeps_its_class_age_and_stale_entry() {
    let (_, stale_entry) = owner_entry(1, |_| {});
    let owner = host_view(11, HostEvidence::Live, Some(reported(11, vec![])));
    let other = host_view(
        12,
        HostEvidence::Live,
        Some(reported(12, vec![stale_entry])),
    );
    let fed = [(&owner, false), (&other, false)];
    let mut blocked = records(
        1,
        v3(),
        vec![owner_entry(1, |e| e.phase = Some(Phase::Held))],
    );
    blocked.record.attempts = 2;
    let read = [(row(1, ShardState::Protected, None), Some(blocked))];
    let unread = ShardState::Unobserved(Source::Store(StoreError::Unavailable));
    let gap = [(row(1, unread, None), None)];
    for viewed in [&fed[..], &[]] {
        let fed_hosts = viewed.len();
        let mut memory = Memory::default();
        let first = build_fed(&fed, &read, &mut memory, &wide(), 1_000);
        assert_eq!(
            (first.rows[0].class, first.rows[0].age_us),
            (Class::Blocked, 0)
        );
        let early = build_fed(viewed, &gap, &mut memory, &wide(), 1_000 + FRESH_US);
        assert_eq!(
            (early.stale_serving, early.stale_oldest_us),
            (0, None),
            "an unread shard's stale entry at the fresh window"
        );
        let missed = build_fed(viewed, &gap, &mut memory, &wide(), 2_500);
        assert_eq!(missed.rows[0].class, Class::Silent);
        let dwelled = if fed_hosts > 0 {
            (1, Some(1_500))
        } else {
            (0, None)
        };
        assert_eq!(
            (missed.stale_serving, missed.stale_oldest_us),
            dwelled,
            "an unread shard's stale entry past the fresh window, {fed_hosts} hosts fed"
        );
        let back = build_fed(&fed, &read, &mut memory, &wide(), 4_000);
        assert_eq!(
            (back.rows[0].class, back.rows[0].age_us),
            (Class::Blocked, 3_000)
        );
        assert_eq!(
            (back.stale_serving, back.stale_oldest_us),
            (1, Some(3_000)),
            "{fed_hosts} hosts fed on the unread tick"
        );
        let kept = build_fed(viewed, &gap, &mut memory, &wide(), 5_000);
        let carried = if fed_hosts > 0 { 4_000 } else { 3_000 };
        assert_eq!(
            (kept.stale_serving, kept.stale_oldest_us),
            (1, Some(carried)),
            "a counted entry on an unread tick, {fed_hosts} hosts fed"
        );
    }
}

/// A stale claim's dwell belongs to its claimed tenure: a host that claims `(g, 2)` against the record's `(g, 4)`,
/// then serves `(g, 4)` through a tick that cannot read the shard, starts a new dwell when the record reads `(g, 6)`
/// and counts nothing more than the fresh window after its first claim; its twin keeps claiming `(g, 2)` and counts.
/// A claim carried across two unread ticks keeps its first-observed time, and so does the shard's class age.
#[test]
fn a_stale_dwell_belongs_to_its_claimed_tenure() {
    let at = |attempts: u32| {
        owner_entry(1, |e| {
            e.tenure = Some((
                record().generation,
                ActivatedEpoch::new(2 * attempts).unwrap(),
            ))
        })
        .1
    };
    let dwell = |claims: [u32; 3]| {
        let owner = host_view(11, HostEvidence::Live, Some(reported(11, vec![])));
        let mut memory = Memory::default();
        let unread = ShardState::Unobserved(Source::Store(StoreError::Unavailable));
        let mut counts = Vec::new();
        for (tick, (claim, attempts)) in claims.into_iter().zip([2, 0, 3]).enumerate() {
            let other = host_view(12, HostEvidence::Live, Some(reported(12, vec![at(claim)])));
            let fed = [(&owner, false), (&other, false)];
            let shards = if attempts == 0 {
                vec![(row(1, unread, None), None)]
            } else {
                let mut records = records(
                    1,
                    v3(),
                    vec![owner_entry(1, |e| e.phase = Some(Phase::Held))],
                );
                records.record.attempts = attempts;
                vec![(row(1, ShardState::Protected, None), Some(records))]
            };
            let now = [1_000, 1_500, 1_000 + 2 * FRESH_US][tick];
            counts.push(build_fed(&fed, &shards, &mut memory, &wide(), now).stale_serving);
        }
        counts
    };
    assert_eq!(
        dwell([1, 2, 2]),
        [0, 0, 0],
        "a new claimed tenure starts a new dwell"
    );
    assert_eq!(
        dwell([1, 1, 1]),
        [0, 0, 1],
        "the same claim carried across the unread tick counts"
    );
    let owner = host_view(11, HostEvidence::Live, Some(reported(11, vec![])));
    let fed = [(&owner, false)];
    let mut blocked = records(
        1,
        v3(),
        vec![owner_entry(1, |e| e.phase = Some(Phase::Held))],
    );
    blocked.record.attempts = 1;
    let read = [(row(1, ShardState::Protected, None), Some(blocked))];
    let unread = ShardState::Unobserved(Source::Store(StoreError::Unavailable));
    let gap = [(row(1, unread, None), None)];
    let mut memory = Memory::default();
    build_fed(&fed, &read, &mut memory, &wide(), 100);
    build_fed(&fed, &gap, &mut memory, &wide(), 200);
    build_fed(&fed, &gap, &mut memory, &wide(), 300);
    let back = build_fed(&fed, &read, &mut memory, &wide(), 400);
    assert_eq!(
        (back.rows[0].class, back.rows[0].age_us),
        (Class::Blocked, 300)
    );
}

/// A self-suspecting host counts while its report is fresh, whatever its verdict, and stops counting once its
/// report is silent.
#[test]
fn a_self_suspecting_host_counts_while_its_report_is_fresh() {
    let mut report = reported(12, vec![]);
    report.host.detector.self_suspect_us = Some(5);
    let count = |verdict: HostEvidence, silent: bool| {
        let view = host_view(12, verdict, Some(report.clone()));
        build_fed(&[(&view, silent)], &[], &mut Memory::default(), &wide(), 5)
            .hosts
            .self_suspect
    };
    for verdict in [
        HostEvidence::Live,
        HostEvidence::Conflict,
        HostEvidence::Unknown,
    ] {
        assert_eq!(count(verdict, false), 1, "{verdict:?}");
        assert_eq!(count(verdict, true), 0, "{verdict:?} silent");
    }
}

/// Each owner entry cell gives its class: parked reads blocked, a closed serving state or a closing or withdrawn
/// phase reads withdrawn, a serving phase with no serving state reads served, and any other phase reads recovering.
#[test]
fn each_owner_entry_cell_gives_its_class() {
    let hosts = [host_view(
        11,
        HostEvidence::Live,
        Some(reported(11, vec![])),
    )];
    let class = |change: fn(&mut VolumeEntry)| {
        let shards = [(
            row(1, ShardState::Protected, None),
            Some(records(1, v3(), vec![owner_entry(1, change)])),
        )];
        let part = build(&hosts, &shards, &mut Memory::default(), &wide(), 5);
        CLASSES[part.classes.iter().position(|&n| n == 1).unwrap()]
    };
    type Change = fn(&mut VolumeEntry);
    let cells: [(Change, Class); 6] = [
        (|e| e.phase = Some(Phase::Parked), Class::Blocked),
        (|e| e.serving = Some(State::Closed), Class::Withdrawn),
        (
            |e| {
                e.serving = None;
                e.phase = Some(Phase::Closing)
            },
            Class::Withdrawn,
        ),
        (
            |e| {
                e.serving = None;
                e.phase = Some(Phase::Withdrawn)
            },
            Class::Withdrawn,
        ),
        (
            |e| {
                e.serving = None;
                e.phase = Some(Phase::Serving)
            },
            Class::Served,
        ),
        (
            |e| {
                e.serving = None;
                e.phase = Some(Phase::Starting)
            },
            Class::Recovering,
        ),
    ];
    for (change, expected) in cells {
        assert_eq!(class(change), expected);
    }
}

/// SERVED-ADMITS-READS: every `REFUSALS` label takes precedence over a serving state or phase in the owner entry,
/// and the shard reads `recovering` with one exception row. Clearing the refusal yields `served` with no row; a
/// held phase beside the refusal reads `blocked` and a withdrawn state `withdrawn`.
#[test]
fn a_serving_owner_entry_that_carries_a_refusal_reads_recovering_and_takes_a_row() {
    let hosts = [host_view(
        11,
        HostEvidence::Live,
        Some(reported(11, vec![])),
    )];
    let read = |change: &dyn Fn(&mut VolumeEntry)| {
        let shards = [(
            row(1, ShardState::Protected, None),
            Some(records(1, v3(), vec![owner_entry(1, change)])),
        )];
        let part = build(&hosts, &shards, &mut Memory::default(), &wide(), 5);
        assert_eq!(part.classes.iter().sum::<u32>(), 1);
        let at = part.classes.iter().position(|&n| n == 1).unwrap();
        (CLASSES[at], part.rows)
    };
    let excepted = |class| {
        let row = ExceptionRow {
            shard: shard(1),
            class,
            standby: Standby::Named,
            age_us: 0,
        };
        (class, vec![row])
    };
    type Shape = fn(&mut VolumeEntry);
    let shapes: [Shape; 4] = [
        |_| {},
        |e| e.phase = None,
        |e| e.serving = None,
        |e| e.withheld = true,
    ];
    for (at, shape) in shapes.into_iter().enumerate() {
        assert_eq!(read(&shape), (Class::Served, vec![]), "shape {at}");
    }
    for &refusal in REFUSALS {
        for (at, shape) in shapes.into_iter().enumerate() {
            let refused = read(&|e| {
                shape(e);
                e.refusal = Some(refusal);
            });
            assert_eq!(
                refused,
                excepted(Class::Recovering),
                "{refusal:?}, shape {at}"
            );
        }
        let beside: [(Shape, Class); 8] = [
            (|e| e.phase = Some(Phase::Held), Class::Blocked),
            (|e| e.phase = Some(Phase::Parked), Class::Blocked),
            (|e| e.hold = Some(Hold::Held), Class::Blocked),
            (|e| e.metadata = Some(Metadata::Unloadable), Class::Blocked),
            (|e| e.serving = Some(State::Withdrawn), Class::Withdrawn),
            (|e| e.serving = Some(State::Closed), Class::Withdrawn),
            (
                |e| (e.serving, e.phase) = (None, Some(Phase::Withdrawn)),
                Class::Withdrawn,
            ),
            (
                |e| (e.serving, e.phase) = (None, Some(Phase::Closing)),
                Class::Withdrawn,
            ),
        ];
        for (at, (reading, class)) in beside.into_iter().enumerate() {
            let read = read(&|e| {
                reading(e);
                e.refusal = Some(refusal);
            });
            assert_eq!(read, excepted(class), "{refusal:?}, reading {at}");
        }
    }
}

/// SERVED-ADMITS-READS: for a single-reach shard, `Denial::WindowExpired` overrides the owner's serving state.
#[test]
fn a_serving_shard_keeps_its_row_while_its_owner_entry_carries_a_window_refusal() {
    let hosts = [host_view(
        11,
        HostEvidence::Live,
        Some(reported(11, vec![])),
    )];
    let expired = Refusal::from(AuthorityRefusal::Admission(Denial::WindowExpired));
    let tick = |refusal: Option<Refusal>, memory: &mut Memory, now_us: u64| {
        let entry = owner_entry(1, |e| e.refusal = refusal);
        assert_eq!(entry.1.serving, Some(State::Serving));
        let mut records = records(1, v3(), vec![entry]);
        records.record = instance_reach(records.record);
        let shards = [(row(1, ShardState::Protected, None), Some(records))];
        let part = build(&hosts, &shards, memory, &wide(), now_us);
        let served = part.classes[at_code(CLASSES, Class::Served)];
        let recovering = part.classes[at_code(CLASSES, Class::Recovering)];
        assert_eq!(part.classes.iter().sum::<u32>(), 1);
        assert_eq!(part.omitted, 0);
        ((served, recovering), part.rows)
    };
    let refused = |age_us| {
        let row = ExceptionRow {
            shard: shard(1),
            class: Class::Recovering,
            standby: Standby::Unneeded,
            age_us,
        };
        ((0, 1), vec![row])
    };
    let served = ((1, 0), vec![]);
    let mut memory = Memory::default();
    assert_eq!(tick(None, &mut memory, 5), served, "inside the window");
    assert_eq!(tick(Some(expired), &mut memory, 7), refused(0));
    assert_eq!(tick(Some(expired), &mut memory, 12), refused(5));
    assert_eq!(tick(None, &mut memory, 13), served, "the window renewed");
    assert_eq!(tick(Some(expired), &mut memory, 20), refused(0));
}

/// A host the directory retires adds to neither the silent hosts nor their population; a silent host that it does
/// not retire adds to both.
#[test]
fn a_retired_host_is_outside_the_silent_gauge() {
    let mut retired = host_view(13, HostEvidence::Lost, None);
    retired.entry = entry(13, 0);
    retired.entry.state = crate::failover::zone_loop::directory::DirectoryState::Retired;
    let silent = host_view(14, HostEvidence::Unknown, None);
    let live = host_view(11, HostEvidence::Live, Some(reported(11, vec![])));
    let fed = [(&live, false), (&retired, true), (&silent, true)];
    let part = build_fed(&fed, &[], &mut Memory::default(), &wide(), 5);
    assert_eq!(part.hosts.silent, known(1, 2));
    assert_eq!(part.hosts.verdicts, [1, 1, 0, 1]);
}

/// Each standby state counts under its name: a live named standby, an enrollment, an exposure within and past the
/// target, and an unknown standby; a shard that needs none counts in no standby slot and its row reads `unneeded`.
#[test]
fn each_standby_state_counts_under_its_name() {
    let hosts = [host_view(11, HostEvidence::Live, None)];
    let enrolling = ShardState::Enrolling {
        need: Need::Standby,
        phase: EnrollPhase::Reserved,
        host: host(12),
    };
    let mut past = row(4, ShardState::NoCandidate, Some(9));
    past.overdue = true;
    past.blocker = Some(Blocker::CensusFull);
    let impaired = |number: u32, attempts: u32| {
        let mut status = row(number, ShardState::VolumeImpaired, Some(9));
        status.overdue = true;
        let mut records = records(number, v3(), vec![]);
        records.record.attempts = attempts;
        (status, Some(records))
    };
    let mut unread = row(
        9,
        ShardState::Unobserved(Source::Store(StoreError::Unavailable)),
        Some(9),
    );
    unread.overdue = true;
    let shards = [
        (row(1, ShardState::Protected, None), None),
        (row(2, enrolling, Some(1)), None),
        (row(3, ShardState::NoCandidate, Some(1)), None),
        (past, None),
        (row(5, ShardState::StandbyUnknown, Some(1)), None),
        (row(6, ShardState::Initial, None), None),
        impaired(7, 0),
        impaired(8, 1),
        (unread, None),
    ];
    let part = build(&hosts, &shards, &mut Memory::default(), &wide(), 5);
    assert_eq!(part.standby, [1, 1, 1, 2, 2]);
    assert_eq!(part.blockers[Blocker::CensusFull.position()], 1);
    let standbys: Vec<(u32, Standby)> = (part.rows.iter())
        .map(|row| (row.shard.get(), row.standby))
        .collect();
    assert!(standbys.contains(&(4, Standby::Past)));
    assert!(standbys.contains(&(6, Standby::Unneeded)));
    assert!(
        standbys.contains(&(7, Standby::Unneeded)),
        "an overdue impaired shard at E = 0: {standbys:?}"
    );
    assert!(
        standbys.contains(&(8, Standby::Past)),
        "an overdue impaired shard at E = 1: {standbys:?}"
    );
}

#[test]
fn a_single_reach_record_past_its_target_reads_unneeded_and_its_shared_twin_reads_past() {
    use crate::failover::records::Reach;
    let hosts = [host_view(11, HostEvidence::Live, None)];
    let states = [
        ShardState::VolumeImpaired,
        ShardState::StandbyUnknown,
        ShardState::NoCandidate,
    ];
    for reach in [Reach::Shared, Reach::Instance, Reach::Attached] {
        let overdue = |number: u32, state: ShardState| {
            let mut status = row(number, state, Some(9));
            status.overdue = true;
            let mut records = records(number, v3(), vec![]);
            records.record.reach = reach;
            (status, Some(records))
        };
        let shards = [1, 2, 3].map(|number| overdue(number, states[number as usize - 1]));
        let part = build(&hosts, &shards, &mut Memory::default(), &wide(), 5);
        let standbys: Vec<Standby> = (1..=3)
            .map(|number| {
                let row = part.rows.iter().find(|row| row.shard.get() == number);
                row.expect("an overdue shard outside the served class takes a row")
                    .standby
            })
            .collect();
        let past = part.standby[at_code(STANDBYS, Standby::Past)];
        match reach {
            Reach::Shared => {
                let expected = [Standby::Past, Standby::Unknown, Standby::Past];
                assert_eq!(standbys, expected);
                assert_eq!(past, 2);
            }
            Reach::Instance | Reach::Attached => {
                assert_eq!(standbys, [Standby::Unneeded; 3], "{reach:?}");
                assert_eq!(part.standby, [0; 5], "{reach:?}");
            }
        }
    }
}

/// A served shard with no standby past its target takes an exception row that reads `served` and `past`, aged from
/// the first tick that observed it past; its control, the same shard within its target, counts as served with no
/// row, and a shard that falls back within its target and past it again starts a new age. The survey's blocker of
/// the served shard counts on every tick.
#[test]
fn a_served_shard_past_its_standby_target_takes_a_row() {
    let hosts = [host_view(
        11,
        HostEvidence::Live,
        Some(reported(11, vec![])),
    )];
    let tick = |overdue: bool, memory: &mut Memory, now_us: u64| {
        let mut status = row(1, ShardState::NoCandidate, Some(9));
        status.overdue = overdue;
        status.blocker = Some(Blocker::NoEligibleHost);
        let records = records(1, v3(), vec![owner_entry(1, |_| {})]);
        let part = build(&hosts, &[(status, Some(records))], memory, &wide(), now_us);
        assert_eq!(part.classes[at_code(CLASSES, Class::Served)], 1);
        assert_eq!(
            (
                part.blockers[Blocker::NoEligibleHost.position()],
                part.blockers.iter().sum::<u32>()
            ),
            (1, 1),
            "a served shard's blocker counts"
        );
        let expected = if overdue {
            Standby::Past
        } else {
            Standby::Within
        };
        assert_eq!(part.standby[at_code(STANDBYS, expected)], 1);
        part.rows
    };
    let past = |age_us| ExceptionRow {
        shard: shard(1),
        class: Class::Served,
        standby: Standby::Past,
        age_us,
    };
    let mut memory = Memory::default();
    assert_eq!(tick(false, &mut memory, 5), vec![], "within its target");
    assert_eq!(tick(true, &mut memory, 7), vec![past(0)]);
    assert_eq!(tick(true, &mut memory, 12), vec![past(5)]);
    assert_eq!(
        tick(false, &mut memory, 13),
        vec![],
        "back within its target"
    );
    assert_eq!(tick(true, &mut memory, 20), vec![past(0)]);
    assert_eq!(tick(true, &mut memory, 26), vec![past(6)]);
    let mut status = row(1, ShardState::NoCandidate, Some(9));
    status.overdue = true;
    let refused = owner_entry(1, |entry| entry.refusal = Some(REFUSALS[0]));
    let shards = [(status, Some(records(1, v3(), vec![refused])))];
    let part = build(&hosts, &shards, &mut memory, &wide(), 27);
    let recovering = ExceptionRow {
        shard: shard(1),
        class: Class::Recovering,
        standby: Standby::Past,
        age_us: 0,
    };
    assert_eq!(
        part.rows,
        vec![recovering],
        "the row of a refusal tick is aged from that tick"
    );
    assert_eq!(
        tick(true, &mut memory, 30),
        vec![past(0)],
        "the served row behind a refusal tick starts a new age"
    );
    let enrolling = ShardState::Enrolling {
        need: Need::Standby,
        phase: EnrollPhase::Reserved,
        host: host(12),
    };
    let mut status = row(1, enrolling, Some(9));
    status.overdue = true;
    let records = records(1, v3(), vec![owner_entry(1, |_| {})]);
    let shards = [(status, Some(records))];
    let part = build(&hosts, &shards, &mut Memory::default(), &wide(), 5);
    assert_eq!(part.classes[at_code(CLASSES, Class::Served)], 1);
    assert_eq!(part.standby[at_code(STANDBYS, Standby::Enrolling)], 1);
    assert_eq!(
        (part.rows.len(), part.omitted),
        (0, 0),
        "an enrollment that holds the census slot reads enrolling past the target"
    );
}

#[test]
fn a_standby_that_the_shard_s_own_running_attempt_ended_counts_as_no_need() {
    use crate::failover::loss::Phase;
    use crate::failover::records::VolumeId;
    let live = |number| host_view(number, HostEvidence::Live, Some(reported(number, vec![])));
    let hosts = [live(12), live(13), live(15)];
    let made = || VolumeId::new("vol-0c").unwrap();
    let needs = |change: &dyn Fn(&mut ShardRecords)| {
        let active = VolumeRecord {
            volume: record().active,
            ..v3()
        };
        let mut held = records(1, active, vec![]);
        (held.record.owner, held.record.standby) = (host(12), Some(host(13)));
        held.record.spare = Some((made(), host(12)));
        held.receipt = Some(Receipt {
            phase: Phase::Created(made()),
            ..crate::failover::loss::tests::receipt()
        });
        held.judgement.health = Some(Health::Lost);
        change(&mut held);
        let shards = [(row(1, ShardState::Protected, None), Some(held))];
        build(&hosts, &shards, &mut Memory::default(), &wide(), 5).needs
    };
    let phase = |held: &mut ShardRecords, phase, attempt| {
        held.record.spare = None;
        let receipt = held.receipt.as_mut().unwrap();
        (receipt.phase, receipt.attempt) = (phase, attempt);
    };
    assert_eq!(needs(&|_| {}), [0, 0], "the attempt's flip serves the need");
    let next = needs(&|held| phase(held, Phase::Open, 2));
    assert_eq!(next, [0, 0], "the attempt behind one that detached");
    for first in [Phase::Open, Phase::Issued] {
        let counted = needs(&|held| phase(held, first, 1));
        assert_eq!(counted, [1, 0], "no attempt has detached: {first:?}");
    }
    let held = needs(&|held| held.receipt.as_mut().unwrap().held = true);
    assert_eq!(held, [1, 0], "a held attempt flips nothing");
    let ended = needs(&|held| held.receipt = None);
    assert_eq!(ended, [1, 0], "no attempt runs");
    let healthy = needs(&|held| {
        phase(held, Phase::Open, 2);
        held.judgement.health = Some(Health::Available);
    });
    assert_eq!(healthy, [1, 0], "the shard enrolls beside the receipt");
    let live = needs(&|held| {
        let owner = held.record.owner;
        let mut events = held.active.events.iter_mut();
        let entry = events.find(|event| event.host == owner).unwrap();
        entry.kind = EventKind::Ended;
        held.record.standby = Some(host(16));
    });
    assert_eq!(live, [0, 1], "a need that no ended standby left");
}

/// A replacement receipt counts under its phase, open, issued or created, and as held while an operator hold stands,
/// only at a later generation than its shard record's; its clean twin at the record's own generation, a replacement
/// the record already holds, counts in no receipt slot.
#[test]
fn a_receipt_counts_only_at_a_later_generation_than_its_record() {
    let counted = |later: bool, held: bool| {
        let mut records = records(1, v3(), vec![]);
        let mut receipt = crate::failover::loss::tests::receipt();
        assert!(receipt.request.generation > records.record.generation);
        if !later {
            receipt.request.generation = records.record.generation;
        }
        receipt.held = held;
        records.receipt = Some(receipt);
        let shards = [(row(1, ShardState::Protected, None), Some(records))];
        build(&[], &shards, &mut Memory::default(), &wide(), 5).receipts
    };
    assert_eq!(counted(true, false), [1, 0, 0, 0]);
    assert_eq!(counted(true, true), [0, 0, 0, 1]);
    assert_eq!(counted(false, false), [0, 0, 0, 0]);
    assert_eq!(counted(false, true), [0, 0, 0, 0]);
    let in_phase = |phase: crate::failover::loss::Phase, held: bool| {
        let mut records = records(1, v3(), vec![]);
        let mut receipt = crate::failover::loss::tests::receipt();
        receipt.phase = phase;
        receipt.held = held;
        records.receipt = Some(receipt);
        let shards = [(row(1, ShardState::Protected, None), Some(records))];
        build(&[], &shards, &mut Memory::default(), &wide(), 5).receipts
    };
    use crate::failover::loss::Phase as ReceiptPhase;
    assert_eq!(in_phase(ReceiptPhase::Issued, false), [0, 1, 0, 0]);
    assert_eq!(in_phase(ReceiptPhase::Issued, true), [0, 0, 0, 1]);
    let created = ReceiptPhase::Created(v3().volume);
    assert_eq!(in_phase(created, false), [0, 0, 1, 0]);
    assert_eq!(in_phase(created, true), [0, 0, 0, 1]);
}

/// An enrollment that holds no census slot reads `enrolling` only on a tick whose plan admitted its reservation;
/// withheld past the standby target it reads `past`, and within it `within`.
#[test]
fn a_withheld_reservation_reads_by_its_exposure() {
    let unreserved = ShardState::Enrolling {
        need: Need::Standby,
        phase: EnrollPhase::Unreserved,
        host: host(12),
    };
    let mut overdue = row(1, unreserved, Some(9));
    overdue.overdue = true;
    let within = row(1, unreserved, Some(1));
    let standby = |status: ShardStatus, reserved: bool| {
        let tally = Tally::default();
        let zone = zone_status(vec![status]);
        let mut memory = Memory::default();
        let bounds = wide();
        let clock = Clock {
            now_us: 5,
            fresh_us: FRESH_US,
            stuck_us: STUCK_US,
        };
        let store = (Alarm::Clear, &tally);
        let mut builder = Builder::new((Zone(1), &zone), [], &mut memory, &bounds, store, clock);
        builder.shard(&status, None, reserved);
        builder.finish().standby
    };
    assert_eq!(standby(overdue, false), [0, 0, 0, 1, 0]);
    assert_eq!(standby(within, false), [0, 0, 1, 0, 0]);
    assert_eq!(standby(overdue, true), [0, 1, 0, 0, 0]);
}

/// ENROLLING-PAST: a shard counts in `enrolling_past` while it reads `enrolling` with its exposure clock open and
/// has read so on every tick that read it for strictly longer than the stuck bound, through each phase past
/// `Unreserved`, a change of host and need, and phase `Unreserved` beside an admitted reservation; it counts in the
/// enrolling slot as before. The run counts from its own first tick: at the bound it counts nothing, and neither
/// does the first tick of an enrollment whose exposure is already far past the bound. A tick that reads the shard
/// `within`, `past` or `unknown`, as needing no standby, or enrolling with its exposure clock closed ends the run,
/// so the next enrollment starts a new one; a tick that could not read the shard keeps the run and counts nothing.
/// Of two enrolling shards, one past the bound and one whose run began later, the count holds the first alone.
#[test]
fn a_shard_enrolling_past_the_stuck_bound_counts_from_the_start_of_its_enrollment() {
    let enrolling = |need: Need, phase: EnrollPhase, number: u64| ShardState::Enrolling {
        need,
        phase,
        host: host(number),
    };
    // One tick at `now_us` over `shards`, with `reserved` for every shard: the enrolling slot and the count of
    // shards enrolling past the bound.
    type Fed = (ShardStatus, Option<ShardRecords>);
    let tick = |memory: &mut Memory, now_us: u64, shards: &[Fed], reserved: bool| {
        let rows = shards.iter().map(|(row, _)| *row).collect();
        let (tally, zone, bounds) = (Tally::default(), zone_status(rows), wide());
        let clock = Clock {
            now_us,
            fresh_us: FRESH_US,
            stuck_us: STUCK_US,
        };
        let store = (Alarm::Clear, &tally);
        let mut builder = Builder::new((Zone(1), &zone), [], memory, &bounds, store, clock);
        for (row, records) in shards {
            builder.shard(row, records.as_ref(), reserved);
        }
        let part = builder.finish();
        let slot = part.standby[at_code(STANDBYS, Standby::Enrolling)];
        (slot, part.enrolling_past)
    };
    let one = |memory: &mut Memory, now_us: u64, state: ShardState, exposure_us: Option<u64>| {
        tick(memory, now_us, &[(row(1, state, exposure_us), None)], false)
    };
    let reserved = enrolling(Need::Standby, EnrollPhase::Reserved, 12);
    let (start, bound, past) = (5, 5 + STUCK_US, 6 + STUCK_US);
    // An exposure far past the bound on the enrollment's first tick counts nothing.
    let long = Some(10 * STUCK_US);

    let mut run = Memory::default();
    assert_eq!(
        one(&mut run, start, reserved, long),
        (1, 0),
        "the first tick"
    );
    let recorded = enrolling(Need::Standby, EnrollPhase::Recorded, 12);
    assert_eq!(one(&mut run, bound, recorded, long), (1, 0), "at the bound");
    let attached = enrolling(Need::Fresh, EnrollPhase::Attached, 13);
    assert_eq!(
        one(&mut run, past, attached, long),
        (1, 1),
        "past the bound"
    );
    let enrolled = enrolling(Need::Fresh, EnrollPhase::Enrolled, 13);
    assert_eq!(one(&mut run, past + 1, enrolled, Some(1)), (1, 1));

    let unreserved = enrolling(Need::Standby, EnrollPhase::Unreserved, 12);
    let admitted = [(row(1, unreserved, long), None)];
    let mut run = Memory::default();
    assert_eq!(tick(&mut run, start, &admitted, true), (1, 0));
    assert_eq!(tick(&mut run, past, &admitted, true), (1, 1), "admitted");
    let mut run = Memory::default();
    assert_eq!(tick(&mut run, start, &admitted, false), (0, 0));
    assert_eq!(tick(&mut run, past, &admitted, false), (0, 0), "withheld");
    assert_eq!(tick(&mut run, past + 1, &admitted, true), (1, 0));

    let mut overdue = row(1, ShardState::NoCandidate, long);
    overdue.overdue = true;
    let mut initial = records(1, v3(), vec![]);
    initial.record.attempts = 0;
    let breaks: [(&str, Fed); 5] = [
        ("within", (row(1, ShardState::NoCandidate, long), None)),
        ("past", (overdue, None)),
        ("unknown", (row(1, ShardState::StandbyUnknown, long), None)),
        ("unneeded", (row(1, reserved, long), Some(initial))),
        ("a closed exposure clock", (row(1, reserved, None), None)),
    ];
    for (reading, broken) in breaks {
        let slot = u32::from(reading == "a closed exposure clock");
        let mut run = Memory::default();
        assert_eq!(one(&mut run, start, reserved, long), (1, 0), "{reading}");
        let between = std::slice::from_ref(&broken);
        assert_eq!(tick(&mut run, start + 1, between, false), (slot, 0));
        assert_eq!(one(&mut run, past, reserved, long), (1, 0), "{reading}");
        assert_eq!(one(&mut run, past + STUCK_US, reserved, long), (1, 0));
        assert_eq!(one(&mut run, past + STUCK_US + 1, reserved, long), (1, 1));
        let mut run = Memory::default();
        assert_eq!(tick(&mut run, start, between, false), (slot, 0));
        assert_eq!(tick(&mut run, past, between, false), (slot, 0), "{reading}");
    }

    let unread = ShardState::Unobserved(Source::Directory);
    let mut run = Memory::default();
    assert_eq!(one(&mut run, start, reserved, long), (1, 0));
    assert_eq!(one(&mut run, start + 1, unread, long), (0, 0), "unread");
    assert_eq!(one(&mut run, past, unread, long), (0, 0), "unread past it");
    assert_eq!(one(&mut run, past + 1, reserved, long), (1, 1));

    let first = (row(1, reserved, Some(1)), None);
    let second = (row(2, attached, long), None);
    let mut run = Memory::default();
    let alone = std::slice::from_ref(&first);
    assert_eq!(tick(&mut run, start, alone, false), (1, 0));
    let both = [first, second];
    assert_eq!(tick(&mut run, bound, &both, false), (2, 0));
    assert_eq!(tick(&mut run, past, &both, false), (2, 1), "shard 1 alone");
    assert_eq!(tick(&mut run, bound + STUCK_US, &both, false), (2, 1));
    assert_eq!(tick(&mut run, past + STUCK_US, &both, false), (2, 2));
}

/// ENROLLING-PAST keeps one run a shard, ascending by shard, whatever order a tick feeds its shards in and however
/// often it feeds one: a tick that feeds shards 3, 3, 1, 2 and 2, each enrolling with its exposure clock open,
/// leaves the runs of shards 1, 2 and 3 from that tick's time. The next builder searches that list by shard, so a
/// tick past the bound that feeds 2, 4, 3 and 1 finds the three runs and counts their shards, and shard 4, which
/// enrolls on that tick, starts a run of its own between them and counts nothing.
#[test]
fn an_enrollment_run_is_kept_once_a_shard_whatever_order_a_tick_feeds_its_shards_in() {
    let reserved = ShardState::Enrolling {
        need: Need::Standby,
        phase: EnrollPhase::Reserved,
        host: host(12),
    };
    let tick = |memory: &mut Memory, now_us: u64, fed: &[u32]| {
        let open = Some(10 * STUCK_US);
        let rows: Vec<_> = (fed.iter())
            .map(|&number| (row(number, reserved, open), None))
            .collect();
        build(&[], &rows, memory, &wide(), now_us).enrolling_past
    };
    let runs = |held: &[(u32, u64)]| -> Vec<(Shard, u64)> {
        (held.iter().map(|&(number, since)| (shard(number), since))).collect()
    };
    let (start, past) = (5, 6 + STUCK_US);
    let mut memory = Memory::default();
    assert_eq!(tick(&mut memory, start, &[3, 3, 1, 2, 2]), 0);
    assert_eq!(
        memory.enrolling,
        runs(&[(1, start), (2, start), (3, start)])
    );
    assert_eq!(tick(&mut memory, past, &[2, 4, 3, 1]), 3);
    let kept = runs(&[(1, start), (2, start), (3, start), (4, past)]);
    assert_eq!(memory.enrolling, kept);
}

/// A settled tick allocates nothing for its ENROLLING-PAST runs. The memory hands each builder the run list the
/// last tick replaced, so from the third tick on the builder of eight shards that keep their runs allocates what
/// the builder of eight enrolling shards with closed exposure clocks allocates, which hold no run. The runs are
/// still read: the third tick is past the bound and counts the eight.
#[test]
fn a_settled_tick_allocates_nothing_for_its_enrollment_runs() {
    let reserved = ShardState::Enrolling {
        need: Need::Standby,
        phase: EnrollPhase::Reserved,
        host: host(12),
    };
    // The allocations of one tick of eight shards, the builder's and the fixture's, which every tick makes alike,
    // and the tick's count of shards enrolling past the bound.
    let tick = |memory: &mut Memory, now_us: u64, exposure_us: Option<u64>| {
        let rows: Vec<_> = (1..=8)
            .map(|number| (row(number, reserved, exposure_us), None))
            .collect();
        let bounds = wide();
        let before = crate::instrument::allocations();
        let part = build(&[], &rows, memory, &bounds, now_us);
        let allocations = crate::instrument::allocations() - before;
        (allocations, part.enrolling_past)
    };
    let open = Some(10 * STUCK_US);
    let (mut runs, mut none) = (Memory::default(), Memory::default());
    for now_us in [5, 6] {
        assert_eq!(tick(&mut runs, now_us, open).1, 0);
        assert_eq!(tick(&mut none, now_us, None).1, 0);
    }
    let past = 6 + STUCK_US;
    let (without, counted) = tick(&mut none, past, None);
    assert_eq!(counted, 0, "a closed exposure clock holds no run");
    assert_eq!(tick(&mut runs, past, open), (without, 8));
}

/// What one tick of [`blocked_ages`] feeds: its shards, and whether its volume listing was whole.
type Ticked<'a> = (&'a [(ShardStatus, Option<ShardRecords>)], bool);

/// The age of the zone's oldest blocked run on each of `ticks`, 100 µs apart over one memory, each under host 11's
/// fresh report.
fn blocked_ages(ticks: &[Ticked<'_>]) -> Vec<Option<u64>> {
    let (mut memory, bounds, tally) = (Memory::default(), wide(), Tally::default());
    let owner = host_view(11, HostEvidence::Live, Some(reported(11, vec![])));
    let mut ages = Vec::new();
    for (at, &(shards, listed)) in (1..).zip(ticks) {
        let mut zone = zone_status(shards.iter().map(|(row, _)| *row).collect());
        zone.complete.volumes = listed;
        let clock = Clock {
            now_us: 100 * at,
            fresh_us: FRESH_US,
            stuck_us: STUCK_US,
        };
        let store = (Alarm::Clear, &tally);
        let fed = [(&owner, false)];
        let mut builder = Builder::new((Zone(1), &zone), fed, &mut memory, &bounds, store, clock);
        for (row, records) in shards {
            builder.shard(row, records.as_ref(), false);
        }
        ages.push(builder.finish().blocked_oldest_us);
    }
    ages
}

/// BLOCKED-RUN for one shard. A run begins at 0 on the first tick that reads the shard `Blocked`, and no other
/// reading begins one. It counts through a later tick that reads another class than `Served` or cannot read the
/// shard, and a tick that leaves the shard out ends it. A served reading ends a run whose last blocked reading came
/// from the owner's entry on any tick, and one whose last blocked reading came from the survey's state, as an
/// impaired volume's or a replacement's that no disk fits, only on a tick with a whole volume listing. A builder that
/// restarts the age at a change of class, or that ends each run at any served reading or none at one, gives another
/// row of ages.
#[test]
fn a_blocked_run_ends_at_a_served_reading_that_its_source_can_judge_and_at_no_other_class() {
    type Fed = [(ShardStatus, Option<ShardRecords>); 1];
    let read = |state: ShardState, entries: Vec<(Host, VolumeEntry)>| -> Fed {
        [(row(1, state, None), Some(records(1, v3(), entries)))]
    };
    let owner =
        |change: fn(&mut VolumeEntry)| read(ShardState::Protected, vec![owner_entry(1, change)]);
    let held = owner(|e| e.phase = Some(Phase::Held));
    let served = owner(|_| {});
    let impaired = read(ShardState::VolumeImpaired, vec![owner_entry(1, |_| {})]);
    let mut unfit = read(
        ShardState::Replacing {
            phase: crate::failover::loss::Phase::Open,
        },
        vec![],
    );
    unfit[0].0.blocker = Some(Blocker::NoEligibleHost);
    let unread: Fed = [(
        row(1, ShardState::Unobserved(Source::Directory), None),
        None,
    )];
    let others = [
        read(ShardState::Protected, vec![]),
        owner(|e| (e.serving, e.phase) = (None, Some(Phase::Recovering))),
        owner(|e| e.serving = Some(State::Withdrawn)),
        read(ShardState::Initial, vec![]),
        read(ShardState::ReplacementHeld, vec![]),
        unread,
    ];
    let (stands, anew) = ([Some(0), Some(100), Some(200)], [Some(0), None, Some(0)]);
    for other in &others {
        assert_eq!(blocked_ages(&[(other, true)]), [None], "{other:?}");
        for blocked in [&held, &impaired] {
            let ages = blocked_ages(&[(blocked, true), (other, true), (blocked, true)]);
            assert_eq!(ages, stands, "{other:?}");
        }
    }
    assert_eq!(blocked_ages(&[(&served, true)]), [None]);
    for (blocked, unlisted) in [(&held, anew), (&impaired, stands), (&unfit, stands)] {
        let around =
            |between: Ticked<'_>| blocked_ages(&[(blocked, true), between, (blocked, true)]);
        assert_eq!(around((&served, false)), unlisted, "{blocked:?}");
        assert_eq!(around((&served, true)), anew, "{blocked:?}");
        assert_eq!(around((&[], true)), anew, "{blocked:?}");
    }
    let last = |first: &Fed, second: &Fed| {
        blocked_ages(&[(first, true), (second, true), (&served, false)])[2]
    };
    assert_eq!(
        last(&held, &impaired),
        Some(200),
        "the survey's reading last"
    );
    assert_eq!(last(&impaired, &held), None, "the owner's reading last");
}

/// BLOCKED-RUN over a zone: the age is the oldest run's over every shard, ahead of the cut of the exception rows.
/// Shard 40 blocks first, beside 33 silent shards, and its rerun then reads `Recovering`, so its row's age restarts
/// and the 32 rows leave it out while the zone's age counts its run. A second shard's later run leaves that age as
/// it is, and the age falls to the second run's once shard 40 reads `Served`. An age taken over the listed rows, or
/// the newest run's, reads otherwise.
#[test]
fn the_oldest_blocked_age_is_taken_over_every_shard_ahead_of_the_cut_of_the_rows() {
    let owner = host_view(11, HostEvidence::Live, Some(reported(11, vec![])));
    let entry = |number, change: fn(&mut VolumeEntry)| {
        let records = records(number, v3(), vec![owner_entry(number, change)]);
        (row(number, ShardState::Protected, None), Some(records))
    };
    let held = |number| entry(number, |e| e.phase = Some(Phase::Held));
    let rerun = entry(40, |e| {
        (e.serving, e.phase) = (None, Some(Phase::Recovering))
    });
    let (mut memory, hosts) = (Memory::default(), [owner]);
    let mut tick = |now_us, more: Vec<(ShardStatus, Option<ShardRecords>)>| {
        let shards = [silent_shards(1..=33), more].concat();
        let part = build(&hosts, &shards, &mut memory, &wide(), now_us);
        let listed = part.rows.iter().any(|row| row.shard == shard(40));
        (part.blocked_oldest_us, listed, part.omitted)
    };
    assert_eq!(tick(100, vec![held(40)]), (Some(0), false, 2));
    assert_eq!(tick(200, vec![rerun]), (Some(100), false, 2));
    assert_eq!(tick(300, vec![held(40), held(41)]), (Some(200), false, 3));
    let served = entry(40, |_| {});
    assert_eq!(tick(400, vec![served, held(41)]), (Some(100), false, 2));
}

/// Each fed step result counts once under its label, a duplicate report and a retained volume count nothing, and
/// the part carries the memory's counts.
#[test]
fn each_step_result_counts_once_under_its_label() {
    use crate::failover::loss::{CreateError, Decision};
    use crate::failover::reconcile::{ReconcileError, StandbyRefusal};
    use crate::failover::standbys::Refusal;
    let mut memory = Memory::default();
    let e = &mut memory.events;
    e.refused(ReportError::Tag);
    e.refused(ReportError::Duplicate);
    e.refused(ReportError::Schema { found: 2 });
    e.foreign();
    e.reserved(Ok(()));
    e.reserved(Err(Refusal::Full));
    e.enrollment_refused(&StandbyRefusal::Tenure);
    e.decided(Decision::Retain);
    e.decided(Decision::Hold(None));
    e.failed(ReconcileError::Held);
    e.created(&Err::<(), _>(CreateError::Unknown));
    e.attached(AttachOutcome::Failed);
    let part = build(&[], &[], &mut memory, &wide(), 5);
    let e = part.events;
    let one = |table: &[u32], at: usize| table[at] == 1 && table.iter().sum::<u32>() == 1;
    assert_eq!(e.refused.iter().sum::<u32>(), 3);
    for kind in [Refused::Tag, Refused::Schema, Refused::Foreign] {
        assert_eq!(e.refused[at_code(REFUSED, kind)], 1, "{kind:?}");
    }
    assert_eq!(e.reservations.iter().sum::<u32>(), 2);
    assert_eq!(
        e.reservations[at_code(RESERVATIONS, Reservation::Reserved)],
        1
    );
    assert_eq!(e.reservations[at_code(RESERVATIONS, Reservation::Full)], 1);
    assert!(one(
        &e.enrollments,
        at_code(ENROLLMENTS, Enrollment::Tenure)
    ));
    assert!(one(&e.decisions, at_code(DECISIONS, Decided::Exhausted)));
    assert!(one(&e.errors, at_code(STEP_ERRORS, StepError::Held)));
    assert!(one(&e.creates, at_code(CREATES, Create::Unknown)));
    assert!(one(&e.attaches, at_code(ATTACHES, AttachOutcome::Failed)));
}

/// A census longer than a cap lowered below it reads its length beside the cap, and the part seals and accepts, so
/// the status keeps sealing when `census-near-cap` reads past its limit. A cap above the census slots reads as the
/// slots, which the codec's census bound admits.
#[test]
fn a_census_past_a_lowered_cap_seals() {
    let mut status = zone_status(Vec::new());
    (status.census, status.cap) = (Some(70), 64);
    let tally = Tally::default();
    let mut memory = Memory::default();
    let bounds = wide();
    let clock = Clock {
        now_us: 5,
        fresh_us: FRESH_US,
        stuck_us: STUCK_US,
    };
    let part = Builder::new(
        (Zone(1), &status),
        [],
        &mut memory,
        &bounds,
        (Alarm::Clear, &tally),
        clock,
    )
    .finish();
    assert_eq!(part.census, known(70, 64));
    assert_eq!(
        (part.attaches.pairs, part.budgets.attempts),
        (Members::Unavailable, Members::Unavailable),
        "a tick that read no shard records reads no pair gauge and no budget"
    );
    let bytes = crate::failover::report::status::tests::sealed(std::slice::from_ref(&part));
    let accepted = crate::failover::report::status::StatusReader::default()
        .accept(&bytes, crate::failover::report::status::tests::key_of)
        .unwrap();
    assert_eq!(accepted.zones, [part]);
    status.cap = standbys::MAX_SLOTS + 1;
    let builder = Builder::new(
        (Zone(1), &status),
        [],
        &mut memory,
        &bounds,
        (Alarm::Clear, &tally),
        clock,
    );
    let part = builder.finish();
    assert_eq!(part.census, known(70, standbys::MAX_SLOTS as u64));
    crate::failover::report::status::tests::sealed(std::slice::from_ref(&part));
}

/// The variant name of `value`: its `Debug` text up to its first payload.
fn variant(value: &impl core::fmt::Debug) -> String {
    let text = format!("{value:?}");
    text.split(['(', '{', ' ']).next().unwrap().to_owned()
}

/// The name of the one label of `table` whose count is 1, every other count being 0.
fn counted<T: core::fmt::Debug>(table: &[T], counts: &[u32]) -> String {
    assert_eq!(counts.iter().sum::<u32>(), 1, "{counts:?}");
    variant(&table[counts.iter().position(|&n| n == 1).unwrap()])
}

#[test]
fn a_refused_second_owner_counts_as_a_refused_field() {
    use crate::failover::report::SecondOwnerRefusal::{Entry, Index, Order, Ranges, Shard};
    for refusal in [Entry, Order, Ranges, Index, Shard] {
        let mut events = Events::default();
        events.refused(ReportError::SecondOwner(refusal));
        assert_eq!(counted(REFUSED, &events.refused), "Field", "{refusal:?}");
    }
}

/// CLOSED-LABELS at the conversions: every variant of each step type counts once, under the label of its own name.
/// Four results take another label and count under it: an admitted reservation as `Reserved`, a hold with a
/// replacement as `Hold`, a hold at the last generation as `Exhausted` and a returned volume as `Created`. Each
/// store alarm reads the status label of its name.
#[test]
fn every_step_variant_counts_under_the_label_of_its_name() {
    use crate::failover::admission::AdmissionError;
    use crate::failover::loss::{CreateError, Decision};
    use crate::failover::reconcile::{ReconcileError, StandbyRefusal};
    use crate::failover::records::{Enrollment as Enroll, LayoutRefusal};
    use crate::failover::report::status::{STORE_ALARMS, StoreState};
    use crate::failover::standbys::Refusal;
    let fed = |feed: &dyn Fn(&mut Events)| {
        let mut events = Events::default();
        feed(&mut events);
        events
    };
    for error in [
        ReportError::Length,
        ReportError::Magic,
        ReportError::Schema { found: 2 },
        ReportError::Writer,
        ReportError::Tag,
        ReportError::Flag,
        ReportError::Field,
    ] {
        let events = fed(&|e| e.refused(error));
        assert_eq!(counted(REFUSED, &events.refused), variant(&error));
    }
    assert_eq!(counted(REFUSED, &fed(&|e| e.foreign()).refused), "Foreign");
    for refusal in [
        Refusal::Headroom,
        Refusal::Full,
        Refusal::Taken,
        Refusal::Ineligible,
        Refusal::Closed,
    ] {
        let events = fed(&|e| e.reserved(Err(refusal)));
        assert_eq!(
            counted(RESERVATIONS, &events.reservations),
            variant(&refusal)
        );
    }
    let reserved = fed(&|e| e.reserved(Ok(())));
    assert_eq!(counted(RESERVATIONS, &reserved.reservations), "Reserved");
    let unavailable = StoreError::Unavailable;
    for refusal in [
        StandbyRefusal::Records(unavailable),
        StandbyRefusal::Tenure,
        StandbyRefusal::Persist(AdmissionError::Record),
        StandbyRefusal::Binding,
        StandbyRefusal::Enrollment(Enroll::Unattached),
        StandbyRefusal::Write(unavailable),
    ] {
        let events = fed(&|e| e.enrollment_refused(&refusal));
        assert_eq!(counted(ENROLLMENTS, &events.enrollments), variant(&refusal));
    }
    let single = fed(&|e| e.enrollment_refused(&StandbyRefusal::SingleReach));
    assert_eq!(counted(ENROLLMENTS, &single.enrollments), "Tenure");
    let request = crate::failover::loss::tests::receipt().request;
    for (decision, label) in [
        (Decision::Provision(request), "Provision"),
        (Decision::Hold(Some(request)), "Hold"),
        (Decision::Hold(None), "Exhausted"),
    ] {
        let events = fed(&|e| e.decided(decision));
        assert_eq!(counted(DECISIONS, &events.decisions), label);
    }
    for error in [
        ReconcileError::Store(unavailable),
        ReconcileError::Conflict,
        ReconcileError::Stale,
        ReconcileError::Retry,
        ReconcileError::Named,
        ReconcileError::Unclean,
        ReconcileError::Layout(LayoutRefusal::TooFewSlots { slots: 1 }),
        ReconcileError::Population(Refusal::Full),
        ReconcileError::Held,
        ReconcileError::Exhausted,
        ReconcileError::Create(CreateError::Failed),
        ReconcileError::ForeignVolume,
    ] {
        let events = fed(&|e| e.failed(error));
        assert_eq!(counted(STEP_ERRORS, &events.errors), variant(&error));
    }
    for error in [ReconcileError::SingleReach, ReconcileError::RowUnlisted] {
        let events = fed(&|e| e.failed(error));
        assert_eq!(
            counted(STEP_ERRORS, &events.errors),
            "Conflict",
            "{error:?}"
        );
    }
    for error in [CreateError::Unknown, CreateError::Failed] {
        let events = fed(&|e| e.created(&Err::<(), _>(error)));
        assert_eq!(counted(CREATES, &events.creates), variant(&error));
    }
    let created = fed(&|e| e.created(&Ok::<_, CreateError>(())));
    assert_eq!(counted(CREATES, &created.creates), "Created");
    for &outcome in ATTACHES {
        let events = fed(&|e| e.attached(outcome));
        assert_eq!(counted(ATTACHES, &events.attaches), variant(&outcome));
    }
    for &outcome in RECLAIMS {
        let events = fed(&|e| e.reclaimed(outcome));
        assert_eq!(counted(RECLAIMS, &events.reclaims), variant(&outcome));
    }
    for &reason in crate::failover::report::status::ALARMS {
        let events = fed(&|e| e.alarmed(reason));
        let counts = &events.alarms;
        assert_eq!(
            counted(crate::failover::report::status::ALARMS, counts),
            variant(&reason)
        );
    }
    for (events, quiet) in [
        (fed(&|e| e.refused(ReportError::Duplicate)), "a duplicate"),
        (fed(&|e| e.decided(Decision::Retain)), "a retained volume"),
    ] {
        assert_eq!(events, Events::default(), "{quiet} counts nothing");
    }
    let alarms = [
        Alarm::Clear,
        Alarm::Regression,
        Alarm::Checkpoint,
        Alarm::Log,
        Alarm::Namespace,
    ];
    assert_eq!(alarms.len(), STORE_ALARMS.len());
    for alarm in alarms {
        let state = StoreState::of(alarm, &Tally::default());
        assert_eq!(variant(&state.alarm), variant(&alarm));
    }
}

/// The status reads each tallied outcome's total in its own slot, the order the wire states: unknown, unavailable,
/// refused, log. A tally whose four totals differ reads each in its slot, and a total at `u32::MAX` reads `u32::MAX`
/// in its slot, as does every total past it.
#[test]
fn each_store_outcome_reads_its_own_slot_and_saturates_at_the_wire_width() {
    use crate::storage::store::Tallied;
    use crate::storage::store::tally_tests::{distinct, totals};
    let slot = |outcome: Tallied| match outcome {
        Tallied::Unknown => 0,
        Tallied::Unavailable => 1,
        Tallied::Refused => 2,
        Tallied::Log => 3,
    };
    let tally = distinct();
    let state = StoreState::of(Alarm::Log, &tally);
    assert_eq!(state.outcomes.len(), Tallied::ALL.len());
    assert_eq!(state.outcomes, [2, 5, 3, 1], "four distinct totals");
    for outcome in Tallied::ALL {
        assert_eq!(
            u64::from(state.outcomes[slot(outcome)]),
            tally.total(outcome),
            "{outcome:?}"
        );
    }
    let max = u64::from(u32::MAX);
    for (counts, read) in [
        (
            [max, max + 1, u64::MAX, 7],
            [u32::MAX, u32::MAX, u32::MAX, 7],
        ),
        (
            [7, max, max + 1, u64::MAX],
            [7, u32::MAX, u32::MAX, u32::MAX],
        ),
        (
            [u64::MAX, 7, max, max + 1],
            [u32::MAX, 7, u32::MAX, u32::MAX],
        ),
        (
            [max + 1, u64::MAX, 7, max],
            [u32::MAX, u32::MAX, 7, u32::MAX],
        ),
    ] {
        let state = StoreState::of(Alarm::Clear, &totals(counts));
        assert_eq!(state.outcomes, read, "{counts:?}");
    }
}

/// ONE-CLASSIFICATION reads the owner's entry only: another host's serving entry at the record's tenure, listed
/// before the owner's withdrawn entry, leaves the shard `withdrawn`, and with no owner entry the shard reads
/// `silent` beside it.
#[test]
fn another_host_s_entry_at_the_record_s_tenure_decides_nothing() {
    let hosts = [
        host_view(11, HostEvidence::Live, Some(reported(11, vec![]))),
        host_view(12, HostEvidence::Live, Some(reported(12, vec![]))),
    ];
    let class = |entries: Vec<(Host, VolumeEntry)>| {
        let shards = [(
            row(1, ShardState::Protected, None),
            Some(records(1, v3(), entries)),
        )];
        let part = build(&hosts, &shards, &mut Memory::default(), &wide(), 5);
        CLASSES[part.classes.iter().position(|&n| n == 1).unwrap()]
    };
    let other = (host(12), owner_entry(1, |_| {}).1);
    let withdrawn = owner_entry(1, |e| e.serving = Some(State::Withdrawn));
    assert_eq!(class(vec![other, withdrawn]), Class::Withdrawn);
    assert_eq!(class(vec![other]), Class::Silent);
}

/// The budgets read the highest attempt counter and the highest generation among the zone's shard records, in either
/// order of the shards, and a record at the last generation reads the generation budget at its limit, which seals.
#[test]
fn the_budgets_read_the_highest_attempt_and_generation() {
    use crate::net::ownership::ShardGeneration;
    let generation = record().generation.get();
    let shard_at = |number: u32, attempts: u32, generation: u64| {
        let mut records = records(number, v3(), vec![]);
        records.record.attempts = attempts;
        records.record.generation = ShardGeneration::new(generation).unwrap();
        (row(number, ShardState::Protected, None), Some(records))
    };
    let budgets = |shards: &[(ShardStatus, Option<ShardRecords>)]| {
        build(&[], shards, &mut Memory::default(), &wide(), 5).budgets
    };
    let (low, high) = (shard_at(1, 1, generation + 7), shard_at(2, 3, generation));
    let limit = u64::from(ATTEMPTS_MAX);
    for shards in [[low.clone(), high.clone()], [high, low]] {
        let read = budgets(&shards);
        assert_eq!(read.attempts, known(3, limit));
        assert_eq!(read.generation, known(generation + 7, GENERATION_MAX));
    }
    let last = [shard_at(1, 1, u64::from(u32::MAX))];
    let part = build(&[], &last, &mut Memory::default(), &wide(), 5);
    assert_eq!(
        part.budgets.generation,
        known(GENERATION_MAX, GENERATION_MAX)
    );
    crate::failover::report::status::tests::sealed(std::slice::from_ref(&part));
}

/// The LSN budget reports the maximum next LSN among shard records read during the tick.
/// A record's next LSN is the end of its last suffix, or its cut when it holds no suffix.
/// When the tick reads zero shard records, `attempts`, `generation` and `lsn` all report `Members::Unavailable`.
/// A record with an empty suffix chain and a cut of 0 contributes a next LSN of 0.
/// When a suffix chain ends at `LSN_LIMIT + 1`, the LSN budget reports that value and the part seals.
/// The builder takes independent maxima for attempts, generation and next LSN across the shard records read.
/// A record contributes its next LSN under every survey state, with a blocker or a receipt, and at each reach.
#[test]
fn the_lsn_budget_reads_the_highest_next_lsn_of_the_records_read() {
    use crate::failover::flip;
    use crate::failover::loss::Phase as ReceiptPhase;
    use crate::failover::records::{Ancestry, ERA, NamedCheckpoint, Reach, Suffix};
    use crate::net::ownership::{ShardGeneration, session_of};
    use crate::storage::LSN_LIMIT;
    let session = |epoch: u32| session_of(u32::try_from(record().generation.get()).unwrap(), epoch);
    let shard_at = |number: u32, cut: u64, ends: &[u64]| {
        let mut records = records(number, v3(), vec![]);
        records.active.volume = records.record.active;
        let r = &mut records.record;
        r.attempts = u32::try_from(ends.len().max(1)).unwrap();
        if cut > 0 {
            r.checkpoint = Some(NamedCheckpoint {
                slot: 0,
                session: session(2),
                capture: 1,
                units: 1,
            });
            r.cut = cut;
        }
        let suffixes: Vec<Suffix> = (ends.iter().zip(1..))
            .map(|(&end, k)| Suffix {
                session: session(2 * k),
                start: end - 2,
                certified: end - 1,
                end,
            })
            .collect();
        r.ancestry = Ancestry::new(&suffixes).unwrap();
        assert_eq!(
            ShardRecord::decode(&r.encode()).as_ref(),
            Ok(&*r),
            "shard {number}"
        );
        (row(number, ShardState::Protected, None), Some(records))
    };
    let budgets = |shards: &[(ShardStatus, Option<ShardRecords>)]| {
        build(&[], shards, &mut Memory::default(), &wide(), 5).budgets
    };
    let limit = LSN_LIMIT + 1;
    assert_eq!(
        budgets(&[]),
        Budgets {
            attempts: Members::Unavailable,
            generation: Members::Unavailable,
            lsn: Members::Unavailable,
        },
        "a tick that read no record"
    );
    let unread = (row(3, ShardState::Protected, None), None);
    assert_eq!(
        budgets(std::slice::from_ref(&unread)).lsn,
        Members::Unavailable
    );
    let (empty, cut, chain, bare) = (
        shard_at(1, 0, &[]),
        shard_at(2, 40, &[]),
        shard_at(4, 40, &[70, 90]),
        shard_at(6, 0, &[60]),
    );
    for (shard, next, why) in [
        (&empty, 0, "neither a checkpoint nor a suffix"),
        (&cut, 40, "a cut and no suffix"),
        (&chain, 90, "the last suffix's end, above its certified end"),
        (&bare, 60, "a suffix and no checkpoint"),
    ] {
        assert_eq!(
            budgets(std::slice::from_ref(shard)).lsn,
            known(next, limit),
            "{why}"
        );
    }
    for shards in [
        [empty.clone(), chain.clone(), cut.clone(), unread.clone()],
        [unread, cut.clone(), chain.clone(), empty.clone()],
    ] {
        assert_eq!(
            budgets(&shards).lsn,
            known(90, limit),
            "the highest of the records read"
        );
    }
    type Edit<'a> = &'a dyn Fn(&mut ShardStatus, &mut ShardRecords);
    let edited = |mut shard: (ShardStatus, Option<ShardRecords>), edit: Edit<'_>| {
        let records = shard.1.as_mut().unwrap();
        edit(&mut shard.0, records);
        let r = &records.record;
        assert_eq!(ShardRecord::decode(&r.encode()).as_ref(), Ok(r));
        assert_eq!(
            records.active.volume, r.active,
            "the active companion is the record of the volume the shard record names"
        );
        shard
    };
    let generation = record().generation.get();
    let most_attempts = edited(cut.clone(), &|_, r| r.record.attempts = 9);
    let last_generation = edited(empty, &|_, r| {
        r.record.generation = ShardGeneration::new(generation + 1).unwrap();
    });
    for shards in [
        [
            most_attempts.clone(),
            chain.clone(),
            last_generation.clone(),
        ],
        [last_generation, chain.clone(), most_attempts],
    ] {
        assert_eq!(
            budgets(&shards),
            Budgets {
                attempts: known(9, u64::from(ATTEMPTS_MAX)),
                generation: known(generation + 1, GENERATION_MAX),
                lsn: known(90, limit),
            },
            "each budget's highest value stands in a record of its own"
        );
    }
    let relaid = |start: u64, certified: u64| {
        edited(chain.clone(), &|_, r| {
            let mut suffixes = r.record.ancestry.as_slice().to_vec();
            let last = suffixes.last_mut().unwrap();
            (last.start, last.certified) = (start, certified);
            r.record.ancestry = Ancestry::new(&suffixes).unwrap();
        })
    };
    for (shard, why) in [
        (
            relaid(82, 82),
            "a fresh reservation of eight blocks, its certified end at its start",
        ),
        (relaid(88, 90), "a suffix certified to its end"),
    ] {
        assert_eq!(budgets(&[shard]).lsn, known(90, limit), "{why}");
    }
    let own_receipt = |r: &ShardRecords, phase: ReceiptPhase, held: bool| Receipt {
        request: crate::failover::loss::Request {
            namespace: r.record.namespace,
            shard: r.record.shard,
            generation: ShardGeneration::new(r.record.generation.get() + 1).unwrap(),
        },
        phase,
        held,
        ..crate::failover::loss::tests::receipt()
    };
    let created = ReceiptPhase::Created(v3().volume);
    type Counted = ([u32; 4], u32);
    const NONE: Counted = ([0; 4], 0);
    let forms: [(&str, Edit<'_>, Counted); 18] = [
        (
            "an enrolling shard",
            &|s, _| {
                s.state = ShardState::Enrolling {
                    need: Need::Standby,
                    phase: EnrollPhase::Reserved,
                    host: host(12),
                }
            },
            NONE,
        ),
        (
            "an unknown owner",
            &|s, _| s.state = ShardState::OwnerUnknown,
            NONE,
        ),
        (
            "a replacement in flight ahead of its receipt",
            &|s, r| {
                s.state = ShardState::Replacing {
                    phase: ReceiptPhase::Open,
                };
                r.judgement.health = Some(Health::Lost);
            },
            NONE,
        ),
        (
            "a held replacement ahead of its receipt",
            &|s, r| {
                s.state = ShardState::ReplacementHeld;
                r.judgement.health = Some(Health::Lost);
            },
            NONE,
        ),
        (
            "a replacement in flight: a lost volume beside the shard's own open receipt",
            &|s, r| {
                s.state = ShardState::Replacing {
                    phase: ReceiptPhase::Open,
                };
                r.judgement.health = Some(Health::Lost);
                r.receipt = Some(own_receipt(r, ReceiptPhase::Open, false));
            },
            ([1, 0, 0, 0], 0),
        ),
        (
            "a replacement whose create returned its volume, beside the shard's own receipt and that volume's record",
            &|s, r| {
                s.state = ShardState::Replacing { phase: created };
                r.judgement.health = Some(Health::Lost);
                r.receipt = Some(own_receipt(r, created, false));
                r.replacement = Some(v3());
            },
            ([0, 0, 1, 0], 0),
        ),
        (
            "a held replacement: a lost volume beside the shard's own held receipt",
            &|s, r| {
                s.state = ShardState::ReplacementHeld;
                r.judgement.health = Some(Health::Lost);
                r.receipt = Some(own_receipt(r, ReceiptPhase::Open, true));
            },
            ([0, 0, 0, 1], 0),
        ),
        (
            "a shard with no candidate",
            &|s, _| s.state = ShardState::NoCandidate,
            NONE,
        ),
        ("a closed shard", &|s, _| s.state = ShardState::Closed, NONE),
        (
            "an unknown standby",
            &|s, _| s.state = ShardState::StandbyUnknown,
            NONE,
        ),
        (
            "an impaired volume",
            &|s, r| {
                s.state = ShardState::VolumeImpaired;
                r.judgement.health = Some(Health::Impaired);
            },
            NONE,
        ),
        (
            "an unconfirmed loss",
            &|s, r| {
                s.state = ShardState::LossUnconfirmed;
                r.judgement.health = Some(Health::Lost);
            },
            NONE,
        ),
        (
            "an exhausted replacement",
            &|s, r| {
                s.state = ShardState::ReplacementExhausted;
                r.judgement.health = Some(Health::Lost);
            },
            NONE,
        ),
        (
            "a requested retirement",
            &|s, _| s.state = ShardState::RetirementRequested,
            NONE,
        ),
        (
            "a survey blocker",
            &|s, _| s.blocker = Some(Blocker::CensusFull),
            NONE,
        ),
        (
            "an owner whose attach ended on the record's active volume",
            &|s, r| {
                s.state = ShardState::NoCandidate;
                let owner = r.record.owner;
                r.active.volume = r.record.active;
                r.active.push(EventKind::Attach, owner, ERA);
                r.active.push(EventKind::Ended, owner, ERA);
                assert!(r.active.ended(owner));
            },
            ([0; 4], 1),
        ),
        (
            "instance reach",
            &|_, r| r.record = instance_reach(r.record),
            NONE,
        ),
        (
            "attached reach",
            &|_, r| {
                r.record = ShardRecord {
                    reach: Reach::Attached,
                    ..instance_reach(r.record)
                }
            },
            NONE,
        ),
    ];
    for (why, edit, counts) in forms {
        let shards = [cut.clone(), edited(chain.clone(), edit)];
        let part = build(&[], &shards, &mut Memory::default(), &wide(), 5);
        assert_eq!(part.budgets.lsn, known(90, limit), "{why}");
        assert_eq!(
            (part.receipts, part.owners_ended),
            counts,
            "{why}: the receipts and the ended owners the builder counts"
        );
    }
    let held = ShardRecord {
        spare: record().spare,
        ..chain.1.as_ref().unwrap().record
    };
    let target = crate::failover::retire::Target::of(&held);
    let flipped = flip::flipped(&held).unwrap();
    let dropped = flip::dropped(&held, target, held.checkpoint.unwrap()).unwrap();
    let first = edited(chain.clone(), &|s, r| {
        s.state = ShardState::Initial;
        r.record = flipped;
        r.active.volume = flipped.active;
    });
    assert_eq!(
        budgets(std::slice::from_ref(&first)).lsn,
        known(0, limit),
        "a record just flipped, an initial shard at E = 0"
    );
    assert_eq!(
        budgets(&[cut.clone(), first]),
        Budgets {
            attempts: known(1, u64::from(ATTEMPTS_MAX)),
            generation: known(generation + 1, GENERATION_MAX),
            lsn: known(40, limit),
        },
        "an initial shard's record holds the highest generation"
    );
    let named = edited(cut.clone(), &|s, r| {
        s.state = ShardState::Initial;
        r.record.attempts = 0;
    });
    assert_eq!(
        budgets(std::slice::from_ref(&named)).lsn,
        known(40, limit),
        "an initial shard's record at E = 0 that names a checkpoint reads its cut"
    );
    let fallen = edited(chain.clone(), &|_, r| {
        r.record = dropped;
        r.active.volume = dropped.active;
        r.spare = dropped.spare.map(|(volume, _)| {
            let mut spare = v3();
            spare.volume = volume;
            spare
        });
    });
    assert_eq!(
        fallen.1.as_ref().map(|r| r.spare.is_some()),
        Some(dropped.spare.is_some()),
        "a dropped record that names a spare stands beside that spare's record"
    );
    assert_eq!(
        budgets(&[fallen]).lsn,
        known(0, limit),
        "a record just dropped"
    );
    let spent = [shard_at(5, 40, &[limit])];
    let part = build(&[], &spent, &mut Memory::default(), &wide(), 5);
    assert_eq!(
        part.budgets.lsn,
        known(limit, limit),
        "a chain that ends at the limit"
    );
    crate::failover::report::status::tests::sealed(std::slice::from_ref(&part));
}

#[test]
fn a_next_lsn_past_the_limit_seals_at_the_limit() {
    use crate::failover::records::{Ancestry, NamedCheckpoint, Suffix};
    use crate::net::ownership::session_of;
    const LIMIT: u64 = (1 << 48) - 1;
    const NARROW: u64 = (1 << 32) - 1;
    let session = session_of(u32::try_from(record().generation.get()).unwrap(), 2);
    let ending_at = |end: u64| {
        let mut records = records(5, v3(), vec![]);
        records.active.volume = records.record.active;
        let r = &mut records.record;
        r.attempts = 1;
        r.checkpoint = Some(NamedCheckpoint {
            slot: 0,
            session,
            capture: 1,
            units: 1,
        });
        r.cut = LIMIT - 8;
        let suffix = Suffix {
            session,
            start: LIMIT - 8,
            certified: LIMIT - 8,
            end,
        };
        r.ancestry = Ancestry::new(&[suffix]).unwrap();
        [(row(5, ShardState::Protected, None), Some(records))]
    };
    for (end, used, why) in [
        (NARROW, NARROW, "a chain that ends at 2^32 - 1"),
        (NARROW + 1, NARROW + 1, "a chain that ends at 2^32"),
        (LIMIT - 1, LIMIT - 1, "a chain that ends below the limit"),
        (LIMIT, LIMIT, "a chain that ends at the limit"),
        (LIMIT + 1, LIMIT, "a chain that ends one past the limit"),
        (u64::MAX, LIMIT, "a chain that ends at 2^64 - 1"),
    ] {
        let part = build(&[], &ending_at(end), &mut Memory::default(), &wide(), 5);
        assert_eq!(part.budgets.lsn, known(used, LIMIT), "{why}");
        crate::failover::report::status::tests::sealed(std::slice::from_ref(&part));
    }
}

/// Each source's completeness, each hold and the cap warning reaches its own flag of the part and no other.
#[test]
fn each_source_and_hold_sets_its_own_flag() {
    use crate::failover::zone_loop::config::CapBelowShards;
    type Set = fn(&mut ZoneStatus);
    type Read = fn(&Flags) -> bool;
    let cases: [(Set, Read); 8] = [
        (|s| s.complete.reports = true, |f| f.reports),
        (|s| s.complete.instances = true, |f| f.instances),
        (|s| s.complete.volumes = true, |f| f.volumes),
        (|s| s.complete.store = true, |f| f.store),
        (|s| s.holds.warm_up = true, |f| f.warm_up),
        (|s| s.holds.zone_host = true, |f| f.zone_host),
        (|s| s.holds.operator = true, |f| f.operator),
        (
            |s| s.cap_below = Some(CapBelowShards { cap: 1, shards: 2 }),
            |f| f.cap_below,
        ),
    ];
    let flags = |set: Option<Set>| {
        let mut status = zone_status(Vec::new());
        status.complete = Completeness {
            reports: false,
            instances: false,
            volumes: false,
            store: false,
        };
        if let Some(set) = set {
            set(&mut status);
        }
        let tally = Tally::default();
        let (mut memory, bounds) = (Memory::default(), wide());
        let clock = Clock {
            now_us: 5,
            fresh_us: FRESH_US,
            stuck_us: STUCK_US,
        };
        let store = (Alarm::Clear, &tally);
        Builder::new((Zone(1), &status), [], &mut memory, &bounds, store, clock)
            .finish()
            .flags
    };
    assert_eq!(flags(None), Flags::default());
    for (at, (set, _)) in cases.iter().enumerate() {
        let read = flags(Some(*set));
        let lit: Vec<usize> = (0..cases.len())
            .filter(|&other| (cases[other].1)(&read))
            .collect();
        assert_eq!(lit, [at], "flag {at}");
    }
}

/// `Memory::track` keeps the refused digests of the hosts the zone's listing holds and drops the others: a refused
/// report counts once while its host stays listed, counts again after the listing dropped the host and its digest,
/// and the digest of a host still listed stays, so its unchanged report counts nothing.
#[test]
fn a_refused_report_counts_again_after_its_host_leaves_the_listing() {
    let mut memory = Memory::default();
    let (bytes, kept) = ([7u8; 40], [9u8; 40]);
    let tag = at_code(REFUSED, Refused::Tag);
    memory.refused(host(11), &kept, ReportError::Tag);
    memory.refused(host(12), &bytes, ReportError::Tag);
    memory.track(&[host(11), host(12)]);
    memory.refused(host(12), &bytes, ReportError::Tag);
    assert_eq!(memory.events.refused[tag], 2);
    memory.track(&[host(11)]);
    assert_eq!(
        memory.refused.keys().copied().collect::<Vec<_>>(),
        [host(11)]
    );
    memory.refused(host(12), &bytes, ReportError::Tag);
    memory.refused(host(11), &kept, ReportError::Tag);
    assert_eq!(memory.events.refused[tag], 3);
}

/// STALE-SERVING over several claims. Two hosts' claims count once each and the age reported is the oldest's. A
/// host that moves its claim to another tenure below the record's starts a new dwell. Of one host's two claims for
/// a shard the older stands, whichever its report lists first, and of two first observed on one tick the one its
/// report lists first.
#[test]
fn the_oldest_stale_claim_stands_and_a_new_tenure_starts_a_new_dwell() {
    let claim = |attempts: u32| {
        owner_entry(1, |e| {
            e.tenure = Some((
                record().generation,
                ActivatedEpoch::new(2 * attempts).unwrap(),
            ))
        })
        .1
    };
    let owner = host_view(11, HostEvidence::Live, Some(reported(11, vec![])));
    let shards = || {
        let mut records = records(1, v3(), vec![]);
        records.record.attempts = 3;
        [(row(1, ShardState::Protected, None), Some(records))]
    };
    // Each tick: the claimed attempts of hosts 12 and 13, and the loop time.
    let run = |ticks: &[(&[u32], &[u32], u64)]| {
        let mut memory = Memory::default();
        let mut last = None;
        for &(first, second, now) in ticks {
            let claims = |attempts: &[u32]| attempts.iter().map(|&a| claim(a)).collect();
            let twelve = host_view(12, HostEvidence::Live, Some(reported(12, claims(first))));
            let thirteen = host_view(13, HostEvidence::Live, Some(reported(13, claims(second))));
            let fed = [(&owner, false), (&twelve, false), (&thirteen, false)];
            let part = build_fed(&fed, &shards(), &mut memory, &wide(), now);
            last = Some((part.stale_serving, part.stale_oldest_us));
        }
        last.unwrap()
    };
    let past = 1_000 + FRESH_US + 1;
    assert_eq!(
        run(&[(&[1], &[], 1_000), (&[1], &[1], 1_500), (&[1], &[1], 2_600)]),
        (2, Some(1_600)),
        "two hosts' claims, the older first observed at 1,000"
    );
    assert_eq!(
        run(&[(&[1], &[], 1_000), (&[2], &[], 1_500), (&[2], &[], past)]),
        (0, None),
        "a claim moved to another tenure starts a new dwell"
    );
    assert_eq!(
        run(&[(&[1], &[], 1_000), (&[1], &[], 1_500), (&[1], &[], past)]),
        (1, Some(FRESH_US + 1)),
        "the same claim keeps its dwell"
    );
    for both in [&[2, 1][..], &[1, 2]] {
        assert_eq!(
            run(&[(&[1], &[], 1_000), (both, &[], 1_500), (both, &[], past)]),
            (1, Some(FRESH_US + 1)),
            "the older of one host's two claims stands: {both:?}"
        );
    }
    assert_eq!(
        run(&[(&[1, 2], &[], 1_000), (&[1], &[], past)]),
        (1, Some(FRESH_US + 1)),
        "of two claims first observed on one tick, the first listed stands"
    );
}

/// A named standby whose host reads unknown or in conflict reads `unknown` whatever earlier survey state the shard
/// takes: an impaired volume or a retirement request, with the standby's live attach of the active volume, counts it
/// `unknown` and not by the exposure the unjudged standby leaves open. The live twin reads `named`, and the same
/// shard with its standby's attach ended, or live with no enrolled pair, reads by its exposure: the plan gives that
/// shard a need whatever the standby's host and the owner read, also beside an owner that holds a live attach and
/// reads live, where the missing pair alone counts the standby lost; with the pair enrolled it reads `unknown`.
#[test]
fn a_named_standby_s_unknown_host_reads_unknown_in_every_survey_state() {
    // The record names `named` standby: host 12 holds a live attach with an enrolled pair, host 15 a live attach
    // with none and host 13 an ended entry. `owner` gives the owner's host, 11 with no live attach of the active
    // volume or 12, and its verdict. The tick feeds the owner and host 15, or else host 12, under `verdict`.
    let read =
        |state: ShardState, owner: (u64, HostEvidence), verdict: HostEvidence, named: u64| {
            let fed = if named == 15 { 15 } else { 12 };
            let hosts = [
                host_view(owner.0, owner.1, None),
                host_view(fed, verdict, None),
            ];
            let open = verdict != HostEvidence::Live || named != 12;
            let mut status = row(1, state, open.then_some(9));
            status.overdue = open;
            let mut records = records(1, v3(), vec![]);
            records.record.active = records.active.volume;
            records.record.owner = host(owner.0);
            records.record.standby = Some(host(named));
            let part = build(
                &hosts,
                &[(status, Some(records))],
                &mut Memory::default(),
                &wide(),
                5,
            );
            let at = part.standby.iter().position(|&n| n == 1).unwrap();
            assert_eq!(part.standby.iter().sum::<u32>(), 1);
            STANDBYS[at]
        };
    let active = v3();
    assert!(active.live(host(12)).is_some() && active.enrolled(host(12)).is_some());
    assert!(active.live(host(13)).is_none());
    assert!(active.live(host(15)).is_some() && active.enrolled(host(15)).is_none());
    let (live, lost, unknown) = (
        HostEvidence::Live,
        HostEvidence::Lost,
        HostEvidence::Unknown,
    );
    for state in [ShardState::VolumeImpaired, ShardState::RetirementRequested] {
        for verdict in [HostEvidence::Unknown, HostEvidence::Conflict] {
            let enrolled = read(state, (11, live), verdict, 12);
            assert_eq!(enrolled, Standby::Unknown, "{state:?} {verdict:?}");
            let unenrolled = read(state, (11, live), verdict, 15);
            assert_eq!(unenrolled, Standby::Past, "{state:?} {verdict:?}: no pair");
            // Host 12 owns with a live attach and reads live, so the missing pair alone counts host 15 lost.
            let attached = read(state, (12, live), verdict, 15);
            assert_eq!(
                attached,
                Standby::Past,
                "{state:?} {verdict:?}: no pair beside an owner with a live attach"
            );
        }
        assert_eq!(read(state, (11, live), live, 12), Standby::Named);
        let ended = read(state, (11, live), unknown, 13);
        assert_eq!(ended, Standby::Past, "{state:?}: an ended standby");
        // Host 11 holds no live attach of the active volume, so it counts lost under either verdict.
        for owner in [lost, live] {
            let pairless = read(state, (11, owner), unknown, 15);
            assert_eq!(
                pairless,
                Standby::Past,
                "{state:?} {owner:?}: no enrolled pair"
            );
        }
        let enrolled = read(state, (11, lost), unknown, 12);
        assert_eq!(enrolled, Standby::Unknown, "{state:?}: an enrolled pair");
    }
}

#[test]
fn a_volume_last_read_lost_counts_as_lost_through_failed_listings_and_whole_ones_that_show_it_in_state_error()
 {
    use crate::failover::records::VolumeId;
    type Step = (
        (bool, bool),
        Option<Option<Health>>,
        Option<&'static str>,
        u32,
    );
    let lost = Some(Some(Health::Lost));
    let impaired = Some(Some(Health::Impaired));
    let available = Some(Some(Health::Available));
    let unjudged = Some(None);
    let (failed, error, other) = ((false, false), (true, true), (true, false));
    let histories: [&[Step]; 10] = [
        &[
            (error, lost, None, 1),
            (failed, unjudged, None, 1),
            (failed, unjudged, None, 1),
            (error, impaired, None, 1),
            (error, impaired, None, 1),
        ],
        &[
            (error, lost, None, 1),
            (error, impaired, None, 1),
            (failed, unjudged, None, 1),
        ],
        &[
            (error, lost, None, 1),
            (failed, unjudged, None, 1),
            (other, available, None, 0),
            (failed, unjudged, None, 0),
        ],
        &[
            (error, lost, None, 1),
            (failed, unjudged, None, 1),
            (error, unjudged, None, 1),
            (error, unjudged, None, 1),
        ],
        &[
            (error, lost, None, 1),
            (failed, None, None, 1),
            (failed, unjudged, None, 1),
            (error, lost, None, 1),
            (error, unjudged, None, 1),
        ],
        &[
            (error, lost, None, 1),
            (error, None, None, 1),
            (failed, None, None, 1),
            (other, None, None, 0),
            (error, None, None, 0),
            (failed, None, None, 0),
        ],
        &[
            (error, lost, None, 1),
            (failed, unjudged, Some("vol-0b"), 0),
            (failed, unjudged, None, 0),
        ],
        &[(failed, unjudged, None, 0), (error, impaired, None, 0)],
        &[
            (error, lost, None, 1),
            (failed, unjudged, None, 1),
            (other, impaired, None, 0),
        ],
        &[
            (error, lost, None, 1),
            (failed, unjudged, None, 1),
            (other, unjudged, None, 0),
        ],
    ];
    let tally = Tally::default();
    let bounds = wide();
    for (history, steps) in histories.into_iter().enumerate() {
        let mut memory = Memory::default();
        for (step, &((listed, errored), read, active, expected)) in steps.iter().enumerate() {
            let fed = read.map(|health| {
                let mut fed = records(1, v3(), Vec::new());
                fed.judgement.health = health;
                if let Some(other) = active {
                    fed.record.active = VolumeId::new(other).unwrap();
                }
                fed
            });
            let state = match fed {
                Some(_) => ShardState::Protected,
                None => ShardState::Unobserved(Source::Store(StoreError::Unavailable)),
            };
            let mut status = zone_status(vec![row(1, state, None)]);
            status.complete.volumes = listed;
            let clock = Clock {
                now_us: 1_000,
                fresh_us: FRESH_US,
                stuck_us: STUCK_US,
            };
            let store = (Alarm::Clear, &tally);
            let hosts: [(&HostView, bool); 0] = [];
            let mut builder = Builder::new(
                (Zone(1), &status),
                hosts,
                &mut memory,
                &bounds,
                store,
                clock,
            );
            let named = fed.as_ref().map(|fed| fed.record.active);
            let kept = records(1, v3(), Vec::new()).record.active;
            builder.errored(errored.then_some(named.unwrap_or(kept)));
            builder.shard(&status.shards[0], fed.as_ref(), false);
            let part = builder.finish();
            assert_eq!(
                part.volumes[health_at(Some(Health::Lost))],
                expected,
                "history {history} step {step}"
            );
            let counted = if fed.is_some() { 1 } else { expected };
            assert_eq!(
                part.volumes.iter().sum::<u32>(),
                counted,
                "history {history} step {step}: a read shard's volume counts once, and an unread shard's only \
                 where it counts lost"
            );
        }
    }
}

#[test]
fn a_shard_counted_exhausted_stays_counted_while_its_volume_counts_lost_and_no_row_decides_otherwise()
 {
    use crate::failover::loss::Phase as Attempt;
    use crate::failover::records::VolumeId;
    type Row = (ShardState, Option<Blocker>);
    type Step = (Row, (bool, bool), Option<Option<Health>>, u32);
    type Seen<'a> = (u64, HostEvidence, bool, &'a VolumeEntry);
    let exhausted: Row = (
        ShardState::ReplacementExhausted,
        Some(Blocker::ReplacementExhausted),
    );
    let unconfirmed: Row = (ShardState::LossUnconfirmed, Some(Blocker::LossUnconfirmed));
    let impaired_row: Row = (ShardState::VolumeImpaired, Some(Blocker::VolumeImpaired));
    let unknown: Row = (ShardState::OwnerUnknown, None);
    let unread: Row = (
        ShardState::Unobserved(Source::Store(StoreError::Unavailable)),
        Some(Blocker::StoreUnavailable),
    );
    let replacing: Row = (
        ShardState::Replacing {
            phase: Attempt::Open,
        },
        None,
    );
    let held: Row = (ShardState::ReplacementHeld, Some(Blocker::CorrelatedHold));
    let retiring: Row = (
        ShardState::RetirementRequested,
        Some(Blocker::RetirementRequested),
    );
    let protected: Row = (ShardState::Protected, None);
    let initial: Row = (ShardState::Initial, None);
    let lost = Some(Some(Health::Lost));
    let impaired = Some(Some(Health::Impaired));
    let available = Some(Some(Health::Available));
    let unjudged = Some(None);
    let (failed, error, other) = ((false, false), (true, true), (true, false));
    let histories: [&[Step]; 10] = [
        &[
            (exhausted, error, lost, 1),
            (unread, error, None, 1),
            (unconfirmed, error, lost, 1),
            (exhausted, error, lost, 1),
        ],
        &[
            (exhausted, error, lost, 1),
            (unknown, failed, unjudged, 1),
            (impaired_row, error, impaired, 1),
            (exhausted, error, lost, 1),
        ],
        &[
            (exhausted, error, lost, 1),
            (protected, other, available, 0),
            (unconfirmed, error, lost, 0),
            (exhausted, error, lost, 1),
        ],
        &[
            (exhausted, error, lost, 1),
            (replacing, error, lost, 0),
            (unconfirmed, error, lost, 0),
        ],
        &[
            (exhausted, error, lost, 1),
            (held, error, lost, 0),
            (unconfirmed, error, lost, 0),
        ],
        &[
            (exhausted, error, lost, 1),
            (retiring, error, lost, 0),
            (unconfirmed, error, lost, 0),
        ],
        &[
            (unconfirmed, error, lost, 0),
            (unread, failed, None, 0),
            (impaired_row, error, impaired, 0),
        ],
        &[
            (exhausted, error, lost, 1),
            (unread, other, None, 0),
            (unconfirmed, error, lost, 0),
        ],
        &[
            (exhausted, error, lost, 1),
            (unread, failed, None, 1),
            (unread, failed, None, 1),
            (unconfirmed, failed, unjudged, 1),
        ],
        &[
            (exhausted, error, lost, 1),
            (protected, failed, unjudged, 1),
            (protected, error, lost, 1),
            (initial, error, lost, 1),
            (exhausted, error, lost, 1),
        ],
    ];
    let parked = owner_entry(1, |e| (e.serving, e.phase) = (None, Some(Phase::Parked))).1;
    let recovering = owner_entry(1, |e| {
        (e.serving, e.phase) = (Some(State::Recovering), Some(Phase::Recovering));
    })
    .1;
    let serving = owner_entry(1, |_| {}).1;
    let earlier = owner_entry(1, |e| {
        e.tenure = Some((record().generation, ActivatedEpoch::new(0).unwrap()));
    })
    .1;
    let (live, unknown_host) = (HostEvidence::Live, HostEvidence::Unknown);
    let owned: [&[(Step, Seen)]; 5] = [
        &[
            ((exhausted, error, lost, 1), (11, live, false, &parked)),
            (
                (protected, error, lost, 1),
                (11, unknown_host, false, &parked),
            ),
            ((exhausted, error, lost, 1), (11, live, false, &parked)),
        ],
        &[
            ((exhausted, error, lost, 1), (11, live, false, &parked)),
            ((unread, error, None, 1), (11, live, false, &parked)),
            ((protected, error, lost, 1), (11, live, false, &parked)),
            ((exhausted, error, lost, 1), (11, live, false, &parked)),
        ],
        &[
            ((exhausted, error, lost, 1), (11, live, false, &parked)),
            ((protected, error, lost, 1), (11, live, false, &recovering)),
            ((exhausted, error, lost, 1), (11, live, false, &parked)),
        ],
        &[
            ((exhausted, error, lost, 1), (11, live, false, &parked)),
            (
                (protected, failed, unjudged, 1),
                (11, live, false, &serving),
            ),
            ((protected, error, lost, 0), (11, live, false, &serving)),
            ((unconfirmed, error, lost, 0), (11, live, false, &serving)),
            ((exhausted, error, lost, 1), (11, live, false, &parked)),
        ],
        &[
            ((exhausted, error, lost, 1), (11, live, false, &parked)),
            ((protected, error, lost, 1), (11, live, true, &serving)),
            ((protected, error, lost, 1), (12, live, false, &serving)),
            ((protected, error, lost, 1), (11, live, false, &earlier)),
            ((unconfirmed, error, lost, 1), (11, live, false, &serving)),
            ((initial, error, lost, 1), (11, live, false, &serving)),
            ((protected, error, lost, 0), (11, live, false, &serving)),
        ],
    ];
    let tally = Tally::default();
    let bounds = wide();
    let kept = records(1, v3(), Vec::new()).record.active;
    let count = |memory: &mut Memory, step: &Step, active: VolumeId, seen: Option<Seen>| {
        let &((state, blocker), (listed, errored), read, _) = step;
        let fed = read.map(|health| {
            let mut fed = records(1, v3(), Vec::new());
            (fed.judgement.health, fed.record.active) = (health, active);
            fed
        });
        let mut status = zone_status(vec![ShardStatus {
            blocker,
            ..row(1, state, None)
        }]);
        status.complete.volumes = listed;
        let clock = Clock {
            now_us: 1_000,
            fresh_us: FRESH_US,
            stuck_us: STUCK_US,
        };
        let view = seen.map(|(number, verdict, silent, entry)| {
            let report = reported(number, vec![*entry]);
            (host_view(number, verdict, Some(report)), silent)
        });
        let hosts = view.iter().map(|(view, silent)| (view, *silent));
        let store = (Alarm::Clear, &tally);
        let mut builder = Builder::new((Zone(1), &status), hosts, memory, &bounds, store, clock);
        builder.errored(errored.then_some(active));
        builder.shard(&status.shards[0], fed.as_ref(), false);
        let part = builder.finish();
        let own = blocker.filter(|own| *own != Blocker::ReplacementExhausted);
        let beside = own.map(|own| part.blockers[own.position()]);
        (
            part.blockers[Blocker::ReplacementExhausted.position()],
            beside,
        )
    };
    for (history, steps) in histories.into_iter().enumerate() {
        let mut memory = Memory::default();
        for (step, fed) in steps.iter().enumerate() {
            let (counted, beside) = count(&mut memory, fed, kept, None);
            assert_eq!(counted, fed.3, "history {history} step {step}");
            assert!(
                beside.is_none_or(|own| own == 1),
                "history {history} step {step}"
            );
        }
    }
    for (history, steps) in owned.into_iter().enumerate() {
        let mut memory = Memory::default();
        for (step, (fed, seen)) in steps.iter().enumerate() {
            let (counted, beside) = count(&mut memory, fed, kept, Some(*seen));
            assert_eq!(counted, fed.3, "owned history {history} step {step}");
            assert!(
                beside.is_none_or(|own| own == 1),
                "owned history {history} step {step}"
            );
        }
    }
    let mut memory = Memory::default();
    let other_volume = VolumeId::new("vol-0b").unwrap();
    let first = count(&mut memory, &(exhausted, error, lost, 1), kept, None);
    let second = count(
        &mut memory,
        &(unconfirmed, error, lost, 0),
        other_volume,
        None,
    );
    assert_eq!(
        (first.0, second.0),
        (1, 0),
        "a loss of another active volume"
    );
}

fn begun_over(raised: impl Fn(u64) -> bool, ticks: u64) -> Vec<ZonePart> {
    use crate::failover::report::status::Alarmed;
    let mut memory = Memory::default();
    let mut parts = Vec::new();
    for tick in 1..=ticks {
        let mut zone = zone_status(Vec::new());
        zone.tick = tick;
        let clock = Clock {
            now_us: tick * 10_000_000,
            fresh_us: 30_000_000,
            stuck_us: 900_000_000,
        };
        let bounds = wide();
        let builder = Builder::new(
            (Zone(1), &zone),
            [],
            &mut memory,
            &bounds,
            (Alarm::Clear, &Tally::default()),
            clock,
        );
        parts.push(builder.finish());
        for _host in 0..if raised(tick) { 2 } else { 0 } {
            memory.alarmed((Alarmed::Fence, shard(1)), (tick, clock.now_us), true);
        }
    }
    parts
}

#[test]
fn an_alarm_that_flaps_each_tick_begins_once_and_one_behind_thirty_clear_ticks_begins_anew() {
    use crate::failover::report::alarm_tests::fired_on_parts;
    let pages =
        |raised: &dyn Fn(u64) -> bool| fired_on_parts("fence-overdue", &begun_over(raised, 100));
    assert_eq!(
        pages(&|tick| tick % 2 == 0),
        1,
        "raised on every other tick"
    );
    assert_eq!(pages(&|tick| [10, 40].contains(&tick)), 1, "29 clear ticks");
    assert_eq!(pages(&|tick| [10, 41].contains(&tick)), 2, "30 clear ticks");
    assert_eq!(pages(&|_| false), 0);
}

fn unfenced_part(
    hosts: &[HostView],
    shards: &[(ShardStatus, Option<ShardRecords>)],
    (page_zero, unlisted, unread): (&[(Shard, Target)], bool, bool),
) -> ZonePart {
    let fed: Vec<(&HostView, bool)> = hosts.iter().map(|view| (view, false)).collect();
    let reads = PageReads {
        unfenced: page_zero.iter().copied().collect(),
        unlisted,
        unread,
    };
    build_classed(&fed, shards, reads, &mut Memory::default(), &wide(), 5).0
}

fn unfenced_counts(
    hosts: &[HostView],
    shards: &[(ShardStatus, Option<ShardRecords>)],
    page_zero: &[(Shard, Target)],
) -> (u32, u32) {
    let part = unfenced_part(hosts, shards, (page_zero, false, false));
    (
        part.owners_lost_unfenced,
        part.owners_lost_unfenced_replaced,
    )
}

fn at_attempt(number: u32, attempts: u32) -> ShardRecords {
    let mut held = records(number, v3(), Vec::new());
    held.record.attempts = attempts;
    held
}

fn replaced_at(number: u32, attempts: u32) -> ShardRecords {
    use crate::failover::records::VolumeId;
    let mut held = at_attempt(number, attempts);
    held.record.active = VolumeId::new(&format!("vol-{:02x}", 0x40 + number)).unwrap();
    held.active.volume = held.record.active;
    held.active.shard = Some(shard(number));
    let mut receipt = crate::failover::loss::tests::receipt();
    receipt.request = crate::failover::loss::Request {
        namespace: held.record.namespace,
        shard: held.record.shard,
        generation: held.record.generation,
    };
    receipt.phase = crate::failover::loss::Phase::Created(held.record.active);
    held.receipt = Some(receipt);
    held
}

const COLD: [ShardState; 3] = [
    ShardState::Replacing {
        phase: crate::failover::loss::Phase::Open,
    },
    ShardState::ReplacementHeld,
    ShardState::ReplacementExhausted,
];

const BLOCKED: [ShardState; 3] = [
    ShardState::VolumeImpaired,
    ShardState::LossUnconfirmed,
    ShardState::RetirementRequested,
];

#[test]
fn a_record_at_e_0_counts_unfenced_only_under_an_owner_the_tick_reads_lost() {
    let initial = row(1, ShardState::Initial, None);
    let count = |hosts: &[HostView], records: Option<ShardRecords>| {
        unfenced_counts(hosts, &[(initial, records)], &[])
    };
    for (verdict, counted) in [
        (HostEvidence::Lost, 1),
        (HostEvidence::Live, 0),
        (HostEvidence::Unknown, 0),
        (HostEvidence::Conflict, 0),
    ] {
        let hosts = [host_view(11, verdict, None)];
        assert_eq!(
            count(&hosts, Some(at_attempt(1, 0))),
            (counted, 0),
            "{verdict:?}"
        );
    }
    let other = [host_view(12, HostEvidence::Lost, None)];
    assert_eq!(
        count(&other, Some(at_attempt(1, 0))),
        (0, 0),
        "a tick that fed no view of the owner reads it unknown"
    );
    let lost = [host_view(11, HostEvidence::Lost, None)];
    assert_eq!(count(&lost, None), (0, 0), "a shard with no record read");
    let live = [host_view(11, HostEvidence::Live, None)];
    let class_of = |state: ShardState, class: Class| {
        let shards = [(row(1, state, None), Some(at_attempt(1, 0)))];
        let part = build(&lost, &shards, &mut Memory::default(), &wide(), 5);
        assert_eq!(part.classes[at_code(CLASSES, class)], 1, "{state:?}");
        shards
    };
    for state in BLOCKED {
        let shards = class_of(state, Class::Blocked);
        assert_eq!(unfenced_counts(&lost, &shards, &[]), (1, 0), "{state:?}");
        assert_eq!(unfenced_counts(&live, &shards, &[]), (0, 0), "{state:?}");
    }
    for state in COLD {
        let shards = class_of(state, Class::Cold);
        assert_eq!(
            unfenced_counts(&lost, &shards, &[]),
            (0, 0),
            "{state:?}: a lost active volume's replacement"
        );
    }
}

#[test]
fn a_record_past_e_0_counts_unfenced_only_at_the_target_the_builder_took_for_its_shard() {
    let state = ShardState::Enrolling {
        need: Need::Fresh,
        phase: EnrollPhase::Reserved,
        host: host(13),
    };
    let held = at_attempt(1, 1);
    let read = Target::of(&held.record);
    let count = |state: ShardState, hosts: &[HostView], page_zero: &[(Shard, Target)]| {
        let shards = [(row(1, state, Some(0)), Some(held.clone()))];
        unfenced_counts(hosts, &shards, page_zero).0
    };
    let lost = [host_view(11, HostEvidence::Lost, None)];
    assert_eq!(count(state, &lost, &[]), 0, "no target for the shard");
    assert_eq!(count(state, &lost, &[(shard(1), read)]), 1);
    let later = Target {
        attempts: 2,
        ..read
    };
    let other = Target {
        owner: host(12),
        ..read
    };
    let next = Target {
        generation: ShardGeneration::new(read.generation.get() + 1).unwrap(),
        ..read
    };
    for (stale, why) in [
        (later, "a target of another attempt"),
        (other, "a target of another owner"),
        (next, "a target of another generation"),
    ] {
        assert_eq!(count(state, &lost, &[(shard(1), stale)]), 0, "{why}");
    }
    assert_eq!(
        count(state, &lost, &[(shard(2), read)]),
        0,
        "a target of another shard"
    );
    for verdict in [
        HostEvidence::Live,
        HostEvidence::Unknown,
        HostEvidence::Conflict,
    ] {
        let hosts = [host_view(11, verdict, None)];
        assert_eq!(count(state, &hosts, &[(shard(1), read)]), 0, "{verdict:?}");
    }
    for blocked in BLOCKED {
        assert_eq!(count(blocked, &lost, &[(shard(1), read)]), 1, "{blocked:?}");
        assert_eq!(
            count(blocked, &lost, &[]),
            0,
            "{blocked:?}: a blocked shard past E = 0 whose reading the caller withdrew"
        );
    }
    for cold in COLD {
        assert_eq!(count(cold, &lost, &[(shard(1), read)]), 0, "{cold:?}");
    }
}

#[test]
fn a_lost_owner_past_e_0_with_no_page_read_reads_false_the_flag_of_the_read_its_actuation_lacked() {
    let enrolling = ShardState::Enrolling {
        need: Need::Fresh,
        phase: EnrollPhase::Reserved,
        host: host(13),
    };
    let read = (shard(1), Target::of(&at_attempt(1, 1).record));
    type Lacked = (bool, bool);
    let built = |state, verdict, attempts, page_zero: &[(Shard, Target)], lacked: Lacked| {
        let shards = [(row(1, state, Some(0)), Some(at_attempt(1, attempts)))];
        let reads = (page_zero, lacked.0, lacked.1);
        let part = unfenced_part(&[host_view(11, verdict, None)], &shards, reads);
        let flags = part.flags;
        (part.owners_lost_unfenced, (flags.volumes, flags.store))
    };
    let lost = HostEvidence::Lost;
    let whole = (true, true);
    for (lacked, flags) in [
        ((true, false), (false, true)),
        ((false, true), (true, false)),
        ((true, true), (false, false)),
        ((false, false), whole),
    ] {
        assert_eq!(
            built(enrolling, lost, 1, &[], lacked),
            (0, flags),
            "{lacked:?}"
        );
        for blocked in BLOCKED {
            let held = built(blocked, lost, 1, &[], lacked);
            assert_eq!(held, (0, flags), "{blocked:?}: {lacked:?}");
        }
    }
    let neither = (true, true);
    assert_eq!(
        built(enrolling, lost, 1, &[read], neither),
        (1, whole),
        "a page read"
    );
    assert_eq!(built(enrolling, lost, 0, &[], neither), (1, whole), "E = 0");
    for verdict in [
        HostEvidence::Live,
        HostEvidence::Unknown,
        HostEvidence::Conflict,
    ] {
        assert_eq!(
            built(enrolling, verdict, 1, &[], neither),
            (0, whole),
            "{verdict:?}"
        );
    }
    for cold in COLD {
        assert_eq!(built(cold, lost, 1, &[], neither), (0, whole), "{cold:?}");
    }
}

#[test]
fn a_counted_shard_counts_as_replaced_only_behind_a_named_volume_and_a_created_receipt_of_its_generation()
 {
    use crate::failover::loss::Phase as ReceiptPhase;
    let initial = row(1, ShardState::Initial, None);
    let counts = |verdict: HostEvidence, change: &dyn Fn(&mut ShardRecords)| {
        let mut held = replaced_at(1, 0);
        change(&mut held);
        let hosts = [host_view(11, verdict, None)];
        unfenced_counts(&hosts, &[(initial, Some(held))], &[])
    };
    let replaced = |change: &dyn Fn(&mut ShardRecords)| counts(HostEvidence::Lost, change);
    assert_eq!(replaced(&|_| {}), (1, 1));
    assert_eq!(
        counts(HostEvidence::Live, &|_| {}),
        (0, 0),
        "a shard the first count leaves out"
    );
    let unnamed = |held: &mut ShardRecords| held.active.shard = None;
    assert_eq!(replaced(&unnamed), (1, 0), "a volume that names no shard");
    let foreign = |held: &mut ShardRecords| held.active.shard = Some(shard(2));
    assert_eq!(replaced(&foreign), (1, 0), "a volume of another shard");
    let bare = |held: &mut ShardRecords| held.receipt = None;
    assert_eq!(replaced(&bare), (1, 0), "no receipt");
    let later = |held: &mut ShardRecords| {
        let next = ShardGeneration::new(held.record.generation.get() + 1).unwrap();
        held.receipt.as_mut().unwrap().request.generation = next;
    };
    assert_eq!(replaced(&later), (1, 0), "a receipt of the next generation");
    let issued =
        |held: &mut ShardRecords| held.receipt.as_mut().unwrap().phase = ReceiptPhase::Issued;
    assert_eq!(replaced(&issued), (1, 0), "an issued receipt");
    assert_ne!(v3().volume, replaced_at(1, 0).record.active);
    let elsewhere = |held: &mut ShardRecords| {
        held.receipt.as_mut().unwrap().phase = ReceiptPhase::Created(v3().volume);
    };
    assert_eq!(
        replaced(&elsewhere),
        (1, 0),
        "a receipt that created another volume"
    );
}

#[test]
fn several_shards_under_one_lost_owner_count_once_each_and_a_live_owner_s_shard_counts_nothing() {
    let initial = |number: u32| row(number, ShardState::Initial, None);
    let enrolling = ShardState::Enrolling {
        need: Need::Fresh,
        phase: EnrollPhase::Reserved,
        host: host(13),
    };
    let bumped = replaced_at(2, 1);
    let read = Target::of(&bumped.record);
    let mut unreplaced = at_attempt(3, 0);
    unreplaced.record.active = crate::failover::records::VolumeId::new("vol-53").unwrap();
    let mut lives = replaced_at(4, 0);
    lives.record.owner = host(12);
    let shards = [
        (initial(1), Some(replaced_at(1, 0))),
        (row(2, enrolling, Some(0)), Some(bumped)),
        (initial(3), Some(unreplaced)),
        (initial(4), Some(lives)),
    ];
    let actives: std::collections::BTreeSet<_> = (shards.iter())
        .map(|(_, held)| held.as_ref().unwrap().record.active)
        .collect();
    assert_eq!(actives.len(), 4, "each shard on a volume of its own");
    let hosts = [
        host_view(11, HostEvidence::Lost, None),
        host_view(12, HostEvidence::Live, None),
    ];
    assert_eq!(
        unfenced_counts(&hosts, &shards, &[(shard(2), read)]),
        (3, 2),
        "three shards of the lost owner, two of them behind a replacement"
    );
    assert_eq!(
        unfenced_counts(&hosts, &shards, &[]),
        (2, 1),
        "the bumped shard with no reading of its page 0"
    );
}

#[test]
fn the_part_counts_each_row_that_holds_moved_once() {
    let moved = |count| Some(crate::failover::zone_loop::status::Moved { count, last_us: 7 });
    let held = ShardStatus {
        moved: moved(2),
        ..row(1, ShardState::NoCandidate, Some(0))
    };
    let expired = ShardStatus {
        moved: moved(0),
        ..row(2, ShardState::Protected, None)
    };
    let rows = [
        (held, None),
        (expired, None),
        (row(3, ShardState::Protected, None), None),
    ];
    let part = build(&[], &rows, &mut Memory::default(), &wide(), 5);
    assert_eq!(part.moved_unserved, 2);
}

#[test]
fn a_shard_counted_exhausted_on_its_tenure_s_evidence_stays_counted_through_a_tick_with_no_instance_listing()
 {
    type Step = ((ShardState, Option<Blocker>), bool, u32);
    let exhausted = (
        ShardState::ReplacementExhausted,
        Some(Blocker::ReplacementExhausted),
    );
    let protected = (ShardState::Protected, None);
    let unconfirmed = (ShardState::LossUnconfirmed, Some(Blocker::LossUnconfirmed));
    let histories: [&[Step]; 3] = [
        &[
            (exhausted, true, 1),
            (protected, false, 1),
            (exhausted, true, 1),
        ],
        &[
            (exhausted, true, 1),
            (unconfirmed, false, 1),
            (unconfirmed, false, 1),
            (exhausted, true, 1),
        ],
        &[
            (exhausted, true, 1),
            (protected, true, 0),
            (protected, false, 0),
        ],
    ];
    let tally = Tally::default();
    let bounds = wide();
    for (history, steps) in histories.into_iter().enumerate() {
        let mut memory = Memory::default();
        for (step, &((state, blocker), instances, expected)) in steps.iter().enumerate() {
            let mut fed = records(1, v3(), Vec::new());
            fed.judgement.health = Some(Health::Available);
            let mut status = zone_status(vec![ShardStatus {
                blocker,
                ..row(1, state, None)
            }]);
            status.complete.instances = instances;
            let clock = Clock {
                now_us: 1_000,
                fresh_us: FRESH_US,
                stuck_us: STUCK_US,
            };
            let store = (Alarm::Clear, &tally);
            let hosts = std::iter::empty::<(&HostView, bool)>();
            let mut builder = Builder::new(
                (Zone(1), &status),
                hosts,
                &mut memory,
                &bounds,
                store,
                clock,
            );
            builder.shard(&status.shards[0], Some(&fed), false);
            let part = builder.finish();
            assert_eq!(
                part.blockers[Blocker::ReplacementExhausted.position()],
                expected,
                "history {history} step {step}"
            );
        }
    }
}

#[test]
fn a_shard_counted_exhausted_on_its_tenure_s_evidence_stays_counted_behind_an_unread_tick_with_no_instance_listing()
 {
    type Step = ((ShardState, Option<Blocker>), bool, bool, Option<u32>);
    let exhausted = (
        ShardState::ReplacementExhausted,
        Some(Blocker::ReplacementExhausted),
    );
    let unread = (
        ShardState::Unobserved(Source::Store(StoreError::Unavailable)),
        Some(Blocker::StoreUnavailable),
    );
    let protected = (ShardState::Protected, None);
    let steps: [Step; 4] = [
        (exhausted, true, true, Some(1)),
        (unread, false, true, None),
        (protected, true, false, Some(1)),
        (exhausted, true, true, Some(1)),
    ];
    let tally = Tally::default();
    let bounds = wide();
    let mut memory = Memory::default();
    for (step, &((state, blocker), read, instances, expected)) in steps.iter().enumerate() {
        let mut fed = records(1, v3(), Vec::new());
        fed.judgement.health = Some(Health::Available);
        let mut status = zone_status(vec![ShardStatus {
            blocker,
            ..row(1, state, None)
        }]);
        status.complete.instances = instances;
        status.complete.store = read;
        let clock = Clock {
            now_us: 1_000,
            fresh_us: FRESH_US,
            stuck_us: STUCK_US,
        };
        let store = (Alarm::Clear, &tally);
        let hosts = std::iter::empty::<(&HostView, bool)>();
        let mut builder = Builder::new(
            (Zone(1), &status),
            hosts,
            &mut memory,
            &bounds,
            store,
            clock,
        );
        builder.shard(&status.shards[0], read.then_some(&fed), false);
        let part = builder.finish();
        let counted = part.blockers[Blocker::ReplacementExhausted.position()];
        assert!(
            expected.is_none_or(|expected| counted == expected),
            "step {step} counts {counted}"
        );
    }
}

#[test]
fn a_shard_counted_exhausted_beside_a_parked_owner_stays_counted_while_a_tick_leaves_the_park_unjudged()
 {
    type Step = ((ShardState, Option<Blocker>), HostEvidence, bool, u32);
    let exhausted = (
        ShardState::ReplacementExhausted,
        Some(Blocker::ReplacementExhausted),
    );
    let protected = (ShardState::Protected, None);
    let unconfirmed = (ShardState::LossUnconfirmed, Some(Blocker::LossUnconfirmed));
    let (live, lost) = (HostEvidence::Live, HostEvidence::Lost);
    let histories: [(Reach, &[Step]); 3] = [
        (
            Reach::Attached,
            &[
                (exhausted, live, true, 1),
                (protected, live, false, 1),
                (unconfirmed, HostEvidence::Unknown, true, 1),
                (unconfirmed, HostEvidence::Conflict, true, 1),
                (exhausted, live, true, 1),
                (unconfirmed, lost, true, 0),
                (protected, live, false, 0),
            ],
        ),
        (
            Reach::Attached,
            &[(exhausted, live, true, 1), (protected, live, true, 0)],
        ),
        (
            Reach::Instance,
            &[
                (exhausted, live, true, 1),
                (unconfirmed, HostEvidence::Unknown, false, 1),
                (protected, live, false, 0),
            ],
        ),
    ];
    let tally = Tally::default();
    let bounds = wide();
    for (history, (reach, steps)) in histories.into_iter().enumerate() {
        let mut memory = Memory::default();
        for (step, &((state, blocker), verdict, volumes, expected)) in steps.iter().enumerate() {
            let parked = owner_entry(1, |entry| {
                entry.serving = None;
                entry.phase = Some(Phase::Parked);
                entry.ended = Some(Ended::Refused);
                entry.metadata = Some(Metadata::OtherDevice);
            });
            let mut fed = records(1, v3(), vec![parked]);
            fed.record.reach = reach;
            fed.judgement.health = volumes.then_some(Health::Available);
            assert!(refused(&fed), "premise: the owner's entry reads refused");
            let mut status = zone_status(vec![ShardStatus {
                blocker,
                ..row(1, state, None)
            }]);
            status.complete.volumes = volumes;
            let clock = Clock {
                now_us: 1_000,
                fresh_us: FRESH_US,
                stuck_us: STUCK_US,
            };
            let store = (Alarm::Clear, &tally);
            let owner = host_view(11, verdict, None);
            let hosts = [(&owner, false)];
            let mut builder = Builder::new(
                (Zone(1), &status),
                hosts,
                &mut memory,
                &bounds,
                store,
                clock,
            );
            builder.shard(&status.shards[0], Some(&fed), false);
            let part = builder.finish();
            assert_eq!(
                part.blockers[Blocker::ReplacementExhausted.position()],
                expected,
                "history {history} step {step}"
            );
        }
    }
}
