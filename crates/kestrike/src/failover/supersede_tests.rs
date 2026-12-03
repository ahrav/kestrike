use super::flip::{FlipRefusal, superseded};
use super::loss::tests::single_reach::{committed, lost_alone, single};
use super::loss::tests::{Plant, with_plant};
use super::loss::{Evidence, single_reach};
use super::reconcile::{ReconcileError, Reconciler, Successor, Supersession};
use super::records::{
    Ancestry, CodecError, Execution, NamedCheckpoint, Reach, ShardRecord, Suffix, TenureBinding,
    VolumeId,
};
use super::retire::Target;
use super::zone_loop::evidence::InstanceState;
use crate::failover::attachments::InstanceId;
use crate::net::ownership::ShardGeneration;
use crate::storage::MetadataOutcome;
use crate::storage::store::sim::{Arm, MemLog, Point, Shared, hooked};
use crate::storage::store::{Client, Key, Outcome, Refusal, StoreError};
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
    decider
        .supersede(&held, next.volume, next.host)
        .map_err(|_| "the successor write commits")?;
    if pages(&store, &read) != paged {
        return Err("the successor write leaves every coverage page as it is");
    }
    let (version, now) = stored(&store);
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
    let store = store_of(populated(Reach::Instance));
    let mut decider = client(&store);
    let held = decider.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let mut owner = client(&store);
    let current = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    owner.bump_bound(&current, binding(b"incarn-8")).unwrap();
    let (before, bumped) = (commits(&store), stored(&store).1);
    let basis = match reads_again {
        true => decider.read::<ShardRecord>(Key::Shard(shard())).unwrap(),
        false => held,
    };
    let next = successor("vol-0c");
    let late = decider.supersede(&basis, next.volume, next.host);
    if late.is_ok() || commits(&store) != before || stored(&store).1 != bumped {
        return Err("a successor write on a read the record left commits nothing");
    }
    if late != Err(StoreError::Refused(Refusal::Condition)) {
        return Err("the late write refuses on its condition");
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
        assert!(matches!(won, Ok(Supersession::Started(_))), "{won:?}");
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
        assert!(matches!(won, Ok(Supersession::Started(_))), "{won:?}");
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
    assert!(matches!(won, Ok(Supersession::Started(_))), "{won:?}");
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
        assert!(matches!(rerun, Ok(Supersession::Started(_))), "{rerun:?}");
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
        .provision(next.volume, next.layout)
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
    assert!(
        matches!(started, Ok(Supersession::Started(_))),
        "{started:?}"
    );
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
    assert!(
        matches!(observed, Ok(Supersession::Started(_))),
        "a judgement made beside the bumped record still starts the successor: {observed:?}"
    );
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
    reconciler(&store).provision(next.volume, other).unwrap();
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
        assert!(matches!(started, Ok(Supersession::Started(_))), "{reach:?}");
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
        .provision(next.volume, next.layout)
        .unwrap();
    assert_eq!(attach_era(&store, next.volume), [0u32; 0]);
    let rerun = reconciler(&store).supersede(shard(), ended(b"incarn-9"), next);
    assert!(matches!(rerun, Ok(Supersession::Started(_))), "{rerun:?}");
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
    assert!(
        matches!(started, Ok(Supersession::Started(_))),
        "{started:?}"
    );
    assert_eq!(
        attach_era(&store, later.volume),
        [later.era],
        "the attach event holds the era the successor names"
    );
}

#[test]
fn a_rerun_after_the_successor_enrolled_its_pair_returns_the_attach_witness_with_no_write() {
    use super::records::{
        CreationSource, Lineage, Modification, RecordedPair, VolumeRecord, VolumeState,
    };
    use crate::failover::evidence::Pair;
    use crate::failover::identity::{Epoch, Exhid, Incarnation, Key as PairKey};
    use crate::host::duties::tests::rewrite;
    let read = populated(Reach::Attached);
    let store = store_of(read);
    let next = successor("vol-0c");
    let started = reconciler(&store).supersede(shard(), lost_alone(&read), next);
    assert!(
        matches!(started, Ok(Supersession::Started(_))),
        "{started:?}"
    );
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
    let rerun = reconciler(&store).supersede(shard(), lost_alone(&read), next);
    assert!(matches!(rerun, Ok(Supersession::Started(_))), "{rerun:?}");
    assert_eq!(store.0.borrow().commit_count(&at), written);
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
        store.release();
        assert_eq!(
            commits(&store),
            before + 1,
            "{arm:?}: no parked write commits"
        );
        assert_eq!(stored(&store).1.binding, Some(binding(b"incarn-8")));
    }
}

#[test]
fn the_step_refuses_a_layout_prefix_past_the_locator_range_before_any_write() {
    use crate::storage::LOCATOR_START_LIMIT;
    let read = populated(Reach::Instance);
    let next = successor("vol-0c");
    for units in [LOCATOR_START_LIMIT, u64::MAX] {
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
        assert_eq!(
            reconciler(&store).supersede(shard(), ended(b"incarn-7"), past),
            Err(ReconcileError::Conflict),
            "{units}: no volume holds a prefix that ends past the locator range"
        );
        assert_eq!(commits(&store), before, "{units}");
        assert_eq!(stored(&store).1, read, "{units}");
        assert!(!volume_held(&store, next.volume), "{units}");
    }
    let store = store_of(read);
    let widest = Successor {
        layout: super::records::Layout {
            units: LOCATOR_START_LIMIT - 1,
            ..next.layout
        },
        ..next
    };
    let started = reconciler(&store).supersede(shard(), ended(b"incarn-7"), widest);
    assert!(
        matches!(started, Ok(Supersession::Started(_))),
        "{started:?}"
    );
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
fn the_step_refuses_a_layout_and_an_era_its_creation_refuses_before_any_write() {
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
    let before = commits(&store);
    assert!(matches!(
        reconciler(&store).supersede(shard(), ended(b"incarn-7"), short),
        Err(ReconcileError::Layout(_))
    ));
    assert_eq!(
        reconciler(&store).supersede(shard(), ended(b"incarn-7"), early),
        Err(ReconcileError::Conflict)
    );
    assert_eq!(commits(&store), before);
    assert_eq!(stored(&store).1, read, "the shard record stays at g");
    assert!(!volume_held(&store, next.volume));
    assert_eq!(
        store.0.borrow().requests(&Key::Volume(read.active)),
        0,
        "the step sends no request on the superseded volume's record"
    );
    for refused in [short, early] {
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
    assert!(matches!(
        reconciler(&crashed).supersede(shard(), ended(b"incarn-9"), short),
        Err(ReconcileError::Layout(_))
    ));
    assert!(
        !volume_held(&crashed, next.volume),
        "a rerun with a refused layout creates no volume record"
    );
    assert_eq!(
        reconciler(&crashed).supersede(shard(), ended(b"incarn-9"), early),
        Err(ReconcileError::Conflict),
        "a rerun refuses an era below the minimum, which the creation of the volume record accepts"
    );
    assert!(!volume_held(&crashed, next.volume));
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
    assert!(matches!(rerun, Ok(Supersession::Started(_))), "{rerun:?}");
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
    assert!(matches!(second, Ok(Supersession::Started(_))), "{second:?}");
    assert_eq!(
        store.release(),
        [Outcome::NotCommitted(Refusal::Condition); 2],
        "the first call's two parked writes refuse behind the second call's commit"
    );
    assert_eq!(commits(&store), before + 1);
    assert_eq!(stored(&store).1, expected(&read, next));
}

/// Rejecting the write-back preserves the version the parked successor write expects.
#[test]
fn a_refused_write_back_behind_an_unknown_successor_write_ends_unknown_and_that_write_can_still_commit()
 {
    let read = populated(Reach::Instance);
    let store = store_of(read);
    let before = commits(&store);
    let limit = store.0.borrow().limit;
    let armed = store.clone();
    let hook = hooked(&store, Key::Shard(shard()), Point::BeforeWrite, move || {
        armed.schedule(Arm::Hold);
        armed.0.borrow_mut().limit = 0;
    });
    let next = successor("vol-0c");
    let mut decider = Reconciler::new(Client::open(hook, MemLog::default()).unwrap());
    assert_eq!(
        decider.supersede(shard(), ended(b"incarn-7"), next),
        Err(ReconcileError::Store(StoreError::Unknown)),
        "the successor write ends unknown and its write-back is rejected for its size"
    );
    assert_eq!(
        commits(&store),
        before,
        "neither write committed in the call"
    );
    store.0.borrow_mut().limit = limit;
    let released = store.release();
    assert!(
        matches!(released.as_slice(), [Outcome::Committed(_)]),
        "the parked successor write commits at its release: {released:?}"
    );
    assert_eq!(stored(&store).1, expected(&read, next));
    assert!(!volume_held(&store, next.volume));
    let rerun = reconciler(&store).supersede(shard(), ended(b"incarn-7"), next);
    assert!(matches!(rerun, Ok(Supersession::Started(_))), "{rerun:?}");
}

#[test]
fn an_unknown_successor_write_that_committed_completes_its_creation_in_the_call() {
    let (store, ended, before) = unknown(Arm::Timeout { commit: true });
    assert!(matches!(ended, Ok(Supersession::Started(_))), "{ended:?}");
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
        assert!(matches!(outran, Ok(Supersession::Started(_))), "{outran:?}");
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
