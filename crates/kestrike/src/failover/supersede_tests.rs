use super::flip::{FlipRefusal, superseded};
use super::loss::tests::single_reach::single;
use super::loss::tests::{Plant, with_plant};
use super::loss::{Decision, Evidence, Phase, Receipt, Request as Replacement, single_reach};
use super::reconcile::{ReconcileError, Reconciler, StandbyGate};
use super::records::{
    Ancestry, EventKind, Execution, Host, Layout, NamedCheckpoint, Reach, Record, ShardRecord,
    Suffix, TenureBinding, VolumeId, VolumeRecord, VolumeState,
};
use crate::failover::attachments::InstanceId;
use crate::net::ownership::ShardGeneration;
use crate::storage::store::sim::{MemLog, Point, Recorder, Request, Shared, hooked};
use crate::storage::store::{Client, Flipped, Key, Refusal, StoreError, Write};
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

#[derive(Debug, Clone, Copy)]
pub(crate) struct Disk {
    pub(crate) volume: VolumeId,
    pub(crate) host: Host,
    pub(crate) layout: Layout,
    pub(crate) era: u32,
}

fn successor(volume: &str) -> Disk {
    let attached = crate::failover::fresh::tests::volume_record();
    Disk {
        volume: VolumeId::new(volume).unwrap(),
        host: record().owner,
        layout: attached.layout,
        era: attached.events[0].era,
    }
}

pub(crate) fn replace(
    store: &Shared,
    evidence: &Evidence,
    disk: Disk,
) -> Result<Option<Flipped>, ReconcileError> {
    let mut client = client(store);
    let read = client.read::<ShardRecord>(Key::Shard(shard()))?;
    if !matches!(single_reach(read.value(), evidence), Decision::Provision(_)) {
        return Ok(None);
    }
    let mut steps = Reconciler::new(client);
    steps.provision_for(shard(), disk.volume, disk.layout)?;
    steps.record_attach(disk.volume, disk.host, disk.era)?;
    let mut client = crate::storage::store_tests::client(store);
    Ok(Some(client.supersede(&read, disk.volume, disk.host)?))
}

fn reconciler(store: &Shared) -> Reconciler<Shared, MemLog> {
    Reconciler::new(client(store))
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
    if written.is_err() {
        return Err("the writing client admits its successor write");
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

fn instance() -> InstanceId {
    InstanceId::new("i-0fedcba9876543210").unwrap()
}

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
        layout: disk.layout,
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
        held: false,
        released: false,
        fence: None,
        judged: None,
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
        entries: disk.layout.entries + 1,
        ..disk.layout
    };
    let (blank, used) = (VolumeState::Provisioning, VolumeState::Fresh);
    let rows = [
        ("open, adoptable", 1, disk.layout, Phase::Open, blank, true),
        ("open, attached", 1, disk.layout, Phase::Open, used, false),
        ("open, another layout", 1, wider, Phase::Open, blank, false),
        (
            "issued, adoptable",
            1,
            disk.layout,
            Phase::Issued,
            blank,
            true,
        ),
        (
            "issued, attached",
            1,
            disk.layout,
            Phase::Issued,
            used,
            true,
        ),
        (
            "created here, adoptable",
            1,
            disk.layout,
            Phase::Created(disk.volume),
            blank,
            true,
        ),
        (
            "created here, attached",
            1,
            disk.layout,
            Phase::Created(disk.volume),
            used,
            true,
        ),
        (
            "created elsewhere",
            1,
            disk.layout,
            Phase::Created(elsewhere),
            blank,
            false,
        ),
        ("settled, open", 0, disk.layout, Phase::Open, blank, false),
        (
            "settled, created here",
            0,
            disk.layout,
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
    let receipt = receipt_of(1, disk.layout, Phase::Created(disk.volume));
    let later = Receipt {
        attempt: 2,
        phase: Phase::Open,
        ..receipt.clone()
    };
    let held = Receipt {
        held: true,
        ..receipt.clone()
    };
    let settled = receipt_of(0, disk.layout, Phase::Created(disk.volume));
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
    let gate = StandbyGate::qualified();
    let disk = successor("vol-0c");
    let store = world(Reach::Instance);
    let left = made(disk, VolumeState::Fresh);
    put_volume(&store, left.clone());
    let receipt = receipt_of(1, disk.layout, Phase::Created(disk.volume));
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
        put_receipt(
            &store,
            receipt_of(1, disk.layout, Phase::Created(disk.volume)),
        );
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
        entries: disk.layout.entries + 1,
        ..disk.layout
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
            disk.layout,
            named(other),
            ReconcileError::Conflict,
        ),
        (
            "no shard",
            here,
            disk.layout,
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
            disk.layout,
            made(disk, VolumeState::Retired),
            ReconcileError::Conflict,
        ),
        (
            "issued",
            Phase::Issued,
            disk.layout,
            blank.clone(),
            ReconcileError::Stale,
        ),
        (
            "another volume",
            elsewhere,
            disk.layout,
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
