use std::cell::RefCell;
use std::rc::Rc;

use super::super::{Tenure, World, start_up};
use super::{Run, enrolled, held_short, rise_to_end};
use crate::failover::admission::AdmissionError;
use crate::failover::fresh::LocalRecords;
use crate::failover::fresh::tests as fresh_tests;
use crate::failover::loss::Evidence;
use crate::failover::poll::Holder;
use crate::failover::reconcile::{Reconciler, Successor, Supersession};
use crate::failover::record::{Binding, LocalRecord};
use crate::failover::records::{LabelState, Reach, ShardRecord, VolumeId};
use crate::failover::restart::{Local, LocalSource};
use crate::failover::single_reach::tests::{fenced_under, fresh_store, single};
use crate::host::recover::{Recovery, Role, survey};
use crate::host::recover_reach_tests::{recovered, recovered_as, tenure};
use crate::host::renewal::Renewal;
use crate::host::serve::tests::{Wire, attachment, endpoint, inline};
use crate::host::{HostGate, Inputs};
use crate::storage::device::sim::{Media, SimControl, SimDisk, media};
use crate::storage::gate_fixture::{arena_with, bounds_of, limits};
use crate::storage::page_coverage::{Interval, Progress, page_of};
use crate::storage::store::sim::{AsReconciler, MemLog, Shared};
use crate::storage::store::{Client, Key};
use crate::storage::store_tests::{client, shard};
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume_fixture::MEDIA;
use crate::storage::warm_sim::storage;
use crate::storage::{CacheVersion, EngineBudget, FormatId, MetadataOutcome};

#[derive(Default, Clone)]
struct Locals(Rc<RefCell<Option<LocalRecord>>>);

impl LocalRecords for Locals {
    fn persist(
        &mut self,
        holder: &Holder,
        attempt: u32,
        key: crate::failover::identity::Key,
    ) -> Result<LocalRecord, AdmissionError> {
        if let Some(record) = self.0.borrow().clone() {
            return match record.binding().volume == holder.volume.as_str() {
                true => Ok(record),
                false => Err(AdmissionError::Binding),
            };
        }
        if attempt > 0 {
            return Err(AdmissionError::AttemptConsumed);
        }
        let issued = fresh_tests::local_record();
        let binding = Binding {
            volume: holder.volume.as_str().to_owned(),
            ..issued.binding().clone()
        };
        let record =
            LocalRecord::fresh(binding, key, || Some(issued.pair().exhid.bytes())).unwrap();
        *self.0.borrow_mut() = Some(record.clone());
        Ok(record)
    }

    fn retain_refusal(&mut self, _: &LocalRecord) -> Result<(), AdmissionError> {
        Ok(())
    }

    fn release_refusal(&mut self, _: &LocalRecord) -> Result<(), AdmissionError> {
        Ok(())
    }
}

impl LocalSource for Locals {
    fn local(&self) -> Result<LocalRecord, Local> {
        self.0.borrow().clone().ok_or(Local::Absent)
    }
}

type Owned<'a> = Tenure<'a, TestPlatform, SimDisk>;

fn successor_volume() -> VolumeId {
    VolumeId::new("vol-0c0ffee").unwrap()
}

fn successor_inputs() -> Inputs {
    let holder = Holder {
        volume: successor_volume(),
        ..*crate::host::recover_tests::inputs().holder()
    };
    Inputs::new(shard(), holder, bounds_of(limits()), limits(), 4).unwrap()
}

fn successor() -> Successor {
    let attached = fresh_tests::volume_record();
    Successor {
        volume: successor_volume(),
        host: crate::host::recover_tests::inputs().holder().host,
        layout: attached.layout,
        era: attached.events[0].era,
    }
}

fn shard_now(store: &Shared) -> ShardRecord {
    crate::failover::restart::tests::shard_now(store)
}

fn commits(store: &Shared) -> usize {
    store.0.borrow().commit_count(&Key::Shard(shard()))
}

fn key_bytes() -> [u8; 32] {
    let mut key = [0x4b; 32];
    key[..8].copy_from_slice(&1u64.to_le_bytes());
    key
}

fn entry(low: u64, high: u64) -> ([u8; 32], Interval) {
    let interval = Interval::new(CacheVersion(low), CacheVersion(high)).unwrap();
    (key_bytes(), interval)
}

fn live_from(owned: Owned<'_>, control: &SimControl, store: &Shared) -> Run {
    let mut owned = owned;
    let world = World::over(store.clone());
    let mut client = client(store);
    let mut renewal = Renewal::new(&mut client);
    renewal.enroll(owned.enrolled.take());
    let storage = storage(1);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let gate = HostGate::qualified();
    let started = start_up(
        &gate,
        owned,
        attachment(&storage),
        endpoint(&wire, &receive),
        &mut budget,
    );
    let mut owner =
        started.unwrap_or_else(|unbrought| panic!("the start ended {:?}", unbrought.exit));
    inline(|| rise_to_end(&mut owner, control, &gate, &mut renewal, &world))
}

fn reconciler(store: &Shared) -> Reconciler<AsReconciler<Shared>, MemLog> {
    Reconciler::new(Client::open(AsReconciler(store.clone()), MemLog::default()).unwrap())
}

/// The state after generation `g` served and lost its device: the store, the device that carries the roots of
/// `g`, the blank device its restart met, the label `g` committed, and the invalidation `g` acknowledged.
struct Lost {
    store: Shared,
    old: Media,
    blank: Media,
    label: FormatId,
    held: ShardRecord,
    outcome: MetadataOutcome,
}

fn lost(reach: Reach, arena: &crate::storage::BufferArena<TestPlatform>) -> Lost {
    let store = fresh_store(single(fresh_tests::shard_record(0), reach));
    let old = media(MEDIA);
    let (recovery, control) = recovered(&store, (&old, true), arena);
    let mut first = tenure(recovery);
    let acknowledged = first
        .fencing
        .cover_page(&mut client(&store), &[entry(3, 5)]);
    assert_eq!(acknowledged, Ok(Progress::Done), "{reach:?}");
    let label = enrolled(&live_from(first, &control, &store));
    let blank = media(MEDIA);
    let (recovery, control) = recovered(&store, (&blank, true), arena);
    let run = live_from(tenure(recovery), &control, &store);
    assert_eq!(run.outcome, MetadataOutcome::BlankDevice, "{reach:?}");
    assert!(held_short(&run), "{reach:?}: {run:?}");
    assert_eq!(run.writes, 0, "{reach:?}");
    let held = shard_now(&store);
    assert_eq!(
        held.label.map(|label| label.state),
        Some(LabelState::Committed)
    );
    Lost {
        store,
        old,
        blank,
        label,
        held,
        outcome: run.outcome,
    }
}

fn superseded_record(lost: &Lost) -> ShardRecord {
    let held = lost.held;
    let tenure = crate::failover::retire::Target::of(&held);
    let evidence = Evidence::opened(lost.outcome, held.label, tenure).unwrap();
    let before = commits(&lost.store);
    let started = reconciler(&lost.store).supersede(shard(), &evidence, successor());
    assert!(
        matches!(started, Ok(Supersession::Started(_))),
        "{started:?}"
    );
    assert_eq!(commits(&lost.store), before + 1, "one write starts g + 1");
    shard_now(&lost.store)
}

fn superseded(lost: &Lost) -> ShardRecord {
    let held = lost.held;
    let next = superseded_record(lost);
    assert_eq!(next.generation.get(), held.generation.get() + 1);
    assert_eq!((next.active, next.attempts), (successor_volume(), 0));
    assert_eq!(
        (next.label, next.binding, next.checkpoint),
        (None, None, None)
    );
    assert_eq!((next.cut, next.ancestry.as_slice().len()), (0, 0));
    assert_eq!((next.pages, next.page_cap), (held.pages, held.page_cap));
    next
}

fn successor_tenure<'a>(
    lost: &Lost,
    device: &Media,
    local: &mut Locals,
    arena: &'a crate::storage::BufferArena<TestPlatform>,
) -> (Owned<'a>, SimControl) {
    let (recovery, control) = recovered_as(
        &lost.store,
        (device, true),
        arena,
        (&successor_inputs(), |_| local.clone()),
    );
    match recovery {
        Recovery::Tenure(tenure) => (*tenure, control),
        Recovery::Ended(ended) => {
            panic!("the successor ended {:?} {:?}", ended.exit, ended.refusal)
        }
        Recovery::Waits => panic!("the successor waits"),
    }
}

fn fill_refused(
    fencing: &crate::storage::page_coverage::Fencing,
    versions: &[u64],
) -> Result<(), &'static str> {
    let admitted = |version: &u64| fencing.admits(&key_bytes(), CacheVersion(*version));
    match versions.iter().any(admitted) {
        true => Err("a fill of a version invalidated at g is admitted at g + 1"),
        false => Ok(()),
    }
}

#[test]
fn a_stop_and_start_reads_blank_device_and_one_write_starts_a_generation_that_enrolls_its_device() {
    for reach in [Reach::Instance, Reach::Attached] {
        let arena = arena_with(16, 9);
        let lost = lost(reach, &arena);
        let next = superseded(&lost);
        let mut local = Locals::default();
        let holder = *successor_inputs().holder();
        let (role, ..) = survey(&mut client(&lost.store), shard(), &holder).unwrap();
        assert_eq!(role, Role::Fresh, "{reach:?}");
        let (owned, control) = successor_tenure(&lost, &lost.blank, &mut local, &arena);
        let session = owned.authority.session();
        assert_eq!(session.generation(), next.generation, "{reach:?}");
        assert!(fenced_under(&lost.store, session), "{reach:?}");
        assert!(
            owned.authority.warm().is_none(),
            "the successor starts empty"
        );
        assert_eq!(
            fill_refused(&owned.fencing, &[3, 4, 5]),
            Ok(()),
            "{reach:?}"
        );
        assert!(
            owned.fencing.admits(&key_bytes(), CacheVersion(6)),
            "{reach:?}"
        );
        let run = live_from(owned, &control, &lost.store);
        let id = enrolled(&run);
        assert_ne!(id, lost.label, "the successor draws its own label");
        assert_eq!(run.outcome, MetadataOutcome::Open, "{reach:?}");
        let now = shard_now(&lost.store);
        assert_eq!(now.generation, next.generation, "{reach:?}");
        assert_eq!((now.checkpoint, now.cut), (None, 0), "{reach:?}");
    }
}

const LATE: [u64; 5] = [3, 4, 5, 20, 21];

/// The old owner's fencing at `g`, the successor record, and whether a successor fencing built by `fence` refuses
/// the fills of every version the old owner acknowledged, one of them between the successor write and the fence.
fn late_invalidation(
    lost: &Lost,
    arena: &crate::storage::BufferArena<TestPlatform>,
    planted: bool,
) -> (
    Result<(), &'static str>,
    crate::storage::page_coverage::Fencing,
    crate::storage::page_coverage::Fencing,
) {
    use crate::storage::page_coverage::Fencing;
    let generation = lost.held.generation.get();
    let old_session = crate::storage::session_at(generation, lost.held.attempts);
    let mut old_client = client(&lost.store);
    let mut old = Fencing::fenced(&mut old_client, &lost.held, &old_session, 4, 4).unwrap();
    let next = superseded(lost);
    let mut unfenced =
        Fencing::new(&next, &crate::storage::session_at(generation + 1, 0), 4).unwrap();
    if planted {
        for at in 0..next.pages.get() {
            let read = unfenced.read_as_fenced(&mut client(&lost.store), at);
            assert_eq!(read, Progress::Done);
        }
    }
    let late = entry(20, 21);
    assert_eq!(
        page_of(&late.0, next.pages),
        page_of(&entry(3, 5).0, next.pages)
    );
    assert_eq!(
        old.cover_page(&mut old_client, &[late]),
        Ok(Progress::Done),
        "the old owner's write commits ahead of the successor's fence"
    );
    let fencing = match planted {
        true => unfenced,
        false => {
            let mut local = Locals::default();
            successor_tenure(lost, &lost.blank, &mut local, arena)
                .0
                .fencing
        }
    };
    (fill_refused(&fencing, &LATE), fencing, old)
}

#[test]
fn an_invalidation_acknowledged_at_g_refuses_its_fill_at_g_plus_one() {
    use crate::storage::page_coverage::Withdraw;
    let arena = arena_with(16, 9);
    let lost = lost(Reach::Instance, &arena);
    let (refused, fencing, mut old) = late_invalidation(&lost, &arena, false);
    assert_eq!(refused, Ok(()));
    let behind = old.cover_page(&mut client(&lost.store), &[entry(30, 30)]);
    assert!(
        matches!(behind, Err(Withdraw::NewerFence { .. })),
        "a write behind the successor's fence is refused and never acknowledged: {behind:?}"
    );
    assert!(fencing.admits(&key_bytes(), CacheVersion(30)));
    assert!(
        !old.admits(&key_bytes(), CacheVersion(40)),
        "the old tenure admits nothing"
    );
}

#[test]
fn negative_control_a_successor_that_answers_coverage_from_a_page_it_did_not_fence() {
    let arena = arena_with(16, 9);
    let lost = lost(Reach::Instance, &arena);
    let (refused, ..) = late_invalidation(&lost, &arena, true);
    assert_eq!(
        refused,
        Err("a fill of a version invalidated at g is admitted at g + 1")
    );
}

fn old_device_refused(reach: Reach) -> Result<(), &'static str> {
    let arena = arena_with(16, 9);
    let lost = lost(reach, &arena);
    superseded_record(&lost);
    let mut local = Locals::default();
    let (owned, control) = successor_tenure(&lost, &lost.old, &mut local, &arena);
    let run = live_from(owned, &control, &lost.store);
    match run.outcome == MetadataOutcome::OtherDevice && held_short(&run) {
        true => Ok(()),
        false => Err("a device with roots of g is served at g + 1"),
    }
}

#[test]
fn negative_control_a_successor_write_that_keeps_the_label() {
    use crate::failover::loss::tests::{Plant, with_plant};
    assert_eq!(old_device_refused(Reach::Instance), Ok(()));
    assert_eq!(
        with_plant(Plant::KeepsLabel, || old_device_refused(Reach::Instance)),
        Err("a device with roots of g is served at g + 1")
    );
}

#[test]
fn the_old_device_under_the_new_name_ends_other_device_before_and_after_the_label_commits() {
    for reach in [Reach::Instance, Reach::Attached] {
        let arena = arena_with(16, 9);
        let lost = lost(reach, &arena);
        let next = superseded(&lost);
        let mut local = Locals::default();
        let roots = lost.old.borrow().clone();
        let (owned, control) = successor_tenure(&lost, &lost.old, &mut local, &arena);
        let before = live_from(owned, &control, &lost.store);
        assert_eq!(before.outcome, MetadataOutcome::OtherDevice, "{reach:?}");
        assert!(held_short(&before), "{reach:?}: {before:?}");
        assert_eq!((before.writes, before.label), (0, None), "{reach:?}");
        let (owned, control) = successor_tenure(&lost, &lost.blank, &mut local, &arena);
        let id = enrolled(&live_from(owned, &control, &lost.store));
        let (owned, control) = successor_tenure(&lost, &lost.old, &mut local, &arena);
        let after = live_from(owned, &control, &lost.store);
        assert_eq!(after.outcome, MetadataOutcome::OtherDevice, "{reach:?}");
        assert!(held_short(&after), "{reach:?}: {after:?}");
        assert_eq!(after.writes, 0, "{reach:?}");
        assert_eq!(
            after.label.map(|label| (label.state, label.id)),
            Some((LabelState::Committed, id))
        );
        assert!(
            *lost.old.borrow() == roots,
            "the old device keeps its roots"
        );
        let now = shard_now(&lost.store);
        assert_eq!(now.generation, next.generation, "{reach:?}");
        assert_eq!(
            (now.checkpoint, now.cut, now.ancestry.as_slice().len()),
            (None, 0, 0)
        );
        let superseded = crate::failover::retire::Target::of(&lost.held);
        let stale = Evidence::opened(lost.outcome, lost.held.label, superseded).unwrap();
        assert_eq!(
            reconciler(&lost.store).supersede(shard(), &stale, successor()),
            Ok(Supersession::Retained),
            "evidence about the superseded tenure retains the successor"
        );
        assert_eq!(shard_now(&lost.store), now);
    }
}
