use std::cell::RefCell;
use std::rc::Rc;

use super::flip::{FlipRefusal, superseded};
use super::loss::tests::single_reach::{self as evidence_of, committed, single};
use super::loss::tests::{Plant, with_plant};
use super::loss::{
    CreateError, Evidence, JudgedTenure, ListedLayout, Phase, Provider, Receipt,
    Request as Replacement, SettleError,
};
use super::reconcile::{AttachRecorded, ReconcileError, Reconciler, StandbyGate};
use super::records::{
    Ancestry, EventKind, Execution, Host, LabelState, Layout, LayoutRefusal, NamedCheckpoint,
    Namespace, Reach, Record, ShardRecord, SuccessorRule, Suffix, TenureBinding, VolumeId,
    VolumeRecord, VolumeState,
};
use super::retire::Target;
use crate::failover::attachments::{InstanceId, Unlisted};
use crate::host::duties::tests::rewrite;
use crate::net::ownership::{Shard, ShardGeneration};
use crate::storage::store::sim::{
    Arm, AsReconciler, MemLog, Point, Recorder, Request, Shared, hooked,
};
use crate::storage::store::{
    Client, Flipped, Item, Key, Outcome, Refusal, Store, StoreError, Unavailable, Write,
};
use crate::storage::store_tests::{client, record, shard, stored};

fn binding(execution: &[u8; 8]) -> TenureBinding {
    TenureBinding {
        instance: InstanceId::new("i-0123456789abcdef0").unwrap(),
        execution: Execution::new(*execution),
    }
}

fn populated(reach: Reach) -> ShardRecord {
    let base = single(reach);
    let named = NamedCheckpoint {
        slot: 1,
        session: (base.generation.get() << 32) | 2,
        capture: 1,
        units: 4,
    };
    ShardRecord {
        checkpoint: Some(named),
        cut: 9,
        ancestry: Ancestry::new(&[Suffix {
            session: named.session,
            start: 9,
            certified: 12,
            end: 12,
        }])
        .unwrap(),
        ..base
    }
}

fn store_of(held: ShardRecord) -> Shared {
    crate::failover::single_reach::tests::created(held, |shared| {
        let store = Shared::new();
        client(&store).create_shard(shared).unwrap();
        store
    })
}

fn reconciler(store: &Shared) -> Reconciler<Shared, MemLog> {
    Reconciler::new(client(store))
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Disk {
    pub(crate) volume: VolumeId,
    pub(crate) host: Host,
    pub(crate) era: u32,
    pub(crate) instance: InstanceId,
}

fn successor(volume: &str) -> Disk {
    Disk {
        volume: VolumeId::new(volume).unwrap(),
        host: record().owner,
        era: crate::failover::fresh::tests::volume_record().events[0].era,
        instance: instance(),
    }
}

fn instance() -> InstanceId {
    InstanceId::new("i-0fedcba9876543210").unwrap()
}

struct Zone<'a> {
    store: &'a Shared,
    shard: Shard,
    disks: &'a [Disk],
    lost: &'a [VolumeId],
}

fn zone<'a>(store: &'a Shared, disks: &'a [Disk]) -> Zone<'a> {
    Zone {
        store,
        shard: shard(),
        disks,
        lost: &[],
    }
}

struct Pick<'a>(&'a Zone<'a>);

impl Provider for Pick<'_> {
    fn create(&mut self, _token: &str, layout: Layout) -> Result<VolumeId, CreateError> {
        let Zone {
            store,
            shard,
            disks,
            lost,
        } = *self.0;
        let held = |disk: &&Disk| {
            let held = store.0.borrow();
            let item = held.current(&Key::Volume(disk.volume));
            item.map(|item| VolumeRecord::decode(&item.value).unwrap())
        };
        let adoptable = |disk: &&Disk| {
            held(disk).is_some_and(|held| {
                (held.state, held.shard, held.layout, held.events.len())
                    == (VolumeState::Provisioning, Some(shard), layout, 0)
            })
        };
        let live = || disks.iter().filter(|disk| !lost.contains(&disk.volume));
        let free = || live().find(|disk| held(disk).is_none());
        let picked = live().find(adoptable).or_else(free);
        picked.map(|disk| disk.volume).ok_or(CreateError::Unknown)
    }

    fn read_volume(&mut self, volume: VolumeId) -> Result<ListedLayout, Unlisted> {
        Ok(ListedLayout {
            units: super::zone_loop::tests::world::UNITS,
            layout: Some(volume_now(self.0.store, volume).layout),
        })
    }
}

pub(crate) fn replace(
    store: &Shared,
    evidence: &Evidence,
    disk: Disk,
) -> Result<Option<Flipped>, ReconcileError> {
    let gate = StandbyGate::qualified();
    let client = Client::open(AsReconciler(store.clone()), MemLog::default()).unwrap();
    let mut steps = Reconciler::new(client);
    if steps.claim(&gate, shard(), evidence)?.is_none() {
        return Ok(None);
    }
    steps.create_replacement(&gate, shard(), 0, &mut Pick(&zone(store, &[disk])))?;
    steps.record_attach_bound(shard(), disk.volume, (disk.host, disk.era), disk.instance)?;
    Ok(Some(steps.supersede(&gate, shard(), disk.volume)?))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Turn {
    Went,
    Rests,
}

fn turn<S: Store>(
    steps: &mut Reconciler<S, MemLog>,
    zone: &Zone<'_>,
    evidence: Option<&Evidence>,
) -> Result<Turn, ReconcileError> {
    let gate = StandbyGate::qualified();
    let at = zone.shard;
    let record = *steps.read::<ShardRecord>(Key::Shard(at))?.value();
    let receipt = match steps.read::<Receipt>(Key::Replacement(at)) {
        Err(StoreError::Absent) => None,
        read => Some(read?.into_value()),
    };
    let Some(receipt) = receipt.filter(|receipt| stands(receipt, &record)) else {
        if let Some(evidence) = evidence
            && steps.claim(&gate, at, evidence)?.is_some()
        {
            return Ok(Turn::Went);
        }
        let listed = zone.disks.iter().map(|disk| disk.volume);
        for volume in listed.chain([first(at)]) {
            match steps.retire(at, volume) {
                Ok(_)
                | Err(
                    ReconcileError::Named
                    | ReconcileError::Conflict
                    | ReconcileError::ForeignVolume
                    | ReconcileError::Store(StoreError::Absent),
                ) => {}
                Err(error) => return Err(error),
            }
        }
        return Ok(Turn::Rests);
    };
    let Phase::Created(volume) = receipt.phase else {
        steps.create_replacement(&gate, at, 0, &mut Pick(zone))?;
        return Ok(Turn::Went);
    };
    let held = steps
        .read::<VolumeRecord>(Key::Volume(volume))?
        .into_value();
    if held.state == VolumeState::Retired || zone.lost.contains(&volume) {
        let retired = match held.state {
            VolumeState::Retired => steps.retire(at, volume)?,
            _ => steps.retire_created(&gate, &receipt)?,
        };
        steps.abandon(&gate, at, &receipt, &retired, 0, false)?;
        return Ok(Turn::Went);
    }
    let disk = zone.disks.iter().find(|disk| disk.volume == volume);
    let disk = disk.expect("premise: each caller lists the volume that a receipt records");
    steps.record_attach_bound(at, volume, (disk.host, disk.era), disk.instance)?;
    steps.supersede(&gate, at, volume)?;
    steps.retire(at, record.active)?;
    Ok(Turn::Rests)
}

fn run<S: Store>(
    steps: &mut Reconciler<S, MemLog>,
    zone: &Zone<'_>,
    evidence: Option<&Evidence>,
) -> Result<(), ReconcileError> {
    for _ in 0..8 {
        if turn(steps, zone, evidence)? == Turn::Rests {
            return Ok(());
        }
    }
    panic!("a caller rests within eight turns");
}

fn stands(receipt: &Receipt, record: &ShardRecord) -> bool {
    receipt.request.generation.get() == record.generation.get() + 1
        && receipt.judged == Some(judged(record))
}

fn judged(record: &ShardRecord) -> JudgedTenure {
    JudgedTenure {
        owner: record.owner,
        attempts: record.attempts,
        committed: (record.label).is_some_and(|label| label.state == LabelState::Committed),
    }
}

fn first(shard: Shard) -> VolumeId {
    match shard == record().shard {
        true => record().active,
        false => VolumeId::new("vol-0e").unwrap(),
    }
}

fn shard_at(store: &Shared, at: Shard) -> ShardRecord {
    let held = store.0.borrow();
    ShardRecord::decode(&held.current(&Key::Shard(at)).unwrap().value).unwrap()
}

fn receipt_at(store: &Shared, at: Shard) -> Option<Receipt> {
    let held = store.0.borrow();
    let item = held.current(&Key::Replacement(at))?;
    Some(Receipt::decode(&item.value).unwrap())
}

fn lost(record: &ShardRecord) -> Evidence {
    match record.reach {
        Reach::Instance => evidence_of::ended(record),
        Reach::Attached | Reach::Shared => evidence_of::opened(record),
    }
}

fn finish(zone: &Zone<'_>, from: u64) {
    let record = shard_at(zone.store, zone.shard);
    let receipt = receipt_at(zone.store, zone.shard);
    let marked = receipt.is_some_and(|receipt| stands(&receipt, &record));
    let evidence = (record.generation.get() == from && !marked).then(|| lost(&record));
    run(&mut reconciler(zone.store), zone, evidence.as_ref()).unwrap();
}

fn all_commits(store: &Shared) -> usize {
    let held = store.0.borrow();
    held.keys().map(|key| held.commit_count(key)).sum()
}

fn volumes(store: &Shared) -> Vec<VolumeRecord> {
    let held = store.0.borrow();
    let records = held.keys().filter_map(|key| match key {
        Key::Volume(_) => held.current(key),
        _ => None,
    });
    (records.map(|item| VolumeRecord::decode(&item.value).unwrap())).collect()
}

#[track_caller]
fn sound(store: &Shared, at: Shard, case: &str) {
    let now = shard_at(store, at);
    let active = volume_now(store, now.active);
    assert!(active.state < VolumeState::Retired, "{case}: {active:?}");
    assert_eq!((active.shard, active.events.len()), (Some(at), 1), "{case}");
}

#[track_caller]
fn settled(zone: &Zone<'_>, generation: u64, case: &str) {
    let now = shard_at(zone.store, zone.shard);
    assert_eq!(
        (now.generation.get(), now.attempts),
        (generation, 0),
        "{case}"
    );
    sound(zone.store, zone.shard, case);
    let created = receipt_at(zone.store, zone.shard).and_then(|receipt| receipt.phase.volume());
    for held in volumes(zone.store) {
        let named = held.volume == now.active || Some(held.volume) == created;
        assert!(
            named || held.state == VolumeState::Retired,
            "{case}: a volume that no record names: {held:?}"
        );
    }
    let commits = all_commits(zone.store);
    finish(zone, 0);
    assert_eq!(all_commits(zone.store), commits, "{case}: nothing is owed");
}

fn commits(store: &Shared) -> usize {
    store.0.borrow().commit_count(&Key::Shard(shard()))
}

fn expected(read: &ShardRecord, next: Disk) -> ShardRecord {
    ShardRecord {
        shard: read.shard,
        generation: ShardGeneration::new(read.generation.get() + 1).unwrap(),
        active: next.volume,
        owner: next.host,
        attempts: 0,
        spare: None,
        checkpoint: None,
        cut: 0,
        pages: read.pages,
        page_cap: read.page_cap,
        namespace: read.namespace,
        ancestry: Ancestry::default(),
        standby: None,
        reach: read.reach,
        label: None,
        binding: None,
    }
}

fn pages(store: &Shared, read: &ShardRecord) -> Vec<usize> {
    let held = store.0.borrow();
    (0..read.pages.get())
        .map(|page| held.commit_count(&Key::Page(read.shard, page)))
        .collect()
}

fn successor_checks() -> Result<(), &'static str> {
    let read = populated(Reach::Instance);
    let store = store_of(read);
    let before = commits(&store);
    let paged = pages(&store, &read);
    let next = successor("vol-0c");
    let mut decider = client(&store);
    let held = decider.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let written = decider.supersede(&held, next.volume, next.host);
    let (version, now) = stored(&store);
    if commits(&store) == before || version != held.version().next().unwrap() {
        return Err("the successor write commits");
    }
    if pages(&store, &read) != paged {
        return Err("the successor write leaves every coverage page as it is");
    }
    if now.checkpoint.is_some() || now.cut != 0 || !now.ancestry.as_slice().is_empty() {
        return Err("the successor names no saved state");
    }
    if (now.pages, now.page_cap) != (read.pages, read.page_cap) {
        return Err("the successor keeps the page count and cap");
    }
    if now != expected(&read, next) || version != held.version().next().unwrap() {
        return Err("the successor is its rule's record at the read's next version");
    }
    let bytes = store
        .0
        .borrow()
        .current(&Key::Shard(shard()))
        .unwrap()
        .value
        .clone();
    if bytes.len() != crate::failover::records::SINGLE_REACH_LEN || commits(&store) != before + 1 {
        return Err("one write of format 4 commits");
    }
    let witness = written.map(|flipped| (flipped.shard(), flipped.generation()));
    if witness != Ok((read.shard, expected(&read, next).generation)) {
        return Err("the witness names the shard and the generation its write made");
    }
    let store = store_of(read);
    let inner = store.clone();
    let hook = hooked(&store, Key::Shard(shard()), Point::BeforeWrite, move || {
        let mut other = client(&inner);
        let held = other.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        other
            .supersede(&held, VolumeId::new("vol-0d").unwrap(), record().owner)
            .unwrap();
    });
    let mut first = Client::open(hook, MemLog::default()).unwrap();
    let held = first.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let lost = first.supersede(&held, next.volume, next.host);
    if lost.is_ok() || commits(&store) != before + 1 {
        return Err("of two writers on one read version one commits");
    }
    if lost != Err(StoreError::Refused(Refusal::Condition)) {
        return Err("the losing write refuses on its condition");
    }
    Ok(())
}

#[test]
fn the_successor_write_commits_once_over_its_read_and_keeps_every_coverage_page() {
    assert_eq!(successor_checks(), Ok(()));
}

#[test]
fn negative_control_a_successor_write_that_keeps_the_checkpoint() {
    assert_eq!(
        with_plant(Plant::KeepsCheckpoint, successor_checks),
        Err("the successor names no saved state")
    );
}

#[test]
fn negative_control_a_successor_write_that_changes_the_page_count() {
    assert_eq!(
        with_plant(Plant::ChangesPages, successor_checks),
        Err("the successor keeps the page count and cap")
    );
}

#[test]
fn negative_control_a_successor_write_without_its_version_condition() {
    assert_eq!(
        with_plant(Plant::Unconditional, successor_checks),
        Err("of two writers on one read version one commits")
    );
}

fn late_write_checks(reads_again: bool) -> Result<(), &'static str> {
    let read = populated(Reach::Instance);
    let store = store_of(read);
    let recorder = Recorder::new(&store);
    let mut decider = Client::open(recorder.clone(), MemLog::default()).unwrap();
    let held = decider.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let stale = held.version();
    let mut owner = client(&store);
    let current = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    owner.bump_bound(&current, binding(b"incarn-8")).unwrap();
    let (before, bumped) = (commits(&store), stored(&store).1);
    let basis = match reads_again {
        true => decider.read::<ShardRecord>(Key::Shard(shard())).unwrap(),
        false => held,
    };
    let next = successor("vol-0c");
    recorder.take();
    let late = decider.supersede(&basis, next.volume, next.host);
    let sent = recorder.take();
    if late.is_ok() || commits(&store) != before || stored(&store).1 != bumped {
        return Err("a successor write on a read the record left commits nothing");
    }
    if late != Err(StoreError::Refused(Refusal::Condition)) {
        return Err("the late write refuses on its condition");
    }
    let conditional = Write::Exact {
        expect: stale,
        value: expected(&read, next).encode(),
    };
    if sent != [Request::Write(Key::Shard(shard()), conditional)] {
        return Err(
            "the store receives one write of the successor conditioned on the stale read's version",
        );
    }
    Ok(())
}

#[test]
fn a_successor_write_on_a_read_the_record_left_refuses_on_its_condition() {
    assert_eq!(late_write_checks(false), Ok(()));
}

#[test]
fn negative_control_a_successor_write_on_a_read_made_at_the_write() {
    assert_eq!(
        late_write_checks(true),
        Err("a successor write on a read the record left commits nothing")
    );
}

#[test]
fn negative_control_a_late_successor_write_of_another_value() {
    assert_eq!(
        with_plant(Plant::KeepsCheckpoint, || late_write_checks(false)),
        Err(
            "the store receives one write of the successor conditioned on the stale read's version"
        )
    );
}

#[test]
fn the_successor_write_refuses_shared_reach_the_active_volume_and_the_last_generation() {
    let read = populated(Reach::Attached);
    let host = record().owner;
    let other = VolumeId::new("vol-0c").unwrap();
    let shared = ShardRecord {
        reach: Reach::Shared,
        label: None,
        binding: None,
        ..read
    };
    assert_eq!(superseded(&shared, other, host), Err(FlipRefusal::Shared));
    assert_eq!(
        superseded(&read, read.active, host),
        Err(FlipRefusal::Active)
    );
    let at = |g: u32| ShardRecord {
        generation: ShardGeneration::new(u64::from(g)).unwrap(),
        ..read
    };
    for last in [at(u32::MAX - 1), at(u32::MAX)] {
        assert_eq!(
            superseded(&last, other, host),
            Err(FlipRefusal::GenerationExhausted)
        );
    }
    let reached = superseded(&at(u32::MAX - 2), other, host).map(|next| next.generation.get());
    assert_eq!(reached, Ok(u64::from(u32::MAX - 1)));
    let store = store_of(read);
    let mut decider = client(&store);
    let held = decider.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let requests = store.0.borrow().requests(&Key::Shard(shard()));
    assert_eq!(
        decider.supersede(&held, read.active, host).map(drop),
        Err(StoreError::Flip(FlipRefusal::Active))
    );
    assert_eq!(store.0.borrow().requests(&Key::Shard(shard())), requests);
}

/// The test constructs `read` directly because the format-4 decoder returns `Field` for a present `spare`.
#[test]
fn the_successor_of_a_record_value_that_names_a_spare_names_none() {
    let spare = (VolumeId::new("vol-0d").unwrap(), Host::new(12).unwrap());
    let read = ShardRecord {
        spare: Some(spare),
        ..populated(Reach::Attached)
    };
    let next = successor("vol-0c");
    assert_ne!(
        spare.0, next.volume,
        "premise: the spare is not the successor"
    );
    let written = superseded(&read, next.volume, next.host).unwrap();
    assert_eq!(written.spare, None);
    assert_eq!(written, expected(&read, next));
}

/// The test constructs `read` directly because the format-4 decoder returns `Field` for a nonzero standby.
#[test]
fn the_successor_of_a_record_value_that_names_a_standby_names_none() {
    let next = successor("vol-0c");
    let standby = Host::new(13).unwrap();
    assert_ne!(
        standby, next.host,
        "premise: the standby is not the successor's owner"
    );
    let read = ShardRecord {
        standby: Some(standby),
        ..populated(Reach::Instance)
    };
    let written = superseded(&read, next.volume, next.host).unwrap();
    assert_eq!(written.standby, None);
    assert_eq!(written, expected(&read, next));
}

const REACHES: [Reach; 2] = [Reach::Instance, Reach::Attached];

fn volume_now(store: &Shared, volume: VolumeId) -> VolumeRecord {
    let held = store.0.borrow();
    VolumeRecord::decode(&held.current(&Key::Volume(volume)).unwrap().value).unwrap()
}

fn version_of(store: &Shared, key: Key) -> crate::storage::store::Version {
    store.0.borrow().current(&key).unwrap().version
}

fn displaced() -> VolumeRecord {
    VolumeRecord {
        volume: record().active,
        shard: Some(shard()),
        ..crate::failover::fresh::tests::volume_record()
    }
}

fn layout() -> Layout {
    displaced().layout
}

fn world(reach: Reach) -> Shared {
    let store = store_of(populated(reach));
    let first = displaced();
    client(&store)
        .create(Key::Volume(first.volume), first)
        .unwrap();
    store
}

fn made(disk: Disk, state: VolumeState) -> VolumeRecord {
    let mut made = VolumeRecord {
        volume: disk.volume,
        layout: layout(),
        shard: Some(shard()),
        state,
        next: 0,
        events: Vec::new(),
        ..displaced()
    };
    made.pairs = Vec::new();
    if state != VolumeState::Provisioning {
        made.push(EventKind::Attach, disk.host, disk.era);
        made.events[0].instance = Some(instance());
    }
    made
}

fn receipt_of(ahead: u64, layout: Layout, phase: Phase) -> Receipt {
    let read = record();
    Receipt {
        request: Replacement {
            namespace: read.namespace,
            shard: read.shard,
            generation: ShardGeneration::new(read.generation.get() + ahead).unwrap(),
        },
        layout,
        attempt: 1,
        phase,
        cause: crate::failover::loss::Cause::Loss,
        held: false,
        released: false,
        fence: None,
        judged: Some(judged(&populated(Reach::Instance))),
    }
}

fn put_receipt(store: &Shared, receipt: Receipt) {
    client(store)
        .create(Key::Replacement(shard()), receipt)
        .unwrap();
}

fn put_volume(store: &Shared, volume: VolumeRecord) {
    client(store)
        .create(Key::Volume(volume.volume), volume)
        .unwrap();
}

fn recorded(recorder: &Recorder) -> Reconciler<Recorder, MemLog> {
    Reconciler::new(Client::open(recorder.clone(), MemLog::default()).unwrap())
}

fn requests(recorder: &Recorder) -> Vec<(bool, Key)> {
    let sent = recorder.take().into_iter();
    sent.map(|request| match request {
        Request::Read(key) => (false, key),
        Request::Write(key, _) => (true, key),
        Request::Device(command) => panic!("a store step sends no device command: {command}"),
    })
    .collect()
}

#[test]
fn a_single_reach_retirement_writes_the_shard_record_back_and_then_retires_the_volume() {
    for reach in REACHES {
        let store = world(reach);
        let disk = successor("vol-0c");
        let left = made(disk, VolumeState::Fresh);
        put_volume(&store, left.clone());
        let (at, volume) = (Key::Shard(shard()), Key::Volume(disk.volume));
        let before = (stored(&store).1, version_of(&store, at));
        let recorder = Recorder::new(&store);
        recorded(&recorder).retire(shard(), disk.volume).unwrap();
        assert_eq!(
            requests(&recorder),
            [
                (false, volume),
                (false, at),
                (false, Key::Replacement(shard())),
                (true, at),
                (true, volume),
            ],
            "{reach:?}"
        );
        assert_eq!(stored(&store).1, before.0, "{reach:?}");
        assert_eq!(version_of(&store, at), before.1.next().unwrap());
        let mut retired = VolumeRecord {
            state: VolumeState::Retired,
            ..left
        };
        retired.events[0].kind = EventKind::Ended;
        assert_eq!(volume_now(&store, disk.volume), retired, "{reach:?}");
        recorded(&recorder).retire(shard(), disk.volume).unwrap();
        assert_eq!(
            requests(&recorder),
            [(false, volume), (false, at)],
            "{reach:?}: a retired volume of this shard takes no second retirement"
        );
    }
}

#[test]
fn a_single_reach_retirement_takes_no_volume_that_is_active_or_that_names_another_shard_or_none() {
    let disk = successor("vol-0c");
    let other = crate::net::ownership::Shard::new(8).unwrap();
    for reach in REACHES {
        for state in [
            VolumeState::Provisioning,
            VolumeState::Fresh,
            VolumeState::Retired,
        ] {
            for named in [None, Some(other)] {
                let store = world(reach);
                let left = VolumeRecord {
                    shard: named,
                    ..made(disk, state)
                };
                put_volume(&store, left.clone());
                let before = commits(&store);
                assert_eq!(
                    reconciler(&store).retire(shard(), disk.volume),
                    Err(ReconcileError::ForeignVolume),
                    "{reach:?} {state:?} {named:?}"
                );
                assert_eq!(volume_now(&store, disk.volume), left);
                assert_eq!(commits(&store), before);
            }
        }
        let store = world(reach);
        let before = commits(&store);
        assert_eq!(
            reconciler(&store).retire(shard(), record().active),
            Err(ReconcileError::Named),
            "{reach:?}"
        );
        assert_eq!(volume_now(&store, record().active), displaced());
        assert_eq!(commits(&store), before);
    }
}

#[test]
fn the_sweep_spares_a_volume_that_a_pending_receipt_records_or_could_adopt() {
    let disk = successor("vol-0c");
    let elsewhere = VolumeId::new("vol-0d").unwrap();
    let wider = Layout {
        entries: layout().entries + 1,
        ..layout()
    };
    let (blank, used) = (VolumeState::Provisioning, VolumeState::Fresh);
    let rows = [
        ("open, adoptable", 1, layout(), Phase::Open, blank, true),
        ("open, attached", 1, layout(), Phase::Open, used, false),
        ("open, another layout", 1, wider, Phase::Open, blank, false),
        ("issued, adoptable", 1, layout(), Phase::Issued, blank, true),
        ("issued, attached", 1, layout(), Phase::Issued, used, true),
        (
            "created here, adoptable",
            1,
            layout(),
            Phase::Created(disk.volume),
            blank,
            true,
        ),
        (
            "created here, attached",
            1,
            layout(),
            Phase::Created(disk.volume),
            used,
            true,
        ),
        (
            "created elsewhere",
            1,
            layout(),
            Phase::Created(elsewhere),
            blank,
            false,
        ),
        ("settled, open", 0, layout(), Phase::Open, blank, false),
        (
            "settled, created here",
            0,
            layout(),
            Phase::Created(disk.volume),
            used,
            false,
        ),
    ];
    for reach in REACHES {
        for (name, ahead, layout, phase, state, spared) in rows {
            let store = world(reach);
            let left = made(disk, state);
            put_volume(&store, left.clone());
            put_receipt(&store, receipt_of(ahead, layout, phase));
            let before = commits(&store);
            let retired = reconciler(&store).retire(shard(), disk.volume);
            let after = volume_now(&store, disk.volume);
            match spared {
                true => {
                    assert_eq!(retired, Err(ReconcileError::Conflict), "{reach:?} {name}");
                    assert_eq!(after, left, "{reach:?} {name}");
                    assert_eq!(commits(&store), before, "{reach:?} {name}");
                }
                false => {
                    assert!(retired.is_ok(), "{reach:?} {name}: {retired:?}");
                    assert_eq!(after.state, VolumeState::Retired, "{reach:?} {name}");
                }
            }
        }
    }
}

#[test]
fn the_abandon_retires_the_one_volume_that_the_pending_receipt_records() {
    let gate = StandbyGate::qualified();
    let disk = successor("vol-0c");
    let receipt = receipt_of(1, layout(), Phase::Created(disk.volume));
    let later = Receipt {
        attempt: 2,
        phase: Phase::Open,
        ..receipt.clone()
    };
    let held = Receipt {
        held: true,
        ..receipt.clone()
    };
    let settled = receipt_of(0, layout(), Phase::Created(disk.volume));
    for (stored, observed, ends) in [
        (&receipt, &receipt, None),
        (&later, &receipt, Some(ReconcileError::Stale)),
        (&receipt, &later, Some(ReconcileError::Stale)),
        (&held, &receipt, Some(ReconcileError::Stale)),
        (&held, &held, Some(ReconcileError::Held)),
        (&settled, &settled, Some(ReconcileError::Stale)),
    ] {
        let store = world(Reach::Instance);
        let left = made(disk, VolumeState::Fresh);
        put_volume(&store, left.clone());
        put_receipt(&store, stored.clone());
        let before = commits(&store);
        let retired = reconciler(&store).retire_created(&gate, observed);
        assert_eq!(retired.err(), ends, "{stored:?} {observed:?}");
        let after = volume_now(&store, disk.volume);
        match ends {
            None => assert_eq!(
                (after.state, commits(&store)),
                (VolumeState::Retired, before + 1)
            ),
            Some(_) => assert_eq!((after, commits(&store)), (left, before)),
        }
    }
}

#[test]
fn no_retirement_writes_beside_a_wide_single_reach_shard_record_and_none_removes_a_spare() {
    use super::attachments::Mismatch;
    use super::retire::{Retirement, Role, Target, Trigger};
    let _narrow = crate::storage::store_tests::narrow_writer();
    let gate = StandbyGate::qualified();
    let disk = successor("vol-0c");
    let store = world(Reach::Instance);
    let left = made(disk, VolumeState::Fresh);
    put_volume(&store, left.clone());
    let receipt = receipt_of(1, layout(), Phase::Created(disk.volume));
    put_receipt(&store, receipt.clone());
    let trigger = Trigger::Attachment(Mismatch::Duplicate);
    let target = Target::of(&stored(&store).1);
    let request = Retirement::new(shard(), disk.volume, Role::Spare, target, trigger).unwrap();
    assert_eq!(
        reconciler(&store).retire_spare(shard(), &request),
        Err(ReconcileError::SingleReach)
    );
    widen(&store);
    let recorder = Recorder::new(&store);
    let mut steps = recorded(&recorder);
    assert_eq!(
        steps.retire(shard(), disk.volume),
        Err(ReconcileError::Conflict)
    );
    assert_eq!(
        steps.retire_created(&gate, &receipt),
        Err(ReconcileError::Conflict)
    );
    assert!(requests(&recorder).iter().all(|(writes, _)| !writes));
    assert_eq!(volume_now(&store, disk.volume), left);
}

fn widen(store: &Shared) {
    let held = stored(store).1;
    let mut chain = held.ancestry.as_slice().to_vec();
    chain[0].end = (1 << 32) + 5;
    let wide = ShardRecord {
        ancestry: Ancestry::new(&chain).unwrap(),
        ..held
    };
    crate::storage::store_tests::plant_chain(store, &wide);
    let held = store.0.borrow();
    let bytes = &held.current(&Key::Shard(shard())).unwrap().value;
    assert_eq!(bytes[4..6], [0, 7], "premise: format 7");
}

fn attached(
    store: &Shared,
    disk: Disk,
    host: Host,
    era: u32,
    instance: InstanceId,
) -> Result<super::reconcile::AttachRecorded, ReconcileError> {
    reconciler(store).record_attach_bound(shard(), disk.volume, (host, era), instance)
}

#[test]
fn the_attach_of_a_created_volume_binds_its_instance_and_a_retry_repeats_host_era_and_instance() {
    let disk = successor("vol-0c");
    let elsewhere = Host::new(disk.host.get() + 1).unwrap();
    let other = InstanceId::new("i-0123456789abcdef0").unwrap();
    for reach in REACHES {
        let store = world(reach);
        put_volume(&store, made(disk, VolumeState::Provisioning));
        put_receipt(&store, receipt_of(1, layout(), Phase::Created(disk.volume)));
        let first = attached(&store, disk, disk.host, disk.era, instance());
        assert!(first.is_ok(), "{reach:?}: {first:?}");
        let written = volume_now(&store, disk.volume);
        assert_eq!(written, made(disk, VolumeState::Fresh), "{reach:?}");
        let version = version_of(&store, Key::Volume(disk.volume));
        assert_eq!(
            attached(&store, disk, disk.host, disk.era, instance()),
            first
        );
        for (host, era, instance) in [
            (elsewhere, disk.era, instance()),
            (disk.host, disk.era + 1, instance()),
            (disk.host, disk.era, other),
        ] {
            assert_eq!(
                attached(&store, disk, host, era, instance),
                Err(ReconcileError::Conflict),
                "{reach:?} {host:?} {era} {instance:?}"
            );
        }
        assert_eq!(volume_now(&store, disk.volume), written, "{reach:?}");
        assert_eq!(version_of(&store, Key::Volume(disk.volume)), version);
    }
}

#[test]
fn the_attach_takes_only_the_receipt_s_volume_under_the_shard_s_name_and_the_receipt_s_layout() {
    let disk = successor("vol-0c");
    let blank = made(disk, VolumeState::Provisioning);
    let wider = Layout {
        entries: layout().entries + 1,
        ..layout()
    };
    let here = Phase::Created(disk.volume);
    let elsewhere = Phase::Created(VolumeId::new("vol-0d").unwrap());
    let named = |shard| VolumeRecord {
        shard,
        ..blank.clone()
    };
    let other = crate::net::ownership::Shard::new(8);
    for (case, phase, layout, left, ends) in [
        (
            "another shard",
            here,
            layout(),
            named(other),
            ReconcileError::Conflict,
        ),
        (
            "no shard",
            here,
            layout(),
            named(None),
            ReconcileError::Conflict,
        ),
        (
            "another layout",
            here,
            wider,
            blank.clone(),
            ReconcileError::Conflict,
        ),
        (
            "a retired volume",
            here,
            layout(),
            made(disk, VolumeState::Retired),
            ReconcileError::Conflict,
        ),
        (
            "issued",
            Phase::Issued,
            layout(),
            blank.clone(),
            ReconcileError::Stale,
        ),
        (
            "another volume",
            elsewhere,
            layout(),
            blank.clone(),
            ReconcileError::Stale,
        ),
    ] {
        let store = world(Reach::Instance);
        put_volume(&store, left.clone());
        put_receipt(&store, receipt_of(1, layout, phase));
        assert_eq!(
            attached(&store, disk, disk.host, disk.era, instance()),
            Err(ends),
            "{case}"
        );
        assert_eq!(volume_now(&store, disk.volume), left, "{case}");
    }
}

#[test]
fn a_write_back_ahead_of_an_owner_s_bump_ends_that_start_and_the_next_one_serves_at_the_same_generation()
 {
    use crate::failover::restart::tests as restart_fixture;
    use crate::failover::single_reach::SingleReachCheck;
    use crate::failover::single_reach::tests::{
        Script, instance, restart_for, restart_store, single,
    };
    use crate::failover::takeover::tests::rewrite;
    let held = ShardRecord {
        label: Some(super::loss::tests::single_reach::committed()),
        ..single(restart_fixture::shard_record(3), instance())
    };
    let store = restart_store(held);
    let writer = store.clone();
    let start = |mut script: Script| {
        restart_for(restart_fixture::restart().holder, instance())
            .run(&mut client(&store), &restart_fixture::sample(), &mut script)
            .map(drop)
    };
    let ended = start(
        Script::new(restart_fixture::own()).on("ready", move || rewrite(&writer, |record| record)),
    );
    assert_eq!(
        ended.unwrap_err().check,
        SingleReachCheck::Bump(StoreError::Refused(Refusal::Condition))
    );
    assert_eq!(stored(&store).1, held, "the write-back changed no field");
    assert!(start(Script::new(restart_fixture::own())).is_ok());
    let now = stored(&store).1;
    assert_eq!(
        (now.generation, now.active, now.attempts),
        (held.generation, held.active, held.attempts + 1)
    );
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Story {
    Whole,
    Next,
    Abandon,
    Raised,
}

struct Told {
    store: Shared,
    disks: Vec<Disk>,
    lost: Vec<VolumeId>,
    from: u64,
}

impl Told {
    fn zone(&self) -> Zone<'_> {
        Zone {
            store: &self.store,
            shard: shard(),
            disks: &self.disks,
            lost: &self.lost,
        }
    }

    fn evidence(&self) -> Option<Evidence> {
        let record = shard_at(&self.store, shard());
        let receipt = receipt_at(&self.store, shard());
        let marked = receipt.is_some_and(|receipt| stands(&receipt, &record));
        (record.generation.get() == self.from && !marked).then(|| lost(&record))
    }
}

fn started(store: &Shared, execution: &[u8; 8]) {
    let mut owner = client(store);
    let held = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    owner.bump_bound(&held, binding(execution)).unwrap();
}

fn created(store: &Shared, disk: Disk) {
    let gate = StandbyGate::qualified();
    let mut steps = reconciler(store);
    let evidence = lost(&shard_at(store, shard()));
    steps.claim(&gate, shard(), &evidence).unwrap().unwrap();
    let mut pick = Pick(&zone(store, std::slice::from_ref(&disk)));
    steps
        .create_replacement(&gate, shard(), 0, &mut pick)
        .unwrap();
}

fn raised(store: &Shared, disk: Disk) {
    created(store, disk);
    attached(store, disk, disk.host, disk.era, disk.instance).unwrap();
}

fn told(story: Story, reach: Reach) -> Told {
    let (one, two) = (successor("vol-0c"), successor("vol-0d"));
    let store = world(reach);
    let from = record().generation.get();
    let tale = |disks: Vec<Disk>, lost, from| Told {
        store: store.clone(),
        disks,
        lost,
        from,
    };
    match story {
        Story::Whole => tale(vec![one], vec![], from),
        Story::Next => {
            finish(&zone(&store, &[one]), from);
            started(&store, b"incarn-8");
            tale(vec![one, two], vec![], from + 1)
        }
        Story::Abandon => {
            raised(&store, one);
            tale(vec![one, two], vec![one.volume], from)
        }
        Story::Raised => {
            let evidence = lost(&shard_at(&store, shard()));
            let gate = StandbyGate::qualified();
            let mut steps = reconciler(&store);
            steps.claim(&gate, shard(), &evidence).unwrap().unwrap();
            started(&store, b"incarn-8");
            tale(vec![one], vec![], from)
        }
    }
}

fn rows(story: Story) -> Vec<(&'static str, Key)> {
    let (shard_key, receipt) = (Key::Shard(shard()), Key::Replacement(shard()));
    let [one, two] = ["vol-0c", "vol-0d"].map(|name| Key::Volume(VolumeId::new(name).unwrap()));
    let first = Key::Volume(record().active);
    let moves = |volume, displaced| {
        vec![
            ("W2", receipt),
            ("W3", volume),
            ("W4", receipt),
            ("W5", volume),
            ("W6", volume),
            ("W7", shard_key),
            ("W8, A1", shard_key),
            ("W8, A2", displaced),
        ]
    };
    let (ahead, behind) = match story {
        Story::Whole => (vec![("W1", receipt)], moves(one, first)),
        Story::Next => (vec![("W0", shard_key), ("W1", receipt)], moves(two, one)),
        Story::Abandon => (
            vec![("A1", shard_key), ("A2", one), ("A3", receipt)],
            moves(two, first),
        ),
        Story::Raised => (vec![("W1b", receipt)], moves(one, first)),
    };
    [ahead, behind].concat()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cut {
    Ahead,
    Lost,
    Kept,
    Parked,
}

struct Cuts {
    inner: Shared,
    cut: Option<(usize, Cut)>,
    written: Rc<RefCell<Vec<Key>>>,
}

impl Store for Cuts {
    fn namespace(&self) -> Namespace {
        self.inner.namespace()
    }

    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.inner.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        let at = self.written.borrow().len();
        self.written.borrow_mut().push(*key);
        match self.cut {
            Some((last, _)) if at > last => panic!("a caller writes behind a write that ended it"),
            Some((last, cut)) if at == last => match cut {
                Cut::Ahead => Outcome::NotCommitted(Refusal::Unsent),
                Cut::Lost => Outcome::Unknown,
                Cut::Parked => {
                    self.inner.schedule(Arm::Hold);
                    self.inner.write(key, write)
                }
                Cut::Kept => {
                    let kept = self.inner.write(key, write);
                    let judged = Outcome::NotCommitted(Refusal::Condition);
                    assert!(matches!(kept, Outcome::Committed(_)) || kept == judged);
                    Outcome::Unknown
                }
            },
            Some(_) | None => self.inner.write(key, write),
        }
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

fn cut_at(told: &Told, cut: Option<(usize, Cut)>) -> (Result<(), ReconcileError>, Vec<Key>) {
    let written = Rc::default();
    let cuts = Cuts {
        inner: told.store.clone(),
        cut,
        written: Rc::clone(&written),
    };
    let mut steps = Reconciler::new(Client::open(cuts, MemLog::default()).unwrap());
    let ended = run(&mut steps, &told.zone(), told.evidence().as_ref());
    let written = written.take();
    (ended, written)
}

#[test]
fn a_caller_with_empty_memory_finishes_behind_every_cut_and_every_lost_reply() {
    for story in STORIES {
        let table = rows(story);
        let whole = told(story, Reach::Instance);
        let (ended, written) = cut_at(&whole, None);
        assert_eq!(ended, Ok(()), "{story:?}");
        let keys: Vec<Key> = table.iter().map(|(_, key)| *key).collect();
        assert_eq!(written, keys, "{story:?}: the rows in order");
        settled(&whole.zone(), whole.from + 1, &format!("{story:?}"));
        for (at, (row, _)) in table.iter().enumerate() {
            for cut in [Cut::Ahead, Cut::Lost, Cut::Kept] {
                let case = format!("{story:?}, {row} {cut:?}");
                let told = told(story, Reach::Instance);
                let (ended, written) = cut_at(&told, Some((at, cut)));
                let error = match cut {
                    Cut::Ahead => StoreError::Refused(Refusal::Unsent),
                    Cut::Lost | Cut::Kept | Cut::Parked => StoreError::Unknown,
                };
                assert_eq!(ended, Err(ReconcileError::Store(error)), "{case}");
                assert_eq!(written, keys[..=at], "{case}");
                finish(&told.zone(), told.from);
                settled(&told.zone(), told.from + 1, &case);
            }
        }
    }
}

const STORIES: [Story; 4] = [Story::Whole, Story::Next, Story::Abandon, Story::Raised];

#[test]
fn a_third_caller_finishes_behind_two_that_stopped_over_one_receipt() {
    for (story, first) in STORIES
        .into_iter()
        .flat_map(|story| (0..rows(story).len()).map(move |at| (story, at)))
    {
        for (ended, again) in [
            (Cut::Lost, Cut::Lost),
            (Cut::Lost, Cut::Kept),
            (Cut::Kept, Cut::Lost),
            (Cut::Kept, Cut::Kept),
        ] {
            for second in 0.. {
                let case = format!("{story:?}, {ended:?} at {first}, {again:?} at {second}");
                let told = told(story, Reach::Instance);
                assert!(cut_at(&told, Some((first, ended))).0.is_err(), "{case}");
                let (stopped, written) = cut_at(&told, Some((second, again)));
                if stopped.is_ok() {
                    assert_eq!(written.len(), second, "{case}: each write was a stop");
                    break;
                }
                finish(&told.zone(), told.from);
                settled(&told.zone(), told.from + 1, &case);
            }
        }
    }
}

#[test]
fn a_write_in_flight_lands_at_any_request_of_the_next_caller_and_one_generation_follows() {
    for (story, parked) in STORIES
        .into_iter()
        .flat_map(|story| (0..rows(story).len()).map(move |at| (story, at)))
    {
        for at in 0.. {
            let case = format!("{story:?}, write {parked} in flight, landing at request {at}");
            let told = told(story, Reach::Instance);
            assert!(
                cut_at(&told, Some((parked, Cut::Parked))).0.is_err(),
                "{case}"
            );
            let store = told.store.clone();
            let evidence = told.evidence();
            let (_, landed) = paused(&told, evidence.as_ref(), at, move || {
                assert_eq!(store.release().len(), 1);
            });
            if !landed {
                let late = told.store.release();
                let refused = [Outcome::NotCommitted(Refusal::Condition)];
                assert_eq!(late, refused, "{case}: behind the next caller's end");
            }
            finish(&told.zone(), told.from);
            settled(&told.zone(), told.from + 1, &case);
            if !landed {
                break;
            }
        }
    }
}

/// Releases the writes in flight and sends the former owner's bump on `held`, the bump first where `ahead`, and
/// returns whether each act landed. An act that lands commits the version behind the one it names. One that does not
/// is refused on its condition, the bump with the shard record as it was. The reply that each write in flight has to
/// get follows from the version its key stands at ahead of the release and from the writes released ahead of it.
#[track_caller]
fn late_acts(
    store: &Shared,
    held: &crate::storage::store::Read<ShardRecord>,
    ahead: bool,
    case: &str,
) -> Vec<bool> {
    let bump = || {
        let before = stored(store);
        let sent = client(store).bump_bound(held, binding(b"incarn-7"));
        let now = stored(store);
        match sent {
            Ok(_) => assert_eq!(Some(now.0), held.version().next(), "{case}: a landed bump"),
            Err(error) => {
                assert_eq!(error, StoreError::Refused(Refusal::Condition), "{case}");
                assert_eq!(now, before, "{case}: a refused bump");
            }
        }
        sent.is_ok()
    };
    let mut landed = Vec::from_iter(ahead.then(bump));
    let parked = store.0.borrow().parked().clone();
    let stands = |key: &Key| store.0.borrow().current(key).map(|item| item.version);
    let versions = parked.iter().map(|(key, _)| (*key, stands(key)));
    let mut versions = std::collections::BTreeMap::from_iter(versions);
    for ((key, write), outcome) in parked.iter().zip(store.release()) {
        let at = versions.get_mut(key).unwrap();
        let (holds, next) = match write {
            Write::Create(_) => (at.is_none(), Some(crate::storage::store::Version::FIRST)),
            Write::Exact { expect, .. } => (*at == Some(*expect), expect.next()),
        };
        let refused = Outcome::NotCommitted(Refusal::Condition);
        let reply = next.filter(|_| holds).map_or(refused, Outcome::Committed);
        assert_eq!(
            outcome, reply,
            "{case}: a late write of {key:?} lands where the version it names stands and nowhere else"
        );
        if holds {
            *at = next;
        }
        landed.push(holds);
    }
    landed.extend((!ahead).then(bump));
    assert_eq!(landed.len(), 3, "{case}: two writes and a bump");
    landed
}

/// Two callers stop one behind the other, each with its last write in flight, and the former owner's bump on the
/// record it read ahead of both is late as well. The three acts go out together at each request of a third caller
/// that moves the shard, and behind its end where it has no request left. One generation follows each run, and no
/// late act lands on a record that moved since the version it names.
#[test]
fn two_writes_in_flight_and_a_late_bump_land_at_any_request_of_a_third_caller_and_one_generation_follows()
 {
    let (mut refusals, mut landings) = (0, 0);
    for (story, first) in STORIES
        .into_iter()
        .flat_map(|story| (0..rows(story).len()).map(move |at| (story, at)))
    {
        'second: for second in 0.. {
            for ahead in [true, false] {
                for at in 0.. {
                    let case = format!(
                        "{story:?}, writes {first} and {second} in flight, bump first {ahead}, at request {at}"
                    );
                    let told = told(story, Reach::Instance);
                    let held = client(&told.store).read(Key::Shard(shard())).unwrap();
                    let stop = |at| cut_at(&told, Some((at, Cut::Parked)));
                    assert!(stop(first).0.is_err(), "{case}");
                    let (stopped, written) = stop(second);
                    if stopped.is_ok() {
                        assert_eq!(written.len(), second, "{case}: each write was a stop");
                        break 'second;
                    }
                    let (store, read, name) = (told.store.clone(), held.clone(), case.clone());
                    let sent = Rc::new(RefCell::new(None));
                    let seen = Rc::clone(&sent);
                    let evidence = told.evidence();
                    let (_, ran) = paused(&told, evidence.as_ref(), at, move || {
                        seen.replace(Some(late_acts(&store, &read, ahead, &name)));
                    });
                    let landed = sent.take();
                    let landed =
                        landed.unwrap_or_else(|| late_acts(&told.store, &held, ahead, &case));
                    let late = landed.contains(&true);
                    assert!(ran || !late, "{case}: behind the third caller's end");
                    refusals += u32::from(landed.contains(&false));
                    landings += u32::from(late);
                    finish(&told.zone(), told.from);
                    settled(&told.zone(), told.from + 1, &case);
                    if !ran {
                        break;
                    }
                }
            }
        }
    }
    assert!(refusals > 0 && landings > 0, "{refusals}, {landings}");
}

struct Ends(Result<VolumeId, CreateError>, Option<LayoutRefusal>, usize);

impl Provider for Ends {
    fn create(&mut self, _token: &str, _layout: Layout) -> Result<VolumeId, CreateError> {
        self.2 += 1;
        self.0
    }

    fn admits(&self, _layout: &Layout) -> Result<(), LayoutRefusal> {
        self.1.map_or(Ok(()), Err)
    }
}

#[test]
fn under_a_mark_each_end_of_a_create_leaves_the_receipt_that_the_next_attempt_reads() {
    let gate = StandbyGate::qualified();
    let refusal = LayoutRefusal::TooWide { units: 9, max: 8 };
    let disk = successor("vol-0c").volume;
    let (failed, unknown) = (CreateError::Failed, CreateError::Unknown);
    let open = receipt_of(1, layout(), Phase::Open);
    let raised = Receipt {
        attempt: 2,
        ..open.clone()
    };
    let issued = receipt_of(1, layout(), Phase::Issued);
    let wide = Some(refusal);
    for (case, (held, attempt), (ends, admits), error, (left, calls)) in [
        (
            "another attempt",
            (&open, 2),
            (Ok(disk), None),
            ReconcileError::Stale,
            (&open, 0),
        ),
        (
            "a refused layout",
            (&open, 1),
            (Ok(disk), wide),
            ReconcileError::Layout(refusal),
            (&open, 0),
        ),
        (
            "an issued one",
            (&issued, 1),
            (Ok(disk), wide),
            ReconcileError::Settle(SettleError::Unread),
            (&issued, 0),
        ),
        (
            "a refused create",
            (&open, 1),
            (Err(failed), None),
            ReconcileError::Create(failed),
            (&raised, 1),
        ),
        (
            "a lost reply",
            (&open, 1),
            (Err(unknown), None),
            ReconcileError::Create(unknown),
            (&issued, 1),
        ),
    ] {
        for reach in REACHES {
            let case = format!("{case}, {reach:?}");
            let store = world(reach);
            put_receipt(&store, held.clone());
            let before = all_commits(&store);
            let mut provider = Ends(ends, admits, 0);
            let admitted = (open.request, attempt);
            let (made, wrote) =
                reconciler(&store).create_attempt(&gate, admitted, 0, &mut provider);
            assert_eq!(made.map(drop), Err(error), "{case}");
            assert_eq!(receipt_at(&store, shard()).as_ref(), Some(left), "{case}");
            assert_eq!(provider.2, calls, "{case}");
            assert_eq!(wrote, all_commits(&store) > before, "{case}");
        }
    }
}

#[test]
fn a_repeat_over_a_created_receipt_returns_its_volume_with_no_create_and_no_write() {
    let gate = StandbyGate::qualified();
    let (disk, other) = (successor("vol-0c"), successor("vol-0d"));
    for (reach, attach) in REACHES
        .into_iter()
        .flat_map(|reach| [(reach, false), (reach, true)])
    {
        let store = world(reach);
        match attach {
            true => raised(&store, disk),
            false => created(&store, disk),
        }
        let before = all_commits(&store);
        let request = receipt_at(&store, shard()).unwrap().request;
        let mut provider = Ends(Ok(other.volume), None, 0);
        let (made, wrote) =
            reconciler(&store).create_attempt(&gate, (request, 1), 0, &mut provider);
        let case = format!("{reach:?}, an attach event {attach}");
        assert_eq!(
            made.unwrap().value(),
            &volume_now(&store, disk.volume),
            "{case}"
        );
        assert_eq!(
            (provider.2, wrote, all_commits(&store)),
            (0, false, before),
            "{case}"
        );
    }
}

#[test]
fn one_whole_replacement_moves_an_attached_shard_and_retires_the_displaced_volume() {
    let told = told(Story::Whole, Reach::Attached);
    let read = stored(&told.store).1;
    finish(&told.zone(), told.from);
    settled(&told.zone(), told.from + 1, "attached");
    assert_eq!(stored(&told.store).1, expected(&read, told.disks[0]));
}

fn disk_of(held: &VolumeRecord) -> Disk {
    successor(held.volume.as_str())
}

struct Pauses {
    inner: Shared,
    at: usize,
    seen: usize,
    then: Option<Box<dyn FnOnce()>>,
}

impl Pauses {
    fn step(&mut self) {
        if self.seen == self.at
            && let Some(then) = self.then.take()
        {
            then();
        }
        self.seen += 1;
    }
}

impl Store for Pauses {
    fn namespace(&self) -> Namespace {
        self.inner.namespace()
    }

    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.step();
        self.inner.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.step();
        self.inner.write(key, write)
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

fn paused(
    told: &Told,
    evidence: Option<&Evidence>,
    at: usize,
    then: impl FnOnce() + 'static,
) -> (Result<(), ReconcileError>, bool) {
    let ran = Rc::new(std::cell::Cell::new(false));
    let runs = Rc::clone(&ran);
    let pauses = Pauses {
        inner: told.store.clone(),
        at,
        seen: 0,
        then: Some(Box::new(move || {
            runs.set(true);
            then();
        })),
    };
    let mut steps = Reconciler::new(Client::open(pauses, MemLog::default()).unwrap());
    let ended = run(&mut steps, &told.zone(), evidence);
    (ended, ran.get())
}

#[test]
fn a_caller_paused_at_each_request_changes_nothing_of_a_later_generation() {
    for story in STORIES {
        let mut pauses = 0;
        for at in 0.. {
            let case = format!("{story:?}, paused at request {at}");
            let mut told = told(story, Reach::Instance);
            let spare = successor("vol-0a");
            told.disks.push(spare);
            let evidence = told.evidence();
            let later = Rc::new(RefCell::new(None));
            let (store, from, lost, seen) = (
                told.store.clone(),
                told.from,
                told.lost.clone(),
                Rc::clone(&later),
            );
            let disks: Vec<Disk> = told.disks.iter().rev().copied().collect();
            let (ended, ran) = paused(&told, evidence.as_ref(), at, move || {
                let zone = Zone {
                    store: &store,
                    shard: shard(),
                    disks: &disks,
                    lost: &lost,
                };
                finish(&zone, from);
                started(&store, b"incarn-9");
                let gate = StandbyGate::qualified();
                let ended = evidence_of::ended(&shard_at(&store, shard()));
                let claimed = reconciler(&store).claim(&gate, shard(), &ended);
                assert!(matches!(claimed, Ok(Some(_))), "{claimed:?}");
                started(&store, b"incarn-0");
                seen.replace(Some((
                    shard_at(&store, shard()),
                    receipt_at(&store, shard()),
                )));
            });
            if !ran {
                break;
            }
            pauses += 1;
            let after = (
                shard_at(&told.store, shard()),
                receipt_at(&told.store, shard()),
            );
            let active = after.0.active;
            assert_eq!(later.take(), Some(after), "{case}: {ended:?}");
            sound(&told.store, shard(), &case);
            finish(&told.zone(), 0);
            for held in volumes(&told.store) {
                let adoptable = held == made(disk_of(&held), VolumeState::Provisioning);
                assert!(
                    held.volume == active || adoptable || held.state == VolumeState::Retired,
                    "{case}: {held:?}"
                );
            }
        }
        assert!(pauses > rows(story).len(), "{story:?}: {pauses}");
    }
}

fn condition<T>() -> Result<T, ReconcileError> {
    Err(StoreError::Refused(Refusal::Condition).into())
}

#[test]
fn a_retirement_paused_behind_its_write_back_is_refused_once_the_shard_names_the_volume() {
    let told = told(Story::Abandon, Reach::Instance);
    let one = told.disks[0];
    let receipt = receipt_at(&told.store, shard()).unwrap();
    let store = told.store.clone();
    let hook = hooked(
        &told.store,
        Key::Shard(shard()),
        Point::AfterWrite,
        move || {
            let gate = StandbyGate::qualified();
            reconciler(&store)
                .supersede(&gate, shard(), one.volume)
                .unwrap();
        },
    );
    let mut paused = Reconciler::new(Client::open(hook, MemLog::default()).unwrap());
    let gate = StandbyGate::qualified();
    assert_eq!(paused.retire_created(&gate, &receipt), condition());
    assert_eq!(stored(&told.store).1.active, one.volume);
    sound(
        &told.store,
        shard(),
        "the volume fence stands ahead of the shard write",
    );
}

#[test]
fn a_shard_write_paused_behind_its_volume_fence_is_refused_once_the_volume_retires() {
    let told = told(Story::Abandon, Reach::Instance);
    let one = told.disks[0];
    let read = stored(&told.store).1;
    let store = told.store.clone();
    let hook = hooked(
        &told.store,
        Key::Volume(one.volume),
        Point::AfterWrite,
        move || {
            let gate = StandbyGate::qualified();
            let receipt = receipt_at(&store, shard()).unwrap();
            reconciler(&store).retire_created(&gate, &receipt).unwrap();
        },
    );
    let mut paused = Reconciler::new(Client::open(hook, MemLog::default()).unwrap());
    let gate = StandbyGate::qualified();
    assert_eq!(paused.supersede(&gate, shard(), one.volume), condition());
    assert_eq!(stored(&told.store).1, read, "the shard stays at g");
    let left = volume_now(&told.store, one.volume);
    assert_eq!(left.state, VolumeState::Retired);
    finish(&told.zone(), told.from);
    settled(&told.zone(), told.from + 1, "the next attempt");
}

#[test]
fn a_sweep_on_a_shard_read_ahead_of_the_shard_write_is_refused_at_its_write_back() {
    let gate = StandbyGate::qualified();
    let told = told(Story::Abandon, Reach::Instance);
    let one = told.disks[0];
    let at = Key::Shard(shard());
    let armed = told.store.clone();
    let hook = hooked(&told.store, at, Point::BeforeWrite, move || {
        armed.schedule(Arm::Hold)
    });
    let sent = over(hook).supersede(&gate, shard(), one.volume);
    assert_eq!(sent, Err(StoreError::Unknown.into()));
    let fenced = version_of(&told.store, Key::Volume(one.volume));
    let store = told.store.clone();
    let hook = hooked(&told.store, at, Point::AfterRead, move || {
        let landed = store.release();
        assert!(matches!(landed[..], [Outcome::Committed(_)]), "{landed:?}");
        started(&store, b"incarn-8");
        let ended = lost(&shard_at(&store, shard()));
        let gate = StandbyGate::qualified();
        let claimed = reconciler(&store).claim(&gate, shard(), &ended);
        assert!(matches!(claimed, Ok(Some(_))), "{claimed:?}");
    });
    assert_eq!(over(hook).retire(shard(), one.volume), condition());
    assert_eq!(stored(&told.store).1.active, one.volume);
    let stands = version_of(&told.store, Key::Volume(one.volume));
    assert_eq!(stands, fenced, "premise: no write moved the volume record");
    sound(
        &told.store,
        shard(),
        "the sweep takes no volume that a shard names",
    );
}

#[test]
fn a_caller_with_no_memory_finishes_an_abandon_whose_volume_reads_retired() {
    let told = told(Story::Abandon, Reach::Instance);
    let receipt = receipt_at(&told.store, shard()).unwrap();
    let gate = StandbyGate::qualified();
    reconciler(&told.store)
        .retire_created(&gate, &receipt)
        .unwrap();
    let blind = Zone {
        lost: &[],
        ..told.zone()
    };
    assert_eq!(
        turn(&mut reconciler(&told.store), &blind, None),
        Ok(Turn::Went)
    );
    let next = receipt_at(&told.store, shard()).unwrap();
    assert_eq!(
        next,
        Receipt {
            attempt: 2,
            phase: Phase::Open,
            ..receipt
        },
        "the next attempt keeps the mark"
    );
    finish(&blind, told.from);
    settled(&blind, told.from + 1, "no memory");
}

fn relabel(store: &Shared, state: Option<LabelState>) {
    let key = Key::Shard(shard());
    rewrite::<ShardRecord>(store, key, |held| ShardRecord {
        label: state.map(|state| super::records::Label {
            state,
            ..committed()
        }),
        ..held
    });
}

fn unlabeled(reach: Reach) -> Shared {
    let store = world(reach);
    relabel(&store, None);
    store
}

#[track_caller]
fn stays(store: &Shared, disk: Disk, case: &str) {
    let gate = StandbyGate::qualified();
    let before = (shard_at(store, shard()), all_commits(store));
    let mut steps = reconciler(store);
    let mut pick = Pick(&zone(store, std::slice::from_ref(&disk)));
    let made = steps.create_replacement(&gate, shard(), 0, &mut pick);
    assert_eq!(made.map(drop), Err(ReconcileError::Stale), "{case}");
    let attached = attached(store, disk, disk.host, disk.era, disk.instance);
    assert_eq!(attached, Err(ReconcileError::Stale), "{case}");
    let moved = steps.supersede(&gate, shard(), disk.volume);
    assert_eq!(moved, Err(ReconcileError::Stale), "{case}");
    let receipt = receipt_at(store, shard()).unwrap();
    let left = steps.retire_created(&gate, &receipt);
    assert_eq!(left, Err(ReconcileError::Stale), "{case}");
    assert_eq!(
        (shard_at(store, shard()), all_commits(store)),
        before,
        "{case}"
    );
}

#[test]
fn a_mark_that_the_shard_record_has_left_moves_nothing_until_fresh_evidence_raises_it() {
    let disk = successor("vol-0c");
    let from = record().generation.get();
    for bumps in [false, true] {
        let store = unlabeled(Reach::Instance);
        raised(&store, disk);
        let marked = receipt_at(&store, shard()).unwrap();
        match bumps {
            true => started(&store, b"incarn-8"),
            false => relabel(&store, Some(LabelState::Committed)),
        }
        let case = format!("bumps {bumps}");
        stays(&store, disk, &case);
        let zone = zone(&store, std::slice::from_ref(&disk));
        run(&mut reconciler(&store), &zone, None).unwrap();
        assert_eq!(shard_at(&store, shard()).generation.get(), from, "{case}");
        assert_eq!(receipt_at(&store, shard()), Some(marked.clone()), "{case}");
        let gate = StandbyGate::qualified();
        let evidence = lost(&shard_at(&store, shard()));
        let claimed = reconciler(&store).claim(&gate, shard(), &evidence);
        let raised = Receipt {
            judged: Some(judged(&shard_at(&store, shard()))),
            ..marked
        };
        assert_eq!(claimed.unwrap().unwrap().into_value(), raised, "{case}");
        finish(&zone, from);
        settled(&zone, from + 1, &case);
    }
}

#[test]
fn a_pending_label_leaves_the_mark_and_a_bump_ahead_of_the_shard_write_refuses_it() {
    let disk = successor("vol-0c");
    let gate = StandbyGate::qualified();
    let store = unlabeled(Reach::Instance);
    raised(&store, disk);
    relabel(&store, Some(LabelState::Pending));
    let owner = store.clone();
    let hook = hooked(&store, Key::Shard(shard()), Point::BeforeWrite, move || {
        started(&owner, b"incarn-8")
    });
    let read = stored(&store).1;
    let mut paused = Reconciler::new(Client::open(hook, MemLog::default()).unwrap());
    assert_eq!(paused.supersede(&gate, shard(), disk.volume), condition());
    let now = stored(&store).1;
    assert_eq!(
        (now.generation, now.active, now.attempts),
        (read.generation, read.active, read.attempts + 1)
    );
    stays(&store, disk, "behind the bump");
    let zone = zone(&store, std::slice::from_ref(&disk));
    finish(&zone, read.generation.get());
    settled(&zone, read.generation.get() + 1, "fresh evidence");
    let store = unlabeled(Reach::Instance);
    raised(&store, disk);
    relabel(&store, Some(LabelState::Pending));
    assert!(
        reconciler(&store)
            .supersede(&gate, shard(), disk.volume)
            .is_ok()
    );
}

#[test]
fn a_claim_on_a_read_ahead_of_the_label_s_commit_leaves_the_mark_that_reads_committed() {
    let store = unlabeled(Reach::Instance);
    let other = store.clone();
    let hook = hooked(&store, Key::Shard(shard()), Point::AfterRead, move || {
        relabel(&other, Some(LabelState::Committed));
        let evidence = lost(&shard_at(&other, shard()));
        let gate = StandbyGate::qualified();
        let claimed = reconciler(&other).claim(&gate, shard(), &evidence);
        assert!(matches!(claimed, Ok(Some(_))), "{claimed:?}");
    });
    let evidence = lost(&shard_at(&store, shard()));
    let mut stale = Reconciler::new(Client::open(hook, MemLog::default()).unwrap());
    let gate = StandbyGate::qualified();
    let claimed = stale.claim(&gate, shard(), &evidence);
    assert_eq!(claimed, Err(ReconcileError::Stale));
    let mark = receipt_at(&store, shard()).unwrap().judged.unwrap();
    assert_eq!(mark, judged(&shard_at(&store, shard())));
    assert!(mark.committed);
}

#[test]
fn a_claim_on_an_old_shard_read_leaves_the_receipt_of_a_later_generation() {
    let disk = successor("vol-0c");
    let store = world(Reach::Instance);
    let evidence = lost(&shard_at(&store, shard()));
    let other = store.clone();
    let hook = hooked(&store, Key::Shard(shard()), Point::AfterRead, move || {
        finish(&zone(&other, &[disk]), record().generation.get());
        started(&other, b"incarn-8");
        let evidence = lost(&shard_at(&other, shard()));
        let gate = StandbyGate::qualified();
        let claimed = reconciler(&other).claim(&gate, shard(), &evidence);
        assert!(matches!(claimed, Ok(Some(_))), "{claimed:?}");
    });
    let mut stale = Reconciler::new(Client::open(hook, MemLog::default()).unwrap());
    let gate = StandbyGate::qualified();
    assert_eq!(
        stale.claim(&gate, shard(), &evidence),
        Err(StoreError::Successor(SuccessorRule::State).into())
    );
    let later = receipt_at(&store, shard()).unwrap();
    assert_eq!(
        later.request.generation.get(),
        record().generation.get() + 2
    );
    assert_eq!(later.judged, Some(judged(&shard_at(&store, shard()))));
}

#[test]
fn a_claim_replaces_an_earlier_receipt_only_once_that_receipt_is_settled() {
    let gate = StandbyGate::qualified();
    let disk = successor("vol-0c");
    let here = Phase::Created(disk.volume);
    let (used, retired) = (VolumeState::Fresh, VolumeState::Retired);
    for (case, ahead, phase, state, claims) in [
        ("open", 0, Phase::Open, used, true),
        ("issued", 0, Phase::Issued, used, false),
        ("a created volume short of retired", 0, here, used, false),
        ("a retired one", 0, here, retired, true),
        (
            "no mark, for the next generation",
            1,
            Phase::Issued,
            used,
            true,
        ),
    ] {
        let store = world(Reach::Instance);
        put_volume(&store, made(disk, state));
        let prior = Receipt {
            judged: None,
            ..receipt_of(ahead, layout(), phase)
        };
        put_receipt(&store, prior.clone());
        let before = all_commits(&store);
        let evidence = lost(&shard_at(&store, shard()));
        let claimed = reconciler(&store).claim(&gate, shard(), &evidence);
        let now = receipt_at(&store, shard()).unwrap();
        if !claims {
            assert_eq!(claimed, Err(ReconcileError::Conflict), "{case}");
            assert_eq!((now, all_commits(&store)), (prior, before), "{case}");
            continue;
        }
        let opened = match ahead {
            0 => receipt_of(1, layout(), Phase::Open),
            _ => receipt_of(1, layout(), phase),
        };
        assert_eq!(claimed.unwrap().unwrap().value(), &opened, "{case}");
        assert_eq!((now, all_commits(&store)), (opened, before + 1), "{case}");
        let again = reconciler(&store).claim(&gate, shard(), &evidence);
        assert!(matches!(again, Ok(Some(_))), "{case}: {again:?}");
        assert_eq!(
            all_commits(&store),
            before + 1,
            "{case}: a repeat writes nothing"
        );
    }
}

#[test]
fn a_receipt_with_no_mark_or_a_held_one_drives_no_step() {
    let gate = StandbyGate::qualified();
    let disk = successor("vol-0c");
    for phase in [Phase::Open, Phase::Issued, Phase::Created(disk.volume)] {
        for (held, state) in [
            (false, VolumeState::Fresh),
            (true, VolumeState::Fresh),
            (true, VolumeState::Provisioning),
        ] {
            let store = world(Reach::Instance);
            put_volume(&store, made(disk, state));
            let marked = receipt_of(1, layout(), phase);
            let receipt = Receipt {
                held,
                judged: marked.judged.filter(|_| held),
                ..marked
            };
            put_receipt(&store, receipt.clone());
            let before = all_commits(&store);
            let case = format!("{phase:?}, held {held}, {state:?}");
            let mut steps = reconciler(&store);
            let mut pick = Pick(&zone(&store, std::slice::from_ref(&disk)));
            let made = steps.create_replacement(&gate, shard(), 0, &mut pick);
            let moved = steps.supersede(&gate, shard(), disk.volume);
            let (creates, moves) = match held {
                true => (ReconcileError::Held, ReconcileError::Held),
                false => (ReconcileError::SingleReach, ReconcileError::Stale),
            };
            assert_eq!(made.map(drop), Err(creates), "{case}");
            assert_eq!(moved, Err(moves), "{case}");
            let bound = attached(&store, disk, disk.host, disk.era, disk.instance);
            assert_eq!(bound, Err(moves), "{case}");
            assert_eq!(all_commits(&store), before, "{case}");
            let evidence = lost(&shard_at(&store, shard()));
            let claimed = steps.claim(&gate, shard(), &evidence);
            assert_eq!(claimed.unwrap().unwrap().value().held, held, "{case}");
        }
    }
    let store = world(Reach::Instance);
    put_receipt(&store, receipt_of(1, layout(), Phase::Open));
    let before = all_commits(&store);
    let mut pick = Pick(&zone(&store, std::slice::from_ref(&disk)));
    let beside = reconciler(&store).create_replacement(&gate, shard(), 1, &mut pick);
    assert_eq!(beside.map(drop), Err(ReconcileError::Held));
    assert_eq!(
        all_commits(&store),
        before,
        "a create beside an impaired volume"
    );
}

#[test]
fn a_claim_takes_no_layout_from_an_active_volume_that_names_another_shard() {
    let gate = StandbyGate::qualified();
    let active = record().active;
    for (named, opens) in [(Shard::new(8), false), (None, true), (Some(shard()), true)] {
        let store = world(Reach::Instance);
        rewrite::<VolumeRecord>(&store, Key::Volume(active), |held| VolumeRecord {
            shard: named,
            ..held
        });
        let prior = receipt_of(0, layout(), Phase::Created(active));
        put_receipt(&store, prior.clone());
        let before = all_commits(&store);
        let evidence = lost(&shard_at(&store, shard()));
        let claimed = reconciler(&store).claim(&gate, shard(), &evidence);
        let now = receipt_at(&store, shard()).unwrap();
        match opens {
            true => {
                assert!(matches!(claimed, Ok(Some(_))), "{named:?}: {claimed:?}");
                assert_eq!(now, receipt_of(1, layout(), Phase::Open), "{named:?}");
            }
            false => {
                assert_eq!(claimed, Err(ReconcileError::ForeignVolume));
                assert_eq!((now, all_commits(&store)), (prior, before));
            }
        }
    }
}

#[test]
fn a_latch_over_a_marked_receipt_writes_nothing() {
    let disk = successor("vol-0c");
    let made_of = receipt_of(1, layout(), Phase::Created(disk.volume));
    for reach in REACHES {
        let store = world(reach);
        put_volume(&store, made(disk, VolumeState::Fresh));
        put_receipt(&store, made_of.clone());
        let before = all_commits(&store);
        let latched = reconciler(&store).latch(&StandbyGate::qualified(), made_of.request);
        assert_eq!(latched, Err(ReconcileError::SingleReach), "{reach:?}");
        assert_eq!(all_commits(&store), before, "{reach:?}");
    }
}

#[test]
fn an_abandon_beside_another_impaired_volume_holds_the_next_attempt_until_a_release() {
    let gate = StandbyGate::qualified();
    let (one, two) = (successor("vol-0c"), successor("vol-0d"));
    let made_of = receipt_of(1, layout(), Phase::Created(one.volume));
    for reach in REACHES {
        let store = world(reach);
        put_volume(&store, made(one, VolumeState::Fresh));
        put_receipt(&store, made_of.clone());
        let mut steps = reconciler(&store);
        let retired = steps.retire_created(&gate, &made_of).unwrap();
        let next = steps.abandon(&gate, shard(), &made_of, &retired, 1, false);
        let opened = Receipt {
            attempt: 2,
            phase: Phase::Open,
            held: true,
            ..made_of.clone()
        };
        assert_eq!(next.unwrap().value(), &opened, "{reach:?}");
        let before = all_commits(&store);
        let disks = [one, two];
        let zone = zone(&store, &disks);
        let held = steps.create_replacement(&gate, shard(), 0, &mut Pick(&zone));
        assert_eq!(held.map(drop), Err(ReconcileError::Held), "{reach:?}");
        assert_eq!(all_commits(&store), before, "{reach:?}");
        let release = super::reconcile::OperatorRelease::diagnosed();
        steps.release_hold(&release, made_of.request).unwrap();
        let beside = steps.create_replacement(&gate, shard(), 1, &mut Pick(&zone));
        assert_eq!(beside.unwrap().value().volume, two.volume, "{reach:?}");
    }
}

fn parked_retirement(store: &Shared, disk: Disk, observed: Option<&Receipt>) {
    let armed = store.clone();
    let hook = hooked(
        store,
        Key::Volume(disk.volume),
        Point::BeforeWrite,
        move || armed.schedule(Arm::Hold),
    );
    let mut steps = over(hook);
    let sent = match observed {
        Some(receipt) => steps.retire_created(&StandbyGate::qualified(), receipt),
        None => steps.retire(shard(), disk.volume),
    };
    assert_eq!(sent, Err(StoreError::Unknown.into()));
}

fn landing(store: &Shared, disk: Disk) -> crate::storage::store::sim::Hook {
    let parked = store.clone();
    hooked(
        store,
        Key::Volume(disk.volume),
        Point::BeforeWrite,
        move || {
            let landed = parked.release();
            assert!(matches!(landed[..], [Outcome::Committed(_)]), "{landed:?}");
        },
    )
}

#[test]
fn a_retirement_that_lands_ahead_of_the_volume_fence_ends_the_step_ahead_of_its_shard_write() {
    let told = told(Story::Abandon, Reach::Instance);
    let one = told.disks[0];
    let receipt = receipt_at(&told.store, shard()).unwrap();
    parked_retirement(&told.store, one, Some(&receipt));
    let before = stored(&told.store);
    let moved =
        over(landing(&told.store, one)).supersede(&StandbyGate::qualified(), shard(), one.volume);
    assert_eq!(moved, condition());
    assert_eq!(stored(&told.store), before, "no shard write is sent");
    let left = volume_now(&told.store, one.volume);
    assert_eq!(left.state, VolumeState::Retired);
    finish(&told.zone(), told.from);
    settled(&told.zone(), told.from + 1, "the next attempt");
}

#[test]
fn a_create_whose_disk_a_late_sweep_retires_picks_another_disk() {
    let (one, two) = (successor("vol-0c"), successor("vol-0d"));
    let store = world(Reach::Instance);
    let from = record().generation.get();
    put_volume(&store, made(one, VolumeState::Provisioning));
    parked_retirement(&store, one, None);
    let disks = [one, two];
    let zone = zone(&store, &disks);
    let evidence = lost(&shard_at(&store, shard()));
    let ended = run(&mut over(landing(&store, one)), &zone, Some(&evidence));
    assert_eq!(ended, Err(ReconcileError::Conflict));
    let receipt = receipt_at(&store, shard()).unwrap();
    assert_eq!((receipt.attempt, receipt.phase), (1, Phase::Issued));
    finish(&zone, from);
    assert_eq!(stored(&store).1.active, two.volume);
    settled(&zone, from + 1, "the disk that the sweep left");
}

#[test]
fn a_build_whose_mark_writer_is_held_claims_nothing_and_reads_nothing() {
    let store = world(Reach::Instance);
    let evidence = lost(&shard_at(&store, shard()));
    let recorder = Recorder::new(&store);
    let mut steps = recorded(&recorder);
    let gate = StandbyGate::qualified();
    let _held = super::loss::WriterHeld::judged();
    assert_eq!(
        steps.claim(&gate, shard(), &evidence),
        Err(StoreError::Successor(SuccessorRule::State).into())
    );
    assert!(requests(&recorder).is_empty());
}

fn second(store: &Shared) -> Shard {
    let other = Shard::new(8).unwrap();
    let held = ShardRecord {
        shard: other,
        active: first(other),
        checkpoint: None,
        cut: 0,
        ancestry: Ancestry::default(),
        ..populated(Reach::Instance)
    };
    client(store)
        .create_shard(ShardRecord {
            reach: Reach::Shared,
            attempts: 0,
            label: None,
            binding: None,
            ..held
        })
        .unwrap();
    rewrite::<ShardRecord>(store, Key::Shard(other), |_| held);
    put_volume(
        store,
        VolumeRecord {
            volume: held.active,
            shard: Some(other),
            ..displaced()
        },
    );
    other
}

#[test]
fn a_shard_that_loses_a_disk_to_another_shard_or_to_an_unnamed_record_takes_another_disk() {
    let (one, two) = (successor("vol-0c"), successor("vol-0d"));
    let from = record().generation.get();
    for named in [true, false] {
        let store = world(Reach::Instance);
        let other = second(&store);
        let winner = store.clone();
        let left = Rc::new(RefCell::new(None));
        let seen = Rc::clone(&left);
        let hook = hooked(
            &store,
            Key::Volume(one.volume),
            Point::BeforeWrite,
            move || {
                match named {
                    true => created(&winner, one),
                    false => put_volume(
                        &winner,
                        VolumeRecord {
                            shard: None,
                            ..made(one, VolumeState::Provisioning)
                        },
                    ),
                }
                seen.replace(Some((
                    volume_now(&winner, one.volume),
                    all_commits(&winner),
                )));
            },
        );
        let disks = [one, two];
        let zone = Zone {
            shard: other,
            ..zone(&store, &disks)
        };
        let evidence = lost(&shard_at(&store, other));
        let mut loser = Reconciler::new(Client::open(hook, MemLog::default()).unwrap());
        let ended = run(&mut loser, &zone, Some(&evidence));
        assert_eq!(ended, Err(ReconcileError::Conflict), "named {named}");
        let held = (volume_now(&store, one.volume), all_commits(&store));
        assert_eq!(
            left.take(),
            Some(held),
            "named {named}: no write to the disk"
        );
        finish(&zone, from);
        let now = shard_at(&store, other);
        assert_eq!((now.generation.get(), now.active), (from + 1, two.volume));
        sound(&store, other, "the second shard");
        if named {
            finish(&self::zone(&store, &disks), from);
            assert_eq!(shard_at(&store, shard()).active, one.volume);
            sound(&store, shard(), "the first shard");
        }
    }
}

#[test]
fn a_created_volume_whose_record_reads_otherwise_than_the_receipt_ends_in_conflict() {
    let disk = successor("vol-0c");
    let wider = Layout {
        entries: layout().entries + 1,
        ..layout()
    };
    let gate = StandbyGate::qualified();
    for blank in [VolumeState::Provisioning, VolumeState::Fresh].map(|state| made(disk, state)) {
        for (case, held) in [
            (
                "another shard",
                VolumeRecord {
                    shard: Shard::new(8),
                    ..blank.clone()
                },
            ),
            (
                "no shard",
                VolumeRecord {
                    shard: None,
                    ..blank.clone()
                },
            ),
            (
                "another layout",
                VolumeRecord {
                    layout: wider,
                    ..blank.clone()
                },
            ),
        ] {
            let store = world(Reach::Instance);
            put_volume(&store, held.clone());
            put_receipt(&store, receipt_of(1, layout(), Phase::Created(disk.volume)));
            let before = all_commits(&store);
            let mut pick = Pick(&zone(&store, std::slice::from_ref(&disk)));
            let mut steps = reconciler(&store);
            let made = steps.create_replacement(&gate, shard(), 0, &mut pick);
            assert_eq!(made.map(drop), Err(ReconcileError::Conflict), "{case}");
            let moved = steps.supersede(&gate, shard(), disk.volume);
            assert_eq!(moved, Err(ReconcileError::Conflict), "{case}");
            assert_eq!(all_commits(&store), before, "{case}");
            assert_eq!(volume_now(&store, disk.volume), held, "{case}");
        }
    }
}

#[test]
fn the_shard_write_takes_only_a_fresh_volume_with_one_attach_that_binds_an_instance() {
    let disk = successor("vol-0c");
    let fresh = made(disk, VolumeState::Fresh);
    let mut unbound = fresh.clone();
    unbound.events[0].instance = None;
    let mut served = fresh.clone();
    served.pairs = vec![super::records::RecordedPair {
        host: disk.host,
        pair: crate::failover::fresh::tests::own(),
        attach: 0,
        limits: None,
    }];
    let gate = StandbyGate::qualified();
    for (case, held) in [
        ("no attach event", made(disk, VolumeState::Provisioning)),
        ("an active volume", made(disk, VolumeState::Active)),
        ("a retired volume", made(disk, VolumeState::Retired)),
        ("an attach that binds no instance", unbound),
        ("a volume with an enrolled pair", served),
    ] {
        let store = world(Reach::Instance);
        put_volume(&store, held.clone());
        put_receipt(&store, receipt_of(1, layout(), Phase::Created(disk.volume)));
        let before = all_commits(&store);
        let moved = reconciler(&store).supersede(&gate, shard(), disk.volume);
        assert_eq!(moved, Err(ReconcileError::Conflict), "{case}");
        assert_eq!(all_commits(&store), before, "{case}");
        assert_eq!(volume_now(&store, disk.volume), held, "{case}");
    }
}

fn over<S: Store>(store: S) -> Reconciler<S, MemLog> {
    Reconciler::new(Client::open(store, MemLog::default()).unwrap())
}

fn ended(store: &Shared) -> Evidence {
    evidence_of::ended(&shard_at(store, shard()))
}

#[test]
fn of_two_deciders_on_one_read_version_one_commits_and_the_loser_rereads_and_retains() {
    let gate = StandbyGate::qualified();
    let disk = successor("vol-0c");
    let store = world(Reach::Instance);
    raised(&store, disk);
    let read = stored(&store).1;
    let before = commits(&store);
    let winner = store.clone();
    let hook = hooked(&store, Key::Shard(shard()), Point::BeforeWrite, move || {
        reconciler(&winner)
            .supersede(&StandbyGate::qualified(), shard(), disk.volume)
            .unwrap();
    });
    assert_eq!(
        over(hook).supersede(&gate, shard(), disk.volume),
        condition()
    );
    assert_eq!(commits(&store), before + 1);
    assert_eq!(stored(&store).1, expected(&read, disk));
    let mut loser = reconciler(&store);
    assert_eq!(
        loser.supersede(&gate, shard(), disk.volume),
        Err(ReconcileError::Stale)
    );
    let stale = evidence_of::ended(&read);
    assert_eq!(loser.claim(&gate, shard(), &stale), Ok(None));
    assert_eq!(commits(&store), before + 1);
}

#[test]
fn a_decider_behind_the_returning_owner_s_bump_rereads_and_retains_on_the_new_binding() {
    let gate = StandbyGate::qualified();
    let store = world(Reach::Instance);
    let read = stored(&store).1;
    started(&store, b"incarn-8");
    let recorder = Recorder::new(&store);
    let claimed = recorded(&recorder).claim(&gate, shard(), &evidence_of::ended(&read));
    assert_eq!(claimed, Ok(None));
    assert_eq!(requests(&recorder), [(false, Key::Shard(shard()))]);
    let now = stored(&store).1;
    assert_eq!((now.generation, now.attempts), (read.generation, 3));
    assert_eq!(now.binding, Some(binding(b"incarn-8")));
    assert_eq!(receipt_at(&store, shard()), None);
}

#[test]
fn a_returning_owner_s_bump_behind_the_successor_write_mints_nothing_and_issues_no_medium_command()
{
    use crate::failover::restart::tests as restart_fixture;
    use crate::failover::single_reach::SingleReachCheck;
    use crate::failover::single_reach::tests::{
        Script, instance, restart_for, restart_store, single,
    };
    let held = ShardRecord {
        label: Some(committed()),
        ..single(restart_fixture::shard_record(3), instance())
    };
    let store = restart_store(held);
    let writer = store.clone();
    let next = Disk {
        host: held.owner,
        ..successor("vol-0c")
    };
    let mut script = Script::new(restart_fixture::own()).on("ready", move || {
        let won = replace(&writer, &evidence_of::opened(&held), next);
        assert!(matches!(won, Ok(Some(_))), "{won:?}");
    });
    let refused = restart_for(restart_fixture::restart().holder, instance())
        .run(&mut client(&store), &restart_fixture::sample(), &mut script)
        .map(drop)
        .unwrap_err();
    assert_eq!(
        refused.check,
        SingleReachCheck::Bump(StoreError::Refused(Refusal::Condition))
    );
    assert_eq!(
        script.calls(),
        ["start", "ready"],
        "no mint and no medium command"
    );
    assert_eq!(stored(&store).1, expected(&held, next));
}

#[test]
fn a_returning_holder_of_the_superseded_volume_issues_no_device_command() {
    use crate::failover::restart::tests as restart_fixture;
    use crate::failover::single_reach::SingleReachCheck;
    use crate::failover::single_reach::tests::{
        Script, instance, restart_for, restart_store, single,
    };
    let held = ShardRecord {
        label: Some(committed()),
        ..single(restart_fixture::shard_record(3), instance())
    };
    let store = restart_store(held);
    let next = Disk {
        host: held.owner,
        ..successor("vol-0c")
    };
    let won = replace(&store, &evidence_of::opened(&held), next);
    assert!(matches!(won, Ok(Some(_))), "{won:?}");
    let written = commits(&store);
    let holder = restart_fixture::restart().holder;
    assert_eq!(
        (holder.volume, holder.host),
        (held.active, next.host),
        "premise: the returning holder names the superseded volume on the successor's host"
    );
    let mut script = Script::new(restart_fixture::own());
    let refused = restart_for(holder, instance())
        .run(&mut client(&store), &restart_fixture::sample(), &mut script)
        .map(drop)
        .unwrap_err();
    assert_eq!(refused.check, SingleReachCheck::Deposed);
    assert!(script.calls().is_empty(), "{:?}", script.calls());
    assert_eq!(commits(&store), written);
    assert_eq!(stored(&store).1, expected(&held, next));
}

#[test]
fn a_shared_record_retains_under_every_evidence_form_and_writes_nothing() {
    let gate = StandbyGate::qualified();
    let store = Shared::new();
    client(&store)
        .create_shard(ShardRecord {
            spare: None,
            ..record()
        })
        .unwrap();
    let record = stored(&store).1;
    let judged = populated(Reach::Instance);
    assert_eq!(
        (judged.shard, judged.generation, judged.active),
        (record.shard, record.generation, record.active),
        "premise: the evidence names the shared record's shard, generation and volume"
    );
    let recorder = Recorder::new(&store);
    for evidence in [evidence_of::opened(&judged), evidence_of::ended(&judged)] {
        let claimed = recorded(&recorder).claim(&gate, shard(), &evidence);
        assert_eq!(claimed, Ok(None));
        assert_eq!(requests(&recorder), [(false, Key::Shard(shard()))]);
    }
}

#[test]
fn a_lost_volume_starts_the_next_generation_on_attached_reach_and_a_decider_behind_a_bump_commits_nothing()
 {
    let gate = StandbyGate::qualified();
    let disk = successor("vol-0c");
    let store = world(Reach::Attached);
    let read = stored(&store).1;
    started(&store, b"incarn-8");
    let before = all_commits(&store);
    let stale = reconciler(&store).claim(&gate, shard(), &evidence_of::failed(&read, 0));
    assert_eq!(
        stale,
        Ok(None),
        "a judgement made beside the earlier attempt"
    );
    assert_eq!(all_commits(&store), before);
    let bumped = stored(&store).1;
    let moved = replace(&store, &evidence_of::failed(&bumped, 0), disk);
    assert!(matches!(moved, Ok(Some(_))), "{moved:?}");
    assert_eq!(stored(&store).1, expected(&bumped, disk));
}

#[test]
fn a_volume_lost_beside_another_is_claimed_held_and_goes_on_behind_the_operator_s_release() {
    let gate = StandbyGate::qualified();
    let disk = successor("vol-0c");
    for claimed_ahead in [false, true] {
        let store = world(Reach::Attached);
        let read = stored(&store).1;
        let mut steps = reconciler(&store);
        if claimed_ahead {
            let alone = steps.claim(&gate, shard(), &evidence_of::failed(&read, 0));
            assert!(!alone.unwrap().unwrap().value().held, "premise");
        }
        let beside = evidence_of::failed(&read, 1);
        let shard_writes = commits(&store);
        for call in ["the claim", "its repeat"] {
            let held = steps.claim(&gate, shard(), &beside).unwrap().unwrap();
            let held = held.value();
            assert_eq!(
                (held.held, held.released, held.phase, held.judged),
                (true, false, Phase::Open, Some(judged(&read))),
                "{call}"
            );
        }
        assert_eq!(commits(&store), shard_writes, "a hold at Open");
        let before = all_commits(&store);
        let created =
            steps.create_replacement(&gate, shard(), 0, &mut Pick(&zone(&store, &[disk])));
        assert_eq!(created.map(drop), Err(ReconcileError::Held));
        assert_eq!(
            all_commits(&store),
            before,
            "a held receipt creates nothing"
        );

        let request = receipt_at(&store, shard()).unwrap().request;
        let release = super::reconcile::OperatorRelease::diagnosed();
        steps.release_hold(&release, request).unwrap();
        let again = steps.claim(&gate, shard(), &beside).unwrap().unwrap();
        assert!(!again.value().held, "a released receipt stays released");
        let moved = replace(&store, &beside, disk);
        assert!(matches!(moved, Ok(Some(_))), "{moved:?}");
        assert_eq!(stored(&store).1, expected(&read, disk));
    }
}

#[test]
fn the_step_ends_exhausted_at_the_last_generation_with_no_write() {
    let gate = StandbyGate::qualified();
    let last = ShardRecord {
        generation: ShardGeneration::new(u64::from(u32::MAX - 1)).unwrap(),
        checkpoint: None,
        cut: 0,
        ancestry: Ancestry::default(),
        ..populated(Reach::Instance)
    };
    let store = world(Reach::Instance);
    rewrite::<ShardRecord>(&store, Key::Shard(shard()), |_| last);
    let before = all_commits(&store);
    let claimed = reconciler(&store).claim(&gate, shard(), &ended(&store));
    assert_eq!(claimed, Err(ReconcileError::Exhausted));
    assert_eq!(all_commits(&store), before);
}

#[test]
fn the_successor_takes_the_host_of_its_volume_s_attach_and_an_attach_for_another_host_conflicts() {
    for reach in REACHES {
        let store = world(reach);
        let read = stored(&store).1;
        let disk = Disk {
            host: Host::new(99).unwrap(),
            ..successor("vol-0c")
        };
        created(&store, disk);
        attached(&store, disk, disk.host, disk.era, disk.instance).unwrap();
        let elsewhere = attached(&store, disk, record().owner, disk.era, disk.instance);
        assert_eq!(elsewhere, Err(ReconcileError::Conflict), "{reach:?}");
        let gate = StandbyGate::qualified();
        reconciler(&store)
            .supersede(&gate, shard(), disk.volume)
            .unwrap();
        assert_eq!(stored(&store).1, expected(&read, disk), "{reach:?}");
    }
}

#[test]
fn a_rerun_after_a_crash_inside_the_creation_records_the_attach_on_the_provisioned_volume() {
    let store = world(Reach::Instance);
    let disk = Disk {
        era: successor("vol-0c").era + 1,
        ..successor("vol-0c")
    };
    created(&store, disk);
    let blank = volume_now(&store, disk.volume);
    assert_eq!(blank, made(disk, VolumeState::Provisioning));
    finish(&zone(&store, &[disk]), record().generation.get());
    assert_eq!(
        volume_now(&store, disk.volume),
        made(disk, VolumeState::Fresh),
        "the attach event holds the era that the caller names"
    );
}

#[test]
fn an_unknown_successor_write_behind_the_owner_s_bump_commits_nothing_and_a_claim_retains() {
    let gate = StandbyGate::qualified();
    for arm in [Arm::Hold, Arm::Failure { commit: false }] {
        let store = world(Reach::Instance);
        raised(&store, successor("vol-0c"));
        let earlier = ended(&store);
        let before = commits(&store);
        let owner = store.clone();
        let hook = hooked(&store, Key::Shard(shard()), Point::BeforeWrite, move || {
            started(&owner, b"incarn-8");
            owner.schedule(arm);
        });
        let moved = over(hook).supersede(&gate, shard(), successor("vol-0c").volume);
        assert_eq!(moved, Err(StoreError::Unknown.into()), "{arm:?}");
        let parked: &[Outcome] = match arm {
            Arm::Hold => &[Outcome::NotCommitted(Refusal::Condition)],
            _ => &[],
        };
        assert_eq!(store.release(), parked, "{arm:?}");
        assert_eq!(commits(&store), before + 1, "{arm:?}: the bump alone");
        let claimed = reconciler(&store).claim(&gate, shard(), &earlier);
        assert_eq!(claimed, Ok(None), "{arm:?}");
        assert_eq!(stored(&store).1.binding, Some(binding(b"incarn-8")));
    }
}

fn sized(store: &Shared, layout: Layout) {
    let key = Key::Volume(record().active);
    rewrite::<VolumeRecord>(store, key, |held| VolumeRecord { layout, ..held });
}

#[track_caller]
fn starts_nothing(layout: Layout, refusal: LayoutRefusal) {
    let gate = StandbyGate::qualified();
    let store = world(Reach::Instance);
    sized(&store, layout);
    let before = all_commits(&store);
    let recorder = Recorder::new(&store);
    let claimed = recorded(&recorder).claim(&gate, shard(), &ended(&store));
    assert_eq!(claimed, Err(ReconcileError::Layout(refusal)), "{layout:?}");
    assert!(requests(&recorder).iter().all(|(writes, _)| !writes));
    assert_eq!(all_commits(&store), before, "{layout:?}");
}

#[test]
fn the_step_refuses_a_layout_prefix_that_leaves_fewer_than_two_payload_units_before_any_write() {
    use crate::storage::{LOCATOR_START_LIMIT, PREFIX_UNIT_MAX};
    assert_eq!(PREFIX_UNIT_MAX, LOCATOR_START_LIMIT - 2);
    for units in [PREFIX_UNIT_MAX + 1, LOCATOR_START_LIMIT, u64::MAX] {
        let past = Layout { units, ..layout() };
        assert_eq!(past.check_floor(), Ok(()), "{units}");
        let max = PREFIX_UNIT_MAX;
        starts_nothing(past, LayoutRefusal::TooWide { units, max });
    }
    let gate = StandbyGate::qualified();
    let store = world(Reach::Instance);
    let widest = Layout {
        units: PREFIX_UNIT_MAX,
        ..layout()
    };
    sized(&store, widest);
    let claimed = reconciler(&store).claim(&gate, shard(), &ended(&store));
    assert_eq!(claimed.unwrap().unwrap().value().layout, widest);
}

fn floor() -> u64 {
    let Layout { slots, entries, .. } = layout();
    super::records::prefix_floor(u64::from(slots), u64::from(entries)).unwrap()
}

#[test]
fn the_step_refuses_a_layout_and_an_era_its_creation_refuses_before_any_write_request() {
    let least = floor() + 6;
    for units in [floor(), floor() + 5] {
        let flat = Layout { units, ..layout() };
        assert_eq!(flat.check_floor(), Ok(()));
        starts_nothing(flat, LayoutRefusal::TooFewDeltaBlocks { units, least });
    }
    let disk = successor("vol-0c");
    let store = world(Reach::Instance);
    created(&store, disk);
    let before = all_commits(&store);
    let recorder = Recorder::new(&store);
    let early = recorded(&recorder).record_attach_bound(
        shard(),
        disk.volume,
        (disk.host, super::records::MIN_ERA - 1),
        disk.instance,
    );
    let field = StoreError::Codec(super::records::CodecError::Field);
    assert_eq!(early, Err(field.into()));
    assert!(requests(&recorder).iter().all(|(writes, _)| !writes));
    assert_eq!(all_commits(&store), before);
}

#[test]
fn the_step_starts_a_successor_whose_layout_holds_six_delta_blocks() {
    let store = world(Reach::Instance);
    let least = Layout {
        units: floor() + 6,
        ..layout()
    };
    assert_eq!(super::records::delta_blocks(&least), 6);
    sized(&store, least);
    let gate = StandbyGate::qualified();
    let claimed = reconciler(&store).claim(&gate, shard(), &ended(&store));
    assert_eq!(claimed.unwrap().unwrap().value().layout, least);
}

#[test]
fn a_second_call_behind_an_unsettled_unknown_write_commits_its_successor_and_the_first_write_refuses()
 {
    let gate = StandbyGate::qualified();
    let disk = successor("vol-0c");
    let store = world(Reach::Instance);
    raised(&store, disk);
    let (read, before) = (stored(&store).1, commits(&store));
    let armed = store.clone();
    let hook = hooked(&store, Key::Shard(shard()), Point::BeforeWrite, move || {
        armed.schedule(Arm::Hold)
    });
    let first = over(hook).supersede(&gate, shard(), disk.volume);
    assert_eq!(first, Err(StoreError::Unknown.into()));
    assert_eq!(commits(&store), before, "the first write is in flight");
    reconciler(&store)
        .supersede(&gate, shard(), disk.volume)
        .unwrap();
    assert_eq!(
        store.release(),
        [Outcome::NotCommitted(Refusal::Condition)],
        "the first call's write refuses behind the second call's commit"
    );
    assert_eq!(commits(&store), before + 1);
    assert_eq!(stored(&store).1, expected(&read, disk));
}

#[test]
fn a_creation_that_a_later_generation_outran_returns_no_attach_witness() {
    let (one, two) = (successor("vol-0c"), successor("vol-0d"));
    let store = world(Reach::Instance);
    created(&store, one);
    let other = store.clone();
    let hook = hooked(
        &store,
        Key::Volume(one.volume),
        Point::BeforeWrite,
        move || {
            let from = record().generation.get();
            finish(&zone(&other, &[one, two]), from);
            started(&other, b"incarn-8");
            finish(&zone(&other, &[one, two]), from + 1);
        },
    );
    let paused =
        over(hook).record_attach_bound(shard(), one.volume, (one.host, one.era), one.instance);
    assert_eq!(paused, condition());
    assert_eq!(stored(&store).1.active, two.volume);
    let left = volume_now(&store, one.volume);
    assert_eq!(left.state, VolumeState::Retired);
}

fn created_for_another_shard(store: &Shared, disk: Disk) {
    let other = second(store);
    let gate = StandbyGate::qualified();
    let mut steps = reconciler(store);
    let evidence = lost(&shard_at(store, other));
    steps.claim(&gate, other, &evidence).unwrap().unwrap();
    let theirs = Zone {
        shard: other,
        ..zone(store, std::slice::from_ref(&disk))
    };
    steps
        .create_replacement(&gate, other, 0, &mut Pick(&theirs))
        .unwrap();
    let held = volume_now(store, disk.volume);
    assert_eq!(
        held.shard,
        Some(other),
        "premise: the create names its shard"
    );
}

struct Names(VolumeId);

impl Provider for Names {
    fn create(&mut self, _token: &str, _layout: Layout) -> Result<VolumeId, CreateError> {
        Ok(self.0)
    }
}

#[test]
fn a_rerun_refuses_a_provisioning_volume_record_that_a_receipt_s_create_named_for_another_shard() {
    let gate = StandbyGate::qualified();
    let disk = successor("vol-0c");
    let store = world(Reach::Instance);
    created_for_another_shard(&store, disk);
    let mut steps = reconciler(&store);
    steps
        .claim(&gate, shard(), &ended(&store))
        .unwrap()
        .unwrap();
    let held = volume_now(&store, disk.volume);
    let made = steps.create_replacement(&gate, shard(), 0, &mut Names(disk.volume));
    assert_eq!(made.map(drop), Err(ReconcileError::Conflict));
    assert_eq!(volume_now(&store, disk.volume), held);
    let receipt = receipt_at(&store, shard()).unwrap();
    assert_eq!(receipt.phase, Phase::Issued, "the claim picks again");
}

#[test]
fn a_rerun_refuses_an_attached_volume_record_that_a_receipt_s_create_named_for_another_shard() {
    let gate = StandbyGate::qualified();
    let disk = successor("vol-0c");
    let store = world(Reach::Instance);
    created_for_another_shard(&store, disk);
    let theirs = Shard::new(8).unwrap();
    reconciler(&store)
        .record_attach_bound(theirs, disk.volume, (disk.host, disk.era), disk.instance)
        .unwrap();
    put_receipt(&store, receipt_of(1, layout(), Phase::Created(disk.volume)));
    let before = all_commits(&store);
    let attached = attached(&store, disk, disk.host, disk.era, disk.instance);
    assert_eq!(attached, Err(ReconcileError::Conflict));
    let moved = reconciler(&store).supersede(&gate, shard(), disk.volume);
    assert_eq!(moved, Err(ReconcileError::Conflict));
    assert_eq!(all_commits(&store), before);
}

struct Unstamps {
    inner: Shared,
    drops: bool,
}

impl Store for Unstamps {
    fn namespace(&self) -> Namespace {
        self.inner.namespace()
    }

    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.inner.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        let (Key::Volume(_), Write::Exact { expect, value }, true) = (key, write, self.drops)
        else {
            return self.inner.write(key, write);
        };
        let unnamed = VolumeRecord {
            shard: None,
            ..VolumeRecord::decode(value).unwrap()
        };
        let write = Write::Exact {
            expect: *expect,
            value: unnamed.encode(),
        };
        self.inner.write(key, &write)
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

fn attach_checks(drops: bool) -> Result<(), &'static str> {
    let disk = successor("vol-0c");
    let store = world(Reach::Attached);
    created(&store, disk);
    let through = Unstamps {
        inner: store.clone(),
        drops,
    };
    let attached = over(through).record_attach_bound(
        shard(),
        disk.volume,
        (disk.host, disk.era),
        disk.instance,
    );
    if attached.is_err() {
        return Err("the attach returns its witness");
    }
    if volume_now(&store, disk.volume).shard != Some(shard()) {
        return Err("behind the attach the volume record names the shard it named before it");
    }
    Ok(())
}

#[test]
fn negative_control_an_attach_write_that_drops_the_shard_the_volume_record_names() {
    assert_eq!(attach_checks(false), Ok(()));
    assert_eq!(
        attach_checks(true),
        Err("behind the attach the volume record names the shard it named before it")
    );
}

#[test]
fn an_unknown_attach_write_ends_the_step_unknown_and_a_rerun_returns_the_witness() {
    for commit in [false, true] {
        let disk = successor("vol-0c");
        let store = world(Reach::Instance);
        created(&store, disk);
        store.schedule(Arm::Pass);
        store.schedule(Arm::Pass);
        store.schedule(Arm::Pass);
        store.schedule(Arm::Timeout { commit });
        let first = attached(&store, disk, disk.host, disk.era, disk.instance);
        assert_eq!(first, Err(StoreError::Unknown.into()), "commit {commit}");
        let state = volume_now(&store, disk.volume).state;
        assert_eq!(state == VolumeState::Fresh, commit);
        let again = attached(&store, disk, disk.host, disk.era, disk.instance);
        assert!(again.is_ok(), "commit {commit}: {again:?}");
        let held = volume_now(&store, disk.volume);
        assert_eq!(held, made(disk, VolumeState::Fresh), "commit {commit}");
    }
}

#[test]
fn every_entry_refuses_a_format_7_shard_record_ahead_of_its_first_write() {
    let _narrow = crate::storage::store_tests::narrow_writer();
    let gate = StandbyGate::qualified();
    let disk = successor("vol-0c");
    for phase in [Phase::Open, Phase::Created(disk.volume)] {
        let store = world(Reach::Instance);
        put_volume(&store, made(disk, VolumeState::Retired));
        let receipt = receipt_of(1, layout(), phase);
        put_receipt(&store, receipt.clone());
        let retired = reconciler(&store).retire(shard(), disk.volume).unwrap();
        widen(&store);
        let before = all_commits(&store);
        let recorder = Recorder::new(&store);
        let mut steps = recorded(&recorder);
        let refused = Err(ReconcileError::Conflict);
        let claimed = steps.claim(&gate, shard(), &ended(&store));
        assert_eq!(claimed.map(drop), refused, "{phase:?}");
        let mut pick = Pick(&zone(&store, std::slice::from_ref(&disk)));
        for others in [0, 1] {
            let made = steps.create_replacement(&gate, shard(), others, &mut pick);
            assert_eq!(made.map(drop), refused, "{phase:?} {others}");
        }
        let attach = (disk.host, disk.era);
        let attached = steps.record_attach_bound(shard(), disk.volume, attach, disk.instance);
        assert_eq!(attached.map(drop), refused, "{phase:?}");
        assert_eq!(
            steps.supersede(&gate, shard(), disk.volume).map(drop),
            refused,
            "{phase:?}"
        );
        let left = steps.abandon(&gate, shard(), &receipt, &retired, 0, false);
        let abandoned = match phase {
            Phase::Created(_) => refused,
            Phase::Open | Phase::Issued => Err(ReconcileError::Stale),
        };
        assert_eq!(left.map(drop), abandoned, "{phase:?}");
        assert!(requests(&recorder).iter().all(|(writes, _)| !writes));
        assert_eq!(all_commits(&store), before, "{phase:?}");
    }
}

#[test]
fn the_shard_write_takes_only_the_created_volume_that_its_caller_names() {
    let gate = StandbyGate::qualified();
    let (judged, recorded) = (successor("vol-0c"), successor("vol-0d"));
    for reach in [Reach::Instance, Reach::Attached] {
        let store = world(reach);
        raised(&store, recorded);
        let before = all_commits(&store);
        let moved = reconciler(&store).supersede(&gate, shard(), judged.volume);
        assert_eq!(moved, Err(ReconcileError::Stale), "{reach:?}");
        assert_eq!(all_commits(&store), before, "{reach:?}: no write");
        let moved = reconciler(&store).supersede(&gate, shard(), recorded.volume);
        assert!(moved.is_ok(), "{reach:?}: {moved:?}");
    }
}

#[test]
fn a_hold_that_a_claim_latches_on_a_created_receipt_refuses_a_shard_write_parked_ahead_of_it() {
    let gate = StandbyGate::qualified();
    let disk = successor("vol-0c");
    let store = world(Reach::Attached);
    raised(&store, disk);
    let read = stored(&store).1;
    let peer = store.clone();
    let hook = hooked(&store, Key::Shard(shard()), Point::BeforeWrite, move || {
        let beside = evidence_of::failed(&shard_at(&peer, shard()), 1);
        let held = reconciler(&peer).claim(&StandbyGate::qualified(), shard(), &beside);
        let held = held.unwrap().unwrap();
        assert_eq!(
            (held.value().held, held.value().phase),
            (true, Phase::Created(disk.volume)),
            "premise: the claim latches the created receipt"
        );
    });
    let parked = over(hook).supersede(&gate, shard(), disk.volume);
    assert_eq!(
        stored(&store).1,
        read,
        "the shard write commits behind a latched hold: {parked:?}"
    );
    assert!(receipt_at(&store, shard()).unwrap().held);
}

#[test]
fn a_shard_write_in_flight_refuses_behind_a_hold_that_the_next_claim_latches() {
    let gate = StandbyGate::qualified();
    let disk = successor("vol-0c");
    let store = world(Reach::Attached);
    raised(&store, disk);
    let (read, before) = (stored(&store).1, commits(&store));
    let armed = store.clone();
    let hook = hooked(&store, Key::Shard(shard()), Point::BeforeWrite, move || {
        armed.schedule(Arm::Hold)
    });
    let first = over(hook).supersede(&gate, shard(), disk.volume);
    assert_eq!(first, Err(StoreError::Unknown.into()));
    assert_eq!(commits(&store), before, "the shard write is in flight");
    let mut steps = reconciler(&store);
    let beside = evidence_of::failed(&read, 1);
    let held = steps.claim(&gate, shard(), &beside).unwrap().unwrap();
    assert_eq!(
        (held.value().held, held.value().phase),
        (true, Phase::Created(disk.volume)),
        "premise: the claim latches the created receipt"
    );
    assert_eq!(
        steps.supersede(&gate, shard(), disk.volume),
        Err(ReconcileError::Held),
        "a shard write that reads the receipt behind the hold"
    );
    assert_eq!(
        store.release(),
        [Outcome::NotCommitted(Refusal::Condition)],
        "the write in flight lands behind the hold"
    );
    assert_eq!(stored(&store).1, read, "the shard stays at g");
}

fn in_flight(store: &Shared, disk: Disk) {
    let armed = store.clone();
    let parks = move || armed.schedule(Arm::Hold);
    let hook = hooked(store, Key::Shard(shard()), Point::BeforeWrite, parks);
    let first = over(hook).supersede(&StandbyGate::qualified(), shard(), disk.volume);
    assert_eq!(first, Err(StoreError::Unknown.into()), "premise");
}

fn left_held(store: &Shared) -> Receipt {
    rewrite::<Receipt>(store, Key::Replacement(shard()), |receipt| Receipt {
        held: true,
        ..receipt
    });
    receipt_at(store, shard()).unwrap()
}

#[test]
fn a_claim_or_a_latch_over_a_hold_that_its_writer_left_at_created_writes_the_barrier() {
    let gate = StandbyGate::qualified();
    let disk = successor("vol-0c");
    for path in ["claim", "latch"] {
        let store = world(Reach::Attached);
        raised(&store, disk);
        let read = stored(&store).1;
        in_flight(&store, disk);
        let left = left_held(&store);
        let receipt = Key::Replacement(shard());
        let before = (commits(&store), version_of(&store, receipt));
        let mut steps = reconciler(&store);
        let held = match path {
            "claim" => {
                let beside = evidence_of::failed(&read, 1);
                steps.claim(&gate, shard(), &beside).map(Option::unwrap)
            }
            _ => steps.latch(&gate, left.request),
        };
        assert_eq!(held.unwrap().value(), &left, "{path}");
        assert_eq!(
            (commits(&store), version_of(&store, receipt)),
            (before.0 + 1, before.1),
            "{path}: one write-back of the shard record and no receipt write"
        );
        assert_eq!(
            store.release(),
            [Outcome::NotCommitted(Refusal::Condition)],
            "{path}: the write in flight lands behind the barrier"
        );
        assert_eq!(stored(&store).1, read, "{path}: the shard stays at g");
    }
}

#[test]
fn a_hold_whose_write_back_loses_to_the_shard_write_in_flight_ends_in_hold_lost() {
    let gate = StandbyGate::qualified();
    let disk = successor("vol-0c");
    for path in ["claim", "claim over a hold", "latch over a hold"] {
        let store = world(Reach::Attached);
        raised(&store, disk);
        let read = stored(&store).1;
        in_flight(&store, disk);
        let request = receipt_at(&store, shard()).unwrap().request;
        if path != "claim" {
            left_held(&store);
        }
        let flight = store.clone();
        let lands = move || {
            let landed = flight.release();
            assert!(matches!(landed[..], [Outcome::Committed(_)]), "{landed:?}");
        };
        let mut steps = over(hooked(
            &store,
            Key::Shard(shard()),
            Point::BeforeWrite,
            lands,
        ));
        let held = match path {
            "latch over a hold" => steps.latch(&gate, request).map(drop),
            _ => {
                let beside = evidence_of::failed(&read, 1);
                steps.claim(&gate, shard(), &beside).map(drop)
            }
        };
        assert_eq!(held, Err(ReconcileError::HoldLost), "{path}");
        assert!(receipt_at(&store, shard()).unwrap().held, "{path}");
        assert_eq!(stored(&store).1, expected(&read, disk), "{path}");
    }
}
