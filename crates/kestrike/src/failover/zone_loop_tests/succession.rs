use crate::failover::loss::tests::{Plant, with_plant};
use crate::failover::loss::{Decision, Phase, Receipt};
use crate::failover::reconcile::{Leftovers, ReconcileError, Reconciler, StandbyGate};
use crate::failover::records::{
    Ancestry, CoveragePage, ERA, EventKind, Execution, Label, LabelState, Reach, ShardRecord,
    TenureBinding, VolumeId, VolumeRecord, VolumeState,
};
use crate::failover::report::{Ended, Metadata, Phase as OwnerPhase, VolumeEntry};
use crate::failover::sim::{host, layout};
use crate::failover::zone_loop::actuate::{Outcome, Reason, Verdict};
use crate::failover::zone_loop::config::{ZoneBounds, ZoneConfig};
use crate::failover::zone_loop::directory::DiskEntry;
use crate::failover::zone_loop::disks::NoDisk;
use crate::failover::zone_loop::evidence::{
    HostEvidence, Instance, InstanceState, ListedVolumeState, StatusCheck, VolumeStatus,
};
use crate::failover::zone_loop::observe::ZoneView;
use crate::failover::zone_loop::plan::{Moves, Step, Survey};
use crate::failover::zone_loop::replace::Replaced;
use crate::failover::zone_loop::status::{Blocker, ShardState};
use crate::failover::zone_loop::succession::{Crossing, Drive, crossing, drive};
use crate::host::duties::tests::rewrite;
use crate::net::ownership::ShardGeneration;
use crate::storage::store::sim::{Arm, AsProvisioner, MemLog, Shared};
use crate::storage::store::{Client, Key};

use super::actuate::{Cell, Site, stored};
use super::config::config_of;
use super::directory::instance;
use super::disks::{NEEDED, list, named};
use super::observe::{
    S, condition, entry, error, id, in_use, owner_of, reconciler, unknown_word, unvalued, volume,
};
use super::replace::receipt;
use super::world::Event;

const HOSTS: u64 = 6;
const FIRST: u64 = 3;
const SINGLE: [Reach; 2] = [Reach::Instance, Reach::Attached];

fn cell_of(reaches: &[Reach]) -> Cell {
    cell_with(reaches, 1)
}

fn cell_with(reaches: &[Reach], replacements: u32) -> Cell {
    cell_over(reaches, |mut config| {
        config.replacements_inflight_max = replacements;
        config.validate().unwrap()
    })
}

fn cell_over(reaches: &[Reach], bounds: impl Fn(ZoneConfig) -> ZoneBounds) -> Cell {
    let mut config = config_of(8);
    config.loss_ticks = 3;
    let shards = u32::try_from(reaches.len()).unwrap();
    let mut cell = Cell::with(HOSTS, shards, true, bounds(config));
    for (number, &reach) in (1..).zip(reaches) {
        if reach == Reach::Shared {
            continue;
        }
        let bound = instance(owner_of(number, HOSTS).get());
        rewrite::<ShardRecord>(cell.store(), Key::Shard(id(number)), |record| ShardRecord {
            reach,
            label: Some(Label {
                state: LabelState::Committed,
                id: crate::storage::FormatId([0x5a; 16]),
            }),
            binding: Some(TenureBinding {
                instance: bound,
                execution: Execution::new(*b"incarn-7"),
            }),
            ..record
        });
        rewrite::<VolumeRecord>(cell.store(), Key::Volume(volume(number)), |held| {
            VolumeRecord {
                shard: Some(id(number)),
                ..held
            }
        });
        if reach == Reach::Instance {
            let volumes = &mut cell.fixture.world.volumes;
            volumes.retain(|row| row.volume != volume(number));
        }
    }
    cell
}

fn disk(number: u64, name: &str, units: u64, reach: Reach) -> DiskEntry {
    DiskEntry {
        host: host(number),
        volume: named(name),
        reach,
        units,
    }
}

fn own_disk(number: u32, reach: Reach) -> DiskEntry {
    disk(
        owner_of(number, HOSTS).get(),
        volume(number).as_str(),
        NEEDED,
        reach,
    )
}

fn offer(cell: &mut Cell, disks: &[DiskEntry]) {
    for disk in disks.iter().filter(|disk| disk.reach == Reach::Attached) {
        let world = &mut cell.fixture.world;
        if world.volumes.iter().all(|row| row.volume != disk.volume) {
            world.volume(disk.volume, in_use());
            world.attach(disk.volume, instance(disk.host.get()));
        }
    }
    let mut listed = disks.to_vec();
    listed.sort_by_key(|disk| disk.volume);
    list(cell, &listed);
}

fn end_owner(cell: &mut Cell, number: u32) {
    cell.lose(owner_of(number, HOSTS).get());
    if cell.shard(number).reach == Reach::Attached {
        cell.fixture.world.volume(volume(number), error());
    }
}

fn record_of(cell: &Cell, volume: VolumeId) -> Option<VolumeRecord> {
    let held = cell
        .store()
        .0
        .borrow()
        .current(&Key::Volume(volume))
        .is_some();
    held.then(|| stored(cell.store(), Key::Volume(volume)))
}

fn row(survey: &Survey, number: u32) -> (ShardState, Option<Blocker>) {
    let mut rows = survey.status().shards.iter();
    let row = rows.find(|row| row.shard == id(number)).unwrap();
    (row.state, row.blocker)
}

fn replacing(phase: Phase) -> (ShardState, Option<Blocker>) {
    (ShardState::Replacing { phase }, None)
}

fn steps_of(outcomes: &[Outcome], number: u32) -> Vec<(Verdict, Option<Replaced>)> {
    let own = outcomes.iter().filter(
        |outcome| matches!(outcome.step, Step::Replace { shard, .. } if shard == id(number)),
    );
    own.map(|outcome| (outcome.verdict, outcome.replaced))
        .collect()
}

fn ticks(cell: &mut Cell, count: usize) -> Vec<(Survey, Vec<Outcome>)> {
    (0..count).map(|_| cell.tick()).collect()
}

fn single_commits(cell: &Cell, number: u32) -> Vec<usize> {
    let active = cell.shard(number).active;
    let store = cell.store().0.borrow();
    let keys = [
        Key::Shard(id(number)),
        Key::Replacement(id(number)),
        Key::Volume(active),
    ];
    keys.iter().map(|key| store.commit_count(key)).collect()
}

fn requests(cell: &Cell, volumes: [VolumeId; 2]) -> Vec<Event> {
    let events = cell.fixture.world.events();
    let sent = |event: &&Event| match event {
        Event::Attach(volume, _) | Event::Detach(volume, _) => volumes.contains(volume),
        _ => false,
    };
    events.iter().filter(sent).copied().collect()
}

fn moved_to(cell: &Cell, number: u32, to: &DiskEntry, generation: u64) {
    let record = cell.shard(number);
    assert_eq!(
        (record.generation.get(), record.active, record.owner),
        (generation, to.volume, to.host)
    );
    assert_eq!((record.attempts, record.label), (0, None));
    assert_eq!((record.checkpoint, record.standby), (None, None));
    let made = record_of(cell, to.volume).unwrap();
    assert_eq!((made.shard, made.layout), (Some(id(number)), layout()));
    let events: Vec<_> = (made.events.iter())
        .map(|event| (event.kind, event.host, event.instance))
        .collect();
    let bound = instance(to.host.get());
    assert_eq!(events, [(EventKind::Attach, to.host, Some(bound))]);
}

fn retired(cell: &Cell, volume: VolumeId) -> bool {
    record_of(cell, volume).is_some_and(|held| held.state == VolumeState::Retired)
}

#[test]
fn an_ended_instance_moves_its_shard_once_and_the_marked_receipt_takes_no_unit_behind_it() {
    for reach in SINGLE {
        let mut cell = cell_of(&[reach, Reach::Shared]);
        let (own, free) = (own_disk(1, reach), disk(4, "vol-0b1", NEEDED, reach));
        offer(&mut cell, &[own, free]);
        ticks(&mut cell, 4);
        assert_eq!(receipt(&cell, 1), None, "{reach:?}: no loss, no receipt");
        assert_eq!(cell.shard(1).generation.get(), FIRST, "premise");
        end_owner(&mut cell, 1);
        let run = ticks(&mut cell, 12);
        let effects_of: Vec<Replaced> = (run.iter())
            .flat_map(|(_, outcomes)| steps_of(outcomes, 1))
            .filter_map(|(_, replaced)| replaced)
            .collect();
        assert!(
            matches!(
                effects_of[..],
                [
                    Replaced::Decided(Decision::Provision(_)),
                    Replaced::Created(Ok(())),
                    Replaced::Recorded,
                    Replaced::Flipped,
                ]
            ),
            "{reach:?}: {effects_of:?}"
        );
        moved_to(&cell, 1, &free, FIRST + 1);
        assert!(retired(&cell, own.volume), "{reach:?}");
        let sent = requests(&cell, [own.volume, free.volume]);
        assert_eq!(sent, [], "{reach:?}: no attach and no detach request");
        let gate = StandbyGate::qualified();
        let bound = [instance(owner_of(1, HOSTS).get())];
        let owed = reconciler(cell.store()).leftover(&gate, own.volume, &bound);
        let none = matches!(owed, Ok(Leftovers::Witnessed(ref witnesses)) if witnesses.is_empty());
        assert!(none, "{reach:?}");
        let kept = receipt(&cell, 1).unwrap();
        assert_eq!(kept.phase, Phase::Created(free.volume), "{reach:?}");

        cell.fixture.world.volume(volume(2), error());
        cell.run_until(12, |cell| cell.fixture.world.provider.calls > 0);
        assert_eq!(receipt(&cell, 1).unwrap(), kept, "{reach:?}");
        assert_eq!(cell.shard(1).generation.get(), FIRST + 1, "{reach:?}");
        cell.clean();
    }
}

fn created_first(cell: &mut Cell, number: u32, reach: Reach) {
    let store = Shared::new();
    let held = cell.shard(number);
    let record = ShardRecord {
        generation: ShardGeneration::new(1).unwrap(),
        attempts: 0,
        spare: None,
        standby: None,
        checkpoint: None,
        cut: 0,
        ancestry: Ancestry::default(),
        label: None,
        binding: None,
        reach,
        ..held
    };
    let named = Some(instance(record.owner.get()));
    let client = Client::open(AsProvisioner(store.clone()), MemLog::default()).unwrap();
    let made = Reconciler::new(client).create_first(record, layout(), ERA, named);
    let made = *made.unwrap().value();
    let first: VolumeRecord = stored(&store, Key::Volume(record.active));
    rewrite::<ShardRecord>(cell.store(), Key::Shard(id(number)), |_| made);
    rewrite::<VolumeRecord>(cell.store(), Key::Volume(record.active), |_| first);
    for page in 0..record.pages.get() {
        let key = Key::Page(id(number), page);
        if cell.store().0.borrow().current(&key).is_some() {
            rewrite::<CoveragePage>(cell.store(), key, |_| CoveragePage::default());
        }
    }
}

#[test]
fn an_instance_that_ends_ahead_of_its_shard_s_first_start_moves_the_shard_once() {
    for reach in SINGLE {
        let mut cell = cell_of(&[reach, Reach::Shared]);
        let (own, free) = (own_disk(1, reach), disk(4, "vol-0b1", NEEDED, reach));
        created_first(&mut cell, 1, reach);
        offer(&mut cell, &[own, free]);
        ticks(&mut cell, 4);
        assert_eq!(receipt(&cell, 1), None, "{reach:?}: a running instance");
        assert_eq!(cell.shard(1).attempts, 0, "premise: no start");
        end_owner(&mut cell, 1);
        let run = ticks(&mut cell, 60);
        let effects: Vec<Replaced> = (run.iter())
            .flat_map(|(_, outcomes)| steps_of(outcomes, 1))
            .filter_map(|(_, replaced)| replaced)
            .collect();
        let flips = effects.iter().filter(|made| **made == Replaced::Flipped);
        assert_eq!(flips.count(), 1, "{reach:?}: {effects:?}");
        moved_to(&cell, 1, &free, 2);
        assert!(retired(&cell, own.volume), "{reach:?}");
        cell.clean();
    }
}

fn state(cell: &mut Cell, number: u64, state: InstanceState) {
    let mut rows = cell.fixture.world.instances.iter_mut();
    let row = rows.find(|row| row.instance == instance(number)).unwrap();
    row.state = state;
}

#[test]
fn a_cut_off_host_and_a_stopped_one_move_nothing_until_the_instance_ends() {
    for reach in SINGLE {
        let mut cell = cell_of(&[reach, Reach::Shared]);
        let (own, free) = (own_disk(1, reach), disk(4, "vol-0b1", NEEDED, reach));
        offer(&mut cell, &[own, free]);
        ticks(&mut cell, 4);
        let owner = owner_of(1, HOSTS).get();
        let before = single_commits(&cell, 1);
        cell.silent.push(owner);
        let shut = [
            InstanceState::Running,
            InstanceState::Stopping,
            InstanceState::Stopped,
        ];
        for listed in shut {
            state(&mut cell, owner, listed);
            for (at, (survey, outcomes)) in ticks(&mut cell, 60).iter().enumerate() {
                let read = row(survey, 1).0;
                let replaces = matches!(read, ShardState::Replacing { .. });
                assert!(!replaces, "{reach:?} {listed:?} tick {at}: {read:?}");
                assert_eq!(steps_of(outcomes, 1), [], "{reach:?} {listed:?} tick {at}");
            }
            assert_eq!(single_commits(&cell, 1), before, "{reach:?} {listed:?}");
        }
        let part = super::slot_host::part_tick(&mut cell).part;
        let rows: Vec<_> = part.rows.iter().map(|row| row.shard).collect();
        assert!(rows.contains(&id(1)), "{reach:?}: {rows:?}");
        cell.now_us += 10 * S;
        end_owner(&mut cell, 1);
        ticks(&mut cell, 12);
        moved_to(&cell, 1, &free, FIRST + 1);
        cell.clean();
    }
}

#[test]
fn a_mark_drives_a_later_loop_once_the_ended_row_has_left_the_listing() {
    for reach in SINGLE {
        let mut cell = cell_of(&[reach]);
        let own = own_disk(1, reach);
        offer(&mut cell, &[own]);
        ticks(&mut cell, 4);
        end_owner(&mut cell, 1);
        cell.run_until(6, |cell| receipt(cell, 1).is_some());
        assert_eq!(receipt(&cell, 1).unwrap().phase, Phase::Open, "{reach:?}");
        let gone = instance(owner_of(1, HOSTS).get());
        let instances = &mut cell.fixture.world.instances;
        instances.retain(|row| row.instance != gone);
        cell.restart();
        let written = single_commits(&cell, 1);
        for (survey, outcomes) in ticks(&mut cell, 40).iter().skip(6) {
            let none = NoDisk::Unfit {
                needed: NEEDED,
                largest: None,
            };
            let read = (replacing(Phase::Open).0, Some(Blocker::NoEligibleHost));
            assert_eq!(row(survey, 1), read, "{reach:?}");
            let waits = [(Verdict::Wait(Reason::NoDisk(none)), None)];
            assert_eq!(steps_of(outcomes, 1), waits, "{reach:?}");
        }
        assert_eq!(single_commits(&cell, 1), written, "{reach:?}");
        let free = disk(4, "vol-0b1", NEEDED, reach);
        offer(&mut cell, &[own, free]);
        ticks(&mut cell, 6);
        moved_to(&cell, 1, &free, FIRST + 1);
        assert!(retired(&cell, own.volume), "{reach:?}");
        cell.clean();
    }
}

#[test]
fn a_shard_that_no_disk_fits_reads_blocked_and_leaves_the_unit_to_the_shard_behind_it() {
    let reach = Reach::Instance;
    let mut cell = cell_of(&[reach, reach, Reach::Shared]);
    let free = disk(5, "vol-0b1", NEEDED, reach);
    offer(&mut cell, &[own_disk(1, reach), own_disk(2, reach), free]);
    ticks(&mut cell, 4);
    end_owner(&mut cell, 1);
    end_owner(&mut cell, 2);
    cell.fixture.world.volume(volume(3), error());
    let run = ticks(&mut cell, 14);
    moved_to(&cell, 1, &free, FIRST + 1);
    let blocked = (replacing(Phase::Open).0, Some(Blocker::NoEligibleHost));
    assert_eq!(row(&run.last().unwrap().0, 2), blocked);
    assert_eq!(receipt(&cell, 2).unwrap().phase, Phase::Open);
    assert!(cell.fixture.world.provider.calls > 0, "shard 3's create");
    cell.clean();
}

#[test]
fn a_disk_one_unit_too_small_takes_no_write_and_no_unit_at_open_and_at_issued() {
    let reach = Reach::Instance;
    for phase in [Phase::Open, Phase::Issued] {
        let mut cell = cell_of(&[reach, Reach::Shared]);
        let small = disk(5, "vol-0b1", NEEDED - 1, reach);
        offer(&mut cell, &[own_disk(1, reach), small]);
        ticks(&mut cell, 4);
        end_owner(&mut cell, 1);
        cell.run_until(6, |cell| receipt(cell, 1).is_some());
        rewrite::<Receipt>(cell.store(), Key::Replacement(id(1)), |receipt| Receipt {
            phase,
            ..receipt
        });
        let written = single_commits(&cell, 1);
        cell.fixture.world.volume(volume(2), error());
        for (survey, outcomes) in ticks(&mut cell, 8) {
            let blocked = (replacing(phase).0, Some(Blocker::NoEligibleHost));
            assert_eq!(row(&survey, 1), blocked, "{phase:?}");
            let none = NoDisk::Unfit {
                needed: NEEDED,
                largest: Some(NEEDED - 1),
            };
            let waits = [(Verdict::Wait(Reason::NoDisk(none)), None)];
            assert_eq!(steps_of(&outcomes, 1), waits, "{phase:?}");
        }
        assert_eq!(single_commits(&cell, 1), written, "{phase:?}");
        assert_eq!(record_of(&cell, small.volume), None, "{phase:?}");
        assert!(
            cell.fixture.world.provider.calls > 0,
            "{phase:?}: shard 2's create"
        );
        cell.clean();
    }
}

fn created(reach: Reach) -> (Cell, [DiskEntry; 3]) {
    let mut cell = cell_of(&[reach, Reach::Shared]);
    let disks = [
        own_disk(1, reach),
        disk(4, "vol-0b1", NEEDED, reach),
        disk(5, "vol-0b2", NEEDED, reach),
    ];
    offer(&mut cell, &disks);
    ticks(&mut cell, 4);
    end_owner(&mut cell, 1);
    let recorded = disks[1].volume;
    cell.run_until(8, |cell| {
        record_of(cell, recorded).is_some_and(|held| !held.events.is_empty())
    });
    (cell, disks)
}

type Fault = fn(&mut Cell, bool);

#[test]
fn one_failed_listing_or_a_silent_host_ahead_of_the_shard_write_retires_nothing() {
    for reach in SINGLE {
        let faults: [(&str, Fault); 2] = [
            ("a failed listing", |cell, on| {
                cell.fixture.world.faults.instances = on;
            }),
            ("a cut off host", |cell, on| {
                cell.silent.retain(|&number| number != 4);
                cell.silent.extend(on.then_some(4));
                cell.fixture.world.faults.reports.clear();
                if on {
                    cell.fixture.world.faults.reports.insert(host(4));
                    cell.now_us += 60 * S;
                }
            }),
        ];
        for (what, fault) in faults {
            let (mut cell, [own, first, _]) = created(reach);
            let written = single_commits(&cell, 1);
            let made = record_of(&cell, first.volume);
            fault(&mut cell, true);
            let count = if what == "a failed listing" { 1 } else { 20 };
            let waited = ticks(&mut cell, count);
            let (survey, outcomes) = waited.last().unwrap();
            let wait = (
                replacing(Phase::Created(first.volume)).0,
                Some(Blocker::LossUnconfirmed),
            );
            assert_eq!(row(survey, 1), wait, "{reach:?} {what}");
            let waits = [(Verdict::Wait(Reason::Unconfirmed), None)];
            let planned = if what == "a failed listing" {
                &waits[..0]
            } else {
                &waits
            };
            assert_eq!(steps_of(outcomes, 1), planned, "{reach:?} {what}");
            assert_eq!(single_commits(&cell, 1), written, "{reach:?} {what}");
            assert_eq!(record_of(&cell, first.volume), made, "{reach:?} {what}");
            let (debts, max_us) = (&cell.zone.survey.debts, u64::MAX);
            let owed = debts.by_host(cell.now_us, max_us);
            assert!(
                owed.is_empty(),
                "{reach:?} {what}: a listed disk owes no attach"
            );
            fault(&mut cell, false);
            ticks(&mut cell, 3);
            moved_to(&cell, 1, &first, FIRST + 1);
            assert!(retired(&cell, own.volume), "{reach:?} {what}");
            cell.clean();
        }
    }
}

const REPLACED: &str = "i-0fedcba9876543210";

fn rebind(cell: &mut Cell, number: u64) {
    let next = crate::failover::attachments::InstanceId::new(REPLACED).unwrap();
    let listing = cell.fixture.listing.as_mut().unwrap();
    listing.version += 1;
    let mut hosts = listing.hosts.iter_mut();
    hosts
        .find(|entry| entry.host == host(number))
        .unwrap()
        .instance = next;
    let rows = &mut cell.fixture.world.instances;
    rows.retain(|row| row.instance != instance(number));
    rows.push(Instance {
        instance: next,
        state: InstanceState::Running,
        system_check: StatusCheck::Ok,
        instance_check: StatusCheck::Ok,
    });
    cell.fixture.reboot(number);
    cell.restart();
}

fn end_replaced(cell: &mut Cell, number: u64) {
    cell.fixture.world.instances.push(Instance {
        instance: instance(number),
        state: InstanceState::Terminated,
        system_check: StatusCheck::NotApplicable,
        instance_check: StatusCheck::NotApplicable,
    });
}

fn given_up(cell: &mut Cell, [own, first, second]: [DiskEntry; 3], what: &str) {
    ticks(cell, 20);
    assert!(retired(cell, first.volume), "{what}");
    moved_to(cell, 1, &second, FIRST + 1);
    assert_eq!(receipt(cell, 1).unwrap().attempt, 2, "{what}");
    assert!(retired(cell, own.volume), "{what}");
    cell.clean();
}

#[test]
fn a_created_disk_is_given_up_when_its_host_is_lost_or_its_entry_leaves_the_list() {
    for reach in SINGLE {
        let (mut cell, disks) = created(reach);
        cell.lose(4);
        given_up(&mut cell, disks, "a lost host");

        let (mut cell, disks) = created(reach);
        offer(&mut cell, &[disks[0], disks[2]]);
        given_up(&mut cell, disks, "an unlisted disk");

        let (mut cell, disks) = created(reach);
        let elsewhere = DiskEntry {
            host: host(6),
            ..disks[1]
        };
        offer(&mut cell, &[disks[0], elsewhere, disks[2]]);
        given_up(&mut cell, disks, "a disk listed under another host");
    }
}

#[test]
fn a_host_live_at_another_instance_waits_and_its_ended_row_gives_up_an_instance_s_disk_alone() {
    for reach in SINGLE {
        let (mut cell, disks) = created(reach);
        rebind(&mut cell, 4);
        let first = disks[1].volume;
        let wait = (
            replacing(Phase::Created(first)).0,
            Some(Blocker::OwnerNotReady),
        );
        let made = record_of(&cell, first);
        let bound = usize::try_from(cell.bounds.fence_us() / (10 * S)).unwrap();
        let waited = ticks(&mut cell, bound + 4);
        let (survey, outcomes) = waited.last().unwrap();
        assert_eq!(row(survey, 1), wait, "{reach:?}");
        let waits = [(
            Verdict::Wait(Reason::NoDisk(NoDisk::Rebound(host(4)))),
            None,
        )];
        assert_eq!(steps_of(outcomes, 1), waits, "{reach:?}");
        assert_eq!(record_of(&cell, first), made, "{reach:?}");
        end_replaced(&mut cell, 4);
        if reach == Reach::Instance {
            given_up(&mut cell, disks, "an ended instance");
            continue;
        }
        let waited = ticks(&mut cell, 12);
        assert_eq!(row(&waited.last().unwrap().0, 1), wait, "{reach:?}");
        assert_eq!(record_of(&cell, first), made, "{reach:?}");
        cell.clean();
    }
}

#[test]
fn the_recorded_disk_bound_again_keeps_its_generation_and_yields_the_unit() {
    for reach in SINGLE {
        let (mut cell, disks) = created(reach);
        rewrite::<ShardRecord>(cell.store(), Key::Shard(id(1)), |record| ShardRecord {
            attempts: record.attempts + 1,
            ..record
        });
        let owner = owner_of(1, HOSTS).get();
        state(&mut cell, owner, InstanceState::Running);
        cell.silent.retain(|&number| number != owner);
        if reach == Reach::Attached {
            cell.fixture.world.volume(volume(1), in_use());
        }
        let written = single_commits(&cell, 1);
        cell.fixture.world.volume(volume(2), error());
        for (survey, outcomes) in ticks(&mut cell, 10) {
            let read = row(&survey, 1).0;
            let replaces = matches!(read, ShardState::Replacing { .. });
            assert!(!replaces, "{reach:?}: {read:?}");
            assert_eq!(steps_of(&outcomes, 1), [], "{reach:?}");
        }
        assert_eq!(single_commits(&cell, 1), written, "{reach:?}");
        assert_eq!(cell.shard(1).active, disks[0].volume, "{reach:?}");
        assert!(cell.fixture.world.provider.calls > 0, "{reach:?}");

        cell.fixture.world.volume(volume(2), in_use());
        end_owner(&mut cell, 1);
        cell.run_until(80, |cell| cell.shard(1).generation.get() > FIRST);
        moved_to(&cell, 1, &disks[1], FIRST + 1);
        let last = receipt(&cell, 1).unwrap();
        let mark = last.judged.unwrap();
        assert_eq!((last.attempt, mark.attempts), (1, 2), "{reach:?}");
        cell.clean();
    }
}

fn others(survey: &Survey, number: u32) -> usize {
    let zone = survey.observation().zone.as_ref().unwrap();
    let mut shards = zone.shards.iter();
    let read = shards.find(|read| read.shard == id(number)).unwrap();
    let records = read.records.as_ref().unwrap().as_ref().unwrap();
    records.judgement.others
}

#[test]
fn a_new_attached_volume_that_lists_impaired_holds_a_lost_neighbor_and_not_its_own_shard() {
    let impaired = super::observe::condition(
        crate::failover::zone_loop::evidence::ListedVolumeState::InUse,
        crate::failover::zone_loop::evidence::VolumeStatus::Impaired,
    );
    let (mut cell, [own, first, _]) = created(Reach::Attached);
    cell.fixture.world.volume(first.volume, impaired);
    let survey = cell.tick().0;
    assert_eq!(others(&survey, 1), 0, "its own new volume");
    ticks(&mut cell, 2);
    moved_to(&cell, 1, &first, FIRST + 1);
    assert!(!receipt(&cell, 1).unwrap().held);
    assert!(retired(&cell, own.volume));

    let (mut cell, [own, first, _]) = created(Reach::Attached);
    cell.fixture.world.volume(first.volume, impaired);
    cell.fixture.world.volume(own.volume, in_use());
    cell.fixture.world.volume(volume(2), error());
    let run = ticks(&mut cell, 8);
    let held = (ShardState::ReplacementHeld, Some(Blocker::CorrelatedHold));
    assert_eq!(others(&run.last().unwrap().0, 2), 1, "the new volume");
    assert_eq!(row(&run.last().unwrap().0, 2), held);
    assert_eq!(cell.fixture.world.provider.calls, 0);
    moved_to(&cell, 1, &first, FIRST + 1);
    cell.clean();
}

fn parked(cell: &Cell, metadata: Metadata) -> VolumeEntry {
    let record = cell.shard(1);
    let active = record.active.as_str().to_owned();
    VolumeEntry {
        metadata: Some(metadata),
        phase: Some(OwnerPhase::Parked),
        ended: Some(Ended::Refused),
        ..entry(&active, 1, record.generation.get(), record.attempts)
    }
}

fn round(cell: &mut Cell, number: u64, own: VolumeEntry) -> Survey {
    let survey = cell.survey_of(|host| match host == number {
        true => vec![own],
        false => Vec::new(),
    });
    cell.actuate(&survey);
    cell.after_actuate();
    survey
}

#[test]
fn a_volume_that_lists_available_behind_a_blank_disk_reads_replacing_and_never_protected() {
    let reach = Reach::Attached;
    let mut cell = cell_of(&[reach]);
    let (own, free) = (own_disk(1, reach), disk(4, "vol-0b1", NEEDED, reach));
    offer(&mut cell, &[own, free]);
    let owner = owner_of(1, HOSTS).get();
    let blank = parked(&cell, Metadata::BlankDevice);
    let mut seen = Vec::new();
    for _ in 0..40 {
        let survey = round(&mut cell, owner, blank);
        seen.push(row(&survey, 1).0);
        if cell.shard(1).active == free.volume {
            break;
        }
    }
    moved_to(&cell, 1, &free, FIRST + 1);
    let from = seen
        .iter()
        .position(|read| matches!(read, ShardState::Replacing { .. }));
    let phases: Vec<Phase> = (seen[from.unwrap()..].iter())
        .map(|read| match read {
            ShardState::Replacing { phase } => *phase,
            other => panic!("{other:?} behind the evidence: {seen:?}"),
        })
        .collect();
    let made = Phase::Created(free.volume);
    assert_eq!(phases, [Phase::Open, Phase::Open, made, made]);
    assert!(retired(&cell, own.volume));
    cell.clean();
}

#[test]
fn a_disk_refused_for_its_own_root_is_left_for_the_next_one_at_the_next_generation() {
    for reach in SINGLE {
        let (mut cell, [_, first, second]) = created(reach);
        ticks(&mut cell, 2);
        moved_to(&cell, 1, &first, FIRST + 1);
        rewrite::<ShardRecord>(cell.store(), Key::Shard(id(1)), |record| ShardRecord {
            attempts: 1,
            binding: Some(TenureBinding {
                instance: instance(4),
                execution: Execution::new(*b"incarn-8"),
            }),
            ..record
        });
        let foreign = parked(&cell, Metadata::OtherDevice);
        for _ in 0..6 {
            round(&mut cell, 4, foreign);
        }
        moved_to(&cell, 1, &second, FIRST + 2);
        assert!(retired(&cell, first.volume), "{reach:?}");
        cell.clean();
    }
}

#[test]
fn a_loss_beside_an_impaired_neighbor_holds_until_the_release_and_keeps_its_mark() {
    let reach = Reach::Attached;
    let mut cell = cell_of(&[reach, Reach::Shared]);
    let (own, free) = (own_disk(1, reach), disk(4, "vol-0b1", NEEDED, reach));
    offer(&mut cell, &[own, free]);
    ticks(&mut cell, 4);
    end_owner(&mut cell, 1);
    impair_neighbor(&mut cell);
    let run = ticks(&mut cell, 10);
    let held = (ShardState::ReplacementHeld, Some(Blocker::CorrelatedHold));
    assert_eq!(row(&run.last().unwrap().0, 1), held);
    let kept = receipt(&cell, 1).unwrap();
    assert_eq!((kept.phase, kept.held), (Phase::Open, true));
    assert_eq!(record_of(&cell, free.volume), None);
    let gate = crate::failover::reconcile::OperatorRelease::diagnosed();
    let released = reconciler(cell.store()).release_hold(&gate, kept.request);
    assert!(!released.unwrap().value().held);
    ticks(&mut cell, 5);
    moved_to(&cell, 1, &free, FIRST + 1);
    cell.clean();
}

#[test]
fn an_operator_hold_keeps_every_write_but_the_mark() {
    for reach in SINGLE {
        let mut cell = cell_of(&[reach]);
        let (own, free) = (own_disk(1, reach), disk(4, "vol-0b1", NEEDED, reach));
        offer(&mut cell, &[own, free]);
        ticks(&mut cell, 4);
        let hold = |cell: &mut Cell, on: bool| {
            let listing = cell.fixture.listing.as_mut().unwrap();
            listing.version += 1;
            listing.zone_hold = on;
        };
        hold(&mut cell, true);
        end_owner(&mut cell, 1);
        ticks(&mut cell, 10);
        let kept = receipt(&cell, 1).unwrap();
        assert_eq!(kept.phase, Phase::Open, "{reach:?}");
        assert!(kept.judged.is_some(), "{reach:?}");
        assert_eq!(record_of(&cell, free.volume), None, "{reach:?}");
        hold(&mut cell, false);
        ticks(&mut cell, 5);
        moved_to(&cell, 1, &free, FIRST + 1);
        cell.clean();
    }
}

#[test]
fn the_ended_owner_s_last_retirement_request_stays_behind_the_evidence() {
    let reach = Reach::Instance;
    let mut cell = cell_of(&[reach]);
    let (own, free) = (own_disk(1, reach), disk(4, "vol-0b1", NEEDED, reach));
    offer(&mut cell, &[own, free]);
    let owner = owner_of(1, HOSTS).get();
    let record = cell.shard(1);
    let asks = VolumeEntry {
        flip: true,
        serving: Some(crate::failover::serving::State::Serving),
        ..entry(own.volume.as_str(), 1, FIRST, record.attempts)
    };
    let mut last = round(&mut cell, owner, asks);
    for _ in 0..4 {
        last = round(&mut cell, owner, asks);
    }
    let asked = (
        ShardState::RetirementRequested,
        Some(Blocker::RetirementRequested),
    );
    assert_eq!(row(&last, 1), asked);
    end_owner(&mut cell, 1);
    let run = ticks(&mut cell, 5);
    assert_eq!(row(&run[0].0, 1), replacing(Phase::Open));
    moved_to(&cell, 1, &free, FIRST + 1);
    cell.clean();
}

const ARMS: [Arm; 2] = [
    Arm::Timeout { commit: true },
    Arm::Timeout { commit: false },
];

fn written_sites(cell: &Cell, from: usize) -> Vec<Site> {
    cell.faults.borrow().sites[from..].to_vec()
}

fn run_listing_a_lower_disk(cell: &mut Cell, disks: &[DiskEntry], behind: VolumeId) {
    let lower = disk(6, "vol-0a9", NEEDED, disks[0].reach);
    let mut listed = false;
    for _ in 0..20 {
        cell.tick();
        if !listed && record_of(cell, behind).is_some() {
            offer(cell, &[disks, &[lower]].concat());
            listed = true;
        }
    }
    assert!(listed, "the volume's record stands");
    assert_eq!(
        record_of(cell, lower.volume),
        None,
        "the lower disk stays free"
    );
}

#[test]
fn a_loop_that_stops_at_any_write_of_the_move_leaves_one_generation_and_the_lost_volume_retired() {
    for reach in SINGLE {
        let disks = [own_disk(1, reach), disk(4, "vol-0b1", NEEDED, reach)];
        let [own, free] = disks;
        let run = |cut: Option<(usize, Arm)>| {
            let mut cell = cell_of(&[reach]);
            offer(&mut cell, &disks);
            ticks(&mut cell, 4);
            end_owner(&mut cell, 1);
            let from = cell.faults.borrow().effects();
            cell.faults.borrow_mut().at = cut.map(|(at, arm)| (from + at, arm));
            run_listing_a_lower_disk(&mut cell, &disks, free.volume);
            moved_to(&cell, 1, &free, FIRST + 1);
            assert_eq!(receipt(&cell, 1).unwrap().attempt, 1, "{reach:?} {cut:?}");
            assert!(retired(&cell, own.volume), "{reach:?} {cut:?}");
            assert_eq!(
                cell.restarts,
                usize::from(cut.is_some()),
                "{reach:?} {cut:?}"
            );
            cell.clean();
            written_sites(&cell, from)
        };
        let (shard, receipt) = (Key::Shard(id(1)), Key::Replacement(id(1)));
        let (made, lost) = (Key::Volume(free.volume), Key::Volume(own.volume));
        let order = [
            receipt, receipt, made, receipt, made, made, shard, shard, lost,
        ];
        assert_eq!(run(None), order.map(Site::Write), "{reach:?}");
        for at in 0..order.len() {
            for arm in ARMS {
                run(Some((at, arm)));
            }
        }
    }
}

#[test]
fn a_loop_that_stops_at_any_write_of_the_abandon_moves_the_shard_to_the_next_disk() {
    for reach in SINGLE {
        let run = |cut: Option<(usize, Arm)>| {
            let (mut cell, [own, first, second]) = created(reach);
            cell.lose(4);
            let from = cell.faults.borrow().effects();
            cell.faults.borrow_mut().at = cut.map(|(at, arm)| (from + at, arm));
            ticks(&mut cell, 24);
            moved_to(&cell, 1, &second, FIRST + 1);
            assert_eq!(receipt(&cell, 1).unwrap().attempt, 2, "{reach:?} {cut:?}");
            for volume in [own.volume, first.volume] {
                assert!(retired(&cell, volume), "{reach:?} {cut:?} {volume:?}");
            }
            cell.clean();
            (written_sites(&cell, from), first.volume)
        };
        let (sites, first) = run(None);
        let abandon = [
            Key::Shard(id(1)),
            Key::Volume(first),
            Key::Replacement(id(1)),
        ];
        assert_eq!(sites[..3], abandon.map(Site::Write), "{reach:?}");
        for at in 0..abandon.len() {
            for arm in ARMS {
                run(Some((at, arm)));
            }
        }
    }
}

#[test]
fn two_loops_over_one_store_make_one_generation() {
    for reach in SINGLE {
        let mut cell = cell_of(&[reach]);
        let disks = [own_disk(1, reach), disk(4, "vol-0b1", NEEDED, reach)];
        offer(&mut cell, &disks);
        let mut other = Cell::open(
            &cell.fixture,
            &cell.faults,
            &cell.hook,
            &cell.after,
            &cell.bounds,
        );
        for tick in 0..24 {
            if tick == 4 {
                end_owner(&mut cell, 1);
            }
            let first = cell.survey();
            std::mem::swap(&mut cell.zone, &mut other);
            let second = cell.survey();
            std::mem::swap(&mut cell.zone, &mut other);
            cell.actuate(&first);
            std::mem::swap(&mut cell.zone, &mut other);
            cell.actuate(&second);
            std::mem::swap(&mut cell.zone, &mut other);
            cell.after_actuate();
        }
        moved_to(&cell, 1, &disks[1], FIRST + 1);
        assert_eq!(receipt(&cell, 1).unwrap().attempt, 1, "{reach:?}");
        assert!(retired(&cell, disks[0].volume), "{reach:?}");
        cell.clean();
    }
}

fn displaced(reach: Reach) -> (Cell, VolumeId) {
    let (mut cell, [own, first, _]) = created(reach);
    let from = cell.faults.borrow().effects();
    cell.faults.borrow_mut().at = Some((from + 2, Arm::Timeout { commit: false }));
    ticks(&mut cell, 1);
    assert_eq!((cell.shard(1).active, cell.restarts), (first.volume, 1));
    assert!(
        !retired(&cell, own.volume),
        "premise: the retirement is owed"
    );
    (cell, own.volume)
}

#[test]
fn a_new_loop_retires_the_displaced_volume_once_the_store_answers_its_read() {
    for reach in SINGLE {
        let (mut cell, own) = displaced(reach);
        cell.faults.borrow_mut().unread = Some(Key::Volume(own));
        ticks(&mut cell, 3);
        assert!(!retired(&cell, own), "{reach:?}");
        cell.faults.borrow_mut().unread = None;
        ticks(&mut cell, 1);
        assert!(retired(&cell, own), "{reach:?}");
        cell.clean();

        let (mut cell, own) = displaced(reach);
        let whole = cell.fixture.listing.as_ref().unwrap().disks.clone();
        let rest: Vec<DiskEntry> = (whole.iter().copied())
            .filter(|disk| disk.volume != own)
            .collect();
        offer(&mut cell, &rest);
        ticks(&mut cell, 3);
        assert!(!retired(&cell, own), "{reach:?}: an unlisted disk");
        offer(&mut cell, &whole);
        ticks(&mut cell, 1);
        assert!(retired(&cell, own), "{reach:?}: the next snapshot lists it");
        cell.clean();

        let (mut cell, own) = displaced(reach);
        rewrite::<VolumeRecord>(cell.store(), Key::Volume(own), |held| VolumeRecord {
            shard: None,
            ..held
        });
        ticks(&mut cell, 6);
        assert!(
            !retired(&cell, own),
            "{reach:?}: a record that names no shard"
        );
        cell.clean();
    }
}

#[test]
fn a_displaced_volume_behind_a_listed_disk_whose_record_never_reads_is_retired_on_the_second_survey()
 {
    for reach in SINGLE {
        let (mut cell, own) = displaced(reach);
        let mut listed = cell.fixture.listing.as_ref().unwrap().disks.clone();
        let ahead = disk(5, "vol-a0", NEEDED, reach);
        listed.push(ahead);
        offer(&mut cell, &listed);
        let first = cell.fixture.listing.as_ref().unwrap().disks[0];
        assert_eq!(first.volume, ahead.volume, "premise: it is read first");
        cell.faults.borrow_mut().unread = Some(Key::Volume(ahead.volume));
        ticks(&mut cell, 2);
        assert!(retired(&cell, own), "{reach:?}");
        ticks(&mut cell, 1);
        let from = cell.fixture.world.events().len();
        ticks(&mut cell, 3);
        let events = &cell.fixture.world.events()[from..];
        let read = |event: &&Event| **event == Event::Read(Key::Volume(own));
        let reads = events.iter().filter(read).count();
        assert!(reach != Reach::Instance || reads == 0, "{reads} reads");
        cell.clean();
    }
}

#[test]
fn a_pass_reads_a_listed_disk_s_record_once_while_a_shard_that_another_record_names_is_unread() {
    for reach in SINGLE {
        let (mut cell, own) = displaced(reach);
        let free = cell.fixture.listing.as_ref().unwrap().disks[2].volume;
        let from = cell.fixture.world.events().len();
        cell.faults.borrow_mut().unread = Some(Key::Shard(id(1)));
        ticks(&mut cell, 3);
        assert!(!retired(&cell, own), "{reach:?}");
        let events = &cell.fixture.world.events()[from..];
        let read = |event: &&Event| **event == Event::Read(Key::Volume(free));
        assert_eq!(events.iter().filter(read).count(), 1, "{reach:?}");
        cell.faults.borrow_mut().unread = None;
        ticks(&mut cell, 1);
        assert!(retired(&cell, own), "{reach:?}");
        cell.clean();
    }
}

#[test]
fn a_pass_stays_open_while_the_shard_that_its_last_answer_names_is_unread() {
    for reach in SINGLE {
        let (mut cell, own) = displaced(reach);
        cell.faults.borrow_mut().unread = Some(Key::Volume(own));
        ticks(&mut cell, 1);
        cell.faults.borrow_mut().unread = Some(Key::Shard(id(1)));
        ticks(&mut cell, 1);
        assert!(!retired(&cell, own), "{reach:?}");
        cell.faults.borrow_mut().unread = None;
        ticks(&mut cell, 1);
        assert!(retired(&cell, own), "{reach:?}");
        cell.clean();
    }
}

fn two_free_disks(reach: Reach) -> (Cell, [DiskEntry; 2]) {
    let mut cell = cell_of(&[reach]);
    let free = [
        disk(4, "vol-0b1", NEEDED, reach),
        disk(5, "vol-0c1", NEEDED, reach),
    ];
    offer(&mut cell, &[own_disk(1, reach), free[0], free[1]]);
    (cell, free)
}

#[test]
fn a_survey_at_open_keeps_no_listed_disk_s_answer_behind_the_first_read_that_fails() {
    for reach in SINGLE {
        let (mut cell, [lower, higher]) = two_free_disks(reach);
        ticks(&mut cell, 4);
        end_owner(&mut cell, 1);
        cell.faults.borrow_mut().unread = Some(Key::Volume(lower.volume));
        cell.run_until(8, |cell| receipt(cell, 1).is_some());
        let seen = cell.fixture.world.events().len();
        ticks(&mut cell, 1);
        let events = &cell.fixture.world.events()[seen..];
        let read = |event: &&Event| **event == Event::Read(Key::Volume(higher.volume));
        assert_eq!(
            events.iter().filter(read).count(),
            1,
            "{reach:?}: the call that fails the lower disk's read asks for the higher disk's record as well"
        );
        assert_eq!(
            receipt(&cell, 1).unwrap().phase,
            Phase::Open,
            "{reach:?}: the pick takes no disk whose answer stands behind the failed read"
        );
        ticks(&mut cell, 1);
        let events = &cell.fixture.world.events()[seen..];
        assert_eq!(events.iter().filter(read).count(), 2, "{reach:?}");
        cell.clean();
    }
}

#[test]
fn a_create_whose_answer_is_lost_keeps_its_disk_once_a_lower_free_disk_reads() {
    for reach in SINGLE {
        let (mut cell, [lower, higher]) = two_free_disks(reach);
        cell.faults.borrow_mut().unread = Some(Key::Volume(lower.volume));
        ticks(&mut cell, 4);
        end_owner(&mut cell, 1);
        let from = cell.faults.borrow().effects();
        let mut faults = cell.faults.borrow_mut();
        faults.survives = true;
        faults.at = Some((from + 2, Arm::Timeout { commit: true }));
        drop(faults);
        for _ in 0..20 {
            cell.tick();
            if record_of(&cell, higher.volume).is_some() {
                cell.faults.borrow_mut().unread = None;
            }
        }
        let made = Site::Write(Key::Volume(higher.volume));
        assert_eq!(written_sites(&cell, from)[2], made, "{reach:?}: premise");
        moved_to(&cell, 1, &higher, FIRST + 1);
        assert_eq!(record_of(&cell, lower.volume), None, "{reach:?}");
        assert_eq!(cell.restarts, 0, "{reach:?}");
        cell.clean();
    }
}

#[test]
fn a_changed_active_volume_starts_a_pass_while_one_is_open() {
    let reach = Reach::Instance;
    let [own, first, second] = [
        own_disk(1, reach),
        disk(4, "vol-0b1", NEEDED, reach),
        disk(5, "vol-0b2", NEEDED, reach),
    ];
    let unread = Key::Volume(named("vol-0f1"));
    for early in [unread, Key::Shard(id(1))] {
        let mut cell = cell_of(&[reach, Reach::Shared]);
        offer(
            &mut cell,
            &[own, first, second, disk(6, "vol-0f1", NEEDED, reach)],
        );
        let mut other = Cell::open(
            &cell.fixture,
            &cell.faults,
            &cell.hook,
            &cell.after,
            &cell.bounds,
        );
        std::mem::swap(&mut cell.zone, &mut other);
        cell.faults.borrow_mut().unread = Some(early);
        for _ in 0..4 {
            cell.survey();
        }
        cell.faults.borrow_mut().unread = None;
        std::mem::swap(&mut cell.zone, &mut other);
        ticks(&mut cell, 4);
        end_owner(&mut cell, 1);
        cell.run_until(16, |cell| retired(cell, own.volume));
        assert_eq!(cell.shard(1).active, first.volume, "premise");
        cell.lose(4);
        cell.run_until(24, |cell| {
            record_of(cell, second.volume).is_some_and(|held| !held.events.is_empty())
        });
        let from = cell.faults.borrow().effects();
        cell.faults.borrow_mut().at = Some((from + 2, Arm::Timeout { commit: false }));
        ticks(&mut cell, 1);
        assert_eq!((cell.shard(1).active, cell.restarts), (second.volume, 1));
        assert!(!retired(&cell, first.volume), "premise: it is owed");
        cell.zone = other;
        cell.faults.borrow_mut().unread = Some(unread);
        ticks(&mut cell, 2);
        assert!(retired(&cell, first.volume), "{early:?}");
        cell.clean();
    }
}

#[test]
fn the_displaced_volume_s_retirement_waits_while_the_next_receipt_reads_issued() {
    for reach in SINGLE {
        let (mut cell, own) = displaced(reach);
        let made = receipt(&cell, 1).unwrap();
        let next = made.request.generation.get() + 1;
        rewrite::<Receipt>(cell.store(), Key::Replacement(id(1)), |receipt| Receipt {
            request: crate::failover::loss::Request {
                generation: crate::net::ownership::ShardGeneration::new(next).unwrap(),
                ..receipt.request
            },
            phase: Phase::Issued,
            ..receipt
        });
        let from = cell.faults.borrow().effects();
        ticks(&mut cell, 3);
        assert_eq!(cell.faults.borrow().effects(), from, "{reach:?}: no write");
        assert!(!retired(&cell, own), "{reach:?}");
        rewrite::<Receipt>(cell.store(), Key::Replacement(id(1)), |_| made);
        ticks(&mut cell, 1);
        assert!(retired(&cell, own), "{reach:?}");
        cell.clean();
    }
}

#[test]
fn negative_control_a_stop_read_as_an_end_moves_the_shard_of_a_stopped_host() {
    let reach = Reach::Instance;
    let free = disk(4, "vol-0b1", NEEDED, reach);
    let stopped = || {
        let mut cell = cell_of(&[reach]);
        offer(&mut cell, &[own_disk(1, reach), free]);
        ticks(&mut cell, 4);
        let owner = owner_of(1, HOSTS).get();
        cell.silent.push(owner);
        state(&mut cell, owner, InstanceState::Stopped);
        ticks(&mut cell, 60);
        cell.shard(1)
    };
    assert_eq!(stopped().active, volume(1));
    let moved = with_plant(Plant::ReadsStoppedAsEnded, stopped);
    assert_eq!(
        moved.active, free.volume,
        "the plant breaks: a cut-off or stopped host moves nothing"
    );
}

#[test]
fn two_lost_disks_move_one_after_the_other_under_one_unit() {
    let reach = Reach::Instance;
    let mut cell = cell_of(&[reach, reach]);
    let free = [
        disk(5, "vol-0b1", NEEDED, reach),
        disk(6, "vol-0b2", NEEDED, reach),
    ];
    offer(
        &mut cell,
        &[own_disk(1, reach), own_disk(2, reach), free[0], free[1]],
    );
    ticks(&mut cell, 4);
    end_owner(&mut cell, 1);
    end_owner(&mut cell, 2);
    for tick in 0..14 {
        cell.tick();
        let in_flight = [1, 2].map(|number| {
            let generation = cell.shard(number).generation;
            receipt(&cell, number).is_some_and(|receipt| {
                receipt.request.generation > generation && receipt.phase != Phase::Open
            })
        });
        assert_ne!(in_flight, [true, true], "tick {tick}");
    }
    moved_to(&cell, 1, &free[0], FIRST + 1);
    moved_to(&cell, 2, &free[1], FIRST + 1);
    cell.clean();
}

#[test]
fn a_host_that_one_picked_disk_fills_gives_a_second_shard_no_disk_at_any_phase_of_the_first() {
    let reach = Reach::Instance;
    let mut cell = cell_with(&[reach, reach], 2);
    let free = [
        disk(5, "vol-0b1", NEEDED, reach),
        disk(5, "vol-0b2", NEEDED, reach),
    ];
    offer(
        &mut cell,
        &[own_disk(1, reach), own_disk(2, reach), free[0], free[1]],
    );
    let listing = cell.fixture.listing.as_mut().unwrap();
    listing.version += 1;
    listing.host_roles_max = 1;
    ticks(&mut cell, 4);
    end_owner(&mut cell, 1);
    end_owner(&mut cell, 2);
    for tick in 0..12 {
        cell.tick();
        assert_eq!(record_of(&cell, free[1].volume), None, "tick {tick}");
    }
    moved_to(&cell, 1, &free[0], FIRST + 1);
    assert_eq!(receipt(&cell, 2).unwrap().phase, Phase::Open);
    cell.clean();
}

#[test]
fn a_receipt_that_another_loop_moved_on_behind_the_survey_keeps_the_shard_until_its_disk_is_judged()
{
    for reach in SINGLE {
        let (mut cell, [_, first, second]) = created(reach);
        let survey = cell.survey();
        let store = cell.store().clone();
        let next = move || {
            let retired = |held| VolumeRecord {
                state: VolumeState::Retired,
                ..held
            };
            rewrite::<VolumeRecord>(&store, Key::Volume(first.volume), retired);
            let made = reconciler(&store).provision(id(1), second.volume, layout(), reach);
            made.unwrap();
            rewrite::<Receipt>(&store, Key::Replacement(id(1)), |receipt| Receipt {
                attempt: 2,
                phase: Phase::Created(second.volume),
                ..receipt
            });
            let mut steps = reconciler(&store);
            let at = (second.host, crate::failover::records::ERA);
            let bound = instance(second.host.get());
            (steps.record_attach_bound(id(1), second.volume, at, bound)).unwrap();
        };
        let armed = (Key::Replacement(id(1)), Box::new(next) as Box<dyn FnOnce()>);
        cell.faults.borrow_mut().before = Some(armed);
        let shard = cell.shard(1);
        let outcomes = cell.actuate(&survey);
        let moved = [(Verdict::Wait(Reason::Moved), None)];
        assert_eq!(steps_of(&outcomes, 1), moved, "{reach:?}");
        assert_eq!(cell.shard(1), shard, "{reach:?}: no shard write");
        cell.after_actuate();
        ticks(&mut cell, 1);
        moved_to(&cell, 1, &second, FIRST + 1);
        cell.clean();
    }
}

#[test]
fn a_new_loop_checks_the_listed_size_of_a_created_disk_ahead_of_the_shard_write() {
    for reach in SINGLE {
        let (mut cell, [own, first, second]) = created(reach);
        let small = DiskEntry {
            units: NEEDED - 1,
            ..first
        };
        offer(&mut cell, &[own, small, second]);
        cell.restart();
        let made = record_of(&cell, first.volume);
        let written = single_commits(&cell, 1);
        let waited = ticks(&mut cell, 12);
        let (survey, outcomes) = waited.last().unwrap();
        let phase = Phase::Created(first.volume);
        let blocked = (replacing(phase).0, Some(Blocker::NoEligibleHost));
        assert_eq!(row(survey, 1), blocked, "{reach:?}");
        let none = NoDisk::Small {
            volume: first.volume,
            needed: NEEDED,
            units: NEEDED - 1,
        };
        let waits = [(Verdict::Wait(Reason::NoDisk(none)), None)];
        assert_eq!(steps_of(outcomes, 1), waits, "{reach:?}");
        assert_eq!(single_commits(&cell, 1), written, "{reach:?}");
        assert_eq!(record_of(&cell, first.volume), made, "{reach:?}");
        offer(&mut cell, &[own, second]);
        ticks(&mut cell, 8);
        moved_to(&cell, 1, &second, FIRST + 1);
        cell.clean();
    }
}

#[test]
fn a_list_that_leaves_out_the_shard_s_own_disk_gives_up_no_created_disk() {
    for reach in SINGLE {
        let (mut cell, [own, first, second]) = created(reach);
        let made = record_of(&cell, first.volume);
        for short in [&[][..], &[second][..]] {
            offer(&mut cell, short);
            let waited = ticks(&mut cell, 4);
            let phase = Phase::Created(first.volume);
            let blocked = (replacing(phase).0, Some(Blocker::NoEligibleHost));
            let (survey, outcomes) = waited.last().unwrap();
            assert_eq!(row(survey, 1), blocked, "{reach:?}");
            let none = NoDisk::Unlisted(first.volume);
            let waits = [(Verdict::Wait(Reason::NoDisk(none)), None)];
            assert_eq!(steps_of(outcomes, 1), waits, "{reach:?}");
            assert_eq!(record_of(&cell, first.volume), made, "{reach:?}");
        }
        offer(&mut cell, &[own, first, second]);
        ticks(&mut cell, 2);
        moved_to(&cell, 1, &first, FIRST + 1);
        cell.clean();

        let (mut cell, [_, first, second]) = created(reach);
        offer(&mut cell, &[second]);
        cell.lose(4);
        ticks(&mut cell, 20);
        assert!(retired(&cell, first.volume), "{reach:?}: a lost host");
        moved_to(&cell, 1, &second, FIRST + 1);
        cell.clean();
    }
}

fn attached_loss() -> (Cell, [DiskEntry; 2]) {
    let reach = Reach::Attached;
    let mut cell = cell_of(&[reach, Reach::Shared]);
    let own = own_disk(1, reach);
    offer(&mut cell, &[own]);
    ticks(&mut cell, 4);
    end_owner(&mut cell, 1);
    cell.run_until(8, |cell| receipt(cell, 1).is_some());
    assert!(!receipt(&cell, 1).unwrap().held, "premise: a lone loss");
    (cell, [own, disk(4, "vol-0b1", NEEDED, reach)])
}

fn impair_neighbor(cell: &mut Cell) {
    use crate::failover::zone_loop::evidence::{ListedVolumeState, VolumeStatus};
    let impaired = super::observe::condition(ListedVolumeState::InUse, VolumeStatus::Impaired);
    cell.fixture.world.volume(volume(2), impaired);
}

#[test]
fn a_neighbor_impaired_behind_the_mark_latches_the_hold_while_the_evidence_stands_alone() {
    let (mut cell, [own, free]) = attached_loss();
    impair_neighbor(&mut cell);
    ticks(&mut cell, 2);
    offer(&mut cell, &[own, free]);
    let run = ticks(&mut cell, 6);
    let held = (ShardState::ReplacementHeld, Some(Blocker::CorrelatedHold));
    assert_eq!(row(&run.last().unwrap().0, 1), held);
    assert!(receipt(&cell, 1).unwrap().held);
    assert_eq!(record_of(&cell, free.volume), None);
    cell.clean();

    let (mut cell, [own, free]) = attached_loss();
    let gone = instance(owner_of(1, HOSTS).get());
    let instances = &mut cell.fixture.world.instances;
    instances.retain(|row| row.instance != gone);
    impair_neighbor(&mut cell);
    let survey = ticks(&mut cell, 4).pop().unwrap().0;
    let zone = survey.observation().zone.as_ref().unwrap();
    let records = zone.shards[0].records.as_ref().unwrap().as_ref().unwrap();
    assert!(records.judgement.others > 0, "premise: a counted neighbor");
    assert!(
        !cell.zone.hold_due(zone, records),
        "the shared latch is not due"
    );
    offer(&mut cell, &[own, free]);
    ticks(&mut cell, 6);
    moved_to(&cell, 1, &free, FIRST + 1);
    assert!(!receipt(&cell, 1).unwrap().held);
    cell.clean();
}

#[test]
fn a_tried_latch_whose_receipt_moved_on_yields_the_tick_s_write_to_another_shard() {
    let reaches = [Reach::Attached, Reach::Shared, Reach::Instance];
    let mut cell = cell_over(&reaches, |mut config| {
        config.replacements_inflight_max = 3;
        config.writes_per_tick = 1;
        config.validate().unwrap()
    });
    let owned = [own_disk(1, reaches[0]), own_disk(3, reaches[2])];
    offer(&mut cell, &owned);
    cell.run_until(80, |cell| cell.shard(2).standby.is_some());
    end_owner(&mut cell, 1);
    cell.run_until(8, |cell| receipt(cell, 1).is_some());
    assert!(!receipt(&cell, 1).unwrap().held, "premise: a lone loss");
    cell.faults.borrow_mut().unwritten = vec![Key::Replacement(id(1))];
    impair_neighbor(&mut cell);
    let lost = (0..8).any(|_| {
        let outcomes = cell.tick().1;
        steps_of(&outcomes, 1) == [(Verdict::Wait(Reason::Unknown), None)]
    });
    assert!(lost, "premise: a latch whose write is lost");
    cell.faults.borrow_mut().unwritten.clear();
    rewrite::<Receipt>(cell.store(), Key::Replacement(id(1)), |receipt| Receipt {
        phase: Phase::Issued,
        ..receipt
    });
    end_owner(&mut cell, 3);
    let outcomes = cell.tick().1;
    let claims = matches!(
        steps_of(&outcomes, 3)[..],
        [(
            Verdict::Advance,
            Some(Replaced::Decided(Decision::Provision(_)))
        )]
    );
    assert!(claims, "{:?}", steps_of(&outcomes, 3));
    assert!(
        receipt(&cell, 1).unwrap().held,
        "the latch takes no write of the tick"
    );
    cell.clean();
}

#[test]
fn an_active_volume_that_names_another_shard_stops_the_step_ahead_of_the_claim() {
    for reach in SINGLE {
        let mut cell = cell_of(&[reach, Reach::Shared]);
        let (own, free) = (own_disk(1, reach), disk(4, "vol-0b1", NEEDED, reach));
        rewrite::<VolumeRecord>(cell.store(), Key::Volume(own.volume), |held| VolumeRecord {
            shard: Some(id(2)),
            ..held
        });
        offer(&mut cell, &[own, free]);
        ticks(&mut cell, 4);
        let written = single_commits(&cell, 1);
        end_owner(&mut cell, 1);
        let run = ticks(&mut cell, 8);
        let (survey, outcomes) = run.last().unwrap();
        let named = (replacing(Phase::Open).0, Some(Blocker::ForeignVolume));
        assert_eq!(row(survey, 1), named, "{reach:?}");
        let foreign = Reason::Step(ReconcileError::ForeignVolume);
        let alarm = [(Verdict::Alarm(foreign), None)];
        assert_eq!(steps_of(outcomes, 1), alarm, "{reach:?}");
        assert_eq!(single_commits(&cell, 1), written, "{reach:?}");
        assert_eq!(receipt(&cell, 1), None, "{reach:?}");
    }
}

#[test]
fn a_host_under_a_move_or_whose_report_states_another_instance_takes_no_shard_write() {
    for reach in SINGLE {
        let (mut cell, [_, first, _]) = created(reach);
        let mut survey = cell.survey();
        let view = survey.edit().observation.zone.as_mut().unwrap();
        let read = |view: &ZoneView, moving: &Moves| {
            let records = view.shards[0].records.as_ref().unwrap().as_ref();
            crossing(view, (records.unwrap(), first.volume), moving)
        };
        let waits = Crossing::Wait(Blocker::OwnerNotReady);
        assert_eq!(read(view, &Moves::NONE), Crossing::Supersede(host(4)));
        let moving = Moves::Known(std::collections::BTreeSet::from([host(4)]));
        assert_eq!(read(view, &moving), waits, "{reach:?}: a move");
        let mut hosts = view.hosts.iter_mut();
        let four = hosts.find(|seen| seen.entry.host == host(4)).unwrap();
        four.stated = Some(instance(99));
        assert_eq!(read(view, &Moves::NONE), waits, "{reach:?}: a statement");
    }
}

#[test]
fn a_hold_that_latches_behind_the_survey_stops_the_attach_event_of_a_created_disk() {
    for reach in SINGLE {
        let mut cell = cell_of(&[reach]);
        let (own, free) = (own_disk(1, reach), disk(4, "vol-0b1", NEEDED, reach));
        offer(&mut cell, &[own, free]);
        ticks(&mut cell, 4);
        end_owner(&mut cell, 1);
        cell.run_until(8, |cell| {
            receipt(cell, 1).is_some_and(|receipt| receipt.phase.volume().is_some())
        });
        let made = record_of(&cell, free.volume).unwrap();
        assert!(made.events.is_empty(), "premise: no attach event yet");
        let survey = cell.survey();
        rewrite::<Receipt>(cell.store(), Key::Replacement(id(1)), |receipt| Receipt {
            held: true,
            ..receipt
        });
        let outcomes = cell.actuate(&survey);
        let waits = [(Verdict::Wait(Reason::Held), None)];
        assert_eq!(steps_of(&outcomes, 1), waits, "{reach:?}");
        assert_eq!(record_of(&cell, free.volume), Some(made), "{reach:?}");
        cell.clean();
    }
}

fn lose_shared(cell: &mut Cell) {
    if cell.shard(1).reach == Reach::Attached {
        cell.fixture.world.volume(volume(1), in_use());
    }
    cell.fixture.world.volume(volume(2), error());
}

fn in_flight(cell: &Cell, number: u32) -> bool {
    let generation = cell.shard(number).generation;
    receipt(cell, number).is_some_and(|receipt| {
        receipt.request.generation > generation && receipt.phase != Phase::Open && !receipt.held
    })
}

type Stop = fn(&mut Cell, [DiskEntry; 3], bool);

fn small(cell: &mut Cell, [own, first, second]: [DiskEntry; 3], on: bool) {
    let units = if on { NEEDED - 1 } else { NEEDED };
    offer(cell, &[own, DiskEntry { units, ..first }, second]);
}

fn issued(cell: &mut Cell, [own, first, second]: [DiskEntry; 3], on: bool) {
    let units = if on { NEEDED - 1 } else { NEEDED };
    let second = DiskEntry { units, ..second };
    offer(cell, &[own, first, second]);
    if on {
        rewrite::<VolumeRecord>(cell.store(), Key::Volume(first.volume), |held| {
            VolumeRecord {
                state: VolumeState::Retired,
                ..held
            }
        });
        rewrite::<Receipt>(cell.store(), Key::Replacement(id(1)), |receipt| Receipt {
            attempt: 2,
            phase: Phase::Issued,
            ..receipt
        });
    }
}

#[test]
fn a_receipt_that_no_tick_can_move_yields_its_unit_and_writes_nothing_until_a_unit_is_free() {
    let stops: [(&str, Stop); 2] = [("a small disk", small), ("no disk at Issued", issued)];
    for reach in SINGLE {
        for (what, stop) in stops {
            let what = format!("{reach:?}: {what}");
            let (mut cell, disks) = created(reach);
            stop(&mut cell, disks, true);
            lose_shared(&mut cell);
            cell.run_until(12, |cell| in_flight(cell, 2));
            assert!(in_flight(&cell, 1), "{what}: premise: both past Open");
            let written = single_commits(&cell, 1);
            stop(&mut cell, disks, false);
            let mut waited = 0;
            while in_flight(&cell, 2) {
                let (_, outcomes) = cell.tick();
                if !in_flight(&cell, 2) {
                    break;
                }
                let waits = [(Verdict::Wait(Reason::NoDisk(NoDisk::Unit)), None)];
                assert_eq!(steps_of(&outcomes, 1), waits, "{what}, tick {waited}");
                assert_eq!(single_commits(&cell, 1), written, "{what}, tick {waited}");
                waited += 1;
                assert!(waited < 400, "{what}: shard 2 ends its replacement");
            }
            assert!(waited > 0, "{what}: premise: shard 2 held the unit");
            ticks(&mut cell, 8);
            let to = if what.ends_with("Issued") {
                disks[2]
            } else {
                disks[1]
            };
            moved_to(&cell, 1, &to, FIRST + 1);
            cell.clean();
        }
    }
}

#[test]
fn a_created_disk_whose_host_lives_at_another_instance_leaves_the_unit_to_another_shard() {
    for reach in SINGLE {
        let (mut cell, disks) = created(reach);
        rebind(&mut cell, 4);
        lose_shared(&mut cell);
        let made = record_of(&cell, disks[1].volume);
        cell.run_until(16, |cell| in_flight(cell, 2));
        assert_eq!(record_of(&cell, disks[1].volume), made, "{reach:?}");
        cell.clean();
    }
}

#[test]
fn an_issued_receipt_whose_own_disk_does_not_read_keeps_its_unit() {
    let reach = Reach::Instance;
    let mut cell = cell_of(&[reach, reach]);
    let free = [
        disk(4, "vol-0b1", NEEDED, reach),
        disk(5, "vol-0b2", NEEDED, reach),
    ];
    let listed = [own_disk(1, reach), own_disk(2, reach), free[0], free[1]];
    offer(&mut cell, &listed);
    ticks(&mut cell, 4);
    end_owner(&mut cell, 1);
    let made = Key::Volume(free[0].volume);
    let from = cell.faults.borrow().effects();
    cell.faults.borrow_mut().at = Some((from + 3, Arm::Timeout { commit: false }));
    cell.run_until(8, |cell| cell.restarts == 1);
    assert_eq!(receipt(&cell, 1).unwrap().phase, Phase::Issued, "premise");
    assert!(record_of(&cell, free[0].volume).is_some(), "premise");
    cell.faults.borrow_mut().unread = Some(made);
    end_owner(&mut cell, 2);
    for tick in 0..12 {
        cell.tick();
        assert!(!in_flight(&cell, 2), "tick {tick}: two receipts in flight");
    }
    assert_eq!(receipt(&cell, 2).unwrap().phase, Phase::Open, "premise");
    cell.faults.borrow_mut().unread = None;
    ticks(&mut cell, 12);
    moved_to(&cell, 1, &free[0], FIRST + 1);
    moved_to(&cell, 2, &free[1], FIRST + 1);
    cell.clean();
}

fn both_created() -> (Cell, [DiskEntry; 4]) {
    let reach = Reach::Instance;
    let mut cell = cell_with(&[reach, reach], 2);
    let listed = [
        own_disk(1, reach),
        own_disk(2, reach),
        disk(4, "vol-0b1", NEEDED, reach),
        disk(5, "vol-0b2", NEEDED, reach),
    ];
    offer(&mut cell, &listed);
    ticks(&mut cell, 4);
    end_owner(&mut cell, 1);
    end_owner(&mut cell, 2);
    cell.run_until(8, |cell| {
        [1, 2].iter().all(|&number| {
            receipt(cell, number).is_some_and(|receipt| receipt.phase.volume().is_some())
        })
    });
    let mut config = config_of(8);
    config.loss_ticks = 3;
    config.replacements_inflight_max = 1;
    cell.bounds = config.validate().unwrap();
    cell.restart();
    (cell, listed)
}

#[test]
fn a_new_loop_over_two_movable_receipts_writes_for_one_shard_at_a_time() {
    let (mut cell, [_, _, first, second]) = both_created();
    let mut writers = Vec::new();
    for _ in 0..12 {
        let before = [1, 2].map(|number| single_commits(&cell, number));
        let made = [first, second].map(|disk| record_of(&cell, disk.volume));
        cell.tick();
        for (at, number) in [1, 2].into_iter().enumerate() {
            let wrote = single_commits(&cell, number) != before[at]
                || record_of(&cell, [first, second][at].volume) != made[at];
            if wrote && writers.last() != Some(&number) {
                writers.push(number);
            }
        }
    }
    assert_eq!(writers, [1, 2]);
    moved_to(&cell, 1, &first, FIRST + 1);
    moved_to(&cell, 2, &second, FIRST + 1);
    cell.clean();
}

#[test]
fn a_shard_that_took_a_yielded_unit_keeps_it_while_its_own_wait_can_end() {
    let reach = Reach::Instance;
    let (mut cell, [own, other, first, second]) = both_created();
    let offered = |cell: &mut Cell, units: u64| {
        let first = DiskEntry { units, ..first };
        offer(cell, &[own, other, first, second]);
    };
    offered(&mut cell, NEEDED - 1);
    state(&mut cell, 5, InstanceState::Stopping);
    ticks(&mut cell, 8);
    let made = record_of(&cell, second.volume);
    offered(&mut cell, NEEDED);
    state(&mut cell, 5, InstanceState::Running);
    let written = single_commits(&cell, 1);
    while cell.shard(2).generation.get() == FIRST {
        let (_, outcomes) = cell.tick();
        let waits = [(Verdict::Wait(Reason::NoDisk(NoDisk::Unit)), None)];
        assert_eq!(steps_of(&outcomes, 1), waits, "{reach:?}");
        assert_eq!(single_commits(&cell, 1), written, "{reach:?}");
    }
    assert_ne!(record_of(&cell, second.volume), made, "shard 2 went on");
    ticks(&mut cell, 6);
    moved_to(&cell, 1, &first, FIRST + 1);
    moved_to(&cell, 2, &second, FIRST + 1);
    cell.clean();
}

fn marked_disk(reach: Reach) -> (Cell, [DiskEntry; 3]) {
    let mut cell = cell_of(&[reach, Reach::Shared]);
    let disks = [
        own_disk(1, reach),
        disk(4, "vol-0b1", NEEDED, reach),
        disk(5, "vol-0b2", NEEDED, reach),
    ];
    offer(&mut cell, &disks);
    ticks(&mut cell, 4);
    end_owner(&mut cell, 1);
    let made = Phase::Created(disks[1].volume);
    cell.run_until(8, |cell| {
        receipt(cell, 1).is_some_and(|receipt| receipt.phase == made)
    });
    let held = record_of(&cell, disks[1].volume).unwrap();
    assert!(held.events.is_empty(), "premise: no attach event yet");
    (cell, disks)
}

fn waits_then_moves(
    (mut cell, [own, first, second]): (Cell, [DiskEntry; 3]),
    (what, waits): (&str, NoDisk),
    fault: impl Fn(&mut Cell, bool),
) {
    let made = record_of(&cell, first.volume);
    let written = single_commits(&cell, 1);
    fault(&mut cell, true);
    for tick in 0..10 {
        let (survey, outcomes) = cell.tick();
        let blocked = (replacing(Phase::Created(first.volume)).0, waits.blocker());
        assert_eq!(row(&survey, 1), blocked, "{what}, tick {tick}");
        let step = [(Verdict::Wait(Reason::NoDisk(waits)), None)];
        assert_eq!(steps_of(&outcomes, 1), step, "{what}, tick {tick}");
    }
    assert_eq!(single_commits(&cell, 1), written, "{what}");
    assert_eq!(record_of(&cell, first.volume), made, "{what}");
    fault(&mut cell, false);
    ticks(&mut cell, 4);
    moved_to(&cell, 1, &first, FIRST + 1);
    assert_eq!(record_of(&cell, second.volume), None, "{what}");
    assert!(retired(&cell, own.volume), "{what}");
    cell.clean();
}

#[test]
fn a_draining_host_takes_no_attach_event_and_no_shard_until_it_is_active_again() {
    use crate::failover::zone_loop::directory::DirectoryState;
    let drain = |cell: &mut Cell, on: bool| {
        let state = if on {
            DirectoryState::Draining
        } else {
            DirectoryState::Active
        };
        cell.list(host(4), state);
    };
    let waits = NoDisk::Draining(host(4));
    for reach in SINGLE {
        waits_then_moves(marked_disk(reach), ("ahead of the event", waits), drain);
        waits_then_moves(created(reach), ("ahead of the shard write", waits), drain);

        let (mut cell, [_, first, _]) = created(reach);
        cell.drain(host(4));
        let survey = cell.survey();
        let view = survey.observation().zone.as_ref().unwrap();
        let mut records = view.shards[0].records.clone().unwrap().unwrap();
        records.record.owner = host(4);
        let own = crossing(view, (&records, first.volume), &Moves::NONE);
        assert_eq!(
            own,
            Crossing::Supersede(host(4)),
            "{reach:?}: its own shard"
        );
    }
}

type Made = fn(Reach) -> (Cell, [DiskEntry; 3]);

const STAGES: [(&str, Made); 2] = [
    ("ahead of the event", marked_disk),
    ("ahead of the shard write", created),
];

#[test]
fn an_attached_disk_that_a_whole_listing_shows_off_its_bound_instance_takes_no_event_and_no_shard()
{
    for (stage, made) in STAGES {
        for (what, waits, fault) in faults_of(named("vol-0b1")) {
            let what = format!("{what}, {stage}");
            waits_then_moves(made(Reach::Attached), (&what, waits), fault);
        }
    }
}

#[test]
fn a_free_attached_disk_is_picked_once_the_listing_shows_it_on_its_host_s_instance_alone() {
    let reach = Reach::Attached;
    let disks = [
        own_disk(1, reach),
        disk(4, "vol-0b1", NEEDED, reach),
        disk(5, "vol-0b2", NEEDED, reach),
        disk(6, "vol-0b3", NEEDED, reach),
    ];
    let [own, first, second, third] = disks;
    for (what, _, fault) in faults_of(first.volume) {
        let mut cell = cell_of(&[reach, Reach::Shared]);
        offer(&mut cell, &disks);
        fault(&mut cell, true);
        ticks(&mut cell, 4);
        end_owner(&mut cell, 1);
        ticks(&mut cell, 12);
        moved_to(&cell, 1, &second, FIRST + 1);
        for free in [first, third] {
            assert_eq!(record_of(&cell, free.volume), None, "{what}");
        }
        assert!(retired(&cell, own.volume), "{what}");
        cell.clean();

        let mut cell = cell_of(&[reach, Reach::Shared]);
        offer(&mut cell, &[own, first]);
        fault(&mut cell, true);
        ticks(&mut cell, 4);
        end_owner(&mut cell, 1);
        let (survey, outcomes) = ticks(&mut cell, 12).pop().unwrap();
        let blocked = (replacing(Phase::Open).0, Some(Blocker::NoEligibleHost));
        assert_eq!(row(&survey, 1), blocked, "{what}, no other disk");
        let none = NoDisk::Unfit {
            needed: NEEDED,
            largest: Some(NEEDED),
        };
        let waits = [(Verdict::Wait(Reason::NoDisk(none)), None)];
        assert_eq!(steps_of(&outcomes, 1), waits, "{what}, no other disk");
        assert_eq!(
            record_of(&cell, first.volume),
            None,
            "{what}, no other disk"
        );
        fault(&mut cell, false);
        ticks(&mut cell, 5);
        moved_to(&cell, 1, &first, FIRST + 1);
        cell.clean();
    }
}

#[test]
fn an_attached_disk_that_lists_error_takes_no_write_and_a_free_one_is_passed_over() {
    let reach = Reach::Attached;
    let first = disk(4, "vol-0b1", NEEDED, reach).volume;
    let fails = |cell: &mut Cell, on: bool| {
        let condition = if on { error() } else { in_use() };
        cell.fixture.world.volume(first, condition);
    };
    let waits = NoDisk::Failed(first);
    waits_then_moves(marked_disk(reach), ("ahead of the event", waits), fails);
    waits_then_moves(created(reach), ("ahead of the shard write", waits), fails);

    let mut cell = cell_of(&[reach, Reach::Shared]);
    let second = disk(5, "vol-0b2", NEEDED, reach);
    let free = disk(4, "vol-0b1", NEEDED, reach);
    offer(&mut cell, &[own_disk(1, reach), free, second]);
    ticks(&mut cell, 4);
    end_owner(&mut cell, 1);
    fails(&mut cell, true);
    ticks(&mut cell, 12);
    moved_to(&cell, 1, &second, FIRST + 1);
    assert_eq!(record_of(&cell, first), None, "the failed disk stays free");
    cell.clean();
}

#[test]
fn an_unknown_status_word_stops_an_attached_disk_at_each_step_and_insufficient_data_at_none() {
    fn free(reach: Reach) -> (Cell, [DiskEntry; 3]) {
        let (mut cell, [own, first]) = attached_loss();
        offer(&mut cell, &[own, first]);
        (cell, [own, first, disk(5, "vol-0b2", NEEDED, reach)])
    }
    fn retried(reach: Reach) -> (Cell, [DiskEntry; 3]) {
        let (cell, disks) = free(reach);
        rewrite::<Receipt>(cell.store(), Key::Replacement(id(1)), |receipt| Receipt {
            phase: Phase::Issued,
            ..receipt
        });
        let made = record_of(&cell, disks[1].volume);
        assert_eq!(made, None, "premise: the create left no record");
        (cell, disks)
    }
    let stages: [(&str, Made); 4] = [
        ("ahead of the pick", free),
        ("at a create's second try", retried),
        STAGES[0],
        STAGES[1],
    ];
    let deleting = condition(ListedVolumeState::Deleting, VolumeStatus::UnknownWord);
    for (stage, made) in stages {
        for (listed, moves) in [
            (unvalued(), true),
            (unknown_word(), false),
            (deleting, false),
        ] {
            let what = format!("{listed:?}, {stage}");
            let (mut cell, [_, first, _]) = made(Reach::Attached);
            let world = &mut cell.fixture.world;
            world.volume(first.volume, listed);
            let mut rows = world.volumes.iter();
            let row = rows.find(|row| row.volume == first.volume).unwrap();
            let shown = (row.condition, row.attachments.len());
            assert_eq!(shown, (listed, 1), "{what}: premise");
            let written = single_commits(&cell, 1);
            let record = record_of(&cell, first.volume);
            ticks(&mut cell, 6);
            if moves {
                moved_to(&cell, 1, &first, FIRST + 1);
            } else {
                assert_eq!(single_commits(&cell, 1), written, "{what}");
                assert_eq!(record_of(&cell, first.volume), record, "{what}");
            }
            cell.clean();
        }
    }
}

#[test]
fn a_volume_in_state_error_under_an_unknown_status_word_counts_as_lost_and_is_no_disk_to_take() {
    let (reach, failed) = (
        Reach::Attached,
        condition(ListedVolumeState::Error, VolumeStatus::UnknownWord),
    );
    let first = named("vol-0b1");
    for (stage, made) in STAGES {
        waits_then_moves(made(reach), (stage, NoDisk::Failed(first)), |cell, on| {
            let listed = if on { failed } else { in_use() };
            cell.fixture.world.volume(first, listed);
        });
    }
    let mut cell = cell_of(&[reach, Reach::Shared]);
    let (own, free) = (own_disk(1, reach), disk(4, "vol-0b1", NEEDED, reach));
    offer(&mut cell, &[own, free]);
    ticks(&mut cell, 4);
    cell.lose(owner_of(1, HOSTS).get());
    cell.fixture.world.volume(own.volume, failed);
    ticks(&mut cell, 12);
    moved_to(&cell, 1, &free, FIRST + 1);
    cell.fixture.world.volume(volume(2), failed);
    cell.run_until(12, |cell| cell.fixture.world.provider.calls > 0);
    assert!(cell.fixture.world.provider.calls > 0, "the Shared shard's");
    cell.clean();
}

#[test]
fn an_unknown_status_word_that_stays_on_a_created_disk_leaves_the_unit_to_another_shard() {
    let (one, two) = (Reach::Attached, Reach::Instance);
    let mut cell = cell_of(&[one, two]);
    let disks = [
        own_disk(1, one),
        own_disk(2, two),
        disk(4, "vol-0b1", NEEDED, one),
        disk(5, "vol-0b2", NEEDED, two),
    ];
    let [_, _, first, second] = disks;
    offer(&mut cell, &disks);
    ticks(&mut cell, 4);
    end_owner(&mut cell, 1);
    cell.run_until(8, |cell| record_of(cell, first.volume).is_some());
    cell.fixture.world.volume(first.volume, unknown_word());
    end_owner(&mut cell, 2);
    cell.run_until(12, |cell| in_flight(cell, 2));
    assert!(in_flight(&cell, 1), "premise: both stand past Open");
    let held = |cell: &Cell| (single_commits(cell, 1), record_of(cell, first.volume));
    let before = held(&cell);
    cell.fixture.world.volume(first.volume, in_use());
    let mut waited = 0;
    while in_flight(&cell, 2) {
        let (_, outcomes) = cell.tick();
        let waits = [(Verdict::Wait(Reason::NoDisk(NoDisk::Unit)), None)];
        assert_eq!(steps_of(&outcomes, 1), waits, "tick {waited}");
        assert_eq!(held(&cell), before, "tick {waited}: one unit, one writer");
        waited += 1;
        assert!(waited < 40, "shard 2 ends its replacement");
    }
    assert!(waited > 0, "premise: shard 2 held the unit");
    moved_to(&cell, 2, &second, FIRST + 1);
    ticks(&mut cell, 6);
    moved_to(&cell, 1, &first, FIRST + 1);
    cell.clean();
}

#[test]
fn a_disk_picked_with_no_unit_leaves_its_host_s_last_slot_to_the_shard_that_holds_the_unit() {
    use crate::failover::report::Gauge;
    for scarce in ["attachments", "roles"] {
        let reach = Reach::Instance;
        let mut cell = cell_of(&[reach, Reach::Shared]);
        let own = own_disk(1, reach);
        offer(&mut cell, &[own]);
        ticks(&mut cell, 4);
        end_owner(&mut cell, 1);
        cell.fixture.world.volume(volume(2), error());
        cell.run_until(12, |cell| {
            receipt(cell, 2).is_some_and(|receipt| receipt.phase.volume().is_some())
        });
        let made = receipt(&cell, 2).unwrap().phase.volume().unwrap();
        assert!(record_of(&cell, made).unwrap().events.is_empty(), "premise");
        for number in (1..=HOSTS).filter(|&number| number != 4) {
            cell.drain(host(number));
        }
        let listing = cell.fixture.listing.as_mut().unwrap();
        match scarce {
            "attachments" => cell.fixture.headroom.attachments = Gauge::known(1, 2),
            _ => listing.host_roles_max = 1,
        }
        let free = disk(4, "vol-0b1", NEEDED, reach);
        offer(&mut cell, &[own, free]);
        cell.run_until(400, |cell| cell.shard(2).generation.get() > FIRST);
        assert_eq!(cell.shard(2).owner, host(4), "{scarce}");
        let listing = cell.fixture.listing.as_mut().unwrap();
        listing.version += 1;
        listing.host_roles_max = 10;
        ticks(&mut cell, 8);
        moved_to(&cell, 1, &free, FIRST + 1);
        cell.clean();
    }
}

#[test]
fn a_host_whose_listed_disk_a_receipt_names_takes_no_standby_role_past_its_cap() {
    let reach = Reach::Instance;
    for lead in 0..9 {
        let mut cell = cell_of(&[reach, Reach::Shared]);
        let own = own_disk(1, reach);
        offer(&mut cell, &[own]);
        cell.run_until(80, |cell| cell.shard(2).standby.is_some());
        let standby = cell.shard(2).standby.unwrap();
        let free = disk(
            if standby == host(4) { 5 } else { 4 },
            "vol-0b1",
            NEEDED,
            reach,
        );
        let kept = [free.host, standby, cell.shard(1).owner, cell.shard(2).owner];
        for number in (1..=HOSTS).filter(|&number| !kept.contains(&host(number))) {
            cell.drain(host(number));
        }
        let listing = cell.fixture.listing.as_mut().unwrap();
        listing.version += 1;
        listing.host_roles_max = 1;
        cell.lose(standby.get());
        ticks(&mut cell, lead);
        offer(&mut cell, &[own, free]);
        end_owner(&mut cell, 1);
        for tick in 0..20 {
            cell.tick();
            let census = super::actuate::census_of(cell.store()).unwrap();
            let slot = census.slot(id(2)).map(|slot| slot.host);
            let stands = [slot, cell.shard(2).standby].contains(&Some(free.host));
            let owns = record_of(&cell, free.volume).is_some();
            assert!(!(stands && owns), "lead {lead}, tick {tick}: two roles");
        }
    }
}

#[test]
fn a_held_receipt_of_a_created_disk_keeps_its_host_s_last_role_until_the_release() {
    let cases = SINGLE
        .into_iter()
        .flat_map(|reach| [(reach, false), (reach, true)]);
    for (reach, created) in cases {
        let mut cell = cell_of(&[reach, Reach::Shared]);
        let own = own_disk(1, reach);
        offer(&mut cell, &[own]);
        cell.run_until(80, |cell| cell.shard(2).standby.is_some());
        let standby = cell.shard(2).standby.unwrap();
        let number = if standby == host(4) { 5 } else { 4 };
        let free = disk(number, "vol-0b1", NEEDED, reach);
        let kept = [free.host, standby, cell.shard(1).owner, cell.shard(2).owner];
        for number in (1..=HOSTS).filter(|&number| !kept.contains(&host(number))) {
            cell.drain(host(number));
        }
        let listing = cell.fixture.listing.as_mut().unwrap();
        listing.version += 1;
        listing.host_roles_max = 1;
        offer(&mut cell, &[own, free]);
        end_owner(&mut cell, 1);
        if !created {
            let from = cell.faults.borrow().effects();
            cell.faults.borrow_mut().at = Some((from + 3, Arm::Timeout { commit: false }));
        }
        cell.run_until(12, |cell| match created {
            true => receipt(cell, 1).is_some_and(|receipt| receipt.phase.volume().is_some()),
            false => cell.restarts == 1,
        });
        let phase = receipt(&cell, 1).unwrap().phase;
        assert_eq!(phase == Phase::Issued, !created, "{reach:?}: premise");
        let made = record_of(&cell, free.volume).unwrap();
        assert!(made.events.is_empty(), "{reach:?}: premise: no event");
        let hold = |receipt: Receipt| Receipt {
            held: true,
            ..receipt
        };
        rewrite::<Receipt>(cell.store(), Key::Replacement(id(1)), hold);
        cell.lose(standby.get());
        let elsewhere = |cell: &Cell, when: &str| {
            let census = super::actuate::census_of(cell.store()).unwrap();
            let slot = census.slot(id(2)).map(|slot| slot.host);
            let roles = [slot, cell.shard(2).standby];
            assert!(
                !roles.contains(&Some(free.host)),
                "{reach:?}, created {created}: {when}"
            );
        };
        for _ in 0..40 {
            cell.tick();
            elsewhere(&cell, "under the hold");
        }
        let gate = crate::failover::reconcile::OperatorRelease::diagnosed();
        let request = receipt(&cell, 1).unwrap().request;
        reconciler(cell.store())
            .release_hold(&gate, request)
            .unwrap();
        ticks(&mut cell, 6);
        moved_to(&cell, 1, &free, FIRST + 1);
        elsewhere(&cell, "behind the release");
        cell.clean();
    }
}

#[test]
fn a_loop_that_swept_ahead_of_another_s_shard_write_retires_the_volume_it_displaced() {
    for reach in SINGLE {
        let (mut cell, [own, first, _]) = created(reach);
        let mut other = Cell::open(
            &cell.fixture,
            &cell.faults,
            &cell.hook,
            &cell.after,
            &cell.bounds,
        );
        std::mem::swap(&mut cell.zone, &mut other);
        for _ in 0..4 {
            cell.survey();
        }
        std::mem::swap(&mut cell.zone, &mut other);
        let from = cell.faults.borrow().effects();
        cell.faults.borrow_mut().at = Some((from + 2, Arm::Timeout { commit: false }));
        ticks(&mut cell, 1);
        assert_eq!((cell.shard(1).active, cell.restarts), (first.volume, 1));
        assert!(!retired(&cell, own.volume), "premise: it is owed");
        cell.zone = other;
        ticks(&mut cell, 2);
        assert!(retired(&cell, own.volume), "{reach:?}");
        cell.clean();
    }
}

#[test]
fn a_shard_that_picks_no_disk_reads_no_listed_disk_s_record_past_the_sweep() {
    let reads = |cell: &mut Cell, disk: VolumeId| {
        ticks(cell, 3);
        let from = cell.fixture.world.events().len();
        ticks(cell, 5);
        let events = &cell.fixture.world.events()[from..];
        let read = |event: &&Event| **event == Event::Read(Key::Volume(disk));
        events.iter().filter(read).count()
    };
    let reach = Reach::Instance;
    let (mut cell, [_, first, second]) = created(reach);
    cell.drain(host(4));
    assert_eq!(reads(&mut cell, second.volume), 0, "a created disk");
    let made = Phase::Created(first.volume);
    assert_eq!(receipt(&cell, 1).unwrap().phase, made, "premise");

    let mut cell = cell_of(&[reach, Reach::Shared]);
    let (own, free) = (own_disk(1, reach), disk(4, "vol-0b1", NEEDED, reach));
    rewrite::<VolumeRecord>(cell.store(), Key::Volume(own.volume), |held| VolumeRecord {
        shard: Some(id(2)),
        ..held
    });
    offer(&mut cell, &[own, free]);
    ticks(&mut cell, 4);
    end_owner(&mut cell, 1);
    ticks(&mut cell, 6);
    assert_eq!(reads(&mut cell, free.volume), 0, "a claim that fails");
    assert_eq!(receipt(&cell, 1), None, "premise");
}

#[test]
fn a_correlated_hold_latches_on_a_tick_whose_writes_and_calls_another_shard_spends() {
    let reach = Reach::Attached;
    let mut cell = cell_over(&[Reach::Shared, reach], |mut config| {
        config.replacements_inflight_max = 2;
        config.writes_per_tick = 1;
        config.validate().unwrap().with_calls(1)
    });
    offer(&mut cell, &[own_disk(2, reach)]);
    ticks(&mut cell, 4);
    cell.fixture.world.volume(volume(1), error());
    impair_neighbor(&mut cell);
    cell.run_until(20, |cell| {
        receipt(cell, 1).is_some_and(|receipt| receipt.held)
    });
    cell.tick();
    let gate = crate::failover::reconcile::OperatorRelease::diagnosed();
    let request = receipt(&cell, 1).unwrap().request;
    let released = reconciler(cell.store()).release_hold(&gate, request);
    assert!(released.unwrap().value().released, "premise");
    end_owner(&mut cell, 2);
    let holds = |survey: &Survey| {
        let zone = survey.observation().zone.as_ref().unwrap();
        matches!(zone.proved.get(&id(2)), Some(Decision::Hold(Some(_))))
    };
    let mut survey = cell.survey();
    for _ in 0..20 {
        if holds(&survey) {
            break;
        }
        cell.now_us += 10 * S;
        survey = cell.survey();
    }
    assert!(holds(&survey), "premise: a correlated loss");
    let outcomes = cell.actuate(&survey);
    let made = [(Verdict::Advance, Some(Replaced::Created(Ok(()))))];
    assert_eq!(steps_of(&outcomes, 1), made, "premise: the budget is spent");
    assert!(receipt(&cell, 2).is_some_and(|receipt| receipt.held));
    cell.clean();
}

#[test]
fn a_host_below_the_era_floor_takes_no_attach_event_and_its_row_names_the_block() {
    let below = crate::failover::records::MIN_ERA - 1;
    for reach in SINGLE {
        let waits = ("an early build", NoDisk::Era(host(4)));
        waits_then_moves(marked_disk(reach), waits, |cell, on| {
            cell.fixture.eras = on.then_some((4, below)).into_iter().collect();
        });
    }
}

#[test]
fn a_queued_retirement_of_a_volume_that_names_another_shard_is_tried_once() {
    for reach in SINGLE {
        let (mut cell, own) = displaced(reach);
        let mut survey = cell.survey();
        for _ in 0..4 {
            if !cell.zone.displaced.is_empty() {
                break;
            }
            cell.actuate(&survey);
            cell.after_actuate();
            survey = cell.survey();
        }
        assert!(!cell.zone.displaced.is_empty(), "premise: a queued one");
        rewrite::<VolumeRecord>(cell.store(), Key::Volume(own), |held| VolumeRecord {
            shard: Some(id(2)),
            ..held
        });
        let written = cell.faults.borrow().effects();
        cell.actuate(&survey);
        cell.after_actuate();
        assert_eq!(cell.faults.borrow().effects(), written, "{reach:?}");
        assert!(cell.zone.displaced.is_empty(), "{reach:?}");
        ticks(&mut cell, 3);
        assert!(!retired(&cell, own), "{reach:?}");
        cell.clean();
    }
}

#[test]
fn a_created_disk_whose_record_the_survey_lacks_waits_for_the_store() {
    for reach in SINGLE {
        let (mut cell, [_, first, _]) = created(reach);
        let mut survey = cell.survey();
        let view = survey.edit().observation.zone.as_mut().unwrap();
        let records = view.shards[0].records.as_mut().unwrap().as_mut().unwrap();
        records.replacement = None;
        let outcomes = cell.actuate(&survey);
        let none = Reason::NoDisk(NoDisk::Unread(first.volume));
        let waits = [(Verdict::Wait(none), None)];
        assert_eq!(steps_of(&outcomes, 1), waits, "{reach:?}");
        assert_eq!(cell.shard(1).generation.get(), FIRST, "{reach:?}");
    }
}

#[test]
fn a_host_under_a_move_reads_as_a_wait_for_its_attacher() {
    for reach in SINGLE {
        let (mut cell, [_, first, _]) = created(reach);
        cell.fixture.stated.insert(4, instance(99));
        let (_, outcomes) = ticks(&mut cell, 2).pop().unwrap();
        let waits = [(Verdict::Wait(Reason::Attacher), None)];
        assert_eq!(steps_of(&outcomes, 1), waits, "{reach:?}");
        assert_eq!(cell.shard(1).generation.get(), FIRST, "{reach:?}");
        cell.fixture.stated.remove(&4);
        ticks(&mut cell, 3);
        moved_to(&cell, 1, &first, FIRST + 1);
        cell.clean();
    }
}

#[test]
fn a_release_behind_the_survey_counts_no_hold() {
    let (mut cell, [own, free]) = attached_loss();
    impair_neighbor(&mut cell);
    let mut survey = cell.survey();
    let claims = |survey: &Survey| {
        let zone = survey.observation().zone.as_ref().unwrap();
        let records = zone.shards[0].records.as_ref().unwrap().as_ref().unwrap();
        drive(zone, records) == Some(Drive::Claim { held: true })
    };
    for _ in 0..6 {
        if claims(&survey) {
            break;
        }
        cell.actuate(&survey);
        cell.after_actuate();
        survey = cell.survey();
    }
    assert!(claims(&survey), "premise: the survey latches the hold");
    rewrite::<Receipt>(cell.store(), Key::Replacement(id(1)), |receipt| Receipt {
        released: true,
        ..receipt
    });
    let request = receipt(&cell, 1).unwrap().request;
    let outcomes = cell.actuate(&survey);
    let decided = Replaced::Decided(Decision::Provision(request));
    assert_eq!(steps_of(&outcomes, 1), [(Verdict::Advance, Some(decided))]);
    cell.after_actuate();
    offer(&mut cell, &[own, free]);
    ticks(&mut cell, 6);
    moved_to(&cell, 1, &free, FIRST + 1);
    cell.clean();
}

#[test]
fn a_created_disk_whose_record_reads_retired_is_given_up_on_a_live_host() {
    for reach in SINGLE {
        let (mut cell, disks) = created(reach);
        rewrite::<VolumeRecord>(cell.store(), Key::Volume(disks[1].volume), |held| {
            VolumeRecord {
                state: VolumeState::Retired,
                ..held
            }
        });
        given_up(&mut cell, disks, "a retired record");
    }
}

#[test]
fn a_loop_whose_list_is_a_tick_old_gives_up_no_disk_that_the_next_list_holds() {
    for reach in SINGLE {
        let (mut cell, [own, first, second]) = created(reach);
        let made = record_of(&cell, first.volume);
        for restarts in [false, true] {
            offer(&mut cell, &[own, second]);
            if restarts {
                cell.restart();
            }
            let (survey, outcomes) = cell.tick();
            let phase = Phase::Created(first.volume);
            let blocked = (replacing(phase).0, Some(Blocker::NoEligibleHost));
            let none = Reason::NoDisk(NoDisk::Unlisted(first.volume));
            let waits = [(Verdict::Wait(none), None)];
            if !restarts {
                assert_eq!(row(&survey, 1), blocked, "{reach:?}");
                assert_eq!(steps_of(&outcomes, 1), waits, "{reach:?}");
            }
            assert_eq!(
                record_of(&cell, first.volume),
                made,
                "{reach:?}, {restarts}"
            );
            cell.drain(host(4));
            offer(&mut cell, &[own, first, second]);
            cell.tick();
            cell.list(
                host(4),
                crate::failover::zone_loop::directory::DirectoryState::Active,
            );
            assert_eq!(
                record_of(&cell, first.volume),
                made,
                "{reach:?}, {restarts}"
            );
        }
        offer(&mut cell, &[own, second]);
        ticks(&mut cell, 1);
        assert!(!retired(&cell, first.volume), "{reach:?}: one list");
        ticks(&mut cell, 1);
        assert!(retired(&cell, first.volume), "{reach:?}: two in a row");
        ticks(&mut cell, 6);
        moved_to(&cell, 1, &second, FIRST + 1);
        cell.clean();
    }
}

#[test]
fn a_disk_with_no_record_that_another_shard_s_record_names_is_passed_over() {
    for reach in SINGLE {
        let mut cell = cell_of(&[reach, Reach::Shared]);
        let disks = [
            own_disk(1, reach),
            disk(4, "vol-0b1", NEEDED, reach),
            disk(5, "vol-0b2", NEEDED, reach),
        ];
        offer(&mut cell, &disks);
        ticks(&mut cell, 4);
        end_owner(&mut cell, 1);
        cell.run_until(8, |cell| receipt(cell, 1).is_some());
        let picked = |cell: &mut Cell| cell.survey().plan().picks.get(&id(1)).copied();
        assert_eq!(picked(&mut cell), Some(Ok(disks[1])), "{reach:?}: premise");
        rewrite::<ShardRecord>(cell.store(), Key::Shard(id(2)), |record| ShardRecord {
            active: disks[1].volume,
            ..record
        });
        assert_eq!(picked(&mut cell), Some(Ok(disks[2])), "{reach:?}");
    }
}

type Listing = fn(&mut Cell, bool);

const UNREAD: [(&str, Listing); 2] = [
    ("failed", |cell, on| cell.fixture.world.faults.volumes = on),
    ("late", |cell, on| cell.fixture.world.faults.late.1 = on),
];

fn faults_of(first: VolumeId) -> [(&'static str, NoDisk, Listing); 4] {
    assert_eq!(first, named("vol-0b1"));
    [
        ("error", NoDisk::Failed(first), |cell, on| {
            let condition = if on { error() } else { in_use() };
            cell.fixture.world.volume(named("vol-0b1"), condition);
        }),
        ("an unknown word", NoDisk::Failed(first), |cell, on| {
            let condition = if on { unknown_word() } else { in_use() };
            cell.fixture.world.volume(named("vol-0b1"), condition);
        }),
        ("detached", NoDisk::Elsewhere(first), |cell, on| {
            let (world, volume) = (&mut cell.fixture.world, named("vol-0b1"));
            match on {
                true => world.detach(volume, instance(4)),
                false => world.attach(volume, instance(4)),
            }
        }),
        ("a third instance", NoDisk::Elsewhere(first), |cell, on| {
            let (world, volume) = (&mut cell.fixture.world, named("vol-0b1"));
            match on {
                true => world.attach(volume, instance(6)),
                false => world.detach(volume, instance(6)),
            }
        }),
    ]
}

#[test]
fn one_unread_listing_in_the_middle_of_a_wait_writes_nothing_and_the_wait_goes_on_behind_it() {
    let unlisted = [(Verdict::Wait(Reason::Unlisted), None)];
    for (listing, unread) in UNREAD {
        for (what, waits, fault) in faults_of(named("vol-0b1")) {
            let what = format!("{what}, a {listing} listing");
            let (mut cell, [own, first, _]) = created(Reach::Attached);
            fault(&mut cell, true);
            let step = [(Verdict::Wait(Reason::NoDisk(waits)), None)];
            let blocked = |blocker| (replacing(Phase::Created(first.volume)).0, blocker);
            let (survey, outcomes) = ticks(&mut cell, 3).pop().unwrap();
            assert_eq!(row(&survey, 1), blocked(waits.blocker()), "{what}");
            assert_eq!(steps_of(&outcomes, 1), step, "{what}");
            let (made, written) = (record_of(&cell, first.volume), single_commits(&cell, 1));
            unread(&mut cell, true);
            let (survey, outcomes) = cell.tick();
            let unread_row = blocked(Some(Blocker::ControlPlaneUnavailable));
            assert_eq!(row(&survey, 1), unread_row, "{what}");
            assert_eq!(steps_of(&outcomes, 1), unlisted, "{what}");
            unread(&mut cell, false);
            let (survey, outcomes) = cell.tick();
            assert_eq!(
                row(&survey, 1),
                blocked(waits.blocker()),
                "{what}, behind it"
            );
            assert_eq!(steps_of(&outcomes, 1), step, "{what}, behind it");
            assert_eq!(record_of(&cell, first.volume), made, "{what}");
            assert_eq!(single_commits(&cell, 1), written, "{what}");
            fault(&mut cell, false);
            ticks(&mut cell, 4);
            moved_to(&cell, 1, &first, FIRST + 1);
            assert!(retired(&cell, own.volume), "{what}");
            cell.clean();
        }
    }
}

#[test]
fn a_free_disk_is_passed_over_on_a_tick_with_no_whole_listing() {
    for (listing, unread) in UNREAD {
        let (mut cell, [own, free]) = attached_loss();
        offer(&mut cell, &[own, free]);
        cell.fixture.world.volume(free.volume, error());
        unread(&mut cell, true);
        let (survey, outcomes) = cell.tick();
        let open = replacing(Phase::Open).0;
        let blocked = (open, Some(Blocker::ControlPlaneUnavailable));
        assert_eq!(row(&survey, 1), blocked, "{listing}");
        let waits = [(Verdict::Wait(Reason::NoDisk(NoDisk::Unsurveyed)), None)];
        assert_eq!(steps_of(&outcomes, 1), waits, "{listing}");
        unread(&mut cell, false);
        let (survey, _) = ticks(&mut cell, 3).pop().unwrap();
        let blocked = (open, Some(Blocker::NoEligibleHost));
        assert_eq!(row(&survey, 1), blocked, "{listing}: it lists error");
        assert_eq!(record_of(&cell, free.volume), None, "{listing}");
        cell.fixture.world.volume(free.volume, in_use());
        ticks(&mut cell, 6);
        moved_to(&cell, 1, &free, FIRST + 1);
        cell.clean();
    }
}

#[test]
fn the_move_of_an_attached_shard_takes_one_tick_longer_behind_one_unread_listing() {
    let left = |cell: &mut Cell| {
        let mut count = 0;
        while cell.shard(1).generation.get() == FIRST {
            cell.tick();
            count += 1;
            assert!(count < 20, "the shard moves");
        }
        count
    };
    for (stage, make) in STAGES {
        for (listing, unread) in UNREAD {
            for (reach, longer) in [(Reach::Attached, 1), (Reach::Instance, 0)] {
                let whole = left(&mut make(reach).0);
                let (mut cell, [_, first, _]) = make(reach);
                unread(&mut cell, true);
                cell.tick();
                unread(&mut cell, false);
                let held = usize::from(cell.shard(1).generation.get() == FIRST);
                let count = 1 + held * left(&mut cell);
                assert_eq!(count, whole + longer, "{reach:?}, {listing}, {stage}");
                moved_to(&cell, 1, &first, FIRST + 1);
                cell.clean();
            }
        }
    }
}

#[test]
fn one_unread_listing_hands_the_unit_of_an_attached_shard_to_no_other_shard() {
    let (one, two) = (Reach::Attached, Reach::Instance);
    for (listing, unread) in UNREAD {
        for issued in [false, true] {
            let what = format!("a {listing} listing, issued {issued}");
            let mut cell = cell_with(&[one, two], 2);
            let listed = [
                own_disk(1, one),
                own_disk(2, two),
                disk(4, "vol-0b1", NEEDED, one),
                disk(5, "vol-0b2", NEEDED, two),
                disk(6, "vol-0b3", NEEDED, one),
            ];
            let [_, _, first, second, third] = listed;
            offer(&mut cell, &listed);
            ticks(&mut cell, 4);
            end_owner(&mut cell, 1);
            cell.run_until(12, |cell| in_flight(cell, 1));
            cell.drain(host(4));
            end_owner(&mut cell, 2);
            cell.run_until(12, |cell| in_flight(cell, 2));
            assert!(in_flight(&cell, 1), "{what}: premise");
            cell.list(
                host(4),
                crate::failover::zone_loop::directory::DirectoryState::Active,
            );
            let mut config = config_of(8);
            config.loss_ticks = 3;
            cell.bounds = config.validate().unwrap();
            cell.restart();
            for _ in 0..3 {
                cell.survey();
                cell.now_us += 10 * S;
            }
            if issued {
                rewrite::<VolumeRecord>(cell.store(), Key::Volume(first.volume), |held| {
                    VolumeRecord {
                        state: VolumeState::Retired,
                        ..held
                    }
                });
                rewrite::<Receipt>(cell.store(), Key::Replacement(id(1)), |receipt| Receipt {
                    attempt: 2,
                    phase: Phase::Issued,
                    ..receipt
                });
            }
            let made = record_of(&cell, second.volume);
            unread(&mut cell, true);
            let (_, outcomes) = cell.tick();
            let waits = [(Verdict::Wait(Reason::NoDisk(NoDisk::Unit)), None)];
            assert_eq!(steps_of(&outcomes, 2), waits, "{what}");
            assert_eq!(record_of(&cell, second.volume), made, "{what}");
            unread(&mut cell, false);
            ticks(&mut cell, 16);
            let to = if issued { third } else { first };
            moved_to(&cell, 1, &to, FIRST + 1);
            moved_to(&cell, 2, &second, FIRST + 1);
            cell.clean();
        }
    }
}

#[test]
fn a_loss_at_the_last_generation_reads_exhausted_and_no_tick_writes() {
    for reach in SINGLE {
        let mut cell = cell_of(&[reach]);
        let last = crate::net::ownership::ShardGeneration::new(u32::MAX.into()).unwrap();
        rewrite::<ShardRecord>(cell.store(), Key::Shard(id(1)), |record| ShardRecord {
            generation: last,
            ..record
        });
        let free = disk(4, "vol-0b1", NEEDED, reach);
        offer(&mut cell, &[own_disk(1, reach), free]);
        ticks(&mut cell, 4);
        let written = single_commits(&cell, 1);
        end_owner(&mut cell, 1);
        let (survey, outcomes) = ticks(&mut cell, 12).pop().unwrap();
        let exhausted = (
            ShardState::ReplacementExhausted,
            Some(Blocker::ReplacementExhausted),
        );
        assert_eq!(row(&survey, 1), exhausted, "{reach:?}");
        assert_eq!(steps_of(&outcomes, 1), [], "{reach:?}");
        assert_eq!(single_commits(&cell, 1), written, "{reach:?}");
        assert_eq!(receipt(&cell, 1), None, "{reach:?}");
        assert_eq!(record_of(&cell, free.volume), None, "{reach:?}");
        let survey = cell.survey();
        let evidence = cell.zone.evidence(&survey, id(1)).expect("the loss");
        let gate = StandbyGate::qualified();
        let claimed = reconciler(cell.store()).claim(&gate, id(1), &evidence);
        assert_eq!(claimed.err(), Some(ReconcileError::Exhausted), "{reach:?}");
        assert_eq!(single_commits(&cell, 1), written, "{reach:?}");
    }
}

fn exhausted_tick(
    cell: &mut Cell,
    own: Option<VolumeEntry>,
) -> ((ShardState, Option<Blocker>), u32, HostEvidence) {
    let owner = owner_of(1, HOSTS).get();
    for number in 1..=cell.fixture.hosts {
        if !cell.silent.contains(&number) {
            let entries = own.filter(|_| number == owner);
            cell.fixture.publish(number, entries.as_slice());
        }
    }
    let directory = Ok(cell.fixture.directory());
    let tick = (cell.zone).tick(directory, &mut cell.fixture.world, cell.now_us);
    cell.now_us += 10 * S;
    let counted = tick.part.blockers[Blocker::ReplacementExhausted.position()];
    let zone = tick
        .survey
        .observation()
        .zone
        .as_ref()
        .expect("a read zone");
    let mut hosts = zone.hosts.iter();
    let view = hosts.find(|view| view.entry.host == host(owner)).unwrap();
    (row(&tick.survey, 1), counted, view.verdict)
}

#[test]
fn an_exhausted_shard_of_single_reach_keeps_its_row_and_its_count_while_no_tick_judges_its_instance()
 {
    let mut cell = cell_of(&[Reach::Instance]);
    let last = ShardGeneration::new(u64::from(u32::MAX) - 1).unwrap();
    rewrite::<ShardRecord>(cell.store(), Key::Shard(id(1)), |record| ShardRecord {
        generation: last,
        ..record
    });
    offer(&mut cell, &[own_disk(1, Reach::Instance)]);
    ticks(&mut cell, 4);
    end_owner(&mut cell, 1);
    let ticked = |cell: &mut Cell| {
        let (read, counted, _) = exhausted_tick(cell, None);
        (read, counted)
    };
    let exhausted = (
        ShardState::ReplacementExhausted,
        Some(Blocker::ReplacementExhausted),
    );
    let listed = (0..12).map(|_| ticked(&mut cell)).last();
    assert_eq!(
        listed,
        Some((exhausted, 1)),
        "the listing shows the bound instance terminated"
    );
    cell.fixture.world.faults.instances = true;
    assert_eq!(
        ticked(&mut cell),
        (exhausted, 1),
        "the instance listing fails"
    );
    assert_eq!(
        ticked(&mut cell),
        (exhausted, 1),
        "the instance listing fails again"
    );
    cell.fixture.world.faults.instances = false;
    cell.fixture.world.faults.late.0 = true;
    assert_eq!(
        ticked(&mut cell),
        (exhausted, 1),
        "the instance listing is late"
    );
    cell.fixture.world.faults.late.0 = false;
    cell.faults.borrow_mut().unread = Some(Key::Shard(id(1)));
    let (unread, _) = ticked(&mut cell);
    assert_eq!(
        unread.1,
        Some(Blocker::StoreUnavailable),
        "the record is unread"
    );
    cell.faults.borrow_mut().unread = None;
    cell.fixture.world.faults.instances = true;
    assert_eq!(
        ticked(&mut cell),
        (exhausted, 1),
        "no listing behind the unread record"
    );
    cell.fixture.world.faults.instances = false;
    assert_eq!(
        ticked(&mut cell),
        (exhausted, 1),
        "the listing shows the instance terminated again"
    );
    let owner = instance(owner_of(1, HOSTS).get());
    let mut rows = cell.fixture.world.instances.iter_mut();
    rows.find(|row| row.instance == owner).unwrap().state = InstanceState::Running;
    let (running, counted) = ticked(&mut cell);
    assert_ne!(running, exhausted, "the listing shows the instance running");
    assert_eq!(counted, 0, "the listing shows the instance running");
    cell.fixture.world.faults.instances = true;
    let (unlisted, counted) = ticked(&mut cell);
    assert_ne!(
        unlisted, exhausted,
        "no listing behind a row that read another state"
    );
    assert_eq!(
        counted, 0,
        "no listing behind a row that read another state"
    );
}

#[test]
fn an_exhausted_shard_whose_owner_is_parked_keeps_its_row_and_its_count_while_no_tick_judges_the_park()
 {
    let exhausted = (
        ShardState::ReplacementExhausted,
        Some(Blocker::ReplacementExhausted),
    );
    for reach in SINGLE {
        let mut cell = cell_of(&[reach]);
        let last = ShardGeneration::new(u64::from(u32::MAX) - 1).unwrap();
        rewrite::<ShardRecord>(cell.store(), Key::Shard(id(1)), |record| ShardRecord {
            generation: last,
            ..record
        });
        offer(&mut cell, &[own_disk(1, reach)]);
        let own = Some(parked(&cell, Metadata::OtherDevice));
        let settled = (0..34).map(|_| exhausted_tick(&mut cell, own)).last();
        assert_eq!(
            settled,
            Some((exhausted, 1, HostEvidence::Live)),
            "{reach:?}: the live owner's entry reads parked and refused past the dwell"
        );
        cell.fixture.world.faults.volumes = true;
        assert_eq!(
            exhausted_tick(&mut cell, own),
            (exhausted, 1, HostEvidence::Live),
            "{reach:?}: the volume listing fails"
        );
        cell.fixture.world.faults.volumes = false;
        cell.fixture.world.faults.late.1 = true;
        assert_eq!(
            exhausted_tick(&mut cell, own),
            (exhausted, 1, HostEvidence::Live),
            "{reach:?}: the volume listing is late"
        );
        cell.fixture.world.faults.late.1 = false;
        let owner = host(owner_of(1, HOSTS).get());
        cell.fixture.world.faults.reports.insert(owner);
        let unread: Vec<_> = (0..5).map(|_| exhausted_tick(&mut cell, own)).collect();
        for (tick, &(read, counted, _)) in unread.iter().enumerate() {
            let what = format!("{reach:?}: the owner's report is unread, tick {tick}");
            assert_eq!((read, counted), (exhausted, 1), "{what}");
        }
        assert_eq!(
            unread.last().map(|read| read.2),
            Some(HostEvidence::Unknown),
            "{reach:?}: premise: the unread host leaves its verdict unknown"
        );
        cell.fixture.world.faults.reports.clear();
        assert_eq!(
            exhausted_tick(&mut cell, own),
            (exhausted, 1, HostEvidence::Live),
            "{reach:?}: the owner's report reads again"
        );
        let (served, counted, verdict) = exhausted_tick(&mut cell, None);
        assert_eq!(verdict, HostEvidence::Live, "{reach:?}: the park ended");
        assert_ne!(served, exhausted, "{reach:?}: the park ended");
        assert_eq!(counted, 0, "{reach:?}: the park ended");
        cell.fixture.world.faults.volumes = true;
        let (unlisted, counted, _) = exhausted_tick(&mut cell, None);
        let what = format!("{reach:?}: no volume listing behind a row that read another state");
        assert_ne!(unlisted, exhausted, "{what}");
        assert_eq!(counted, 0, "{what}");
    }
}

fn shard_commits(cell: &Cell) -> usize {
    cell.store().0.borrow().commit_count(&Key::Shard(id(1)))
}

fn held_errors(cell: &Cell) -> u32 {
    use crate::failover::report::alarm_tests::controls::slot;
    use crate::failover::report::status::{STEP_ERRORS, StepError};
    cell.zone.telemetry.events.errors[slot(STEP_ERRORS, StepError::Held)]
}

fn write_in_flight(cell: &Cell, to: VolumeId) {
    use crate::storage::store::sim::{AsReconciler, Point, hooked};
    let armed = cell.store().clone();
    let parks = move || armed.schedule(Arm::Hold);
    let hook = hooked(cell.store(), Key::Shard(id(1)), Point::BeforeWrite, parks);
    let client = Client::open(AsReconciler(hook), MemLog::default()).unwrap();
    let parked = Reconciler::new(client).supersede(&StandbyGate::qualified(), id(1), to);
    let unknown = ReconcileError::Store(crate::storage::store::StoreError::Unknown);
    assert_eq!(parked.map(drop), Err(unknown), "premise");
}

fn refused_in_flight(cell: &Cell) {
    use crate::storage::store::{Outcome as Written, Refusal};
    let landed = cell.store().release();
    assert_eq!(landed, [Written::NotCommitted(Refusal::Condition)]);
}

fn held_row(cell: &mut Cell) {
    let held = (ShardState::ReplacementHeld, Some(Blocker::CorrelatedHold));
    assert_eq!(row(&cell.survey(), 1), held);
}

#[test]
fn a_hold_that_the_claim_latches_at_created_refuses_a_shard_write_in_flight_and_is_barred_once() {
    let (mut cell, [own, first, _]) = created(Reach::Attached);
    write_in_flight(&cell, first.volume);
    impair_neighbor(&mut cell);
    let before = shard_commits(&cell);
    let outcomes = cell.tick().1;
    let held = receipt(&cell, 1).unwrap();
    assert_eq!(
        (held.held, held.phase),
        (true, Phase::Created(first.volume))
    );
    let decided = Replaced::Decided(Decision::Hold(Some(held.request)));
    let waits = [(Verdict::Wait(Reason::Held), Some(decided))];
    assert_eq!(steps_of(&outcomes, 1), waits);
    assert_eq!(shard_commits(&cell), before + 1, "the barrier");
    refused_in_flight(&cell);
    ticks(&mut cell, 3);
    assert_eq!(
        shard_commits(&cell),
        before + 1,
        "a barrier the loop saw land"
    );
    assert_eq!(cell.shard(1).active, own.volume);
    held_row(&mut cell);
    cell.clean();
}

#[test]
fn a_loop_repeats_the_barrier_of_a_hold_at_created_until_it_sees_it_land() {
    let (mut cell, [own, first, _]) = created(Reach::Attached);
    write_in_flight(&cell, first.volume);
    impair_neighbor(&mut cell);
    let before = shard_commits(&cell);
    cell.faults.borrow_mut().unwritten.push(Key::Shard(id(1)));
    let outcomes = cell.tick().1;
    let unknown = [(Verdict::Wait(Reason::Unknown), None)];
    assert_eq!(steps_of(&outcomes, 1), unknown, "a hold with no barrier");
    let held = receipt(&cell, 1).unwrap();
    assert_eq!(
        (held.held, held.phase),
        (true, Phase::Created(first.volume))
    );
    cell.restart();
    cell.tick();
    assert!(cell.zone.hold_barred.is_empty(), "a lost write-back");
    assert_eq!(shard_commits(&cell), before);
    cell.faults.borrow_mut().unwritten.clear();
    cell.tick();
    assert_eq!(shard_commits(&cell), before + 1, "the barrier lands");
    refused_in_flight(&cell);
    ticks(&mut cell, 3);
    assert_eq!(
        shard_commits(&cell),
        before + 1,
        "a barrier the loop saw land"
    );
    cell.restart();
    ticks(&mut cell, 3);
    assert_eq!(shard_commits(&cell), before + 2, "a loop with empty memory");
    assert_eq!(cell.shard(1).active, own.volume);
    held_row(&mut cell);
    cell.clean();
}

#[test]
fn a_hold_at_created_whose_write_back_loses_to_the_shard_write_in_flight_is_lost_by_name() {
    use crate::storage::store::Outcome as Written;
    for (case, left) in [("the claim's latch", false), ("the barrier pass", true)] {
        let (mut cell, [_, first, _]) = created(Reach::Attached);
        write_in_flight(&cell, first.volume);
        impair_neighbor(&mut cell);
        if left {
            rewrite::<Receipt>(cell.store(), Key::Replacement(id(1)), |receipt| Receipt {
                held: true,
                ..receipt
            });
        }
        let released = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let (seen, store) = (released.clone(), cell.store().clone());
        let lands: Box<dyn FnOnce()> = Box::new(move || seen.borrow_mut().extend(store.release()));
        *cell.hook.borrow_mut() = Some((Key::Shard(id(1)), lands));
        let counted = held_errors(&cell);
        let outcomes = cell.tick().1;
        assert!(
            matches!(released.borrow()[..], [Written::Committed(_)]),
            "{case}: the write in flight commits ahead of the write-back"
        );
        moved_to(&cell, 1, &first, FIRST + 1);
        assert!(receipt(&cell, 1).unwrap().held, "{case}");
        let lost = (Verdict::Alarm(Reason::Step(ReconcileError::HoldLost)), None);
        assert!(
            steps_of(&outcomes, 1).contains(&lost),
            "{case}: {outcomes:?}"
        );
        assert_eq!(held_errors(&cell), counted + 1, "{case}: counted once");
        assert!(cell.zone.hold_barred.is_empty(), "{case}");
        let outcomes = cell.tick().1;
        assert!(!steps_of(&outcomes, 1).contains(&lost), "{case}");
        assert_eq!(held_errors(&cell), counted + 1, "{case}");
    }
}

#[test]
fn a_build_that_writes_no_judged_tenure_alarms_at_each_claim_of_an_ended_owner_and_writes_nothing()
{
    use crate::failover::loss::WriterHeld;
    use crate::failover::records::SuccessorRule;
    use crate::storage::store::StoreError;

    let refused = ReconcileError::Store(StoreError::Successor(SuccessorRule::State));
    let alarm = (Verdict::Alarm(Reason::Step(refused)), None);
    for reach in SINGLE {
        let mut cell = cell_of(&[reach, Reach::Shared]);
        let (own, free) = (own_disk(1, reach), disk(4, "vol-0b1", NEEDED, reach));
        offer(&mut cell, &[own, free]);
        ticks(&mut cell, 4);
        end_owner(&mut cell, 1);
        let before = single_commits(&cell, 1);
        let held = WriterHeld::judged();
        let run = ticks(&mut cell, 8);
        drop(held);
        let claims: Vec<_> = (run.iter())
            .flat_map(|(_, outcomes)| steps_of(outcomes, 1))
            .collect();
        assert!(!claims.is_empty(), "{reach:?}: premise, a tick claims");
        assert!(
            claims.iter().all(|step| *step == alarm),
            "{reach:?}: {claims:?}"
        );
        assert_eq!(
            single_commits(&cell, 1),
            before,
            "{reach:?}: the shard, its receipt and its volume take no write"
        );
        assert_eq!(receipt(&cell, 1), None, "{reach:?}");
        let last = &run.last().unwrap().0;
        assert_eq!(row(last, 1), replacing(Phase::Open), "{reach:?}");

        ticks(&mut cell, 8);
        moved_to(&cell, 1, &free, FIRST + 1);
        cell.clean();
    }
}
