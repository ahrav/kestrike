use super::flip::{FlipRefusal, superseded};
use super::loss::tests::single_reach::single;
use super::loss::tests::{Plant, with_plant};
use super::loss::{Decision, Evidence, single_reach};
use super::reconcile::{ReconcileError, Reconciler};
use super::records::{
    Ancestry, Execution, Host, Layout, NamedCheckpoint, Reach, Record, ShardRecord, Suffix,
    TenureBinding, VolumeId,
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
