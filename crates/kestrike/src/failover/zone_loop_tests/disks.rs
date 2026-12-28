use std::collections::{BTreeMap, BTreeSet};

use crate::failover::loss::tests::receipt;
use crate::failover::loss::{Phase, Receipt, Request};
use crate::failover::reconcile::StandbyGate;
use crate::failover::records::{
    CreationSource, ERA, EventKind, Layout, Lineage, MIN_ERA, Reach, ShardRecord, VolumeId,
    VolumeRecord, VolumeState,
};
use crate::failover::report::{Gauge, Phase as EntryPhase};
use crate::failover::sim::{host, layout};
use crate::failover::standbys::tests::report_of;
use crate::failover::zone_loop::directory::{DirectoryState, DiskEntry};
use crate::failover::zone_loop::disks::{DiskRecords, NoDisk};
use crate::failover::zone_loop::evidence::HostEvidence;
use crate::failover::zone_loop::observe::{ShardView, Source, ZoneView};
use crate::failover::zone_loop::plan::{Context, Debts, Moves, Survey, Zone};
use crate::failover::zone_loop::slot::Slots;
use crate::failover::zone_loop::status::Exposure;
use crate::failover::zone_loop::succession::Listed;
use crate::net::ownership::ShardGeneration;
use crate::storage::store::{Key, StoreError};
use crate::storage::store_tests::OWNER;

use super::actuate::Cell;
use super::directory::instance;
use super::loss::garble;
use super::observe::{START, id, in_use, owner_of, reconciler};
use super::single_reach::{attached_pair, judgement};
use super::survey::{Scene, bounds_with, owner_entry, records};

type Picks = Vec<Result<DiskEntry, NoDisk>>;

const OPEN_AND_ISSUED: [Phase; 2] = [Phase::Open, Phase::Issued];
/// A fixture volume needs 64 prefix units plus at least two payload units.
pub(super) const NEEDED: u64 = 66;

pub(super) fn named(volume: &str) -> VolumeId {
    VolumeId::new(volume).unwrap()
}

fn disk(number: u64, volume: &str, units: u64) -> DiskEntry {
    DiskEntry {
        host: host(number),
        volume: named(volume),
        reach: Reach::Instance,
        units,
    }
}

fn unfit(largest: Option<u64>) -> Result<DiskEntry, NoDisk> {
    Err(NoDisk::Unfit {
        needed: NEEDED,
        largest,
    })
}

fn created(volume: &str, shard: u32) -> VolumeRecord {
    VolumeRecord {
        volume: named(volume),
        state: VolumeState::Provisioning,
        source: CreationSource::Provisioned,
        lineage: Lineage::None,
        modification: None,
        layout: layout(),
        next: 0,
        forced: false,
        fence: 0,
        pairs: Vec::new(),
        events: Vec::new(),
        shard: Some(id(shard)),
    }
}

fn scene(shards: u32, disks: &[DiskEntry]) -> Scene {
    let single = |number: u32| {
        let active = crate::failover::fresh::tests::volume_record();
        let mut held = records(number, OWNER, None, active);
        held.record.reach = Reach::Instance;
        held
    };
    let mut scene = Scene::new((1..=shards).map(single).collect());
    scene.listing.disks = disks.to_vec();
    scene
}

fn unrecorded(scene: &Scene) -> DiskRecords {
    let disks = scene.listing.disks.iter();
    disks.map(|disk| (disk.volume, Ok(None))).collect()
}

fn receipt_of(record: &ShardRecord, phase: Phase) -> Receipt {
    let next = record.generation.get() + 1;
    Receipt {
        request: Request {
            namespace: record.namespace,
            shard: record.shard,
            generation: ShardGeneration::new(next).unwrap(),
        },
        phase,
        ..receipt()
    }
}

type Due = (ShardRecord, Receipt);

fn picks_of(view: &ZoneView, moving: &Moves, read: &DiskRecords, due: &[Due]) -> Picks {
    let ordered: Vec<&ShardView> = view.shards.iter().collect();
    let context = Context {
        bounds: &bounds_with(|_| {}),
        now_us: START,
        tick: 1,
        warming: false,
        starts: &BTreeMap::new(),
        exposure: &Exposure::default(),
        stuck: &BTreeSet::new(),
        overdue: &BTreeSet::new(),
        silent: &BTreeSet::new(),
        slots: &Slots::default(),
        units: &[],
        withheld: &BTreeMap::new(),
        unissued: &BTreeMap::new(),
        debts: &Debts::default(),
        moving,
        lapsed: &BTreeSet::new(),
        kept: &BTreeSet::new(),
        replacing: &BTreeSet::new(),
        stalled: &BTreeSet::new(),
        orphaned: &BTreeSet::new(),
        due: &BTreeSet::new(),
        fenced: &BTreeSet::new(),
        taking: &BTreeSet::new(),
    };
    let zone = Zone::new(view, &ordered, view.census.as_ref().unwrap(), &context);
    let (mut hosts, mut disks) = (BTreeMap::new(), BTreeSet::new());
    let pick =
        |(record, receipt): &Due| zone.disk((record, receipt), read, (&mut hosts, &mut disks));
    due.iter().map(pick).collect()
}

fn picks_under(scene: &Scene, moving: &Moves, read: &DiskRecords, phase: Phase) -> Picks {
    let observation = scene.observation();
    let single = (scene.shards.iter()).filter(|held| held.record.reach != Reach::Shared);
    let due: Vec<Due> = single
        .map(|held| (held.record, receipt_of(&held.record, phase)))
        .collect();
    picks_of(observation.zone.as_ref().unwrap(), moving, read, &due)
}

fn picks(scene: &Scene, read: &DiskRecords, phase: Phase) -> Picks {
    picks_under(scene, &Moves::NONE, read, phase)
}

#[test]
fn two_shards_take_a_disk_each_and_the_second_finds_none_where_one_is_listed() {
    let (first, second) = (disk(12, "vol-0a", NEEDED), disk(13, "vol-0b", NEEDED));
    for phase in OPEN_AND_ISSUED {
        let two = scene(2, &[first, second]);
        assert_eq!(
            picks(&two, &unrecorded(&two), phase),
            [Ok(first), Ok(second)]
        );
        let one = scene(2, &[first]);
        assert_eq!(
            picks(&one, &unrecorded(&one), phase),
            [Ok(first), unfit(None)]
        );
    }
}

#[test]
fn the_disk_that_names_the_shard_is_picked_ahead_of_a_free_one_with_a_lower_name() {
    let (free, own) = (disk(12, "vol-0a", NEEDED), disk(13, "vol-0b", NEEDED));
    let mut scene = scene(1, &[free, own]);
    let mut read = unrecorded(&scene);
    read.insert(own.volume, Ok(Some(created("vol-0b", 1))));
    for verdict in [HostEvidence::Live, HostEvidence::Lost] {
        scene.verdicts.insert(13, verdict);
        for phase in OPEN_AND_ISSUED {
            assert_eq!(
                picks(&scene, &read, phase),
                [Ok(own)],
                "{verdict:?} {phase:?}"
            );
        }
    }
}

#[test]
fn an_unread_record_stops_the_pick_at_issued_and_is_the_answer_at_open_where_no_other_disk_fits() {
    let (free, unread) = (disk(12, "vol-0a", NEEDED), disk(13, "vol-0b", NEEDED));
    let stopped = Err(NoDisk::Unread(unread.volume));
    let failed = Source::Store(StoreError::Unavailable);
    for answer in [Some(Err(failed)), None] {
        let both = scene(1, &[free, unread]);
        let mut read = unrecorded(&both);
        read.remove(&unread.volume);
        read.extend(answer.clone().map(|answer| (unread.volume, answer)));
        assert_eq!(picks(&both, &read, Phase::Issued), [stopped], "{answer:?}");
        assert_eq!(picks(&both, &read, Phase::Open), [Ok(free)], "{answer:?}");
        let small = scene(1, &[disk(12, "vol-0a", NEEDED - 1), unread]);
        for phase in OPEN_AND_ISSUED {
            assert_eq!(
                picks(&small, &read, phase),
                [stopped],
                "{answer:?} {phase:?}"
            );
        }
        read.insert(free.volume, Ok(Some(created("vol-0a", 1))));
        assert_eq!(picks(&both, &read, Phase::Issued), [Ok(free)], "{answer:?}");
    }
}

#[test]
fn a_disk_with_any_other_record_is_left() {
    let (taken, free) = (disk(12, "vol-0a", NEEDED), disk(13, "vol-0b", NEEDED));
    let own = || created("vol-0a", 1);
    let in_state = |state| VolumeRecord { state, ..own() };
    let mut attached = own();
    attached.push(EventKind::Attach, host(12), ERA).unwrap();
    let wider = Layout {
        units: 65,
        ..layout()
    };
    let rows = [
        (
            "another layout",
            VolumeRecord {
                layout: wider,
                ..own()
            },
        ),
        ("an attach event", attached),
        ("fresh", in_state(VolumeState::Fresh)),
        ("active", in_state(VolumeState::Active)),
        ("retired", in_state(VolumeState::Retired)),
        ("deleted", in_state(VolumeState::Deleted)),
        ("another shard", created("vol-0a", 2)),
        (
            "no shard",
            VolumeRecord {
                shard: None,
                ..own()
            },
        ),
    ];
    for (what, held) in rows {
        for phase in OPEN_AND_ISSUED {
            let both = scene(1, &[taken, free]);
            let mut read = unrecorded(&both);
            read.insert(taken.volume, Ok(Some(held.clone())));
            assert_eq!(picks(&both, &read, phase), [Ok(free)], "{what} {phase:?}");
            let alone = scene(1, &[taken]);
            assert_eq!(
                picks(&alone, &read, phase),
                [unfit(None)],
                "{what} {phase:?}"
            );
        }
    }
}

#[test]
fn a_disk_one_unit_too_small_is_passed_over_and_its_size_is_in_the_answer() {
    let (small, fits) = (disk(12, "vol-0a", NEEDED - 1), disk(13, "vol-0b", NEEDED));
    for phase in OPEN_AND_ISSUED {
        let both = scene(1, &[small, fits]);
        assert_eq!(picks(&both, &unrecorded(&both), phase), [Ok(fits)]);
        let alone = scene(1, &[small]);
        assert_eq!(picks(&alone, &unrecorded(&alone), phase), [unfit(Some(65))]);
        let mut ended = scene(1, &[small, disk(13, "vol-0b", 900)]);
        ended.verdicts.insert(13, HostEvidence::Lost);
        assert_eq!(
            picks(&ended, &unrecorded(&ended), phase),
            [unfit(Some(900))]
        );
    }
}

#[test]
fn a_disk_of_the_other_reach_is_passed_over_read_or_unread() {
    let attached = DiskEntry {
        reach: Reach::Attached,
        ..disk(12, "vol-0a", NEEDED)
    };
    let own = disk(13, "vol-0b", NEEDED);
    let alone = scene(1, &[attached]);
    let both = scene(1, &[attached, own]);
    let mut read = unrecorded(&both);
    for phase in OPEN_AND_ISSUED {
        assert_eq!(picks(&alone, &read, phase), [unfit(None)]);
        assert_eq!(picks(&both, &read, phase), [Ok(own)]);
    }
    read.remove(&attached.volume);
    assert_eq!(picks(&both, &read, Phase::Issued), [Ok(own)]);
}

#[test]
fn the_owner_s_host_comes_last_and_has_no_exemption_from_the_roles_cap() {
    let (owners, other) = (disk(OWNER, "vol-0a", NEEDED), disk(13, "vol-0b", NEEDED));
    let both = scene(1, &[owners, other]);
    assert_eq!(picks(&both, &unrecorded(&both), Phase::Open), [Ok(other)]);
    let mut alone = scene(1, &[owners]);
    let read = unrecorded(&alone);
    alone.listing.host_roles_max = 2;
    assert_eq!(picks(&alone, &read, Phase::Open), [Ok(owners)]);
    alone.listing.host_roles_max = 1;
    assert_eq!(picks(&alone, &read, Phase::Open), [unfit(Some(NEEDED))]);
}

type Change = fn(&mut Scene);

fn verdict_of_12(scene: &mut Scene, verdict: HostEvidence) {
    scene.verdicts.insert(12, verdict);
}

fn state_of_12(scene: &mut Scene, state: DirectoryState) {
    let mut hosts = scene.listing.hosts.iter_mut();
    hosts.find(|entry| entry.host == host(12)).unwrap().state = state;
}

#[test]
fn a_free_disk_on_a_host_that_cannot_take_the_role_is_passed_over() {
    let (first, second) = (disk(12, "vol-0a", NEEDED), disk(13, "vol-0b", NEEDED));
    let refused: [(&str, Change); 8] = [
        ("lost", |scene| verdict_of_12(scene, HostEvidence::Lost)),
        ("unknown", |scene| {
            verdict_of_12(scene, HostEvidence::Unknown)
        }),
        ("conflict", |scene| {
            verdict_of_12(scene, HostEvidence::Conflict)
        }),
        ("draining", |scene| {
            state_of_12(scene, DirectoryState::Draining)
        }),
        ("retired", |scene| {
            state_of_12(scene, DirectoryState::Retired)
        }),
        ("an earlier era", |scene| {
            scene.reports.get_mut(&12).unwrap().host.build.era = MIN_ERA - 1;
        }),
        ("no recovery slot", |scene| {
            let full = report_of(host(12), Gauge::known(0, 64), Gauge::known(2, 2));
            scene.reports.insert(12, full);
        }),
        ("no report", |scene| drop(scene.reports.remove(&12))),
    ];
    for (what, change) in refused {
        let mut scene = scene(1, &[first, second]);
        let read = unrecorded(&scene);
        assert_eq!(picks(&scene, &read, Phase::Open), [Ok(first)], "{what}");
        change(&mut scene);
        assert_eq!(picks(&scene, &read, Phase::Open), [Ok(second)], "{what}");
        scene.listing.disks = vec![first];
        let alone = picks(&scene, &read, Phase::Open);
        assert_eq!(alone, [unfit(Some(NEEDED))], "{what}");
    }
    let scene = scene(1, &[first, second]);
    let read = unrecorded(&scene);
    let moving = Moves::Known(BTreeSet::from([host(12)]));
    assert_eq!(
        picks_under(&scene, &moving, &read, Phase::Open),
        [Ok(second)]
    );
    let mut observation = scene.observation();
    let view = observation.zone.as_mut().unwrap();
    let record = scene.shards[0].record;
    let due = (record, receipt_of(&record, Phase::Open));
    let mut stating = |stated| {
        let mut hosts = view.hosts.iter_mut();
        let twelve = hosts.find(|seen| seen.entry.host == host(12)).unwrap();
        twelve.stated = Some(super::directory::instance(stated));
        picks_of(view, &Moves::NONE, &read, std::slice::from_ref(&due))
    };
    assert_eq!(stating(12), [Ok(first)]);
    let other = "its report states another instance";
    assert_eq!(stating(99), [Ok(second)], "{other}");
}

#[test]
fn the_roles_cap_counts_a_host_s_roles_and_the_picks_of_the_same_plan() {
    let (first, second) = (disk(12, "vol-0a", NEEDED), disk(12, "vol-0b", NEEDED));
    let mut scene = scene(2, &[first, second]);
    let read = unrecorded(&scene);
    scene.listing.host_roles_max = 2;
    assert_eq!(picks(&scene, &read, Phase::Open), [Ok(first), Ok(second)]);
    scene.listing.host_roles_max = 1;
    let capped = [Ok(first), unfit(Some(NEEDED))];
    assert_eq!(picks(&scene, &read, Phase::Open), capped);
    let active = crate::failover::fresh::tests::volume_record();
    scene.shards.push(records(3, 12, None, active));
    scene.listing.shards.push(super::directory::shard_entry(3));
    let full = [unfit(Some(NEEDED)), unfit(Some(NEEDED))];
    assert_eq!(picks(&scene, &read, Phase::Open), full);
}

#[test]
fn a_full_attachment_gauge_and_the_lost_disk_s_hold_leave_the_host_its_free_disk() {
    let owners = disk(OWNER, "vol-0a", NEEDED);
    let mut scene = scene(1, &[owners]);
    let mut report = report_of(host(OWNER), Gauge::known(64, 64), Gauge::known(0, 2));
    let held = owner_entry(1, |entry| entry.phase = Some(EntryPhase::Held)).1;
    report.entries.push(held);
    scene.reports.insert(OWNER, report);
    assert_eq!(
        picks(&scene, &unrecorded(&scene), Phase::Open),
        [Ok(owners)]
    );
}

pub(super) fn list(cell: &mut Cell, disks: &[DiskEntry]) {
    let listing = cell.fixture.listing.as_mut().unwrap();
    listing.version += 1;
    listing.disks = disks.to_vec();
}

#[test]
fn the_loop_reads_the_record_of_each_listed_disk_past_a_failed_read() {
    let mut cell = Cell::new(6, 1);
    let volumes = ["vol-0a1", "vol-0a2", "vol-0a3", "vol-0a4"];
    list(&mut cell, &volumes.map(|volume| disk(4, volume, NEEDED)));
    let [garbled, unread, recorded, absent] = volumes.map(named);
    garble(cell.store(), Key::Volume(garbled));
    cell.faults.borrow_mut().unread = Some(Key::Volume(unread));
    let made = reconciler(cell.store()).provision(id(1), recorded, layout(), Reach::Shared);
    let made = made.unwrap().into_value();
    let directory = cell.fixture.directory();
    let read = (cell.zone).disk_records(&directory, &mut cell.fixture.world);
    let undecoded = |read| matches!(read, &Err(Source::Store(StoreError::Codec(_))));
    assert!(undecoded(&read[&garbled]), "{:?}", read[&garbled]);
    let failed = Err(Source::Store(StoreError::Unavailable));
    assert_eq!(read[&unread], failed);
    assert_eq!(read[&recorded], Ok(Some(made)));
    assert_eq!(read[&absent], Ok(None));
    assert_eq!(read.len(), 4);
}

#[test]
fn the_create_takes_the_disk_picked_for_an_attached_shard_and_the_next_pick_gives_it_again() {
    let attached = |number, volume| DiskEntry {
        reach: Reach::Attached,
        ..disk(number, volume, NEEDED)
    };
    let (lower, free) = (attached(5, "vol-0a1"), attached(4, "vol-0b1"));
    let neighbors = disk(6, "vol-0f1", NEEDED);
    let ticks = 3;
    let mut cell = attached_pair(ticks);
    cell.lose(owner_of(1, 6).get());
    for listed in [lower, free] {
        cell.fixture.world.volume(listed.volume, in_use());
        (cell.fixture.world).attach(listed.volume, instance(listed.host.get()));
    }
    list(&mut cell, &[free, neighbors]);
    let made = reconciler(cell.store()).provision(id(2), neighbors.volume, layout(), Reach::Shared);
    made.unwrap();
    let mut survey = cell.tick().0;
    for _ in 1..ticks {
        survey = cell.tick().0;
    }
    let evidence = cell.zone.evidence(&survey, id(1)).unwrap();
    let record = cell.shard(1);
    let gate = StandbyGate::qualified();
    let claimed = cell.zone.reconciler.claim(&gate, id(1), &evidence);
    let receipt = claimed.unwrap().unwrap().into_value();
    let picked = |cell: &mut Cell, survey: &Survey, due: Due| {
        let view = survey.observation().zone.as_ref().unwrap();
        let read = (cell.zone).disk_records(&view.directory, &mut cell.fixture.world);
        picks_of(view, &Moves::NONE, &read, &[due])
    };
    let first = picked(&mut cell, &survey, (record, receipt.clone()));
    assert_eq!(first, [Ok(free)]);
    let (request, attempt) = (receipt.request, receipt.attempt);
    let mut takes = Listed(free.volume);
    let steps = &mut cell.zone.reconciler;
    let made = steps.create_attempt(&gate, (request, attempt), 0, &mut takes);
    let expected = created("vol-0b1", 1);
    assert_eq!(made.0.unwrap().into_value(), expected);
    list(&mut cell, &[lower, free, neighbors]);
    let survey = cell.survey();
    let judged = judgement(&survey);
    assert_eq!((judged.others, judged.complete), (0, true));
    let issued = Receipt {
        phase: Phase::Issued,
        ..receipt
    };
    let again = picked(&mut cell, &survey, (record, issued));
    assert_eq!(again, [Ok(free)]);
    let neighbor = cell.shard(2);
    let due = (neighbor, receipt_of(&neighbor, Phase::Issued));
    assert_eq!(picked(&mut cell, &survey, due), [Ok(lower)]);
    cell.clean();
}
