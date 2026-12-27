use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::super::Tenure;
use super::{device_refused, enrolled, held_short, live_from, live_moving, live_then};
use crate::failover::admission::AdmissionError;
use crate::failover::fresh::LocalRecords;
use crate::failover::fresh::tests as fresh_tests;
use crate::failover::loss::Evidence;
use crate::failover::loss::tests::single_reach::opened;
use crate::failover::poll::Holder;
use crate::failover::reconcile::Reconciler;
use crate::failover::record::{Binding, LocalRecord};
use crate::failover::records::{LabelState, Reach, ShardRecord, VolumeId};
use crate::failover::restart::tests::shard_now;
use crate::failover::restart::{Local, LocalSource};
use crate::failover::retire::Target;
use crate::failover::single_reach::tests::{fenced_under, first_generation, fresh_store, single};
use crate::failover::single_reach::{HoldRecords, HoldSource, WINDOW_MAX_US};
use crate::failover::supersede_tests::{Disk, replace};
use crate::host::recover::{Role, survey};
use crate::host::recover_reach_tests::{
    recovered, recovered_past_the_wait, recovered_under, tenure,
};
use crate::host::serve::Rising;
use crate::host::{Exit, Inputs};
use crate::storage::device::sim::{Media, SimControl, SimDisk, media};
use crate::storage::gate_fixture::{ZeroClock, arena_with, bounds_with, limits};
use crate::storage::page_coverage::{Interval, Progress};
use crate::storage::store::sim::{AsReconciler, MemLog, Shared};
use crate::storage::store::{Client, Key};
use crate::storage::store_tests::{client, shard};
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume_fixture::MEDIA;
use crate::storage::{CacheVersion, FormatId, MetadataOutcome};

#[derive(Default, Clone)]
pub(crate) struct Locals(Rc<RefCell<Option<LocalRecord>>>, Rc<Cell<bool>>);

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
}

impl LocalSource for Locals {
    fn local(&self) -> Result<LocalRecord, Local> {
        self.0.borrow().clone().ok_or(Local::Absent)
    }
}

impl HoldSource for Locals {
    fn held(&self, _: &LocalRecord) -> Result<bool, Local> {
        Ok(self.1.get())
    }

    fn release_held(&self, _: &LocalRecord) -> Result<(), AdmissionError> {
        self.1.set(false);
        Ok(())
    }
}

impl HoldRecords for Locals {
    fn hold(&mut self, _: &LocalRecord) -> Result<(), AdmissionError> {
        self.1.set(true);
        Ok(())
    }

    fn release_hold(&mut self, _: &LocalRecord) -> Result<(), AdmissionError> {
        self.1.set(false);
        Ok(())
    }
}

type Owned<'a> = Tenure<'a, TestPlatform, SimDisk>;

pub(crate) fn successor_volume() -> VolumeId {
    VolumeId::new("vol-0c0ffee").unwrap()
}

pub(crate) fn successor_inputs() -> Inputs {
    let holder = Holder {
        volume: successor_volume(),
        ..*crate::host::recover_tests::inputs().holder()
    };
    let bounds = bounds_with(limits(), WINDOW_MAX_US, 0);
    Inputs::new(shard(), holder, bounds, limits(), 4).unwrap()
}

pub(crate) fn successor() -> Disk {
    let holder = *crate::host::recover_tests::inputs().holder();
    Disk {
        volume: successor_volume(),
        host: holder.host,
        era: fresh_tests::volume_record().events[0].era,
        instance: holder.instance,
    }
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

pub(crate) fn reconciler(store: &Shared) -> Reconciler<AsReconciler<Shared>, MemLog> {
    Reconciler::new(Client::open(AsReconciler(store.clone()), MemLog::default()).unwrap())
}

struct Lost {
    store: Shared,
    old: Media,
    blank: Media,
    label: FormatId,
    held: ShardRecord,
    outcome: MetadataOutcome,
}

fn lost_then<T>(
    reach: Reach,
    arena: &crate::storage::BufferArena<TestPlatform>,
    then: impl FnOnce(&Lost, Evidence) -> T,
) -> (Lost, T) {
    let store = fresh_store(first_generation(single(
        fresh_tests::shard_record(0),
        reach,
    )));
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
    let (_, made) = live_then(tenure(recovery), &control, &store, |run| {
        assert_eq!(run.outcome, MetadataOutcome::BlankDevice, "{reach:?}");
        assert!(device_refused(run), "{reach:?}: {run:?}");
        assert_eq!(run.writes, 0, "{reach:?}");
        let Rising::Short(Exit::Refused(crate::host::Refusal::Device {
            tenure: refusing, ..
        })) = run.rising
        else {
            panic!("{reach:?}: {run:?}");
        };
        let held = shard_now(&store);
        assert_eq!(Target::of(&held), refusing, "{reach:?}");
        assert_eq!(
            run.label.map(|label| label.state),
            Some(LabelState::Committed)
        );
        let lost = Lost {
            store: store.clone(),
            old,
            blank: blank.clone(),
            label,
            held,
            outcome: run.outcome,
        };
        let evidence = opened(&held);
        let then = then(&lost, evidence);
        (lost, then)
    });
    made
}

fn superseded_record(lost: &Lost, evidence: Evidence) -> ShardRecord {
    let before = commits(&lost.store);
    let superseded = Key::Volume(lost.held.active);
    let left = lost.store.0.borrow().commit_count(&superseded);
    assert!(matches!(
        replace(&lost.store, &evidence, successor()),
        Ok(Some(_))
    ));
    assert_eq!(commits(&lost.store), before + 1, "one write starts g + 1");
    assert_eq!(
        lost.store.0.borrow().commit_count(&superseded),
        left,
        "the superseded volume's record stays as it is"
    );
    shard_now(&lost.store)
}

fn superseded(lost: &Lost, evidence: Evidence) -> ShardRecord {
    let held = lost.held;
    let next = superseded_record(lost, evidence);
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
    let (recovery, control) = recovered_past_the_wait(
        &lost.store,
        (device, true),
        (arena, Box::new(ZeroClock)),
        (&successor_inputs(), |_| local.clone()),
    );
    (tenure(recovery), control)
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
        let (lost, next) = lost_then(reach, &arena, superseded);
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

#[test]
fn a_stop_inside_the_wait_leaves_no_label_and_the_next_owner_waits_the_whole_length() {
    use super::super::{World, turn};
    use crate::failover::serving::State;
    use crate::host::HostGate;
    use crate::host::renewal::Renewal;
    use crate::host::serve::start_up;
    use crate::host::serve::tests::{Wire, attachment, endpoint, inline};
    use crate::storage::Operation;
    use crate::storage::gate_fixture::{OwnerClock, Strategy};
    const READ_PERIOD: u64 = 100;
    let arena = arena_with(16, 9);
    let (lost, _) = lost_then(Reach::Instance, &arena, superseded);
    let local = Locals::default();
    let now = Rc::new(Cell::new(0));
    for (attempts, mark, inside) in [
        (1, 20_001_000, &[1_000][..]),
        (2, 35_000_000, &[15_000_000, 34_999_900, 35_000_000]),
    ] {
        now.set(inside[0]);
        let strategy = Strategy::Honest {
            offset_us: 0,
            error_us: 0,
        };
        let serving = OwnerClock {
            strategy,
            now: Rc::clone(&now),
        };
        let clocked: (_, Box<dyn crate::storage::ServingClock>) = (&arena, Box::new(serving));
        let sources = (&successor_inputs(), |_| local.clone());
        let (recovery, control) =
            recovered_under(&lost.store, (&lost.blank, true), clocked, sources);
        let world = World::over(lost.store.clone());
        let mut client = world.client();
        let mut renewal = Renewal::new(&mut client);
        let (storage, wire) = (crate::storage::warm_sim::storage(1), Wire::new());
        let receive = wire.pool();
        let mut budget = crate::storage::EngineBudget::new(1 << 26);
        let gate = HostGate::qualified();
        let started = start_up(
            &gate,
            tenure(recovery),
            attachment(&storage),
            endpoint(&wire, &receive),
            &mut budget,
            Some(&mut renewal),
        );
        let mut owner =
            started.unwrap_or_else(|unbrought| panic!("the start ended {:?}", unbrought.exit));
        inline(|| {
            let interval = Interval::new(CacheVersion(0), CacheVersion(5)).unwrap();
            let entry = (key_bytes(), interval);
            let mut work = crate::storage::WorkBudget::new(1 << 20);
            let held = owner.invalidate_interval(&entry.0, interval, 4, &mut work);
            assert!(held.is_ok(), "premise: the INVALIDATE is held: {held:?}");
            let mut pages = world.client();
            let mut acknowledged = Vec::new();
            for &at in inside {
                now.set(at);
                for _ in 0..64 {
                    let rising = turn(&mut owner, &control, &gate, Some(&mut renewal), &world);
                    assert_eq!(rising, Rising::Initializing, "E = {attempts}, at {at}");
                }
                assert_eq!(
                    owner.serving_window(),
                    (None, None, Some(mark)),
                    "E = {attempts}, at {at}"
                );
                assert_eq!(renewal.sent_at(), Some(at), "a naming read was sent");
                assert_eq!(owner.authority_state(), State::Recovering);
                let covered = owner.cover_pending(&mut pages, &mut acknowledged, at);
                assert_eq!(covered, Ok(()));
                assert_eq!(
                    (owner.held_invalidations(), acknowledged.len()),
                    (1, 0),
                    "E = {attempts}, at {at}: no acknowledgment inside the wait"
                );
                let record = shard_now(&lost.store);
                assert_eq!((record.attempts, record.label), (attempts, None));
                let commands = [Operation::Read, Operation::Write].map(|op| control.accepted(op));
                assert_eq!(commands, [0, 0], "no device command inside the wait");
            }
            if attempts == 1 {
                return;
            }
            now.set(mark + READ_PERIOD);
            let risen = (0..4_000)
                .map(|_| turn(&mut owner, &control, &gate, Some(&mut renewal), &world))
                .find(|rising| *rising != Rising::Initializing);
            assert_eq!(risen, Some(Rising::Live), "the wait ends by the clock");
            let covered = owner.cover_pending(&mut pages, &mut acknowledged, now.get());
            assert_eq!((covered, acknowledged), (Ok(()), vec![entry]));
            let label = shard_now(&lost.store).label;
            assert_eq!(
                label.map(|label| label.state),
                Some(LabelState::Committed),
                "the label is written behind the wait"
            );
        });
    }
}

#[test]
fn an_open_outcome_names_the_attempt_that_read_it_and_retains_a_later_attempt_of_the_owner() {
    let arena = arena_with(16, 9);
    let (lost, retained) = lost_then(Reach::Instance, &arena, |lost, evidence| {
        crate::failover::takeover::tests::rewrite(&lost.store, |held| ShardRecord {
            attempts: held.attempts + 1,
            ..held
        });
        let before = commits(&lost.store);
        let retained = replace(&lost.store, &evidence, successor());
        assert_eq!(commits(&lost.store), before);
        retained
    });
    assert_eq!(retained, Ok(None));
    let now = shard_now(&lost.store);
    assert_eq!(
        (now.generation, now.attempts, now.label),
        (
            lost.held.generation,
            lost.held.attempts + 1,
            lost.held.label
        )
    );
}

fn old_owner_behind_a_successor(renewal_read: bool) {
    use super::super::{DELTA, live_with_duties, next_view};
    use crate::failover::serving::State;
    use crate::failover::takeover::tests::rewrite;
    use crate::storage::page_coverage::Fencing;
    live_with_duties(|world, owner, duties, control, _| {
        rewrite(&world.store, |held| ShardRecord {
            reach: Reach::Attached,
            ..held
        });
        let (sent_at, exit) = next_view(owner, duties, control, world);
        assert_eq!(exit, None);
        assert_eq!(
            owner.serving_window(),
            (Some(sent_at), Some(sent_at + DELTA), None),
            "premise: the old owner renewed its window on the record of Attached reach"
        );
        let held = shard_now(&world.store);
        let started = replace(&world.store, &opened(&held), successor());
        assert!(matches!(started, Ok(Some(_))), "{started:?}");
        rewrite(&world.store, |next| ShardRecord {
            attempts: 1,
            ..next
        });
        let next = shard_now(&world.store);
        assert_eq!(next.generation.get(), held.generation.get() + 1);
        let session = crate::storage::session_at(next.generation.get(), 0);
        let mut successor = client(&world.store);
        let mut fencing = Fencing::fenced(&mut successor, &next, &session, 4, 4).unwrap();
        assert_eq!(
            fencing.cover_page(&mut successor, &[entry(3, 5)]),
            Ok(Progress::Done),
            "the successor acknowledges an invalidation"
        );
        if renewal_read {
            let mut returning = world.client();
            let read = crate::host::renewal::Renewal::new(&mut returning).read(owner, world.now());
            assert_eq!(read, Ok(()), "the read returns the successor's record");
            assert!(
                world.serving() < sent_at + DELTA,
                "premise: the read is sent inside the renewed window"
            );
        } else {
            let (later, exit) = next_view(owner, duties, control, world);
            assert!(
                later < sent_at + DELTA,
                "premise: the view is sent inside the renewed window"
            );
            assert_eq!(exit, Some(Exit::Deposed));
        }
        assert_eq!(owner.authority_state(), State::Withdrawn);
        assert!(owner.has_successor());
        assert!(
            !owner.record_window_open(world.now()),
            "the old owner admits no GET from the read that shows the successor"
        );
        assert!(owner.authority_report().refusal.is_some());
    });
}

#[test]
fn an_old_owner_inside_its_renewed_window_admits_nothing_from_the_view_that_shows_a_successor_s_invalidation()
 {
    old_owner_behind_a_successor(false);
}

#[test]
fn an_old_owner_inside_its_renewed_window_admits_nothing_from_the_renewal_read_that_shows_a_successor()
 {
    old_owner_behind_a_successor(true);
}

const LATE: [u64; 5] = [3, 4, 5, 20, 21];

fn late_invalidation(
    reach: Reach,
    arena: &crate::storage::BufferArena<TestPlatform>,
    planted: bool,
) -> (
    Result<(), &'static str>,
    crate::storage::page_coverage::Fencing,
    crate::storage::page_coverage::Fencing,
    Lost,
) {
    use crate::storage::page_coverage::Fencing;
    let (lost, (mut old, mut old_client, next)) = lost_then(reach, arena, |lost, evidence| {
        let generation = lost.held.generation.get();
        let stored = lost.held.attempts - 1;
        let old_session = crate::storage::session_at(generation, stored);
        assert!(
            fenced_under(&lost.store, &old_session),
            "the refusing tenure fenced its pages under the session of the stored attempt"
        );
        let mut old_client = client(&lost.store);
        let old = Fencing::fenced(&mut old_client, &lost.held, &old_session, 4, 4).unwrap();
        (old, old_client, superseded(lost, evidence))
    });
    let generation = lost.held.generation.get();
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
        old.cover_page(&mut old_client, &[late]),
        Ok(Progress::Done),
        "the old owner's write commits ahead of the successor's fence"
    );
    let fencing = match planted {
        true => unfenced,
        false => {
            let mut local = Locals::default();
            successor_tenure(&lost, &lost.blank, &mut local, arena)
                .0
                .fencing
        }
    };
    let refused = fill_refused(&fencing, &LATE);
    (refused, fencing, old, lost)
}

#[test]
fn an_invalidation_acknowledged_at_g_refuses_its_fill_at_g_plus_one() {
    use crate::storage::page_coverage::Withdraw;
    for reach in [Reach::Instance, Reach::Attached] {
        let arena = arena_with(16, 9);
        let (refused, fencing, mut old, lost) = late_invalidation(reach, &arena, false);
        assert_eq!(refused, Ok(()), "{reach:?}");
        let behind = old.cover_page(&mut client(&lost.store), &[entry(30, 30)]);
        assert!(
            matches!(behind, Err(Withdraw::NewerFence { .. })),
            "a write behind the successor's fence is refused and never acknowledged: {behind:?}"
        );
        assert!(fencing.admits(&key_bytes(), CacheVersion(30)), "{reach:?}");
        assert!(
            !old.admits(&key_bytes(), CacheVersion(40)),
            "the old tenure admits nothing"
        );
    }
}

#[test]
fn negative_control_a_successor_that_answers_coverage_from_a_page_it_did_not_fence() {
    let arena = arena_with(16, 9);
    let (refused, ..) = late_invalidation(Reach::Instance, &arena, true);
    assert_eq!(
        refused,
        Err("a fill of a version invalidated at g is admitted at g + 1")
    );
}

fn old_device_refused(reach: Reach, relabelled: bool) -> Result<(), &'static str> {
    let arena = arena_with(16, 9);
    let (lost, _) = lost_then(reach, &arena, superseded_record);
    let mut local = Locals::default();
    let (owned, control) = successor_tenure(&lost, &lost.old, &mut local, &arena);
    let first = live_from(owned, &control, &lost.store);
    assert_eq!(
        (
            first.outcome,
            device_refused(&first),
            shard_now(&lost.store).attempts,
            shard_now(&lost.store).label
        ),
        (MetadataOutcome::OtherDevice, true, 1, None),
        "premise: the successor's first open refuses the device at E = 1 with no label"
    );
    if relabelled {
        crate::failover::takeover::tests::rewrite(&lost.store, |record| ShardRecord {
            label: lost.held.label,
            ..record
        });
    }
    let (owned, control) = successor_tenure(&lost, &lost.old, &mut local, &arena);
    let run = live_from(owned, &control, &lost.store);
    if run.outcome == MetadataOutcome::OtherDevice && device_refused(&run) {
        return Ok(());
    }
    assert_eq!(
        (run.rising, run.outcome),
        (crate::host::serve::Rising::Live, MetadataOutcome::Open),
        "the open that did not refuse served"
    );
    Err("a device with roots of g is served at g + 1")
}

#[test]
fn negative_control_a_successor_record_that_names_the_label_of_g() {
    assert_eq!(old_device_refused(Reach::Instance, false), Ok(()));
    assert_eq!(
        old_device_refused(Reach::Instance, true),
        Err("a device with roots of g is served at g + 1")
    );
}

#[test]
fn a_successor_write_that_keeps_the_label_is_refused_before_any_write_request() {
    use crate::failover::loss::tests::{Plant, with_plant};
    use crate::failover::records::CodecError;
    use crate::storage::store::StoreError;
    use crate::storage::store::sim::{Recorder, Request};
    for reach in [Reach::Instance, Reach::Attached] {
        let arena = arena_with(16, 9);
        lost_then(reach, &arena, |lost, _| {
            let before = commits(&lost.store);
            let recorder = Recorder::new(&lost.store);
            let recorded = Client::open(AsReconciler(recorder.clone()), MemLog::default());
            let mut writer = recorded.unwrap();
            let read = writer.read::<ShardRecord>(Key::Shard(shard())).unwrap();
            let Disk { volume, host, .. } = successor();
            let written = with_plant(Plant::KeepsLabel, || writer.supersede(&read, volume, host));
            assert_eq!(
                written,
                Err(StoreError::Codec(CodecError::Field)),
                "{reach:?}: the record codec refuses a label at E = 0"
            );
            let sent = recorder.take();
            assert_eq!(
                sent,
                [Request::Read(Key::Shard(shard()))],
                "{reach:?}: the client sends the read of the shard record and no write request"
            );
            assert_eq!(commits(&lost.store), before, "{reach:?}: no write commits");
            assert_eq!(shard_now(&lost.store), lost.held, "{reach:?}");
        });
    }
}

#[test]
fn the_old_device_under_the_new_name_ends_other_device_before_and_after_the_label_commits() {
    for reach in [Reach::Instance, Reach::Attached] {
        let arena = arena_with(16, 9);
        let (lost, next) = lost_then(reach, &arena, |lost, evidence| {
            let next = superseded(lost, evidence);
            let written = commits(&lost.store);
            let rerun = replace(&lost.store, &opened(&lost.held), successor());
            assert_eq!(rerun, Ok(None));
            assert_eq!(commits(&lost.store), written, "and writes no shard record");
            next
        });
        let mut local = Locals::default();
        let roots = lost.old.borrow().clone();
        let (owned, control) = successor_tenure(&lost, &lost.old, &mut local, &arena);
        let before = live_from(owned, &control, &lost.store);
        assert_eq!(before.outcome, MetadataOutcome::OtherDevice, "{reach:?}");
        assert!(device_refused(&before), "{reach:?}: {before:?}");
        assert_eq!((before.writes, before.label), (0, None), "{reach:?}");
        let (owned, control) = successor_tenure(&lost, &lost.blank, &mut local, &arena);
        let id = enrolled(&live_from(owned, &control, &lost.store));
        let (owned, control) = successor_tenure(&lost, &lost.old, &mut local, &arena);
        let after = live_from(owned, &control, &lost.store);
        assert_eq!(after.outcome, MetadataOutcome::OtherDevice, "{reach:?}");
        assert!(device_refused(&after), "{reach:?}: {after:?}");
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
        assert_eq!(
            replace(&lost.store, &opened(&lost.held), successor()),
            Ok(None),
            "a made value that repeats the superseded tenure's refusal retains the successor"
        );
        assert_eq!(shard_now(&lost.store), now);
    }
}

#[test]
fn a_write_back_ahead_of_each_label_write_ends_that_start_and_the_next_one_serves_at_the_same_generation()
 {
    for committing in [false, true] {
        let arena = arena_with(16, 9);
        let record = first_generation(single(fresh_tests::shard_record(0), Reach::Instance));
        let store = fresh_store(record);
        let device = media(MEDIA);
        let (recovery, control) = recovered(&store, (&device, true), &arena);
        let started = tenure(recovery);
        if !committing {
            crate::failover::takeover::tests::rewrite(&store, |held| held);
        }
        let (run, ()) = live_moving(started, &control, &store, committing, |_| ());
        assert!(held_short(&run), "committing {committing}: {run:?}");
        let state = shard_now(&store).label.map(|label| label.state);
        assert_eq!(state, committing.then_some(LabelState::Pending));
        let (recovery, control) = recovered(&store, (&device, true), &arena);
        enrolled(&live_from(tenure(recovery), &control, &store));
        let now = shard_now(&store);
        assert_eq!(
            (now.generation, now.active),
            (record.generation, record.active),
            "committing {committing}"
        );
    }
}
