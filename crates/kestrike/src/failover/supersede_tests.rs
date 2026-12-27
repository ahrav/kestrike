use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::flip::{FlipRefusal, superseded};
use super::loss::tests::single_reach::{committed, lost_alone, single};
use super::loss::tests::{Plant, with_plant};
use super::loss::{Evidence, single_reach};
use super::reconcile::{ReconcileError, Reconciler, Successor, Supersession};
use super::records::{
    Ancestry, CodecError, Execution, LayoutRefusal, NamedCheckpoint, Namespace, Reach, Record,
    ShardRecord, Suffix, TenureBinding, VolumeId, VolumeRecord, VolumeState,
};
use super::retire::{Retirement, Role, Target, Trigger};
use super::zone_loop::evidence::InstanceState;
use crate::failover::attachments::{InstanceId, Mismatch};
use crate::net::ownership::ShardGeneration;
use crate::storage::MetadataOutcome;
use crate::storage::store::sim::{Arm, MemLog, Point, Recorder, Request, Shared, hooked};
use crate::storage::store::{
    Client, Item, Key, Outcome, Refusal, Store, StoreError, Unavailable, Write,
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

fn successor(volume: &str) -> Successor {
    let attached = crate::failover::fresh::tests::volume_record();
    Successor {
        generation: ShardGeneration::new(record().generation.get() + 1).unwrap(),
        volume: VolumeId::new(volume).unwrap(),
        host: record().owner,
        layout: attached.layout,
        era: attached.events[0].era,
    }
}

fn reconciler(store: &Shared) -> Reconciler<Shared, MemLog> {
    Reconciler::new(client(store))
}

fn witness(next: Successor) -> String {
    format!(
        "Ok(Started(AttachRecorded {{ volume: {:?}, host: {:?} }}))",
        next.volume, next.host
    )
}

#[track_caller]
pub(crate) fn assert_started(result: &Result<Supersession, ReconcileError>, next: Successor) {
    assert_eq!(format!("{result:?}"), witness(next));
}

fn ended(execution: &[u8; 8]) -> Evidence {
    Evidence::instance(binding(execution), InstanceState::Terminated)
}

fn commits(store: &Shared) -> usize {
    store.0.borrow().commit_count(&Key::Shard(shard()))
}

fn volume_held(store: &Shared, volume: VolumeId) -> bool {
    store.0.borrow().current(&Key::Volume(volume)).is_some()
}

fn expected(read: &ShardRecord, next: Successor) -> ShardRecord {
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
    let spare = (
        VolumeId::new("vol-0d").unwrap(),
        super::records::Host::new(12).unwrap(),
    );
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
    let standby = super::records::Host::new(13).unwrap();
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

#[test]
fn of_two_deciders_on_one_read_version_one_commits_and_the_loser_rereads_and_retains() {
    let read = populated(Reach::Instance);
    let store = store_of(read);
    let before = commits(&store);
    let inner = store.clone();
    let hook = hooked(&store, Key::Shard(shard()), Point::BeforeWrite, move || {
        let won = reconciler(&inner).supersede(shard(), ended(b"incarn-7"), successor("vol-0d"));
        assert_started(&won, successor("vol-0d"));
    });
    let mut loser = Reconciler::new(Client::open(hook, MemLog::default()).unwrap());
    let lost = loser.supersede(shard(), ended(b"incarn-7"), successor("vol-0c"));
    assert_eq!(lost, Ok(Supersession::Retained));
    assert_eq!(commits(&store), before + 1);
    assert_eq!(stored(&store).1, expected(&read, successor("vol-0d")));
    assert!(volume_held(&store, successor("vol-0d").volume));
    assert!(
        !volume_held(&store, successor("vol-0c").volume),
        "the loser creates no volume record"
    );
}

#[test]
fn a_decider_behind_the_returning_owner_s_bump_rereads_and_retains_on_the_new_binding() {
    let read = populated(Reach::Instance);
    let store = store_of(read);
    let inner = store.clone();
    let hook = hooked(&store, Key::Shard(shard()), Point::BeforeWrite, move || {
        let mut owner = client(&inner);
        let held = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        owner.bump_bound(&held, binding(b"incarn-8")).unwrap();
    });
    let mut decider = Reconciler::new(Client::open(hook, MemLog::default()).unwrap());
    let decided = decider.supersede(shard(), ended(b"incarn-7"), successor("vol-0c"));
    assert_eq!(decided, Ok(Supersession::Retained));
    let now = stored(&store).1;
    assert_eq!((now.generation, now.attempts), (read.generation, 3));
    assert_eq!(now.binding, Some(binding(b"incarn-8")));
    assert!(!volume_held(&store, successor("vol-0c").volume));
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
    let next = Successor {
        host: held.owner,
        ..successor("vol-0c")
    };
    let mut script = Script::new(restart_fixture::own()).on("ready", move || {
        let evidence =
            Evidence::opened(MetadataOutcome::BlankDevice, held.label, Target::of(&held));
        let won = reconciler(&writer).supersede(shard(), evidence.unwrap(), next);
        assert_started(&won, next);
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
    let next = Successor {
        host: held.owner,
        ..successor("vol-0c")
    };
    let evidence = Evidence::opened(MetadataOutcome::BlankDevice, held.label, Target::of(&held));
    let won = reconciler(&store).supersede(shard(), evidence.unwrap(), next);
    assert_started(&won, next);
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
fn a_rerun_after_a_crash_between_the_write_and_the_creation_completes_the_creation() {
    let read = populated(Reach::Attached);
    let store = store_of(read);
    let next = successor("vol-0c");
    let mut crashed = client(&store);
    let held = crashed.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    crashed.supersede(&held, next.volume, next.host).unwrap();
    let written = commits(&store);
    assert!(!volume_held(&store, next.volume));
    let evidence =
        || Evidence::opened(MetadataOutcome::OtherDevice, read.label, Target::of(&read)).unwrap();
    for _ in 0..2 {
        let rerun = reconciler(&store).supersede(shard(), evidence(), next);
        assert_started(&rerun, next);
        assert_eq!(commits(&store), written, "the rerun writes no shard record");
    }
    let volume = client(&store)
        .read::<crate::failover::records::VolumeRecord>(Key::Volume(next.volume))
        .unwrap();
    let events = &volume.value().events;
    assert_eq!(events.len(), 1);
    assert_eq!((events[0].host, events[0].era), (next.host, next.era));
}

#[test]
fn the_step_refuses_a_held_volume_name_and_a_host_the_open_outcome_does_not_name() {
    let read = populated(Reach::Instance);
    let store = store_of(read);
    let next = successor("vol-0c");
    reconciler(&store)
        .provision(shard(), next.volume, next.layout)
        .unwrap();
    let before = commits(&store);
    let evidence =
        || Evidence::opened(MetadataOutcome::BlankDevice, read.label, Target::of(&read)).unwrap();
    assert_eq!(
        reconciler(&store).supersede(shard(), evidence(), next),
        Err(ReconcileError::Conflict)
    );
    let elsewhere = Successor {
        host: crate::failover::records::Host::new(99).unwrap(),
        ..successor("vol-0e")
    };
    let requests = store.0.borrow().requests(&Key::Shard(shard()));
    assert_eq!(
        reconciler(&store).supersede(shard(), evidence(), elsewhere),
        Err(ReconcileError::Conflict)
    );
    assert_eq!(store.0.borrow().requests(&Key::Shard(shard())), requests);
    assert_eq!(commits(&store), before);
    let unread = store_of(read);
    let before = commits(&unread);
    unread.schedule(Arm::Pass);
    unread.schedule(Arm::Unavailable);
    assert_eq!(
        reconciler(&unread).supersede(shard(), evidence(), successor("vol-0e")),
        Err(ReconcileError::Store(StoreError::Unavailable)),
        "a read of the successor's volume record that returns no value shows no absence"
    );
    assert_eq!(commits(&unread), before);
    assert!(!volume_held(&unread, successor("vol-0e").volume));
    assert_eq!(
        single_reach(&read, &evidence()),
        super::loss::Decision::Provision(super::loss::Request {
            namespace: read.namespace,
            shard: read.shard,
            generation: ShardGeneration::new(read.generation.get() + 1).unwrap(),
        })
    );
}

#[test]
fn a_shared_record_retains_under_every_evidence_form_and_writes_nothing() {
    let held = ShardRecord {
        reach: Reach::Shared,
        label: Some(committed()),
        binding: Some(binding(b"incarn-7")),
        ..populated(Reach::Instance)
    };
    let store = Shared::new();
    client(&store)
        .create_shard(ShardRecord {
            checkpoint: None,
            cut: 0,
            ancestry: Ancestry::default(),
            attempts: 0,
            label: None,
            binding: None,
            ..held
        })
        .unwrap();
    let record = stored(&store).1;
    let before = commits(&store);
    for evidence in [
        Evidence::opened(
            MetadataOutcome::BlankDevice,
            record.label,
            Target::of(&record),
        )
        .unwrap(),
        ended(b"incarn-7"),
        lost_alone(&record),
    ] {
        assert_eq!(
            reconciler(&store).supersede(shard(), evidence, successor("vol-0c")),
            Ok(Supersession::Retained)
        );
    }
    let own = Successor {
        generation: record.generation,
        volume: record.active,
        ..successor("vol-0c")
    };
    assert_eq!(
        reconciler(&store).supersede(shard(), lost_alone(&record), own),
        Ok(Supersession::Retained),
        "a Shared record that names the caller's generation, volume and host resumes no creation"
    );
    assert_eq!(commits(&store), before);
    assert!(!volume_held(&store, record.active));
}

#[test]
fn a_lost_volume_starts_the_next_generation_on_attached_reach_and_a_decider_behind_a_bump_commits_nothing()
 {
    let read = populated(Reach::Attached);
    let store = store_of(read);
    let next = successor("vol-0c");
    let started = reconciler(&store).supersede(shard(), lost_alone(&read), next);
    assert_started(&started, next);
    assert_eq!(stored(&store).1, expected(&read, next));
    let store = store_of(read);
    let before = commits(&store);
    let inner = store.clone();
    let hook = hooked(&store, Key::Shard(shard()), Point::BeforeWrite, move || {
        let mut owner = client(&inner);
        let held = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        owner.bump_bound(&held, binding(b"incarn-8")).unwrap();
    });
    let mut decider = Reconciler::new(Client::open(hook, MemLog::default()).unwrap());
    assert_eq!(
        decider.supersede(shard(), lost_alone(&read), next),
        Ok(Supersession::Retained),
        "a judgement made beside the attempt ahead of the bump is void for the bumped record"
    );
    assert_eq!(commits(&store), before + 1, "the owner's bump alone");
    assert_eq!(
        reconciler(&store).supersede(shard(), lost_alone(&read), next),
        Ok(Supersession::Retained),
        "a second call with the same row"
    );
    assert_eq!(commits(&store), before + 1, "no write behind the bump");
    let bumped = stored(&store).1;
    assert_eq!(
        (bumped.generation, bumped.attempts),
        (read.generation, read.attempts + 1)
    );
    assert!(!volume_held(&store, next.volume));
    let observed = reconciler(&store).supersede(shard(), lost_alone(&bumped), next);
    assert_started(&observed, next);
    assert_eq!(stored(&store).1, expected(&bumped, next));
}

#[test]
fn the_step_ends_exhausted_at_the_last_generation_with_no_write() {
    let last = ShardRecord {
        generation: ShardGeneration::new(u64::from(u32::MAX - 1)).unwrap(),
        ..populated(Reach::Instance)
    };
    let store = store_of(ShardRecord {
        checkpoint: None,
        cut: 0,
        ancestry: Ancestry::default(),
        ..last
    });
    let before = commits(&store);
    assert_eq!(
        reconciler(&store).supersede(shard(), ended(b"incarn-7"), successor("vol-0c")),
        Err(ReconcileError::Exhausted)
    );
    assert_eq!(commits(&store), before);
    assert!(!volume_held(&store, successor("vol-0c").volume));
}

#[test]
fn a_rerun_refuses_a_volume_record_of_another_layout_and_retains_a_tenure_the_write_did_not_start()
{
    let read = populated(Reach::Attached);
    let store = store_of(read);
    let next = successor("vol-0c");
    let mut crashed = client(&store);
    let held = crashed.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    crashed.supersede(&held, next.volume, next.host).unwrap();
    let other = super::records::Layout {
        entries: next.layout.entries + 1,
        ..next.layout
    };
    reconciler(&store)
        .provision(shard(), next.volume, other)
        .unwrap();
    assert_eq!(
        reconciler(&store).supersede(shard(), ended(b"incarn-7"), next),
        Err(ReconcileError::Conflict)
    );
    let left = ShardRecord {
        attempts: 0,
        checkpoint: None,
        cut: 0,
        ancestry: Ancestry::default(),
        label: None,
        binding: None,
        ..populated(Reach::Instance)
    };
    let named = populated(Reach::Instance);
    let below = ShardGeneration::new(left.generation.get() + 1).unwrap();
    for (kept, held, generation) in [
        (
            "a binding",
            ShardRecord {
                binding: named.binding,
                ..left
            },
            left.generation,
        ),
        (
            "a checkpoint and a cut",
            ShardRecord {
                checkpoint: named.checkpoint,
                cut: named.cut,
                ..left
            },
            left.generation,
        ),
        (
            "a checkpoint alone",
            ShardRecord {
                checkpoint: named.checkpoint,
                ..left
            },
            left.generation,
        ),
        (
            "an attempt above 0",
            ShardRecord {
                attempts: 1,
                ..left
            },
            left.generation,
        ),
        ("the generation below the successor's", left, below),
    ] {
        let store = store_of(left);
        super::takeover::tests::rewrite(&store, |_| held);
        let own = Successor {
            generation,
            volume: held.active,
            ..successor("vol-0c")
        };
        let before = commits(&store);
        assert_eq!(
            reconciler(&store).supersede(shard(), ended(b"incarn-9"), own),
            Ok(Supersession::Retained),
            "{kept}: such a record is none the successor write left"
        );
        assert_eq!(commits(&store), before, "{kept}");
        assert!(!volume_held(&store, own.volume), "{kept}");
    }
    let labelled = ShardRecord {
        label: named.label,
        ..left
    };
    let store = store_of(left);
    super::takeover::tests::rewrite(&store, |_| labelled);
    let own = Successor {
        generation: left.generation,
        volume: left.active,
        ..successor("vol-0c")
    };
    let before = commits(&store);
    assert_eq!(
        reconciler(&store).supersede(shard(), ended(b"incarn-9"), own),
        Err(ReconcileError::Store(StoreError::Codec(CodecError::Field))),
        "a label at E = 0: the record codec refuses the read, and the rerun starts nothing"
    );
    assert_eq!(commits(&store), before);
    assert!(!volume_held(&store, own.volume));
    let store = store_of(populated(Reach::Instance));
    let (won, other) = (successor("vol-0d"), successor("vol-0c"));
    let mut writer = client(&store);
    let held = writer.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    writer.supersede(&held, won.volume, won.host).unwrap();
    let before = commits(&store);
    assert_eq!(
        reconciler(&store).supersede(shard(), ended(b"incarn-9"), other),
        Ok(Supersession::Retained),
        "a successor of the caller's generation and host on another volume is none this caller's"
    );
    assert_eq!(commits(&store), before);
    assert!(!volume_held(&store, other.volume) && !volume_held(&store, won.volume));
}

#[test]
fn a_decider_outrun_to_the_last_generation_ends_exhausted() {
    let read = populated(Reach::Instance);
    let store = store_of(read);
    let inner = store.clone();
    let hook = hooked(&store, Key::Shard(shard()), Point::BeforeWrite, move || {
        super::takeover::tests::rewrite(&inner, |held| ShardRecord {
            generation: ShardGeneration::new(u64::from(u32::MAX - 1)).unwrap(),
            checkpoint: None,
            cut: 0,
            ancestry: Ancestry::default(),
            ..held
        });
    });
    let mut decider = Reconciler::new(Client::open(hook, MemLog::default()).unwrap());
    assert_eq!(
        decider.supersede(shard(), ended(b"incarn-7"), successor("vol-0c")),
        Err(ReconcileError::Exhausted),
        "the record read again holds the evidence's binding at the last generation"
    );
    assert!(!volume_held(&store, successor("vol-0c").volume));
}

#[test]
fn the_successor_takes_the_host_the_caller_names_and_a_rerun_for_another_host_retains() {
    let other = super::records::Host::new(99).unwrap();
    for (reach, evidence) in [
        (Reach::Instance, ended(b"incarn-7")),
        (Reach::Attached, lost_alone(&populated(Reach::Attached))),
    ] {
        let read = populated(reach);
        let store = store_of(read);
        let next = Successor {
            host: other,
            ..successor("vol-0c")
        };
        let started = reconciler(&store).supersede(shard(), evidence, next);
        assert_started(&started, next);
        assert_eq!(stored(&store).1, expected(&read, next), "{reach:?}");
        let volume = client(&store)
            .read::<super::records::VolumeRecord>(Key::Volume(next.volume))
            .unwrap();
        let hosts: Vec<_> = volume
            .value()
            .events
            .iter()
            .map(|event| event.host)
            .collect();
        assert_eq!(hosts, [other], "{reach:?}");
        let written = commits(&store);
        let elsewhere = successor("vol-0c");
        assert_ne!(elsewhere.host, other);
        assert_eq!(
            reconciler(&store).supersede(shard(), ended(b"incarn-9"), elsewhere),
            Ok(Supersession::Retained),
            "{reach:?}: the started tenure names another host"
        );
        assert_eq!(commits(&store), written, "{reach:?}");
    }
}

#[test]
fn a_rerun_after_a_crash_inside_the_creation_records_the_attach_on_the_provisioned_volume() {
    let read = populated(Reach::Instance);
    let store = store_of(read);
    let next = successor("vol-0c");
    let mut crashed = client(&store);
    let held = crashed.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    crashed.supersede(&held, next.volume, next.host).unwrap();
    reconciler(&store)
        .provision(shard(), next.volume, next.layout)
        .unwrap();
    assert_eq!(attach_era(&store, next.volume), [0u32; 0]);
    let rerun = reconciler(&store).supersede(shard(), ended(b"incarn-9"), next);
    assert_started(&rerun, next);
    assert_eq!(attach_era(&store, next.volume), [next.era]);
    let later = Successor {
        era: next.era + 1,
        ..next
    };
    assert_ne!(
        later.era,
        super::records::MIN_ERA,
        "premise: the era is none the creation would choose by itself"
    );
    let store = store_of(read);
    let started = reconciler(&store).supersede(shard(), ended(b"incarn-7"), later);
    assert_started(&started, later);
    assert_eq!(
        attach_era(&store, later.volume),
        [later.era],
        "the attach event holds the era the successor names"
    );
}

#[test]
fn a_rerun_after_the_successor_enrolled_its_pair_returns_the_attach_witness_with_no_write() {
    use super::records::{CreationSource, Lineage, Modification, RecordedPair};
    use crate::failover::evidence::Pair;
    use crate::failover::identity::{Epoch, Exhid, Incarnation, Key as PairKey};
    use crate::host::duties::tests::rewrite;
    let read = populated(Reach::Attached);
    let store = store_of(read);
    let next = successor("vol-0c");
    let started = reconciler(&store).supersede(shard(), lost_alone(&read), next);
    assert_started(&started, next);
    let at = Key::Volume(next.volume);
    let bounds = crate::storage::gate_fixture::bounds_of(crate::storage::gate_fixture::limits());
    let exhid = Exhid::new([0xE1; 16]).unwrap();
    rewrite::<VolumeRecord>(&store, at, |held| {
        let key = held.attach_key(next.host).unwrap();
        let pair = Pair { exhid, key };
        held.enroll(next.host, pair, &bounds).unwrap().unwrap()
    });
    let enrolled = client(&store).read::<VolumeRecord>(at).unwrap();
    let enrolled = enrolled.value().clone();
    let written = store.0.borrow().commit_count(&at);
    let shard_written = commits(&store);
    let rerun = reconciler(&store).supersede(shard(), lost_alone(&read), next);
    assert_started(&rerun, next);
    assert_eq!(
        rerun, started,
        "the rerun returns the first creation's result"
    );
    assert_eq!(store.0.borrow().commit_count(&at), written);
    assert_eq!(commits(&store), shard_written);
    assert_eq!(
        (enrolled.shard, volume_record(&store, next.volume)),
        (Some(shard()), enrolled.clone()),
        "behind the rerun the enrolled record the step created holds its value and names the shard"
    );
    assert_eq!(
        displaced(&store, next),
        [Ok(VolumeState::Retired); 2],
        "once displaced, the enrolled volume whose record names the shard retires under both entries"
    );
    let later = Successor {
        era: next.era + 1,
        ..next
    };
    assert_eq!(
        reconciler(&store).supersede(shard(), lost_alone(&read), later),
        Err(ReconcileError::Conflict),
        "an attach event of another era is none the successor recorded"
    );
    let foreign = PairKey::new(Epoch::new(2).unwrap(), Incarnation::new(1).unwrap());
    let rekeyed = RecordedPair {
        pair: Pair {
            exhid,
            key: foreign,
        },
        ..enrolled.pairs[0]
    };
    let shard_commits = commits(&store);
    for (clause, planted) in [
        (
            "a pair under a key the attach does not derive",
            VolumeRecord {
                pairs: vec![rekeyed],
                ..enrolled.clone()
            },
        ),
        (
            "a nonzero fence",
            VolumeRecord {
                fence: (1 << 32) | 2,
                ..enrolled.clone()
            },
        ),
        (
            "a modification record",
            VolumeRecord {
                modification: Some(Modification::Completed),
                ..enrolled.clone()
            },
        ),
        (
            "a lineage",
            VolumeRecord {
                lineage: Lineage::Snapshot,
                ..enrolled.clone()
            },
        ),
        (
            "a foreign source",
            VolumeRecord {
                source: CreationSource::Foreign,
                ..enrolled.clone()
            },
        ),
        (
            "a state behind Fresh",
            VolumeRecord {
                state: VolumeState::Active,
                ..enrolled.clone()
            },
        ),
        (
            "a compacted attachment history",
            VolumeRecord {
                next: enrolled.next + 1,
                ..enrolled.clone()
            },
        ),
    ] {
        rewrite::<VolumeRecord>(&store, at, |_| planted);
        let written = store.0.borrow().commit_count(&at);
        assert_eq!(
            reconciler(&store).supersede(shard(), lost_alone(&read), next),
            Err(ReconcileError::Conflict),
            "{clause}"
        );
        assert_eq!(store.0.borrow().commit_count(&at), written, "{clause}");
        assert_eq!(commits(&store), shard_commits, "{clause}");
    }
}

#[test]
fn a_decider_outrun_by_a_write_that_keeps_the_tenure_ends_retry_with_no_write() {
    let read = populated(Reach::Instance);
    let store = store_of(read);
    let before = commits(&store);
    let inner = store.clone();
    let hook = hooked(&store, Key::Shard(shard()), Point::BeforeWrite, move || {
        let mut other = client(&inner);
        let held = other.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        other.replace(&held, *held.value()).unwrap();
    });
    let mut decider = Reconciler::new(Client::open(hook, MemLog::default()).unwrap());
    assert_eq!(
        decider.supersede(shard(), ended(b"incarn-7"), successor("vol-0c")),
        Err(ReconcileError::Retry),
        "the reread still provisions, so the caller observes again"
    );
    assert_eq!(
        commits(&store),
        before + 1,
        "the other writer's commit alone"
    );
    assert_eq!(stored(&store).1, read);
    assert!(!volume_held(&store, successor("vol-0c").volume));
}

#[test]
fn an_unknown_successor_write_behind_the_owner_s_bump_retains_and_creates_nothing() {
    for arm in [Arm::Hold, Arm::Failure { commit: false }] {
        let read = populated(Reach::Instance);
        let store = store_of(read);
        let before = commits(&store);
        let inner = store.clone();
        let hook = hooked(&store, Key::Shard(shard()), Point::BeforeWrite, move || {
            let mut owner = client(&inner);
            let held = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
            owner.bump_bound(&held, binding(b"incarn-8")).unwrap();
            inner.schedule(arm);
        });
        let next = successor("vol-0c");
        let mut decider = Reconciler::new(Client::open(hook, MemLog::default()).unwrap());
        assert_eq!(
            decider.supersede(shard(), ended(b"incarn-7"), next),
            Ok(Supersession::Retained),
            "{arm:?}: the write-back loses to the bump and the rule retains on the bumped record"
        );
        assert_eq!(commits(&store), before + 1, "{arm:?}: the bump alone");
        assert!(!volume_held(&store, next.volume), "{arm:?}");
        let parked: &[Outcome] = match arm {
            Arm::Hold => &[Outcome::NotCommitted(Refusal::Condition)],
            _ => &[],
        };
        assert_eq!(
            store.release(),
            parked,
            "{arm:?}: a parked successor write refuses at its release"
        );
        assert_eq!(
            commits(&store),
            before + 1,
            "{arm:?}: no parked write commits"
        );
        assert_eq!(stored(&store).1.binding, Some(binding(b"incarn-8")));
    }
}

#[test]
fn the_step_refuses_a_layout_prefix_that_leaves_fewer_than_two_payload_units_before_any_write() {
    use crate::storage::{LOCATOR_START_LIMIT, PREFIX_UNIT_MAX};
    assert_eq!(PREFIX_UNIT_MAX, LOCATOR_START_LIMIT - 2);
    let read = populated(Reach::Instance);
    let next = successor("vol-0c");
    for units in [PREFIX_UNIT_MAX + 1, LOCATOR_START_LIMIT, u64::MAX] {
        let store = store_of(read);
        let before = commits(&store);
        let past = Successor {
            layout: super::records::Layout {
                units,
                ..next.layout
            },
            ..next
        };
        assert_eq!(past.layout.check_floor(), Ok(()), "{units}");
        let max = PREFIX_UNIT_MAX;
        assert_eq!(
            reconciler(&store).supersede(shard(), ended(b"incarn-7"), past),
            Err(ReconcileError::Layout(LayoutRefusal::TooWide {
                units,
                max
            })),
            "{units}: no validated volume holds a prefix that leaves fewer than two payload units"
        );
        assert_eq!(commits(&store), before, "{units}");
        assert_eq!(stored(&store).1, read, "{units}");
        assert!(!volume_held(&store, next.volume), "{units}");
    }
    let store = store_of(read);
    let widest = Successor {
        layout: super::records::Layout {
            units: PREFIX_UNIT_MAX,
            ..next.layout
        },
        ..next
    };
    let started = reconciler(&store).supersede(shard(), ended(b"incarn-7"), widest);
    assert_started(&started, widest);
}

#[test]
fn the_step_writes_the_generation_its_successor_names_and_no_other() {
    let read = populated(Reach::Instance);
    let store = store_of(read);
    let before = commits(&store);
    let later = Successor {
        generation: ShardGeneration::new(read.generation.get() + 2).unwrap(),
        ..successor("vol-0c")
    };
    assert_eq!(
        reconciler(&store).supersede(shard(), ended(b"incarn-7"), later),
        Err(ReconcileError::Stale)
    );
    assert_eq!(commits(&store), before);
    assert!(!volume_held(&store, later.volume));
}

#[test]
fn the_step_refuses_a_layout_and_an_era_its_creation_refuses_before_any_write_request() {
    let read = populated(Reach::Instance);
    let store = store_of(read);
    let next = successor("vol-0c");
    let short = Successor {
        layout: super::records::Layout {
            slots: 0,
            ..next.layout
        },
        ..next
    };
    let early = Successor {
        era: super::records::MIN_ERA - 1,
        ..next
    };
    let wide = Successor {
        layout: super::records::Layout {
            units: crate::storage::PREFIX_UNIT_MAX + 1,
            ..next.layout
        },
        ..next
    };
    assert_eq!(wide.layout.check_floor(), Ok(()));
    let floor =
        super::records::prefix_floor(u64::from(next.layout.slots), u64::from(next.layout.entries));
    let flat = Successor {
        layout: super::records::Layout {
            units: floor.unwrap(),
            ..next.layout
        },
        ..next
    };
    let narrow = Successor {
        layout: super::records::Layout {
            units: floor.unwrap() + 5,
            ..next.layout
        },
        ..next
    };
    assert_eq!(
        (
            flat.layout.check_floor(),
            super::records::delta_blocks(&flat.layout),
            super::records::delta_blocks(&narrow.layout),
            super::records::delta_blocks(&next.layout) >= 6
        ),
        (Ok(()), 0, 5, true),
        "premise: the layout at its floor holds no delta block, the narrow one five and the successor's six or more"
    );
    let before = commits(&store);
    let recorder = Recorder::new(&store);
    let mut step = Reconciler::new(Client::open(recorder.clone(), MemLog::default()).unwrap());
    assert!(matches!(
        step.supersede(shard(), ended(b"incarn-7"), short),
        Err(ReconcileError::Layout(_))
    ));
    assert_eq!(
        step.supersede(shard(), ended(b"incarn-7"), early),
        Err(ReconcileError::Conflict),
        "{early:?}"
    );
    let for_good = [
        (
            wide,
            LayoutRefusal::TooWide {
                units: wide.layout.units,
                max: crate::storage::PREFIX_UNIT_MAX,
            },
        ),
        (
            flat,
            LayoutRefusal::TooFewDeltaBlocks {
                units: flat.layout.units,
                least: flat.layout.units + 6,
            },
        ),
        (
            narrow,
            LayoutRefusal::TooFewDeltaBlocks {
                units: narrow.layout.units,
                least: flat.layout.units + 6,
            },
        ),
    ];
    for (refused, clause) in for_good {
        assert_eq!(
            step.supersede(shard(), ended(b"incarn-7"), refused),
            Err(ReconcileError::Layout(clause)),
            "a layout the step refuses for good is no moved record: {refused:?}"
        );
    }
    let sent = recorder.take();
    let reads = sent
        .iter()
        .filter(|request| **request == Request::Read(Key::Shard(shard())))
        .count();
    assert_eq!(
        (reads, sent.len()),
        (5, 5),
        "each refused call reads the shard record once and sends no other request: {sent:?}"
    );
    assert_eq!(commits(&store), before);
    assert_eq!(stored(&store).1, read, "the shard record stays at g");
    assert!(!volume_held(&store, next.volume));
    assert_eq!(
        store.0.borrow().requests(&Key::Volume(read.active)),
        0,
        "the step sends no request on the superseded volume's record"
    );
    for refused in [short, early, wide, flat, narrow] {
        assert_eq!(
            reconciler(&store).supersede(shard(), ended(b"incarn-9"), refused),
            Ok(Supersession::Retained),
            "evidence the rule retains ends Retained whatever the creation inputs"
        );
    }
    let crashed = store_of(read);
    let mut writer = client(&crashed);
    let held = writer.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    writer.supersede(&held, next.volume, next.host).unwrap();
    let written = stored(&crashed);
    assert_eq!(written.1, expected(&read, next));
    let recorder = Recorder::new(&crashed);
    let mut rerun = Reconciler::new(Client::open(recorder.clone(), MemLog::default()).unwrap());
    assert!(matches!(
        rerun.supersede(shard(), ended(b"incarn-9"), short),
        Err(ReconcileError::Layout(_))
    ));
    assert_eq!(
        rerun.supersede(shard(), ended(b"incarn-9"), early),
        Err(ReconcileError::Conflict),
        "a rerun refuses an era below the minimum, which the creation of the volume record accepts"
    );
    for (refused, clause) in for_good {
        assert_eq!(
            rerun.supersede(shard(), ended(b"incarn-9"), refused),
            Err(ReconcileError::Layout(clause)),
            "a rerun refuses {clause:?}, which the creation of the volume record accepts"
        );
    }
    let sent = recorder.take();
    let reads = sent
        .iter()
        .filter(|request| **request == Request::Read(Key::Shard(shard())))
        .count();
    assert_eq!(
        (reads, sent.len()),
        (5, 5),
        "each refused rerun reads the shard record once and sends no other request: {sent:?}"
    );
    assert!(
        !volume_held(&crashed, next.volume),
        "a refused rerun creates no volume record"
    );
    assert_eq!(
        stored(&crashed),
        written,
        "the shard record keeps its value and its version"
    );
    let last = store_of(ShardRecord {
        generation: ShardGeneration::new(u64::from(u32::MAX - 1)).unwrap(),
        checkpoint: None,
        cut: 0,
        ancestry: Ancestry::default(),
        ..read
    });
    assert_eq!(
        reconciler(&last).supersede(shard(), ended(b"incarn-7"), short),
        Err(ReconcileError::Exhausted),
        "a hold ends Exhausted whatever the creation inputs"
    );
}

fn attach_era(store: &Shared, volume: VolumeId) -> Vec<u32> {
    let held = client(store)
        .read::<super::records::VolumeRecord>(Key::Volume(volume))
        .unwrap();
    held.value().events.iter().map(|event| event.era).collect()
}

#[test]
fn a_decider_that_lost_its_write_leaves_the_creation_to_the_winner_of_the_same_name() {
    let read = populated(Reach::Instance);
    let store = store_of(read);
    let winner = successor("vol-0c");
    let loser = Successor {
        era: winner.era + 1,
        ..winner
    };
    let inner = store.clone();
    let hook = hooked(&store, Key::Shard(shard()), Point::BeforeWrite, move || {
        let mut crashed = client(&inner);
        let held = crashed.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        crashed
            .supersede(&held, winner.volume, winner.host)
            .unwrap();
    });
    let mut lost = Reconciler::new(Client::open(hook, MemLog::default()).unwrap());
    assert_eq!(
        lost.supersede(shard(), ended(b"incarn-7"), loser),
        Ok(Supersession::Retained),
        "the loser rereads and retains"
    );
    assert!(
        !volume_held(&store, winner.volume),
        "the loser creates no volume record"
    );
    let rerun = reconciler(&store).supersede(shard(), ended(b"incarn-7"), winner);
    assert_started(&rerun, winner);
    assert_eq!(attach_era(&store, winner.volume), [winner.era]);
}

fn unknown(arm: Arm) -> (Shared, Result<Supersession, ReconcileError>, usize) {
    let store = store_of(populated(Reach::Instance));
    let before = commits(&store);
    let armed = store.clone();
    let hook = hooked(&store, Key::Shard(shard()), Point::BeforeWrite, move || {
        armed.schedule(arm)
    });
    let mut decider = Reconciler::new(Client::open(hook, MemLog::default()).unwrap());
    let ended = decider.supersede(shard(), ended(b"incarn-7"), successor("vol-0c"));
    (store, ended, before)
}

#[test]
fn an_unknown_successor_write_that_did_not_commit_cannot_commit_behind_the_call() {
    for arm in [Arm::Hold, Arm::Failure { commit: false }] {
        let (store, ended, before) = unknown(arm);
        assert_eq!(ended, Err(ReconcileError::Retry), "{arm:?}");
        assert_eq!(commits(&store), before + 1, "{arm:?}: the write-back");
        let parked: &[Outcome] = match arm {
            Arm::Hold => &[Outcome::NotCommitted(Refusal::Condition)],
            _ => &[],
        };
        assert_eq!(
            store.release(),
            parked,
            "{arm:?}: a parked successor write refuses at its release"
        );
        assert_eq!(stored(&store).1, populated(Reach::Instance), "{arm:?}");
        assert!(!volume_held(&store, successor("vol-0c").volume), "{arm:?}");
    }
}

#[test]
fn a_second_call_behind_an_unsettled_unknown_write_commits_its_successor_and_the_first_write_refuses()
 {
    let read = populated(Reach::Instance);
    let store = store_of(read);
    let before = commits(&store);
    let armed = store.clone();
    let hook = hooked(&store, Key::Shard(shard()), Point::BeforeWrite, move || {
        armed.schedule(Arm::Hold);
        armed.schedule(Arm::Hold);
    });
    let next = successor("vol-0c");
    let mut decider = Reconciler::new(Client::open(hook, MemLog::default()).unwrap());
    assert_eq!(
        decider.supersede(shard(), ended(b"incarn-7"), next),
        Err(ReconcileError::Store(StoreError::Unknown)),
        "the successor write and its write-back both end unknown"
    );
    assert_eq!(commits(&store), before);
    let second = reconciler(&store).supersede(shard(), ended(b"incarn-7"), next);
    assert_started(&second, next);
    assert_eq!(
        store.release(),
        [Outcome::NotCommitted(Refusal::Condition); 2],
        "the first call's two parked writes refuse behind the second call's commit"
    );
    assert_eq!(commits(&store), before + 1);
    assert_eq!(stored(&store).1, expected(&read, next));
}

struct Denies<S> {
    inner: S,
    writes: Rc<Cell<usize>>,
    from: usize,
}

impl<S: Store> Store for Denies<S> {
    fn namespace(&self) -> Namespace {
        self.inner.namespace()
    }

    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.inner.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        if *key != Key::Shard(shard()) {
            return self.inner.write(key, write);
        }
        self.writes.set(self.writes.get() + 1);
        match self.writes.get() >= self.from {
            true => Outcome::NotCommitted(Refusal::Denied),
            false => self.inner.write(key, write),
        }
    }
}

/// Rejecting the write-back preserves the version the parked successor write expects.
#[test]
fn a_refused_write_back_behind_an_unknown_successor_write_ends_unknown_and_that_write_can_still_commit()
 {
    for refusal in [Refusal::Rejected, Refusal::Denied] {
        let read = populated(Reach::Instance);
        let store = store_of(read);
        let before = commits(&store);
        let limit = store.0.borrow().limit;
        let armed = store.clone();
        let hook = hooked(&store, Key::Shard(shard()), Point::BeforeWrite, move || {
            armed.schedule(Arm::Hold);
            if refusal == Refusal::Rejected {
                armed.0.borrow_mut().limit = 0;
            }
        });
        let writes = Rc::new(Cell::new(0));
        let denying = Denies {
            inner: hook,
            writes: writes.clone(),
            from: match refusal {
                Refusal::Denied => 2,
                _ => usize::MAX,
            },
        };
        let next = successor("vol-0c");
        let mut decider = Reconciler::new(Client::open(denying, MemLog::default()).unwrap());
        assert_eq!(
            decider.supersede(shard(), ended(b"incarn-7"), next),
            Err(ReconcileError::Store(StoreError::Unknown)),
            "{refusal:?}: the successor write ends unknown and its write-back is refused"
        );
        assert_eq!(
            writes.get(),
            2,
            "{refusal:?}: the step sent the successor write and its write-back"
        );
        assert_eq!(
            commits(&store),
            before,
            "{refusal:?}: neither write committed in the call"
        );
        store.0.borrow_mut().limit = limit;
        let released = store.release();
        assert!(
            matches!(released.as_slice(), [Outcome::Committed(_)]),
            "{refusal:?}: the parked successor write commits at its release: {released:?}"
        );
        assert_eq!(stored(&store).1, expected(&read, next), "{refusal:?}");
        assert!(!volume_held(&store, next.volume), "{refusal:?}");
        let rerun = reconciler(&store).supersede(shard(), ended(b"incarn-7"), next);
        assert_started(&rerun, next);
    }
}

/// The reread behind a write-back that lost its condition tells a committed successor write from another writer's
/// record.
#[test]
fn an_unavailable_reread_behind_a_write_back_that_lost_its_condition_ends_unknown_and_a_rerun_completes_the_creation()
 {
    let read = populated(Reach::Instance);
    let store = store_of(read);
    let before = commits(&store);
    let requests = |store: &Shared| store.0.borrow().requests(&Key::Shard(shard()));
    let asked = requests(&store);
    let armed = store.clone();
    let hook = hooked(&store, Key::Shard(shard()), Point::BeforeWrite, move || {
        armed.schedule(Arm::Timeout { commit: true });
        armed.schedule(Arm::Pass);
        armed.schedule(Arm::Unavailable);
    });
    let next = successor("vol-0c");
    let mut decider = Reconciler::new(Client::open(hook, MemLog::default()).unwrap());
    assert_eq!(
        decider.supersede(shard(), ended(b"incarn-7"), next),
        Err(ReconcileError::Store(StoreError::Unknown)),
        "the successor write committed under an unknown reply, its write-back lost its condition and the \
         reread returned no value"
    );
    assert_eq!(
        requests(&store),
        asked + 4,
        "the step's read, the successor write, the write-back and the reread"
    );
    assert_eq!(commits(&store), before + 1, "the successor write alone");
    assert_eq!(stored(&store).1, expected(&read, next));
    assert!(!volume_held(&store, next.volume));
    let rerun = reconciler(&store).supersede(shard(), ended(b"incarn-7"), next);
    assert_started(&rerun, next);
    assert_eq!(
        commits(&store),
        before + 1,
        "the rerun writes no shard record"
    );
    assert_eq!(attach_era(&store, next.volume), [next.era]);
}

#[test]
fn an_unknown_successor_write_that_committed_completes_its_creation_in_the_call() {
    let (store, ended, before) = unknown(Arm::Timeout { commit: true });
    assert_started(&ended, successor("vol-0c"));
    assert_eq!(commits(&store), before + 1, "the successor write alone");
    let next = successor("vol-0c");
    assert_eq!(
        stored(&store).1,
        expected(&populated(Reach::Instance), next)
    );
    assert_eq!(attach_era(&store, next.volume), [next.era]);
}

#[test]
fn a_creation_that_a_later_generation_outran_returns_no_attach_witness() {
    let read = populated(Reach::Attached);
    let store = store_of(read);
    let first = successor("vol-0c");
    let second = Successor {
        generation: ShardGeneration::new(first.generation.get() + 1).unwrap(),
        ..successor("vol-0d")
    };
    let inner = store.clone();
    let at = Key::Volume(first.volume);
    let hook = hooked(&store, at, Point::AfterWrite, move || {
        let displaced = expected(&read, first);
        let outran = reconciler(&inner).supersede(shard(), lost_alone(&displaced), second);
        assert_started(&outran, second);
    });
    let mut paused = Reconciler::new(Client::open(hook, MemLog::default()).unwrap());
    assert_eq!(
        paused.supersede(shard(), lost_alone(&read), first),
        Err(ReconcileError::Stale),
        "the shard names the later successor behind the attach event"
    );
    let now = stored(&store).1;
    assert_eq!(
        (now.generation, now.active),
        (second.generation, second.volume)
    );
}

#[test]
fn a_rerun_resumes_no_creation_at_a_generation_the_successor_write_never_writes() {
    use super::flip::next_generation;
    let last = u64::from(u32::MAX);
    let first = ShardRecord {
        generation: ShardGeneration::new(1).unwrap(),
        ..populated(Reach::Instance)
    };
    let written: Vec<_> = [1, last - 2, last - 1, last]
        .into_iter()
        .map(|generation| {
            let read = ShardRecord {
                generation: ShardGeneration::new(generation).unwrap(),
                ..first
            };
            next_generation(&read).map(ShardGeneration::get)
        })
        .collect();
    assert_eq!(
        written,
        [Some(2), Some(last - 1), None, None],
        "premise: the successor write names a generation from 2 to 2^32 - 2"
    );
    for generation in [1, last] {
        let clean = ShardRecord {
            generation: ShardGeneration::new(generation).unwrap(),
            attempts: 0,
            label: None,
            binding: None,
            checkpoint: None,
            cut: 0,
            ancestry: Ancestry::default(),
            ..first
        };
        let store = store_of(clean);
        let named = Successor {
            generation: clean.generation,
            volume: clean.active,
            host: clean.owner,
            ..successor("vol-0c")
        };
        let before = commits(&store);
        assert_eq!(
            reconciler(&store).supersede(shard(), ended(b"incarn-7"), named),
            Ok(Supersession::Retained),
            "{generation}: a clean record at a generation outside the writer's range is no started successor"
        );
        assert_eq!(commits(&store), before, "{generation}");
        assert_eq!(
            store.0.borrow().requests(&Key::Volume(named.volume)),
            0,
            "{generation}: the step sends no request on the volume's record"
        );
        assert!(!volume_held(&store, named.volume), "{generation}");
    }
    for (generation, ended) in [
        (1, ReconcileError::Stale),
        (last, ReconcileError::Exhausted),
    ] {
        let clean = ShardRecord {
            generation: ShardGeneration::new(generation).unwrap(),
            attempts: 0,
            label: None,
            binding: None,
            checkpoint: None,
            cut: 0,
            ancestry: Ancestry::default(),
            ..populated(Reach::Attached)
        };
        let store = store_of(clean);
        let named = Successor {
            generation: clean.generation,
            volume: clean.active,
            host: clean.owner,
            ..successor("vol-0c")
        };
        let before = commits(&store);
        assert_eq!(
            reconciler(&store).supersede(shard(), lost_alone(&clean), named),
            Err(ended),
            "{generation}: the rule's answer for a lost volume comes ahead of the resume"
        );
        assert_eq!(commits(&store), before, "{generation}");
        assert_eq!(
            store.0.borrow().requests(&Key::Volume(named.volume)),
            0,
            "{generation}: the step sends no request on the volume's record"
        );
    }
    for generation in [2, last - 1] {
        let clean = ShardRecord {
            generation: ShardGeneration::new(generation).unwrap(),
            attempts: 0,
            label: None,
            binding: None,
            checkpoint: None,
            cut: 0,
            ancestry: Ancestry::default(),
            ..first
        };
        let store = store_of(clean);
        let named = Successor {
            generation: clean.generation,
            volume: clean.active,
            host: clean.owner,
            ..successor("vol-0c")
        };
        let resumed = reconciler(&store).supersede(shard(), ended(b"incarn-7"), named);
        assert_started(&resumed, named);
    }
}

#[test]
fn an_unavailable_reread_behind_a_successor_write_that_lost_its_condition_ends_unavailable_and_creates_nothing()
 {
    let read = populated(Reach::Instance);
    let store = store_of(read);
    let before = commits(&store);
    let inner = store.clone();
    let hook = hooked(&store, Key::Shard(shard()), Point::BeforeWrite, move || {
        let mut other = client(&inner);
        let held = other.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        other.replace(&held, *held.value()).unwrap();
        inner.schedule(Arm::Pass);
        inner.schedule(Arm::Unavailable);
    });
    let next = successor("vol-0c");
    let mut decider = Reconciler::new(Client::open(hook, MemLog::default()).unwrap());
    assert_eq!(
        decider.supersede(shard(), ended(b"incarn-7"), next),
        Err(ReconcileError::Store(StoreError::Unavailable)),
        "the successor write refused on its condition, so the failed reread leaves no write of the step's unsettled"
    );
    assert_eq!(
        commits(&store),
        before + 1,
        "the other writer's commit alone"
    );
    assert_eq!(stored(&store).1, read);
    assert!(!volume_held(&store, next.volume));
    assert_eq!(store.release(), []);
}

#[test]
fn a_write_back_that_loses_to_a_write_that_keeps_the_tenure_ends_retry_and_creates_nothing() {
    for arm in [Arm::Hold, Arm::Failure { commit: false }] {
        let read = populated(Reach::Instance);
        let store = store_of(read);
        let before = commits(&store);
        let inner = store.clone();
        let hook = hooked(&store, Key::Shard(shard()), Point::BeforeWrite, move || {
            let mut other = client(&inner);
            let held = other.read::<ShardRecord>(Key::Shard(shard())).unwrap();
            other.replace(&held, *held.value()).unwrap();
            inner.schedule(arm);
        });
        let next = successor("vol-0c");
        let mut decider = Reconciler::new(Client::open(hook, MemLog::default()).unwrap());
        assert_eq!(
            decider.supersede(shard(), ended(b"incarn-7"), next),
            Err(ReconcileError::Retry),
            "{arm:?}: the record read behind the lost write-back still provisions"
        );
        assert_eq!(
            commits(&store),
            before + 1,
            "{arm:?}: the other writer's commit alone"
        );
        let parked: &[Outcome] = match arm {
            Arm::Hold => &[Outcome::NotCommitted(Refusal::Condition)],
            _ => &[],
        };
        assert_eq!(store.release(), parked, "{arm:?}");
        assert_eq!(stored(&store).1, read, "{arm:?}");
        assert!(!volume_held(&store, next.volume), "{arm:?}");
    }
}

#[test]
fn a_write_back_that_loses_to_a_record_at_the_last_generation_ends_exhausted_and_creates_nothing() {
    for arm in [Arm::Hold, Arm::Failure { commit: false }] {
        let read = populated(Reach::Instance);
        let store = store_of(read);
        let before = commits(&store);
        let inner = store.clone();
        let hook = hooked(&store, Key::Shard(shard()), Point::BeforeWrite, move || {
            super::takeover::tests::rewrite(&inner, |held| ShardRecord {
                generation: ShardGeneration::new(u64::from(u32::MAX - 1)).unwrap(),
                checkpoint: None,
                cut: 0,
                ancestry: Ancestry::default(),
                ..held
            });
            inner.schedule(arm);
        });
        let next = successor("vol-0c");
        let mut decider = Reconciler::new(Client::open(hook, MemLog::default()).unwrap());
        assert_eq!(
            decider.supersede(shard(), ended(b"incarn-7"), next),
            Err(ReconcileError::Exhausted),
            "{arm:?}: the record read behind the lost write-back holds the binding at the last generation"
        );
        assert_eq!(
            commits(&store),
            before + 1,
            "{arm:?}: the other writer's commit alone"
        );
        let parked: &[Outcome] = match arm {
            Arm::Hold => &[Outcome::NotCommitted(Refusal::Condition)],
            _ => &[],
        };
        assert_eq!(store.release(), parked, "{arm:?}");
        assert!(!volume_held(&store, next.volume), "{arm:?}");
    }
}

struct Makes(VolumeId, Option<super::records::Layout>);

impl super::loss::Provider for Makes {
    fn create(
        &mut self,
        _token: &str,
        layout: super::records::Layout,
    ) -> Result<VolumeId, super::loss::CreateError> {
        self.1 = Some(layout);
        Ok(self.0)
    }

    fn read_volume(
        &mut self,
        volume: VolumeId,
    ) -> Result<super::loss::ListedLayout, super::attachments::Unlisted> {
        let listed = super::loss::ListedLayout {
            units: super::zone_loop::tests::world::UNITS,
            layout: self.1,
        };
        (volume == self.0)
            .then_some(listed)
            .ok_or(super::attachments::Unlisted)
    }
}

fn other_shard() -> crate::net::ownership::Shard {
    crate::net::ownership::Shard::new(8).unwrap()
}

fn created_under_a_receipt(store: &Shared, next: Successor) {
    use super::loss::Health;
    use super::reconcile::StandbyGate;
    let other = ShardRecord {
        shard: other_shard(),
        active: VolumeId::new("vol-0e").unwrap(),
        spare: None,
        ..record()
    };
    let key = Key::Shard(other.shard);
    if store.0.borrow().current(&key).is_none() {
        client(store).create_shard(other).unwrap();
    }
    let gate = StandbyGate::qualified();
    let mut steps = reconciler(store);
    let lost = (other.active, Health::Lost);
    let receipt = steps.replacement(&gate, other.shard, lost, 0, next.layout);
    assert!(matches!(receipt, Ok(Some(_))), "{receipt:?}");
    let created = steps
        .create_replacement(&gate, other.shard, 0, &mut Makes(next.volume, None))
        .unwrap();
    assert_eq!(
        (created.value().volume, created.value().shard),
        (next.volume, Some(other.shard)),
        "premise: the create under the other shard's receipt names that shard on the volume record"
    );
}

fn crashed_before_the_creation(read: ShardRecord, next: Successor) -> Shared {
    let store = store_of(read);
    let mut crashed = client(&store);
    let held = crashed.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    crashed.supersede(&held, next.volume, next.host).unwrap();
    store
}

fn writes_of(store: &Shared, next: Successor) -> [usize; 3] {
    let held = store.0.borrow();
    [
        held.commit_count(&Key::Shard(shard())),
        held.commit_count(&Key::Shard(other_shard())),
        held.commit_count(&Key::Volume(next.volume)),
    ]
}

#[test]
fn a_rerun_refuses_a_provisioning_volume_record_that_a_receipt_s_create_named_for_another_shard() {
    let read = populated(Reach::Attached);
    let next = successor("vol-0c");
    let store = crashed_before_the_creation(read, next);
    created_under_a_receipt(&store, next);
    assert_eq!(attach_era(&store, next.volume), [0u32; 0]);
    let before = writes_of(&store, next);
    assert_eq!(
        reconciler(&store).supersede(shard(), ended(b"incarn-9"), next),
        Err(ReconcileError::Conflict),
        "the volume record names another shard"
    );
    assert_eq!(writes_of(&store, next), before);
    assert_eq!(attach_era(&store, next.volume), [0u32; 0]);
}

#[test]
fn a_rerun_refuses_an_attached_volume_record_that_a_receipt_s_create_named_for_another_shard() {
    let read = populated(Reach::Attached);
    let next = successor("vol-0c");
    let store = crashed_before_the_creation(read, next);
    created_under_a_receipt(&store, next);
    reconciler(&store)
        .record_attach(next.volume, next.host, next.era)
        .unwrap();
    assert_eq!(attach_era(&store, next.volume), [next.era]);
    let before = writes_of(&store, next);
    assert_eq!(
        reconciler(&store).supersede(shard(), ended(b"incarn-9"), next),
        Err(ReconcileError::Conflict),
        "the attached volume record names another shard"
    );
    assert_eq!(writes_of(&store, next), before);
}

#[test]
fn a_rerun_refuses_an_enrolled_volume_record_that_a_receipt_s_create_named_for_another_shard_behind_the_provisioning()
 {
    use crate::failover::evidence::Pair;
    use crate::failover::identity::Exhid;
    use crate::host::duties::tests::rewrite;
    let read = populated(Reach::Attached);
    let next = successor("vol-0c");
    let store = crashed_before_the_creation(read, next);
    let unnamed = crate::failover::reconcile_tests::unnamed(next.volume, next.layout);
    client(&store)
        .create(Key::Volume(next.volume), unnamed)
        .unwrap();
    let at = Key::Volume(next.volume);
    let inner = store.clone();
    let enrolled = Rc::new(Cell::new(None));
    let seen = enrolled.clone();
    let hook = hooked(&store, at, Point::AfterRead, move || {
        created_under_a_receipt(&inner, next);
        reconciler(&inner)
            .record_attach(next.volume, next.host, next.era)
            .unwrap();
        let bounds =
            crate::storage::gate_fixture::bounds_of(crate::storage::gate_fixture::limits());
        rewrite::<VolumeRecord>(&inner, at, |held| {
            let key = held.attach_key(next.host).unwrap();
            let exhid = Exhid::new([0xE1; 16]).unwrap();
            let pair = Pair { exhid, key };
            held.enroll(next.host, pair, &bounds).unwrap().unwrap()
        });
        seen.set(Some(writes_of(&inner, next)));
    });
    let mut rerun = Reconciler::new(Client::open(hook, MemLog::default()).unwrap());
    assert_eq!(
        rerun.supersede(shard(), ended(b"incarn-9"), next),
        Err(ReconcileError::Store(StoreError::Refused(
            Refusal::Condition
        ))),
        "the naming write loses its version condition to the other shard's create"
    );
    assert_eq!(
        reconciler(&store).supersede(shard(), ended(b"incarn-9"), next),
        Err(ReconcileError::Conflict),
        "the enrolled volume record names another shard"
    );
    let before = enrolled.get();
    assert!(
        before.is_some(),
        "premise: the other shard's create ran behind the step's provisioning read"
    );
    assert_eq!(Some(writes_of(&store, next)), before);
    let held = client(&store).read::<VolumeRecord>(at).unwrap();
    assert_eq!(
        (held.value().shard, held.value().pairs.len()),
        (Some(other_shard()), 1)
    );
}

fn volume_record(store: &Shared, volume: VolumeId) -> VolumeRecord {
    let held = store.0.borrow();
    VolumeRecord::decode(&held.current(&Key::Volume(volume)).unwrap().value).unwrap()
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
}

fn displaced(store: &Shared, next: Successor) -> [Result<VolumeState, ReconcileError>; 2] {
    let copy = |of: &Shared| Shared(Rc::new(RefCell::new(of.0.borrow().clone())));
    let moved = copy(store);
    let later = Successor {
        generation: ShardGeneration::new(next.generation.get() + 1).unwrap(),
        ..successor("vol-0d")
    };
    let started = reconciler(&moved).supersede(shard(), lost_alone(&stored(&moved).1), later);
    assert_started(&started, later);
    let named = stored(&moved).1;
    assert_eq!(
        (named.active, named.spare, named.standby),
        (later.volume, None, None),
        "premise: the shard record names the displaced volume in no role"
    );
    assert!(
        moved
            .0
            .borrow()
            .current(&Key::Replacement(shard()))
            .is_none(),
        "premise: the shard holds no replacement receipt"
    );
    let at = Key::Volume(next.volume);
    let before = volume_record(&moved, next.volume);
    [false, true].map(|spare| {
        let own = copy(&moved);
        let written = (commits(&own), own.0.borrow().commit_count(&at));
        let mut step = reconciler(&own);
        let retired = match spare {
            false => step.retire(shard(), next.volume),
            true => {
                let trigger = Trigger::Attachment(Mismatch::Duplicate);
                let target = Target::of(&named);
                let request =
                    Retirement::new(shard(), next.volume, Role::Spare, target, trigger).unwrap();
                step.retire_spare(shard(), &request)
            }
        };
        let after = volume_record(&own, next.volume);
        let writes = (commits(&own), own.0.borrow().commit_count(&at));
        match retired {
            Ok(_) => {
                let kept = VolumeRecord {
                    state: VolumeState::Retired,
                    ..before.clone()
                };
                assert_eq!(after, kept, "{spare}: a retirement changes the state alone");
                assert_eq!(writes, (written.0 + 1, written.1 + 1), "{spare}");
            }
            Err(_) => {
                assert_eq!(after, before, "{spare}: a refusal writes no volume record");
                assert_eq!(writes, written, "{spare}");
            }
        }
        assert_eq!(stored(&own).1, named, "{spare}: the shard record's value");
        retired.map(|_| after.state)
    })
}

fn own_record_checks(named: bool, drops: bool) -> Result<(), &'static str> {
    let read = populated(Reach::Attached);
    let next = successor("vol-0c");
    let store = crashed_before_the_creation(read, next);
    let mut first = reconciler(&store);
    let provisioned = match named {
        true => first.provision(shard(), next.volume, next.layout),
        false => {
            let unnamed = crate::failover::reconcile_tests::unnamed(next.volume, next.layout);
            let created = client(&store).create(Key::Volume(next.volume), unnamed);
            created.map_err(ReconcileError::from)
        }
    };
    let stamp = named.then(shard);
    if provisioned.map(|held| held.value().shard) != Ok(stamp) {
        return Err("premise: the provisioned record names the step's own shard or none");
    }
    let written = commits(&store);
    for _ in 0..2 {
        let through = Unstamps {
            inner: store.clone(),
            drops,
        };
        let mut step = Reconciler::new(Client::open(through, MemLog::default()).unwrap());
        let rerun = step.supersede(shard(), ended(b"incarn-9"), next);
        if format!("{rerun:?}") != witness(next) {
            return Err("a rerun returns the attach witness");
        }
        if commits(&store) != written {
            return Err("a rerun writes no shard record");
        }
        if attach_era(&store, next.volume) != [next.era] {
            return Err("the volume record holds the one attach event");
        }
        if volume_record(&store, next.volume).shard != Some(shard()) {
            return Err("behind the attach the volume record names the shard it named before it");
        }
    }
    if displaced(&store, next) != [Ok(VolumeState::Retired); 2] {
        return Err("the displaced volume retires under the shard its record names");
    }
    Ok(())
}

#[test]
fn a_rerun_completes_the_creation_over_a_volume_record_that_names_no_shard_or_its_own() {
    for named in [false, true] {
        assert_eq!(own_record_checks(named, false), Ok(()), "{named}");
    }
}

#[test]
fn negative_control_an_attach_write_that_drops_the_shard_the_volume_record_names() {
    assert_eq!(
        own_record_checks(true, true),
        Err("behind the attach the volume record names the shard it named before it")
    );
}

#[test]
fn a_decider_on_an_open_outcome_behind_the_owner_s_bump_retains_with_the_owner_s_commit_alone() {
    for reach in [Reach::Instance, Reach::Attached] {
        let read = populated(reach);
        let store = store_of(read);
        let before = commits(&store);
        let inner = store.clone();
        let hook = hooked(&store, Key::Shard(shard()), Point::BeforeWrite, move || {
            let mut owner = client(&inner);
            let held = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
            owner.bump_bound(&held, binding(b"incarn-8")).unwrap();
        });
        assert!(
            matches!(read.label, Some(label) if label.state == super::records::LabelState::Committed),
            "premise: the record names a committed label: {:?}",
            read.label
        );
        let evidence =
            Evidence::opened(MetadataOutcome::OtherDevice, read.label, Target::of(&read)).unwrap();
        let next = successor("vol-0c");
        let mut decider = Reconciler::new(Client::open(hook, MemLog::default()).unwrap());
        assert_eq!(
            decider.supersede(shard(), evidence, next),
            Ok(Supersession::Retained),
            "{reach:?}: the outcome names the attempt the bump ended"
        );
        assert_eq!(commits(&store), before + 1, "{reach:?}: the bump alone");
        let now = stored(&store).1;
        assert_eq!(
            (now.generation, now.attempts, now.label),
            (read.generation, read.attempts + 1, read.label),
            "{reach:?}"
        );
        assert!(!volume_held(&store, next.volume), "{reach:?}");
        assert_eq!(store.release(), [], "{reach:?}");
    }
}

#[test]
fn a_failed_watermark_log_at_the_reread_behind_a_lost_write_back_returns_the_log_s_error_and_withdraws_the_client()
 {
    use crate::storage::store::Alarm;
    let read = populated(Reach::Instance);
    let store = store_of(read);
    let before = commits(&store);
    let log = MemLog::default();
    let failing = log.fail.clone();
    let armed = store.clone();
    let hook = hooked(&store, Key::Shard(shard()), Point::BeforeWrite, move || {
        armed.schedule(Arm::Timeout { commit: true });
        failing.set(true);
    });
    let next = successor("vol-0c");
    let mut decider = Reconciler::new(Client::open(hook, log).unwrap());
    assert_eq!(
        decider.supersede(shard(), ended(b"incarn-7"), next),
        Err(ReconcileError::Store(StoreError::Log)),
        "the reread behind the lost write-back read the committed successor and the log refused its mark"
    );
    assert_eq!(decider.store_state().0, Alarm::Log);
    assert_eq!(commits(&store), before + 1, "the successor write alone");
    assert_eq!(stored(&store).1, expected(&read, next));
    assert!(!volume_held(&store, next.volume));
    assert_eq!(
        decider.supersede(shard(), ended(b"incarn-7"), next),
        Err(ReconcileError::Store(StoreError::Withdrawn)),
        "the withdrawn client refuses the next call"
    );
    let rerun = reconciler(&store).supersede(shard(), ended(b"incarn-7"), next);
    assert_started(&rerun, next);
}

#[test]
fn the_step_starts_a_successor_whose_layout_holds_six_delta_blocks() {
    let read = populated(Reach::Instance);
    let store = store_of(read);
    let next = successor("vol-0c");
    let floor =
        super::records::prefix_floor(u64::from(next.layout.slots), u64::from(next.layout.entries));
    let least = Successor {
        layout: super::records::Layout {
            units: floor.unwrap() + 6,
            ..next.layout
        },
        ..next
    };
    assert_eq!(
        (
            least.layout.check_floor(),
            super::records::delta_blocks(&least.layout)
        ),
        (Ok(()), 6),
        "premise: six units above the floor hold six delta blocks"
    );
    let started = reconciler(&store).supersede(shard(), ended(b"incarn-7"), least);
    assert_started(&started, least);
    assert_eq!(stored(&store).1, expected(&read, least));
}

#[test]
fn a_rerun_over_an_enrolled_volume_record_that_names_its_own_shard_returns_the_attach_witness_with_no_write()
 {
    use crate::failover::evidence::Pair;
    use crate::failover::identity::Exhid;
    use crate::host::duties::tests::rewrite;
    let read = populated(Reach::Attached);
    let next = successor("vol-0c");
    let store = crashed_before_the_creation(read, next);
    let mut first = reconciler(&store);
    first.provision(shard(), next.volume, next.layout).unwrap();
    first
        .record_attach(next.volume, next.host, next.era)
        .unwrap();
    let at = Key::Volume(next.volume);
    let bounds = crate::storage::gate_fixture::bounds_of(crate::storage::gate_fixture::limits());
    rewrite::<VolumeRecord>(&store, at, |held| {
        let key = held.attach_key(next.host).unwrap();
        let exhid = Exhid::new([0xE1; 16]).unwrap();
        let pair = Pair { exhid, key };
        held.enroll(next.host, pair, &bounds).unwrap().unwrap()
    });
    let held = client(&store).read::<VolumeRecord>(at).unwrap();
    assert_eq!(
        (held.value().shard, held.value().pairs.len()),
        (Some(shard()), 1),
        "premise: the enrolled record names the step's own shard"
    );
    let before = (commits(&store), store.0.borrow().commit_count(&at));
    let rerun = reconciler(&store).supersede(shard(), ended(b"incarn-9"), next);
    assert_started(&rerun, next);
    assert_eq!(
        (commits(&store), store.0.borrow().commit_count(&at)),
        before
    );
    assert_eq!(
        volume_record(&store, next.volume),
        *held.value(),
        "behind the rerun the enrolled record holds its value, the step's own shard included"
    );
    assert_eq!(
        displaced(&store, next),
        [Ok(VolumeState::Retired); 2],
        "once displaced, the enrolled volume whose record names the step's shard retires under either entry"
    );
}

#[test]
fn a_rerun_over_an_attached_volume_record_that_names_no_shard_refuses_until_the_operator_s_naming()
{
    use crate::failover::evidence::Pair;
    use crate::failover::identity::Exhid;
    use crate::failover::reconcile::OperatorRelease;
    use crate::host::duties::tests::rewrite;
    for enrolled in [false, true] {
        let read = populated(Reach::Attached);
        let next = successor("vol-0c");
        let store = crashed_before_the_creation(read, next);
        let at = Key::Volume(next.volume);
        let unnamed = crate::failover::reconcile_tests::unnamed(next.volume, next.layout);
        client(&store).create(at, unnamed).unwrap();
        reconciler(&store)
            .record_attach(next.volume, next.host, next.era)
            .unwrap();
        if enrolled {
            let bounds =
                crate::storage::gate_fixture::bounds_of(crate::storage::gate_fixture::limits());
            rewrite::<VolumeRecord>(&store, at, |held| {
                let key = held.attach_key(next.host).unwrap();
                let exhid = Exhid::new([0xE1; 16]).unwrap();
                let pair = Pair { exhid, key };
                held.enroll(next.host, pair, &bounds).unwrap().unwrap()
            });
        }
        let held = volume_record(&store, next.volume);
        assert_eq!(
            (
                held.shard,
                held.pairs.len(),
                attach_era(&store, next.volume)
            ),
            (None, usize::from(enrolled), vec![next.era]),
            "enrolled {enrolled}, premise: the attached record names no shard"
        );
        let before = (commits(&store), store.0.borrow().commit_count(&at));
        assert_eq!(
            reconciler(&store).supersede(shard(), ended(b"incarn-9"), next),
            Err(ReconcileError::Conflict),
            "enrolled {enrolled}: the rerun returns no attach witness over a record that names no shard"
        );
        assert_eq!(
            (commits(&store), store.0.borrow().commit_count(&at)),
            before,
            "enrolled {enrolled}: the refusal writes neither record"
        );
        assert_eq!(
            volume_record(&store, next.volume),
            held,
            "enrolled {enrolled}"
        );
        reconciler(&store)
            .name_active(&OperatorRelease::diagnosed(), shard(), next.volume)
            .unwrap();
        let rerun = reconciler(&store).supersede(shard(), ended(b"incarn-9"), next);
        assert_started(&rerun, next);
        assert_eq!(
            volume_record(&store, next.volume),
            VolumeRecord {
                shard: Some(shard()),
                ..held
            },
            "enrolled {enrolled}: behind the naming the rerun returns the witness and writes nothing"
        );
    }
}

#[test]
fn an_unknown_attach_write_ends_the_step_unknown_and_a_rerun_returns_the_witness() {
    for commit in [false, true] {
        let read = populated(Reach::Instance);
        let store = store_of(read);
        let next = successor("vol-0c");
        let at = Key::Volume(next.volume);
        let armed = store.clone();
        let hook = hooked(&store, at, Point::BeforeWrite, move || {
            armed.schedule(Arm::Pass);
            armed.schedule(Arm::Pass);
            armed.schedule(Arm::Timeout { commit });
        });
        let mut step = Reconciler::new(Client::open(hook, MemLog::default()).unwrap());
        assert_eq!(
            step.supersede(shard(), ended(b"incarn-7"), next),
            Err(ReconcileError::Store(StoreError::Unknown)),
            "commit {commit}: the attach write's unknown reply leaves the step unknown"
        );
        assert_eq!(stored(&store).1, expected(&read, next), "commit {commit}");
        let attached: &[u32] = match commit {
            true => &[next.era],
            false => &[],
        };
        assert_eq!(attach_era(&store, next.volume), attached, "commit {commit}");
        let rerun = reconciler(&store).supersede(shard(), ended(b"incarn-9"), next);
        assert_started(&rerun, next);
        assert_eq!(
            attach_era(&store, next.volume),
            [next.era],
            "commit {commit}"
        );
    }
}

fn wide_predecessor() -> (Shared, ShardRecord) {
    let store = store_of(populated(Reach::Instance));
    let held = stored(&store).1;
    let mut chain = held.ancestry.as_slice().to_vec();
    chain[0].end = (1 << 32) + 5;
    let wide = ShardRecord {
        ancestry: Ancestry::new(&chain).unwrap(),
        ..held
    };
    crate::storage::store_tests::plant_chain(&store, &wide);
    let bytes = store.0.borrow().current(&Key::Shard(shard())).cloned();
    assert_eq!(bytes.unwrap().value[4..6], [0, 7], "premise: format 7");
    (store, wide)
}

fn unknown_over_wide(arm: Arm) -> (Shared, ShardRecord, Result<Supersession, ReconcileError>) {
    unknown_over_wide_behind(move |store| store.schedule(arm))
}

fn unknown_over_wide_behind(
    first: impl FnOnce(&Shared) + 'static,
) -> (Shared, ShardRecord, Result<Supersession, ReconcileError>) {
    let (store, wide) = wide_predecessor();
    let armed = store.clone();
    let hook = hooked(&store, Key::Shard(shard()), Point::BeforeWrite, move || {
        first(&armed)
    });
    let mut decider = Reconciler::new(Client::open(hook, MemLog::default()).unwrap());
    let ended = decider.supersede(shard(), ended(b"incarn-7"), successor("vol-0c"));
    (store, wide, ended)
}

fn overwrite(store: &Shared, bytes: Vec<u8>) {
    let key = Key::Shard(shard());
    let mut raw = store.clone();
    let expect = raw.read(&key).unwrap().unwrap().version;
    let planted = raw.write(
        &key,
        &Write::Exact {
            expect,
            value: bytes,
        },
    );
    assert!(matches!(planted, Outcome::Committed(_)), "{planted:?}");
}

#[test]
fn an_unknown_successor_write_over_a_format_7_predecessor_settles_by_its_reread() {
    let narrow = crate::storage::store_tests::narrow_writer();
    let next = successor("vol-0c");
    let requests = |store: &Shared| store.0.borrow().requests(&Key::Shard(shard()));

    let (store, wide) = wide_predecessor();
    let (before, asked) = (commits(&store), requests(&store));
    drop(store);
    let (store, _, lost) = unknown_over_wide(Arm::Timeout { commit: true });
    assert_started(&lost, next);
    assert_eq!(commits(&store), before + 1, "the successor write alone");
    assert_eq!(stored(&store).1, expected(&wide, next));
    assert_eq!(attach_era(&store, next.volume), [next.era]);

    let (store, wide, held) = unknown_over_wide(Arm::Hold);
    assert_eq!(held, Err(ReconcileError::Store(StoreError::Unknown)));
    assert_eq!(
        requests(&store),
        asked + 3,
        "the step's read, the successor write and the reread"
    );
    assert_eq!(commits(&store), before);
    assert_eq!(stored(&store).1, wide);
    let released = store.release();
    assert!(
        matches!(released.as_slice(), [Outcome::Committed(_)]),
        "the held successor write commits behind the call: {released:?}"
    );
    assert_eq!(stored(&store).1, expected(&wide, next));
    assert!(!volume_held(&store, next.volume));
    let rerun = reconciler(&store).supersede(shard(), ended(b"incarn-7"), next);
    assert_started(&rerun, next);

    let (store, wide, failed) = unknown_over_wide(Arm::Failure { commit: false });
    assert_eq!(failed, Err(ReconcileError::Store(StoreError::Unknown)));
    assert_eq!(commits(&store), before);
    assert_eq!(stored(&store).1, wide);
    let rerun = reconciler(&store).supersede(shard(), ended(b"incarn-7"), next);
    assert_started(&rerun, next);
    assert_eq!(stored(&store).1, expected(&wide, next));

    let (store, wide, unread) = unknown_over_wide_behind(|store| {
        store.schedule(Arm::Timeout { commit: true });
        store.schedule(Arm::Unavailable);
    });
    assert_eq!(unread, Err(ReconcileError::Store(StoreError::Unknown)));
    assert_eq!(stored(&store).1, expected(&wide, next));
    assert!(!volume_held(&store, next.volume));
    let rerun = reconciler(&store).supersede(shard(), ended(b"incarn-7"), next);
    assert_started(&rerun, next);

    let (store, wide, moved) = unknown_over_wide_behind(|store| {
        let same = store.0.borrow().current(&Key::Shard(shard())).cloned();
        overwrite(store, same.unwrap().value);
        store.schedule(Arm::Hold);
    });
    assert_eq!(moved, Err(ReconcileError::Retry));
    assert_eq!(stored(&store).1, wide);
    assert!(!volume_held(&store, next.volume));

    let (store, _, undecoded) = unknown_over_wide_behind(|store| {
        let held = store.0.borrow().current(&Key::Shard(shard())).cloned();
        let mut bytes = held.unwrap().value;
        bytes[4..6].copy_from_slice(&[0, 9]);
        overwrite(store, bytes);
        store.schedule(Arm::Timeout { commit: false });
    });
    assert_eq!(
        undecoded,
        Err(ReconcileError::Store(StoreError::Unknown)),
        "a reread that decodes no record shows no outcome of the write"
    );
    assert!(!volume_held(&store, next.volume));
    let rerun = reconciler(&store).supersede(shard(), ended(b"incarn-7"), next);
    assert!(
        matches!(rerun, Err(ReconcileError::Store(StoreError::Codec(_)))),
        "the rerun's own read names the record it cannot decode: {rerun:?}"
    );

    drop(narrow);
    let (store, wide, held) = unknown_over_wide(Arm::Hold);
    assert_eq!(
        held,
        Err(ReconcileError::Retry),
        "this build writes the read record back in its format 7"
    );
    assert_eq!(commits(&store), before + 1, "the write-back");
    assert_eq!(stored(&store).1, wide);
    let bytes = store.0.borrow().current(&Key::Shard(shard())).cloned();
    assert_eq!(
        bytes.unwrap().value[4..6],
        [0, 7],
        "the write-back's format"
    );
    assert_eq!(
        store.release(),
        [Outcome::NotCommitted(Refusal::Condition)],
        "the held successor write loses its condition behind the write-back"
    );
}
