use std::cell::Cell;
use std::rc::Rc;

use super::super::{PLANT, Plant};
use super::{
    BUFFER, STEP, Serving, Tenure, World, key, own, shard_now, start_up, tenure_over, turn,
};
use crate::failover::records::{Label, LabelState, ShardRecord};
use crate::host::renewal::Renewal;
use crate::host::serve::Rising;
use crate::host::serve::tests::{Wire, attachment, endpoint, inline};
use crate::host::time_namespace::Source;
use crate::host::{Exit, HostGate};
use crate::storage::device::sim::{Fault, Media, SimControl, media, sim_attached, substitute};
use crate::storage::gate_fixture::arena_with;
use crate::storage::store::{Outcome, Refusal};
use crate::storage::volume_fixture::{
    BootstrapPlant, MEDIA, config_for, facts, fixture_format, planted,
};
use crate::storage::warm_sim::storage;
use crate::storage::{EngineBudget, FormatId, Labeled, MetadataOutcome, Operation, Readiness};

#[derive(Debug)]
pub(super) struct Run {
    pub(super) rising: Rising,
    pub(super) outcome: MetadataOutcome,
    pub(super) format: Option<FormatId>,
    pub(super) label: Option<Label>,
    pub(super) writes: usize,
    pub(super) readiness: Readiness,
    pub(super) live_on_commit: bool,
    pub(super) from_commit: Vec<(Rising, Readiness)>,
    pub(super) commits_after: usize,
    pub(super) unanswered_after: usize,
    pub(super) write_requests: usize,
    pub(super) requests_after: usize,
    pub(super) last_read: Option<(u64, bool)>,
    pub(super) outage_end: u64,
    pub(super) moved: Option<(usize, usize)>,
}

#[derive(Clone, Copy)]
struct Stepping {
    write_latency: u64,
    outage: u64,
    moved: bool,
}

const STEPPED: Stepping = Stepping {
    write_latency: 0,
    outage: 0,
    moved: false,
};

thread_local! {
    static READS: std::cell::RefCell<Vec<(usize, Fault)>> = const { std::cell::RefCell::new(Vec::new()) };
    static STOP: Cell<Option<usize>> = const { Cell::new(None) };
}

struct Scripted;

impl Scripted {
    fn new(reads: &[(usize, Fault)], stop: Option<usize>) -> Self {
        READS.set(reads.to_vec());
        STOP.set(stop);
        Self
    }
}

impl Drop for Scripted {
    fn drop(&mut self) {
        READS.take();
        STOP.set(None);
    }
}

fn label(state: LabelState, id: FormatId) -> Option<Label> {
    Some(Label { state, id })
}

pub(super) fn bring_up_over(device: &Media, held: Option<Label>, fail: &[Option<Outcome>]) -> Run {
    bring_up_after(device, (held, u32::from(held.is_some())), fail)
}

pub(super) fn bring_up_after(
    device: &Media,
    held: (Option<Label>, u32),
    fail: &[Option<Outcome>],
) -> Run {
    bring_up_stepped(device, held, fail, STEPPED)
}

fn bring_up_stepped(
    device: &Media,
    held: (Option<Label>, u32),
    fail: &[Option<Outcome>],
    stepping: Stepping,
) -> Run {
    let (outage, moved) = (stepping.outage, stepping.moved);
    started_over(
        device,
        held,
        (fail, stepping.write_latency),
        |owner, control, gate, renewal, (world, requested)| {
            let mut run =
                inline(|| rise_moving(owner, control, gate, renewal, (world, outage, moved)));
            run.write_requests -= requested;
            run
        },
    )
}

fn started_over<R>(
    device: &Media,
    (held, attempts): (Option<Label>, u32),
    (fail, write_latency): (&[Option<Outcome>], u64),
    drive: impl FnOnce(
        &mut Serving<'_, '_, '_>,
        &SimControl,
        &HostGate,
        &mut Renewal<'_>,
        (&World, usize),
    ) -> R,
) -> R {
    let world = World::first_generation();
    crate::failover::takeover::tests::rewrite(&world.store, |record| ShardRecord {
        label: held,
        attempts,
        ..record
    });
    let arena = arena_with(16, 9);
    let (disk, control) = sim_attached(config_for(7), Rc::clone(device), facts(BUFFER));
    let mut tenure: Tenure<'_, _, _> = tenure_over(&world, &arena, disk, &control, own(), false);
    let read = crate::storage::store_tests::client(&world.store)
        .read::<ShardRecord>(key())
        .expect("the bumped record");
    tenure.authority = tenure
        .authority
        .labeled(crate::host::recover::labeled(read.value()));
    tenure.enrolled = Some(crate::host::recover::Enrollment::planted(read));
    let mut client = world.client();
    let mut renewal = Renewal::new(&mut client);
    world.timed.write_latency.set(write_latency);
    world.timed.fail.borrow_mut().extend(fail.iter().copied());
    let storage = storage(1);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let gate = HostGate::qualified();
    let requested = world.timed.writes.get();
    let started = start_up(
        &gate,
        tenure,
        attachment(&storage),
        endpoint(&wire, &receive),
        &mut budget,
        Some(&mut renewal),
    );
    let mut owner = match started {
        Ok(owner) => owner,
        Err(unbrought) => panic!("the start ended {:?}", unbrought.exit),
    };
    drive(
        &mut owner,
        &control,
        &gate,
        &mut renewal,
        (&world, requested),
    )
}

pub(super) fn rise_to_end(
    owner: &mut Serving<'_, '_, '_>,
    control: &SimControl,
    gate: &HostGate,
    renewal: &mut Renewal<'_>,
    world: &World,
) -> Run {
    rise_moving(owner, control, gate, renewal, (world, 0, false))
}

fn rise_moving(
    owner: &mut Serving<'_, '_, '_>,
    control: &SimControl,
    gate: &HostGate,
    renewal: &mut Renewal<'_>,
    (world, outage, moved): (&World, u64, bool),
) -> Run {
    let committed = || {
        let label = shard_now(&world.store).1.label;
        label.is_some_and(|label| label.state == LabelState::Committed)
    };
    let commits = || world.store.0.borrow().commit_count(&super::key());
    let mut sent_at_commit = None;
    let mut from_commit = Vec::new();
    let (mut commits_at, mut reads_at, mut requests_at) = (None, 0, 0);
    let pending = || {
        let label = shard_now(&world.store).1.label;
        label.is_some_and(|label| label.state == LabelState::Pending)
    };
    let mut moved_at = None;
    let (base, mut planted, mut wrote) = (world.timed.writes.get(), 0, None);
    for turned in 0..4_000 {
        let reads = crate::storage::owner_fixture::read_tokens(control);
        for (nth, &token) in reads.iter().enumerate().skip(planted) {
            let fault =
                READS.with_borrow(|faults| faults.iter().find(|fault| fault.0 == nth).copied());
            if let Some((_, fault)) = fault {
                control.fault(token, fault);
            }
        }
        planted = reads.len();
        let (before, counted, requested) = (committed(), commits(), world.timed.writes.get());
        let rising = turn(owner, control, gate, Some(&mut *renewal), world);
        wrote = wrote.or((world.timed.writes.get() > base).then_some(turned));
        let stopped = STOP
            .get()
            .zip(wrote)
            .is_some_and(|(behind, at)| turned >= at + behind);
        if moved && moved_at.is_none() && pending() {
            crate::failover::takeover::tests::rewrite(&world.store, |record| record);
            moved_at = Some((commits(), world.timed.writes.get()));
        }
        if !before && committed() {
            sent_at_commit = Some(renewal.sent_at());
            commits_at = Some(counted);
            requests_at = requested;
            reads_at = world.timed.reads.borrow().len();
            let now = world.timed.clock.get();
            world.timed.outage.set((now, now + outage));
        }
        if sent_at_commit.is_some() {
            from_commit.push((rising.clone(), owner.readiness()));
        }
        let live_on_commit =
            rising == Rising::Live && sent_at_commit.is_some_and(|sent| renewal.sent_at() <= sent);
        if rising != Rising::Initializing || stopped {
            return Run {
                rising,
                outcome: owner.volume_metadata_outcome(),
                format: owner.volume_format_id(),
                label: shard_now(&world.store).1.label,
                writes: control.accepted(Operation::Write),
                readiness: owner.readiness(),
                live_on_commit,
                commits_after: commits_at.map_or(0, |at| commits() - at),
                unanswered_after: (world.timed.reads.borrow()[reads_at..].iter())
                    .filter(|(_, answered)| !answered)
                    .count(),
                requests_after: commits_at.map_or(0, |_| world.timed.writes.get() - requests_at),
                last_read: world.timed.reads.borrow().last().copied(),
                outage_end: world.timed.outage.get().1,
                from_commit,
                write_requests: world.timed.writes.get(),
                moved: moved_at.map(|(at, sent)| (commits() - at, world.timed.writes.get() - sent)),
            };
        }
    }
    panic!("the bring-up never ended");
}

pub(super) fn other_device() -> Media {
    let other = media(MEDIA);
    let run = bring_up_over(&other, None, &[]);
    assert_eq!(
        run.rising,
        Rising::Live,
        "premise: the other device formats"
    );
    other
}

fn held(run: &Run) -> bool {
    matches!(run.rising, Rising::Short(Exit::Held { .. }))
}

fn unchanged(device: &Media, run: impl FnOnce() -> Run) -> Run {
    let before = device.borrow().clone();
    let run = run();
    assert_eq!(run.writes, 0, "a refusal writes nothing to the device");
    assert!(
        *device.borrow() == before,
        "a refusal leaves the device as it was"
    );
    run
}

pub(super) fn enrolled(run: &Run) -> FormatId {
    let id = run.label.map(|label| label.id);
    assert_eq!(run.format, id, "the roots carry the label's ID: {run:?}");
    assert_eq!(run.rising, Rising::Live, "{run:?}");
    assert_eq!(
        run.label.map(|label| label.state),
        Some(LabelState::Committed),
        "the label commits before Live"
    );
    id.expect("an enrolled label")
}

fn other_device_refused(held: Option<Label>) {
    let other = other_device();
    let run = unchanged(&other, || bring_up_over(&other, held, &[]));
    assert_eq!(run.outcome, MetadataOutcome::OtherDevice, "{held:?}");
    assert!(device_refused(&run), "{held:?}: {run:?}");
    assert_eq!(run.label, held, "a refusal writes no label");
}

pub(super) fn held_short(run: &Run) -> bool {
    held(run) && run.readiness != Readiness::Live
}

pub(super) fn device_refused(run: &Run) -> bool {
    let Rising::Short(Exit::Refused(crate::host::Refusal::Device { outcome, .. })) = &run.rising
    else {
        return false;
    };
    *outcome == run.outcome && run.readiness != Readiness::Live
}

#[test]
fn a_blank_device_under_no_label_enrolls_pending_ahead_of_its_format_and_commits_before_live() {
    for fill in crate::storage::device::sim::Fill::ALL {
        let _fill = fill.hold();
        let device = media(MEDIA);
        let run = bring_up_over(&device, None, &[]);
        enrolled(&run);
    }
}

fn the_format_takes_the_pending_label_s_id() {
    let device = media(MEDIA);
    let run = bring_up_over(&device, None, &[]);
    assert_eq!(
        run.format,
        run.label.map(|label| label.id),
        "the format takes the pending label's ID"
    );
}

#[test]
fn a_format_writes_the_id_its_pending_label_recorded() {
    the_format_takes_the_pending_label_s_id();
}

#[test]
#[should_panic(expected = "the format takes the pending label's ID")]
fn negative_control_a_format_that_draws_its_own_id() {
    let _plant = Planted::new(Plant::FormatDrawsItsOwnId);
    planted(
        BootstrapPlant::LabelUnread,
        the_format_takes_the_pending_label_s_id,
    );
}

#[test]
fn roots_of_another_id_than_the_pending_label_hold_the_bring_up_with_the_label_pending() {
    let _plant = Planted::new(Plant::FormatDrawsItsOwnId);
    let run = planted(BootstrapPlant::LabelUnread, || {
        bring_up_over(&media(MEDIA), None, &[])
    });
    assert!(held_short(&run), "{run:?}");
    let pending = run.label.expect("the pending label");
    assert_eq!(pending.state, LabelState::Pending, "no commit is written");
    assert_ne!(
        run.format.expect("premise: the roots carry a format ID"),
        pending.id,
        "premise: the roots carry another ID"
    );
}

fn a_refused_commit_holds_short_of_live() {
    let device = media(MEDIA);
    let run = bring_up_over(
        &device,
        None,
        &[None, Some(Outcome::NotCommitted(Refusal::Condition))],
    );
    assert!(
        held_short(&run),
        "a refused commit holds the bring-up short of Live: {run:?}"
    );
    assert_eq!(
        (run.writes, run.readiness),
        (2, Readiness::Loaded),
        "the two RESET roots, and the held owner loaded short of replay"
    );
    assert_eq!(
        run.label.map(|label| label.state),
        Some(LabelState::Pending)
    );
}

#[test]
fn a_refused_or_unanswered_commit_holds_the_bring_up_short_of_live() {
    a_refused_commit_holds_short_of_live();
    let device = media(MEDIA);
    let run = bring_up_over(&device, None, &[None, Some(Outcome::Unknown)]);
    assert!(held_short(&run), "{run:?}");
}

#[test]
#[should_panic(expected = "a refused commit holds the bring-up short of Live")]
fn negative_control_a_commit_behind_live() {
    let _plant = Planted::new(Plant::CommitBehindLive);
    planted(
        BootstrapPlant::LabelUnread,
        a_refused_commit_holds_short_of_live,
    );
}

#[test]
fn a_refused_or_unanswered_pending_write_holds_with_no_device_write() {
    for answer in [Outcome::NotCommitted(Refusal::Condition), Outcome::Unknown] {
        let device = media(MEDIA);
        let run = unchanged(&device, || bring_up_over(&device, None, &[Some(answer)]));
        assert!(held_short(&run), "{answer:?}: {run:?}");
        assert_eq!(run.label, None, "{answer:?}");
        assert_eq!(run.outcome, MetadataOutcome::Unformatted, "{answer:?}");
        let rerun = bring_up_after(&device, (None, 1), &[]);
        enrolled(&rerun);
    }
}

const OTHER: FormatId = FormatId([0x5a; 16]);

fn polled(owner: &mut Serving<'_, '_, '_>, control: &SimControl) {
    for turn in 1..=8 {
        control.tick(64);
        owner.poll(BEHIND_US + turn * 100);
    }
}

const BEHIND_US: u64 = 1_000_000;

fn stored(
    store: &crate::storage::store::sim::Shared,
    edit: impl FnOnce(ShardRecord) -> ShardRecord,
) -> crate::storage::store::Read<ShardRecord> {
    crate::failover::takeover::tests::rewrite(store, edit);
    crate::storage::store_tests::client(store)
        .read::<ShardRecord>(key())
        .expect("the shard record")
}

fn held_owner<S: crate::storage::store::Store, R>(
    store: &crate::storage::store::sim::Shared,
    device: &Media,
    through: S,
    then: impl FnOnce(&mut Serving<'_, '_, '_>, &Renewal<'_>, &SimControl) -> R,
) -> R {
    use crate::host::recover_reach_tests::{recovered, tenure};
    use crate::host::serve::tests::turns;
    let arena = arena_with(16, 9);
    let (recovery, control) = recovered(store, (device, true), &arena);
    let tenure = tenure(recovery);
    let log = crate::storage::store::sim::MemLog::default();
    let mut client = crate::storage::store::Client::open(through, log).expect("a client");
    let mut renewal = Renewal::new(&mut client);
    let storage = storage(1);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let gate = HostGate::qualified();
    let brought = inline(|| {
        crate::host::serve::bring_up(
            (&gate, &Source::INITIAL),
            tenure,
            attachment(&storage),
            endpoint(&wire, &receive),
            &mut budget,
            Some(&mut renewal),
            turns(&control),
            crate::host::serve::tests::unread(&crate::host::link::Link::default()),
        )
    });
    let mut unbrought = match brought {
        Ok(owner) => panic!(
            "premise: the bring-up holds, and it read {:?}",
            owner.readiness()
        ),
        Err(unbrought) => unbrought,
    };
    assert!(
        matches!(unbrought.exit, Exit::Held { .. }),
        "premise: the bring-up holds, and it ended {:?}",
        unbrought.exit
    );
    let crate::host::serve::Custody::Owner(owner) = &mut unbrought.custody else {
        panic!("premise: a held bring-up hands its owner back");
    };
    then(owner, &renewal, &control)
}

fn refusing(
    store: &crate::storage::store::sim::Shared,
    writes: &[Option<Outcome>],
) -> super::Timed {
    let timed = World::over(store.clone()).timed;
    timed.fail.borrow_mut().extend(writes.iter().copied());
    timed
}

#[test]
fn the_owner_of_a_held_bring_up_formats_only_under_a_read_of_its_tenure_s_pending_label() {
    let store = single_store();
    let device = media(MEDIA);
    let through = refusing(&store, &[Some(Outcome::NotCommitted(Refusal::Condition))]);
    held_owner(&store, &device, through, |owner, renewal, control| {
        assert_eq!(
            (
                owner.volume_metadata_outcome(),
                control.accepted(Operation::Write)
            ),
            (MetadataOutcome::Unformatted, 0),
            "premise: the bring-up holds on an unformatted volume"
        );
        let unlabeled = renewal.enrolled().expect("the handle's enrolled read");
        let elsewhere = stored(&store, |record| ShardRecord {
            label: label(LabelState::Pending, OTHER),
            attempts: record.attempts + 1,
            ..record
        });
        let committed = stored(&store, |record| ShardRecord {
            label: label(LabelState::Committed, OTHER),
            attempts: record.attempts - 1,
            ..record
        });
        let pending = stored(&store, |record| ShardRecord {
            label: label(LabelState::Pending, OTHER),
            ..record
        });
        let tenure = owner.tenure();
        assert!(
            unlabeled.names_tenure(tenure) && unlabeled.value().label.is_none(),
            "premise: the handle's read names the tenure with no label"
        );
        assert!(
            !elsewhere.names_tenure(tenure)
                && committed.names_tenure(tenure)
                && pending.names_tenure(tenure),
            "premise: one stored read names another tenure, and two name the owner's"
        );
        let before = device.borrow().clone();
        let unformatted = Err(MetadataOutcome::Unformatted);
        assert_eq!(owner.format(), unformatted, "with no read");
        assert_eq!(
            owner.format_from(fixture_format),
            unformatted,
            "under an ID that a closure fills"
        );
        assert_eq!(
            owner.format_under(unlabeled),
            unformatted,
            "under the handle's read, which states no label"
        );
        assert_eq!(
            owner.format_under(&elsewhere),
            unformatted,
            "under another tenure's pending label"
        );
        assert_eq!(
            owner.format_under(&committed),
            unformatted,
            "under the tenure's committed label"
        );
        polled(owner, control);
        assert_eq!(
            (
                owner.volume_metadata_outcome(),
                control.accepted(Operation::Write)
            ),
            (MetadataOutcome::Unformatted, 0),
            "a refused format stages no RESET"
        );
        assert!(
            *device.borrow() == before,
            "both root slots keep their bytes"
        );
        assert_eq!(owner.format_under(&pending), Ok(()));
        polled(owner, control);
        assert_eq!(
            (owner.volume_format_id(), control.accepted(Operation::Write)),
            (Some(OTHER), 2),
            "the format under the tenure's pending label writes both roots under the read's ID"
        );
    });
    assert_eq!(
        enrolled(&rerun(&store, &cut_with(&device, None))),
        OTHER,
        "the next start admits the roots under the label its store holds and commits that label"
    );
}

#[test]
fn the_owner_of_a_held_bring_up_begins_replay_only_under_a_read_of_its_tenure_s_committed_label() {
    let store = single_store();
    let device = media(MEDIA);
    let refused = Some(Outcome::NotCommitted(Refusal::Condition));
    let through = refusing(&store, &[None, refused]);
    held_owner(&store, &device, through, |owner, renewal, _| {
        let id = owner
            .volume_format_id()
            .expect("premise: the roots carry a format ID");
        let pending = renewal.enrolled().expect("the handle's enrolled read");
        assert_eq!(
            (
                owner.readiness(),
                pending.value().label,
                shard_now(&store).1.label
            ),
            (
                Readiness::Loaded,
                label(LabelState::Pending, id),
                label(LabelState::Pending, id)
            ),
            "premise: the bring-up holds at Loaded, and the handle's read states the store's pending label of the roots' ID"
        );
        let unlabeled = stored(&store, |record| ShardRecord {
            label: None,
            ..record
        });
        let elsewhere = stored(&store, |record| ShardRecord {
            label: label(LabelState::Committed, id),
            attempts: record.attempts + 1,
            ..record
        });
        let foreign = stored(&store, |record| ShardRecord {
            label: label(LabelState::Committed, OTHER),
            attempts: record.attempts - 1,
            ..record
        });
        let committed = stored(&store, |record| ShardRecord {
            label: label(LabelState::Committed, id),
            ..record
        });
        let tenure = owner.tenure();
        assert!(
            pending.names_tenure(tenure)
                && unlabeled.names_tenure(tenure)
                && !elsewhere.names_tenure(tenure)
                && foreign.names_tenure(tenure)
                && committed.names_tenure(tenure),
            "premise: one stored read names another tenure, and every other read names the owner's"
        );
        let feed = owner.storage().feed_contract();
        let not_ready = Err(crate::storage::ReadinessError::NotReady);
        assert_eq!(owner.begin_replay(feed, 0), not_ready, "with no read");
        assert_eq!(
            owner.begin_replay_under(pending, feed, 0),
            not_ready,
            "under the handle's read, which states the label pending"
        );
        assert_eq!(
            owner.begin_replay_under(&unlabeled, feed, 0),
            not_ready,
            "under a read that states no label"
        );
        assert_eq!(
            owner.begin_replay_under(&elsewhere, feed, 0),
            not_ready,
            "under another tenure's committed label of the volume's format ID"
        );
        assert_eq!(
            owner.begin_replay_under(&foreign, feed, 0),
            not_ready,
            "under the tenure's committed label of another format ID"
        );
        assert_eq!(owner.complete_replay(), not_ready);
        assert_eq!(owner.readiness(), Readiness::Loaded);
        assert_eq!(
            owner.begin_replay_under(&committed, feed, 0),
            Ok(Readiness::Live),
            "the replay under the tenure's committed label of the volume's format ID"
        );
    });
}

#[test]
fn an_unanswered_label_write_leaves_the_handle_no_enrolled_read() {
    use crate::storage::store::sim::Arm;
    let unanswered =
        |store: &crate::storage::store::sim::Shared, device: &Media, arm| AtShardWrites {
            inner: store.clone(),
            media: Rc::clone(device),
            seen: Rc::default(),
            arm: Some(arm),
        };
    for commit in [true, false] {
        let store = single_store();
        let arm = Some((1, Arm::Timeout { commit: true }));
        let first = enroll_through(&store, &media(MEDIA), arm);
        let earlier = first.label.expect("premise: the first start's label");
        assert_eq!(
            (earlier.state, first.writes),
            (LabelState::Pending, 0),
            "premise: the first start leaves a pending label and a blank volume"
        );
        let device = media(MEDIA);
        let through = unanswered(&store, &device, (1, Arm::Timeout { commit }));
        held_owner(&store, &device, through, |owner, renewal, control| {
            let held = shard_now(&store).1.label.expect("the stored label");
            assert_eq!(
                (held.state, held.id != earlier.id),
                (LabelState::Pending, commit),
                "premise: the store holds the restart's pending ID where its unanswered write committed"
            );
            assert_eq!(
                (
                    owner.volume_metadata_outcome(),
                    control.accepted(Operation::Write)
                ),
                (MetadataOutcome::Unformatted, 0),
                "premise: the restart holds on an unformatted volume"
            );
            assert_eq!(
                renewal.enrolled(),
                None,
                "{commit}: behind an unanswered pending write the handle states no label"
            );
        });
    }
    for commit in [true, false] {
        let store = single_store();
        let device = media(MEDIA);
        let through = unanswered(&store, &device, (2, Arm::Timeout { commit }));
        held_owner(&store, &device, through, |owner, renewal, _| {
            assert_eq!(
                owner.readiness(),
                Readiness::Loaded,
                "premise: the bring-up holds behind its format"
            );
            assert_eq!(
                renewal.enrolled(),
                None,
                "{commit}: behind an unanswered commit the handle states no label"
            );
        });
    }
}

#[test]
fn a_commit_that_outlasts_the_record_window_reaches_live_only_behind_a_later_naming_read() {
    let stepping = Stepping {
        write_latency: 2 * super::DELTA,
        ..STEPPED
    };
    let run = bring_up_stepped(&media(MEDIA), (None, 0), &[], stepping);
    enrolled(&run);
    assert!(
        !run.live_on_commit,
        "the turn whose commit outlasted the window stays short of Live: {run:?}"
    );
    let outaged = Stepping {
        outage: 4 * super::DELTA,
        ..stepping
    };
    let run = bring_up_stepped(&media(MEDIA), (None, 0), &[], outaged);
    enrolled(&run);
    let (last, held) = run.from_commit.split_last().expect("the commit turn");
    assert_eq!(*last, (Rising::Live, run.readiness), "{run:?}");
    assert!(
        held.len() >= 2
            && held
                .iter()
                .all(|turned| *turned == (Rising::Initializing, Readiness::Loaded)),
        "the commit turn and each turn of the outage behind it end short of Live at Loaded: {run:?}"
    );
    assert!(
        run.unanswered_after > 0,
        "premise: a read behind the commit went unanswered: {run:?}"
    );
    assert!(
        !run.live_on_commit,
        "Live follows a naming read sent after the commit: {run:?}"
    );
    assert_eq!(
        run.commits_after, 1,
        "the commit is the one store write from the commit turn on: {run:?}"
    );
    assert_eq!(
        run.requests_after, 1,
        "the store takes one write request from the commit turn on: {run:?}"
    );
    let (sent, answered) = run.last_read.expect("a read behind the commit");
    assert!(
        answered && sent >= run.outage_end,
        "Live follows an answered read sent at or after the outage's end: {run:?}"
    );
}

enum Handed {
    Nothing,
    Named,
    Edited(Box<ShardRecord>),
}

struct HandedOver {
    exit: Option<Exit>,
    writes: usize,
    unchanged: bool,
    requests: usize,
    label: Option<Label>,
    enrolled: bool,
}

fn handed_over(device: &Media, held: Option<Label>, handed: Handed) -> HandedOver {
    use crate::host::serve::tests::turns;
    let world = World::first_generation();
    if held.is_some() {
        crate::failover::takeover::tests::rewrite(&world.store, |record| ShardRecord {
            label: held,
            attempts: 1,
            ..record
        });
    }
    let arena = arena_with(16, 9);
    let (disk, control) = sim_attached(config_for(7), Rc::clone(device), facts(BUFFER));
    let mut tenure: Tenure<'_, _, _> = tenure_over(&world, &arena, disk, &control, own(), false);
    let (_, named) = shard_now(&world.store);
    tenure.authority = tenure
        .authority
        .labeled(crate::host::recover::labeled(&named));
    tenure.enrolled = match handed {
        Handed::Nothing => None,
        Handed::Named => Some(crate::host::recover::Enrollment::planted(
            crate::storage::store_tests::client(&world.store)
                .read::<ShardRecord>(key())
                .expect("the bumped record"),
        )),
        Handed::Edited(edit) => {
            let edited = ShardRecord {
                attempts: named.attempts,
                generation: named.generation,
                owner: named.owner,
                label: named.label,
                ..*edit
            };
            let planted = crate::storage::store_tests::planted(&edited);
            let key = crate::storage::store::Key::Shard(edited.shard);
            Some(crate::host::recover::Enrollment::planted(
                crate::storage::store_tests::client(&planted)
                    .read::<ShardRecord>(key)
                    .expect("the edited read"),
            ))
        }
    };
    let requests = world.timed.writes.get();
    let mut client = world.client();
    let mut renewal = Renewal::new(&mut client);
    let storage = storage(1);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let gate = HostGate::qualified();
    let before = device.borrow().clone();
    let ended = inline(|| {
        crate::host::serve::bring_up(
            (&gate, &Source::INITIAL),
            tenure,
            attachment(&storage),
            endpoint(&wire, &receive),
            &mut budget,
            Some(&mut renewal),
            turns(&control),
            crate::host::serve::tests::unread(&crate::host::link::Link::default()),
        )
    });
    let exit = ended
        .map(drop)
        .err()
        .map(|unbrought| unbrought.exit.clone());
    HandedOver {
        exit,
        writes: control.accepted(Operation::Write),
        unchanged: *device.borrow() == before,
        requests: world.timed.writes.get() - requests,
        label: shard_now(&world.store).1.label,
        enrolled: renewal.enrolled().is_some(),
    }
}

fn held_unwritten(case: &str, run: &HandedOver, held: Option<Label>) {
    assert!(
        matches!(run.exit, Some(Exit::Held { .. })),
        "{case}: {:?}",
        run.exit
    );
    assert_eq!(run.writes, 0, "{case}: no device write");
    assert!(run.unchanged, "{case}: the device is unchanged");
    assert_eq!(
        run.requests, 0,
        "{case}: the store receives no write request"
    );
    assert_eq!(run.label, held, "{case}");
    assert!(!run.enrolled, "{case}: the read is not enrolled");
}

#[test]
fn a_bring_up_enrolls_no_read_of_another_tenure_and_holds_before_any_device_write() {
    use crate::failover::records::VolumeId;
    let other = VolumeId::new("vol-0fedcba9876543210").unwrap();
    let record = shard_now(&World::first_generation().store).1;
    let edits = [
        (
            "another active volume",
            ShardRecord {
                active: other,
                ..record
            },
        ),
        (
            "another shard",
            ShardRecord {
                shard: crate::net::ownership::Shard::new(8).unwrap(),
                ..record
            },
        ),
    ];
    for (case, edit) in edits {
        let run = handed_over(&media(MEDIA), None, Handed::Edited(Box::new(edit)));
        held_unwritten(case, &run, None);
    }
    let (own_roots, id) = formatted();
    for held in [
        label(LabelState::Pending, id),
        label(LabelState::Committed, id),
    ] {
        for (case, edit) in edits {
            let device = cut_with(&own_roots, None);
            let run = handed_over(&device, held, Handed::Edited(Box::new(edit)));
            held_unwritten(&format!("{held:?}: {case}"), &run, held);
        }
    }
    let pending = label(LabelState::Pending, id);
    let device = cut_with(&own_roots, None);
    let run = handed_over(&device, pending, Handed::Nothing);
    held_unwritten("a pending label with no read", &run, pending);
    let device = cut_with(&own_roots, None);
    let run = handed_over(&device, pending, Handed::Named);
    assert_eq!(
        run.exit, None,
        "control: the tenure's own read resets over and commits"
    );
    assert_eq!(run.label, label(LabelState::Committed, id));
    let committed = label(LabelState::Committed, id);
    let device = cut_with(&own_roots, None);
    let run = handed_over(&device, committed, Handed::Nothing);
    held_unwritten("a committed label with no read", &run, committed);
    let device = cut_with(&own_roots, None);
    let run = handed_over(&device, committed, Handed::Named);
    assert_eq!(
        run.exit, None,
        "control: the tenure's own read opens a committed label"
    );
    assert_eq!(
        (run.requests, run.label),
        (0, committed),
        "a committed label sends no label write"
    );
}

#[derive(Debug, PartialEq, Eq)]
struct Unstarted {
    exit: Exit,
    driver: bool,
    issued: bool,
    commands: usize,
    unchanged: bool,
    requests: usize,
    label: Option<Label>,
    enrolled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Handle {
    Absent,
    Fresh,
    Planted,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Read {
    Absent,
    Named,
    Misbound,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Behind {
    Attach,
    IssuedFacade,
    RefusedShape,
}

fn unstarted(
    state: Option<LabelState>,
    (handle, read): (Handle, Read),
    behind: Behind,
) -> (Unstarted, Option<Label>, crate::failover::retire::Target) {
    let (own_roots, id) = formatted();
    let held = state.and_then(|state| label(state, id));
    let device = match state {
        Some(_) => cut_with(&own_roots, None),
        None => media(MEDIA),
    };
    let world = World::first_generation();
    crate::failover::takeover::tests::rewrite(&world.store, |record| ShardRecord {
        label: held,
        attempts: 1,
        ..record
    });
    let arena = arena_with(16, 9);
    let (disk, control) = sim_attached(config_for(7), Rc::clone(&device), facts(BUFFER));
    let mut tenure: Tenure<'_, _, _> = tenure_over(&world, &arena, disk, &control, own(), false);
    let (_, named) = shard_now(&world.store);
    tenure.authority = tenure
        .authority
        .labeled(crate::host::recover::labeled(&named));
    let target = crate::failover::retire::Target {
        generation: named.generation,
        owner: named.owner,
        attempts: named.attempts,
    };
    let named_read = || {
        crate::host::recover::Enrollment::planted(
            crate::storage::store_tests::client(&world.store)
                .read::<ShardRecord>(key())
                .expect("the tenure's record"),
        )
    };
    tenure.enrolled = match read {
        Read::Absent => None,
        Read::Named => Some(named_read()),
        Read::Misbound => {
            let other = ShardRecord {
                active: crate::failover::records::VolumeId::new("vol-0fedcba9876543210").unwrap(),
                ..named
            };
            let planted = crate::storage::store_tests::planted(&other);
            Some(crate::host::recover::Enrollment::planted(
                crate::storage::store_tests::client(&planted)
                    .read::<ShardRecord>(crate::storage::store::Key::Shard(other.shard))
                    .expect("the misbound read"),
            ))
        }
    };
    let requests = world.timed.writes.get();
    let mut client = world.client();
    let mut renewal = Renewal::new(&mut client);
    if handle == Handle::Planted {
        renewal.enroll(Some(named_read()));
    }
    let storage = storage(1);
    let _facade = (behind == Behind::IssuedFacade).then(|| storage.issue_cache());
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let gate = match behind {
        Behind::RefusedShape => HostGate::serving(),
        Behind::Attach | Behind::IssuedFacade => HostGate::qualified(),
    };
    let attachment = match behind {
        Behind::RefusedShape => crate::host::serve::Attachment {
            depth: 1,
            ..attachment(&storage)
        },
        Behind::Attach | Behind::IssuedFacade => attachment(&storage),
    };
    let before = device.borrow().clone();
    let started = start_up(
        &gate,
        tenure,
        attachment,
        endpoint(&wire, &receive),
        &mut budget,
        (handle != Handle::Absent).then_some(&mut renewal),
    );
    let unbrought = started.map(drop).expect_err("the start ends the tenure");
    let left = Unstarted {
        exit: unbrought.exit.clone(),
        driver: matches!(
            unbrought.custody,
            crate::host::serve::Custody::Driver { .. }
        ),
        issued: storage.is_issued(),
        commands: control.accepted(Operation::Read) + control.accepted(Operation::Write),
        unchanged: *device.borrow() == before,
        requests: world.timed.writes.get() - requests,
        label: shard_now(&world.store).1.label,
        enrolled: renewal.enrolled().is_some(),
    };
    (left, held, target)
}

fn held_ahead_of(state: Option<LabelState>, handed: (Handle, Read), behind: Behind) {
    let (left, label, recovery) = unstarted(state, handed, behind);
    assert_eq!(
        left,
        Unstarted {
            exit: Exit::Held { recovery },
            driver: true,
            issued: behind == Behind::IssuedFacade,
            commands: 0,
            unchanged: true,
            requests: 0,
            label,
            enrolled: false,
        },
        "{state:?}, {handed:?}, {behind:?}: the start holds at the tenure's target with the driver in its custody, the facade as it stood, no device command, no store write and no read on its handle"
    );
}

fn held_ahead_of_the_attach(state: Option<LabelState>, handed: (Handle, Read)) {
    held_ahead_of(state, handed, Behind::Attach);
}

#[test]
fn a_stepped_bring_up_with_no_enrolled_read_holds_before_any_device_write() {
    for state in [None, Some(LabelState::Pending), Some(LabelState::Committed)] {
        held_ahead_of_the_attach(state, (Handle::Fresh, Read::Absent));
        held_ahead_of_the_attach(state, (Handle::Fresh, Read::Misbound));
        held_ahead_of_the_attach(state, (Handle::Planted, Read::Absent));
    }
}

#[test]
fn a_labeled_start_handed_no_store_handle_holds_before_any_device_write() {
    for state in [Some(LabelState::Pending), Some(LabelState::Committed), None] {
        for read in [Read::Named, Read::Absent] {
            held_ahead_of_the_attach(state, (Handle::Absent, read));
        }
    }
}

#[test]
fn an_unenrolled_labeled_start_holds_ahead_of_an_issued_facade_and_of_a_refused_shape() {
    let state = Some(LabelState::Committed);
    for (behind, fault) in [
        (
            Behind::IssuedFacade,
            "storage: the facade is already issued",
        ),
        (Behind::RefusedShape, "attach shape: "),
    ] {
        let (enrolled, ..) = unstarted(state, (Handle::Fresh, Read::Named), behind);
        assert!(
            matches!(&enrolled.exit, Exit::Fault(text) if text.starts_with(fault)),
            "{behind:?}: control: an enrolled start is refused there: {:?}",
            enrolled.exit
        );
        held_ahead_of(state, (Handle::Fresh, Read::Absent), behind);
        held_ahead_of(state, (Handle::Absent, Read::Named), behind);
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Acts {
    clock_reads: u32,
    store_reads: usize,
    store_writes: usize,
    device_reads: usize,
    driver_calls: usize,
}

fn one_turn(
    owner: &mut Serving<'_, '_, '_>,
    control: &SimControl,
    gate: &HostGate,
    records: Option<&mut Renewal<'_>>,
    world: &World,
) -> (Rising, Acts) {
    world.clock.set(world.now() + super::STEP);
    control.tick(64);
    let counts = || {
        (
            world.timed.reads.borrow().len(),
            world.timed.writes.get(),
            control.accepted(Operation::Read),
            control.driver_calls(),
        )
    };
    let before = counts();
    let clock_reads = std::cell::Cell::new(0);
    let rising = inline(|| {
        crate::host::serve::turn_up(gate, owner, records, || {
            clock_reads.set(clock_reads.get() + 1);
            world.now()
        })
    });
    let after = counts();
    let acts = Acts {
        clock_reads: clock_reads.get(),
        store_reads: after.0 - before.0,
        store_writes: after.1 - before.1,
        device_reads: after.2 - before.2,
        driver_calls: after.3 - before.3,
    };
    (rising, acts)
}

#[test]
fn a_turn_handed_a_fresh_handle_under_a_label_holds_before_any_device_write() {
    let (own_roots, id) = formatted();
    for state in [Some(LabelState::Pending), Some(LabelState::Committed), None] {
        let held = state.and_then(|state| label(state, id));
        let device = match state {
            Some(_) => cut_with(&own_roots, None),
            None => media(MEDIA),
        };
        let world = World::first_generation();
        crate::failover::takeover::tests::rewrite(&world.store, |record| ShardRecord {
            label: held,
            attempts: 1,
            ..record
        });
        let arena = arena_with(16, 9);
        let (disk, control) = sim_attached(config_for(7), Rc::clone(&device), facts(BUFFER));
        let mut tenure: Tenure<'_, _, _> =
            tenure_over(&world, &arena, disk, &control, own(), false);
        let read = crate::storage::store_tests::client(&world.store)
            .read::<ShardRecord>(key())
            .expect("the bumped record");
        tenure.authority = tenure
            .authority
            .labeled(crate::host::recover::labeled(read.value()));
        tenure.enrolled = Some(crate::host::recover::Enrollment::planted(read));
        let mut client = world.client();
        let mut renewal = Renewal::new(&mut client);
        let storage = storage(1);
        let wire = Wire::new();
        let receive = wire.pool();
        let mut budget = EngineBudget::new(1 << 26);
        let gate = HostGate::qualified();
        let started = start_up(
            &gate,
            tenure,
            attachment(&storage),
            endpoint(&wire, &receive),
            &mut budget,
            Some(&mut renewal),
        );
        let mut owner =
            started.unwrap_or_else(|unbrought| panic!("the start ended {:?}", unbrought.exit));
        if state.is_none() {
            let unformatted = (0..4_000).any(|_| {
                let (rising, _) = one_turn(&mut owner, &control, &gate, Some(&mut renewal), &world);
                assert_eq!(rising, Rising::Initializing, "premise: the probes run");
                owner.volume_metadata_outcome() == MetadataOutcome::Unformatted
            });
            assert!(
                unformatted && control.accepted(Operation::Write) == 0,
                "premise: under no label the blank device waits unformatted, so the next turn can format"
            );
        }
        let before = device.borrow().clone();
        let requests = world.timed.writes.get();
        let mut other = world.client();
        let mut fresh = Renewal::new(&mut other);
        let (handless, acts) = one_turn(&mut owner, &control, &gate, None, &world);
        assert_eq!(
            handless,
            Rising::Short(Exit::Fault(
                "renewal: a record-basis tenure with no store handle".to_owned()
            )),
            "{state:?}: a turn handed no handle keeps its fault"
        );
        assert_eq!(
            acts,
            Acts::default(),
            "{state:?}: the fault stands ahead of the turn's clock read, store read and poll"
        );
        let unwritten = |case: &str, (rising, acts): (Rising, Acts)| {
            assert!(
                matches!(rising, Rising::Short(Exit::Held { .. })),
                "{state:?}, {case}: the first turn holds: {rising:?}"
            );
            assert_eq!(
                acts,
                Acts::default(),
                "{state:?}, {case}: the hold stands ahead of the turn's clock read, store read and poll"
            );
            assert_eq!(
                control.accepted(Operation::Write),
                0,
                "{state:?}, {case}: no device write"
            );
            assert!(
                *device.borrow() == before,
                "{state:?}, {case}: the device is unchanged"
            );
            assert_eq!(
                world.timed.writes.get(),
                requests,
                "{state:?}, {case}: the store receives no write request"
            );
        };
        unwritten(
            "a fresh handle",
            one_turn(&mut owner, &control, &gate, Some(&mut fresh), &world),
        );
        let named = shard_now(&world.store).1;
        let later = ShardRecord {
            attempts: named.attempts + 1,
            ..named
        };
        let planted = crate::storage::store_tests::planted(&later);
        let mut third = world.client();
        let mut elsewhere = Renewal::new(&mut third);
        elsewhere.enroll(Some(crate::host::recover::Enrollment::planted(
            crate::storage::store_tests::client(&planted)
                .read::<ShardRecord>(crate::storage::store::Key::Shard(later.shard))
                .expect("the later tenure's read"),
        )));
        unwritten(
            "a handle whose enrolled read names a later tenure",
            one_turn(&mut owner, &control, &gate, Some(&mut elsewhere), &world),
        );
        let moved = ShardRecord {
            active: crate::failover::records::VolumeId::new("vol-0fedcba9876543210").unwrap(),
            ..named
        };
        let planted = crate::storage::store_tests::planted(&moved);
        let mut fourth = world.client();
        let mut misbound = Renewal::new(&mut fourth);
        misbound.enroll(Some(crate::host::recover::Enrollment::planted(
            crate::storage::store_tests::client(&planted)
                .read::<ShardRecord>(crate::storage::store::Key::Shard(moved.shard))
                .expect("the read of the tenure on another active volume"),
        )));
        unwritten(
            "a handle whose enrolled read names the tenure on another active volume",
            one_turn(&mut owner, &control, &gate, Some(&mut misbound), &world),
        );
        let run = inline(|| rise_to_end(&mut owner, &control, &gate, &mut renewal, &world));
        assert_eq!(
            (run.rising, run.label.map(|label| label.state)),
            (Rising::Live, Some(LabelState::Committed)),
            "{state:?}: control, the start's own handle reaches Live under a committed label"
        );
    }
}

#[test]
fn commit_label_holds_a_pending_label_on_a_handle_with_no_enrolled_read() {
    let (own_roots, id) = formatted();
    let pending = label(LabelState::Pending, id);
    let device = cut_with(&own_roots, None);
    let world = World::first_generation();
    crate::failover::takeover::tests::rewrite(&world.store, |record| ShardRecord {
        label: pending,
        attempts: 1,
        ..record
    });
    let arena = arena_with(16, 9);
    let (disk, control) = sim_attached(config_for(7), Rc::clone(&device), facts(BUFFER));
    let mut tenure: Tenure<'_, _, _> = tenure_over(&world, &arena, disk, &control, own(), false);
    let read = crate::storage::store_tests::client(&world.store)
        .read::<ShardRecord>(key())
        .expect("the bumped record");
    tenure.authority = tenure
        .authority
        .labeled(crate::host::recover::labeled(read.value()));
    tenure.enrolled = Some(crate::host::recover::Enrollment::planted(read));
    let mut client = world.client();
    let mut renewal = Renewal::new(&mut client);
    let storage = storage(1);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let gate = HostGate::qualified();
    let started = start_up(
        &gate,
        tenure,
        attachment(&storage),
        endpoint(&wire, &receive),
        &mut budget,
        Some(&mut renewal),
    );
    let mut owner =
        started.unwrap_or_else(|unbrought| panic!("the start ended {:?}", unbrought.exit));
    inline(|| {
        for _ in 0..4_000 {
            world.clock.set(world.now() + 10);
            control.tick(64);
            let now = world.now();
            if renewal.due(&mut owner, now) {
                let _ = renewal.read(&mut owner, now);
            }
            owner.poll(now);
            if !owner.readiness().initializing() {
                break;
            }
        }
    });
    assert_eq!(owner.readiness(), Readiness::Loaded, "premise");
    let requests = world.timed.writes.get();
    let mut other = world.client();
    let mut fresh = Renewal::new(&mut other);
    let unenrolled = super::super::commit_label(&mut owner, Some(&mut fresh));
    let handless = super::super::commit_label(&mut owner, None);
    let held = Err(Exit::Held {
        recovery: owner.tenure().target(),
    });
    assert_eq!(unenrolled, held, "a handle with no enrolled read");
    assert_eq!(handless, held, "no handle");
    let named = shard_now(&world.store).1;
    let later = ShardRecord {
        attempts: named.attempts + 1,
        label: label(LabelState::Committed, id),
        ..named
    };
    let planted = crate::storage::store_tests::planted(&later);
    let mut third = world.client();
    let mut elsewhere = Renewal::new(&mut third);
    elsewhere.enroll(Some(crate::host::recover::Enrollment::planted(
        crate::storage::store_tests::client(&planted)
            .read::<ShardRecord>(crate::storage::store::Key::Shard(later.shard))
            .expect("the later tenure's read"),
    )));
    assert_eq!(
        owner.volume_format_id(),
        Some(id),
        "premise: the later tenure's committed label carries the volume's own format ID"
    );
    let foreign = super::super::commit_label(&mut owner, Some(&mut elsewhere));
    assert_eq!(
        foreign, held,
        "a handle enrolled on a later tenure's committed label holds at the owner's own tenure"
    );
    assert_eq!(
        world.timed.writes.get(),
        requests,
        "the store receives no write request"
    );
    assert_eq!(
        shard_now(&world.store).1.label,
        pending,
        "the label stays pending"
    );
    assert_eq!(
        super::super::commit_label(&mut owner, Some(&mut renewal)),
        Ok(true),
        "control: the enrolled handle commits"
    );
}

struct Planted;

impl Planted {
    fn new(plant: Plant) -> Self {
        PLANT.with(|cell| cell.set(Some(plant)));
        Self
    }
}

impl Drop for Planted {
    fn drop(&mut self) {
        PLANT.with(|cell| cell.set(None));
    }
}

fn formatted() -> (Media, FormatId) {
    let device = media(MEDIA);
    let run = bring_up_over(&device, None, &[]);
    let id = enrolled(&run);
    (device, id)
}

fn cut_with(own: &Media, substituted: Option<Media>) -> Media {
    let device = media(MEDIA);
    substitute(&device, substituted.as_ref().unwrap_or(own), &[]);
    device
}

#[test]
fn a_start_that_misreads_both_roots_under_a_pending_label_and_stops_leaves_the_enrollment_to_finish_under_its_first_id()
 {
    use crate::storage::Slot;
    let (both, own) = formatted();
    let pending = label(LabelState::Pending, own);
    let committed = label(LabelState::Committed, own);
    let device = cut_with(&both, None);
    let before = device.borrow().clone();
    let misread = [(0, Fault::CorruptSuccess), (1, Fault::CorruptSuccess)];
    let stopped = {
        let _scripted = Scripted::new(&misread, Some(0));
        bring_up_after(&device, (pending, 1), &[])
    };
    let cut = (
        stopped.outcome,
        stopped.label,
        stopped.write_requests,
        (stopped.writes, *device.borrow() == before),
    );
    let first = bring_up_after(&device, (stopped.label, 2), &[]);
    let second = bring_up_after(&device, (first.label, 3), &[]);
    let clean = [first, second].map(|run| (run.rising, run.outcome, run.label, run.format));
    let live = (Rising::Live, MetadataOutcome::Open, committed, Some(own));
    assert_eq!(
        (cut, clean),
        (
            (
                MetadataOutcome::SlotUnreadable { slot: Slot::A },
                pending,
                0,
                (0, true)
            ),
            [live.clone(), live]
        ),
        "the misreading start ends by itself and writes neither the record nor the device, and each clean start reaches Live under the first ID"
    );
}

#[test]
fn a_second_root_read_that_fails_holds_the_bring_up_with_no_label_write_and_no_device_write() {
    use crate::storage::{DeviceStatus, Slot};
    let pending = label(LabelState::Pending, FormatId([0x37; 16]));
    let failed = Fault::Status(DeviceStatus::Kernel(-5));
    for (nth, slot) in [(8, Slot::A), (9, Slot::B)] {
        let device = media(MEDIA);
        let _scripted = Scripted::new(&[(nth, failed)], None);
        let run = unchanged(&device, || bring_up_over(&device, pending, &[]));
        assert_eq!(
            (run.outcome, run.label, run.write_requests),
            (MetadataOutcome::SlotUnreadable { slot }, pending, 0),
            "{slot:?}, the read at index {nth}: {run:?}"
        );
        assert!(held_short(&run), "{slot:?}: {run:?}");
    }
}

fn each_device_at_the_cut(own: &Media, held: Option<Label>, own_ends: impl Fn(&Run)) {
    let pending = held.map(|label| label.id);
    let run = bring_up_after(&cut_with(own, None), (held, 1), &[]);
    own_ends(&run);
    let blank = bring_up_after(&cut_with(own, Some(media(MEDIA))), (held, 1), &[]);
    match held.map(|label| label.state) {
        Some(LabelState::Committed) => {
            assert_eq!(blank.outcome, MetadataOutcome::BlankDevice, "{held:?}");
            assert_eq!(
                blank.writes, 0,
                "a blank device under a committed label is refused unwritten"
            );
            assert!(device_refused(&blank), "{blank:?}");
        }
        _ => {
            let id = enrolled(&blank);
            assert_ne!(Some(id), pending, "a blank device enrolls a newly drawn ID");
        }
    }
    let other = cut_with(own, Some(other_device()));
    let run = unchanged(&other, || bring_up_after(&other, (held, 1), &[]));
    assert_eq!(run.outcome, MetadataOutcome::OtherDevice, "{held:?}");
    assert!(device_refused(&run), "{run:?}");
    assert_eq!(run.label, held, "a refusal writes no label");
}

#[test]
fn every_cut_of_the_enrollment_ends_as_stated_with_the_own_a_blank_and_another_device() {
    let unanswered = media(MEDIA);
    each_device_at_the_cut(&unanswered, None, |run| {
        enrolled(run);
    });
    let id = FormatId([0x37; 16]);
    let pending = label(LabelState::Pending, id);
    each_device_at_the_cut(&media(MEDIA), pending, |run| {
        assert_ne!(
            enrolled(run),
            id,
            "a newly drawn ID replaces the pending one"
        );
    });
    let (both, own) = formatted();
    let half = cut_with(&both, None);
    half.borrow_mut()[4096..8192].fill(0);
    let ids = |store: &Media| crate::storage::volume_fixture::root_formats(store, 4096);
    assert_eq!(
        (ids(&both), ids(&half)),
        ([Some(own), Some(own)], [Some(own), None]),
        "premise: both roots carry the enrolled ID, and the cut keeps slot A's and clears slot B's"
    );
    let pending = label(LabelState::Pending, own);
    each_device_at_the_cut(&half, pending, |run| {
        assert_eq!(
            enrolled(run),
            own,
            "the open resets over the own root and commits"
        );
    });
    each_device_at_the_cut(&both, pending, |run| {
        assert_eq!(
            enrolled(run),
            own,
            "the pending arm resets over and commits"
        );
    });
    let committed = label(LabelState::Committed, own);
    each_device_at_the_cut(&both, committed, |run| {
        assert_eq!(enrolled(run), own, "the committed arm's compare matches");
    });
}

#[test]
fn a_stepped_enrollment_held_between_its_reset_roots_writes_no_commit_until_the_second_root_s_terminal()
 {
    use crate::storage::device::sim::Captured;
    let world = World::first_generation();
    let arena = arena_with(16, 9);
    let device = media(MEDIA);
    let blank = device.borrow().clone();
    let (disk, control) = sim_attached(config_for(7), Rc::clone(&device), facts(BUFFER));
    let mut tenure: Tenure<'_, _, _> = tenure_over(&world, &arena, disk, &control, own(), false);
    let read = crate::storage::store_tests::client(&world.store)
        .read::<ShardRecord>(key())
        .expect("the bumped record");
    tenure.authority = tenure
        .authority
        .labeled(crate::host::recover::labeled(read.value()));
    tenure.enrolled = Some(crate::host::recover::Enrollment::planted(read));
    let mut client = world.client();
    let mut renewal = Renewal::new(&mut client);
    let (storage, wire) = (storage(1), Wire::new());
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let gate = HostGate::qualified();
    let started = start_up(
        &gate,
        tenure,
        attachment(&storage),
        endpoint(&wire, &receive),
        &mut budget,
        Some(&mut renewal),
    );
    let Ok(mut owner) = started else {
        panic!("premise: the stepped bring-up starts")
    };
    let writes = || {
        let events = control.capture().events;
        let tokens = events.iter().filter_map(|event| match *event {
            Captured::Submitted {
                token,
                operation: Operation::Write,
                ..
            } => Some(token),
            _ => None,
        });
        tokens.collect::<Vec<_>>()
    };
    let stored = |world: &World| shard_now(&world.store).1.label;
    let pending = |world: &World| stored(world).filter(|label| label.state == LabelState::Pending);
    let ids = |store: &Media| crate::storage::volume_fixture::root_formats(store, 4096);
    let turn_on = |owner: &mut Serving<'_, '_, '_>, renewal: &mut Renewal<'_>| {
        inline(|| turn(owner, &control, &gate, Some(renewal), &world))
    };
    let second = (0..4_000)
        .find_map(|_| {
            assert_eq!(
                turn_on(&mut owner, &mut renewal),
                Rising::Initializing,
                "the bring-up holds Initializing until the second RESET is submitted"
            );
            let [_, second] = writes()[..] else {
                return None;
            };
            control.hold(second);
            Some(second)
        })
        .expect("the second RESET is submitted within 4,000 turns");
    let id = pending(&world)
        .expect("the label stays pending at the second RESET")
        .id;
    let slot = ROOT_SLOTS / 2;
    assert_eq!(
        (
            ids(&device)[0],
            device.borrow()[slot..ROOT_SLOTS] == blank[slot..ROOT_SLOTS]
        ),
        (Some(id), true),
        "premise: slot A holds the pending label's root and slot B is untouched"
    );
    let snapshot = cut_with(&device, None);
    let at_hold = stored(&world);
    for unexecuted in [true, false] {
        if !unexecuted {
            control.execute(second);
            assert_eq!(
                ids(&device),
                [Some(id); 2],
                "premise: the second root's bytes moved"
            );
        }
        for _ in 0..64 {
            assert_eq!(turn_on(&mut owner, &mut renewal), Rising::Initializing);
            assert_eq!(
                stored(&world),
                at_hold,
                "{unexecuted}: no committed-label write while the second RESET's terminal is held"
            );
        }
    }
    assert_eq!(writes().len(), 2, "one root write at a time");
    control.release(second);
    let delivered = control.delivered(Operation::Write);
    let rising = (0..4_000)
        .map(|_| turn_on(&mut owner, &mut renewal))
        .find(|rising| *rising != Rising::Initializing)
        .expect("the bring-up leaves Initializing within 4,000 turns of the release");
    assert_eq!(delivered, 1, "premise: the second terminal was withheld");
    assert_eq!(control.delivered(Operation::Write), 2);
    assert_eq!(rising, Rising::Live);
    assert_eq!(stored(&world), label(LabelState::Committed, id));
    assert_eq!(
        ids(&device),
        [Some(id); 2],
        "both roots carry the pending ID at the commit"
    );
    each_device_at_the_cut(&snapshot, at_hold, |run| {
        assert_eq!(enrolled(run), id, "the own device keeps its pending ID");
    });
}

#[test]
fn a_device_with_other_roots_ends_other_device_under_every_label_state() {
    let id = FormatId([0x41; 16]);
    for held in [
        None,
        label(LabelState::Pending, id),
        label(LabelState::Committed, id),
    ] {
        other_device_refused(held);
    }
}

#[test]
fn a_root_at_another_layout_s_position_holds_the_bring_up_short_of_live_with_no_label_write() {
    use crate::storage::volume_fixture::root_of_unit;
    let device = media(MEDIA);
    let root = root_of_unit(8192, FormatId([0x5a; 16]), 3, crate::storage::Slot::B);
    device.borrow_mut()[8192..16_384].copy_from_slice(&root);
    let blank = bring_up_over(&media(MEDIA), None, &[]);
    assert_eq!(
        (blank.rising, blank.write_requests),
        (Rising::Live, 2),
        "premise: the store double counts a blank enrollment's pending write and its commit"
    );
    let refusal = Outcome::NotCommitted(Refusal::Condition);
    let refused = bring_up_over(&media(MEDIA), None, &[Some(refusal)]);
    assert_eq!(
        (refused.label, refused.write_requests),
        (None, 1),
        "premise: the store double counts a pending write that the store refuses"
    );
    let pending = label(LabelState::Pending, FormatId([0x41; 16]));
    let own = label(LabelState::Pending, FormatId([0x5a; 16]));
    for (held, ended) in [
        (None, MetadataOutcome::OtherDevice),
        (pending, MetadataOutcome::OtherDevice),
        (own, MetadataOutcome::FormatMismatch),
    ] {
        let run = unchanged(&device, || bring_up_over(&device, held, &[]));
        assert_eq!(run.outcome, ended, "{held:?}");
        let (holds, parks) = (held_short(&run), device_refused(&run));
        let other = ended == MetadataOutcome::OtherDevice;
        assert_eq!((holds, parks), (!other, other), "{held:?}: {run:?}");
        assert_eq!(run.label, held, "the label stays as it stood");
        assert_eq!(run.write_requests, 0, "{held:?}: no label write is issued");
    }
}

fn live_from(
    tenure: Tenure<
        '_,
        crate::storage::test_platform::TestPlatform,
        crate::storage::device::sim::SimDisk,
    >,
    control: &SimControl,
    store: &crate::storage::store::sim::Shared,
) -> Run {
    live_then(tenure, control, store, |_| ()).0
}

fn live_then<T>(
    tenure: Tenure<
        '_,
        crate::storage::test_platform::TestPlatform,
        crate::storage::device::sim::SimDisk,
    >,
    control: &SimControl,
    store: &crate::storage::store::sim::Shared,
    held: impl FnOnce(&Run) -> T,
) -> (Run, T) {
    live_moving(tenure, control, store, false, held)
}

fn live_moving<T>(
    tenure: Tenure<
        '_,
        crate::storage::test_platform::TestPlatform,
        crate::storage::device::sim::SimDisk,
    >,
    control: &SimControl,
    store: &crate::storage::store::sim::Shared,
    moved: bool,
    held: impl FnOnce(&Run) -> T,
) -> (Run, T) {
    let world = World::over(store.clone());
    let mut client = world.client();
    let mut renewal = Renewal::new(&mut client);
    let storage = storage(1);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let gate = HostGate::qualified();
    let started = start_up(
        &gate,
        tenure,
        attachment(&storage),
        endpoint(&wire, &receive),
        &mut budget,
        Some(&mut renewal),
    );
    let mut owner =
        started.unwrap_or_else(|unbrought| panic!("the start ended {:?}", unbrought.exit));
    let moving = (&world, 0, moved);
    let run = inline(|| rise_moving(&mut owner, control, &gate, &mut renewal, moving));
    let then = held(&run);
    drop(owner);
    (run, then)
}

#[test]
fn a_recovered_tenure_s_label_writes_condition_on_its_sequence_s_read_and_on_the_pending_write() {
    use crate::failover::records::Reach;
    use crate::failover::single_reach::tests::{first_generation, fresh_store, single};
    use crate::host::recover_reach_tests::{recovered, tenure};
    use crate::host::serve::tests::turns;
    for reach in [Reach::Instance, Reach::Attached] {
        let store = fresh_store(single(
            first_generation(crate::failover::fresh::tests::shard_record(0)),
            reach,
        ));
        let device = media(MEDIA);
        let arena = arena_with(16, 9);
        let (recovery, control) = recovered(&store, (&device, true), &arena);
        let tenure = tenure(recovery);
        let read = tenure
            .enrolled
            .clone()
            .expect("the fresh sequence's read")
            .read()
            .clone();
        let (version, _) = shard_now(&store);
        assert_eq!(
            read.version(),
            version,
            "{reach:?}: premise: the read is the store's current version"
        );
        let commits = store.0.borrow().commit_count(&super::key());
        let mut client = crate::storage::store_tests::client(&store);
        let mut renewal = Renewal::new(&mut client);
        let storage = storage(1);
        let wire = Wire::new();
        let receive = wire.pool();
        let mut budget = EngineBudget::new(1 << 26);
        let gate = HostGate::qualified();
        let owner = inline(|| {
            crate::host::serve::bring_up(
                (&gate, &Source::INITIAL),
                tenure,
                attachment(&storage),
                endpoint(&wire, &receive),
                &mut budget,
                Some(&mut renewal),
                turns(&control),
                crate::host::serve::tests::unread(&crate::host::link::Link::default()),
            )
        })
        .unwrap_or_else(|unbrought| panic!("{reach:?}: the bring-up ended {:?}", unbrought.exit));
        assert_eq!(owner.readiness(), Readiness::Live, "{reach:?}");
        let format = owner.volume_format_id().expect("the roots' ID");
        drop(owner);
        let (after, record) = shard_now(&store);
        assert_eq!(
            record.label,
            label(LabelState::Committed, format),
            "{reach:?}: the label commits the roots' ID"
        );
        assert_eq!(
            store.0.borrow().commit_count(&super::key()) - commits,
            2,
            "{reach:?}: the pending write and the commit, each on the version before it"
        );
        assert_ne!(after, version, "{reach:?}");
        let enrolled = renewal.enrolled().expect("the commit's read");
        assert_eq!(
            enrolled.version(),
            after,
            "{reach:?}: the enrollment follows each acknowledged write"
        );
        let fresh = crate::storage::store_tests::client(&store)
            .read::<ShardRecord>(key())
            .expect("a fresh read");
        assert_eq!(
            enrolled, &fresh,
            "{reach:?}: the enrollment is the read a fresh client takes behind the commit"
        );
    }
}

#[test]
fn a_shard_version_moved_between_the_pending_write_and_the_commit_holds_the_commit_short_of_live() {
    let still = bring_up_stepped(&media(MEDIA), (None, 0), &[], STEPPED);
    enrolled(&still);
    assert_eq!(still.moved, None, "premise: the control moves no version");
    let stepping = Stepping {
        moved: true,
        ..STEPPED
    };
    let run = bring_up_stepped(&media(MEDIA), (None, 0), &[], stepping);
    let (commits, requests) = run
        .moved
        .expect("the version moved behind the pending write");
    assert!(held_short(&run), "{run:?}");
    assert_eq!(run.readiness, Readiness::Loaded, "{run:?}");
    assert_eq!(
        run.label.map(|label| (label.state, Some(label.id))),
        Some((LabelState::Pending, run.format)),
        "the store keeps the pending label over the roots' ID"
    );
    assert!(requests >= 1, "the commit is sent behind the move: {run:?}");
    assert_eq!(
        commits, 0,
        "the commit conditions on the pending write's version and loses its condition: {run:?}"
    );
}

#[test]
fn a_version_advance_behind_the_sequence_s_read_holds_the_pending_write_with_no_device_write() {
    use crate::host::recover_reach_tests::{recovered, tenure};
    use crate::host::serve::tests::turns;
    let store = single_store();
    let device = media(MEDIA);
    let arena = arena_with(16, 9);
    let (recovery, control) = recovered(&store, (&device, true), &arena);
    let tenure = tenure(recovery);
    crate::failover::takeover::tests::rewrite(&store, |record| record);
    let commits = store.0.borrow().commit_count(&super::key());
    let mut client = crate::storage::store_tests::client(&store);
    let mut renewal = Renewal::new(&mut client);
    let storage = storage(1);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let gate = HostGate::qualified();
    let before = device.borrow().clone();
    let ended = inline(|| {
        crate::host::serve::bring_up(
            (&gate, &Source::INITIAL),
            tenure,
            attachment(&storage),
            endpoint(&wire, &receive),
            &mut budget,
            Some(&mut renewal),
            turns(&control),
            crate::host::serve::tests::unread(&crate::host::link::Link::default()),
        )
    });
    let exit = ended
        .map(drop)
        .err()
        .map(|unbrought| unbrought.exit.clone());
    assert!(matches!(exit, Some(Exit::Held { .. })), "{exit:?}");
    assert_eq!(control.accepted(Operation::Write), 0, "no device write");
    assert!(*device.borrow() == before, "the device is unchanged");
    assert_eq!(
        store.0.borrow().commit_count(&super::key()),
        commits,
        "the pending write on the sequence's version loses its condition"
    );
    assert_eq!(shard_now(&store).1.label, None);
}

#[test]
fn an_unknown_fresh_bump_is_followed_by_a_restart_that_reaches_live_cold_and_commits_its_label() {
    use crate::failover::records::Reach;
    use crate::failover::single_reach::SingleReachCheck;
    use crate::failover::single_reach::tests::{first_generation, fresh_store, single};
    use crate::host::cause::Cause;
    use crate::host::recover::{Recovery, Role, survey};
    use crate::host::recover_reach_tests::{recovered, tenure};
    use crate::storage::OpenReason;
    use crate::storage::store::StoreError;
    use crate::storage::store::sim::Arm;
    for reach in [Reach::Instance, Reach::Attached] {
        let store = fresh_store(single(
            first_generation(crate::failover::fresh::tests::shard_record(0)),
            reach,
        ));
        let device = media(MEDIA);
        let arena = arena_with(16, 9);
        for _ in 0..5 {
            store.schedule(Arm::Pass);
        }
        store.schedule(Arm::Timeout { commit: true });
        let (unknown, _) = recovered(&store, (&device, true), &arena);
        let Recovery::Ended(ended) = unknown else {
            panic!("{reach:?}: the fresh sequence did not end")
        };
        assert_eq!(
            ended.cause,
            Some(Cause::Open(OpenReason::SingleReach(
                SingleReachCheck::Bump(StoreError::Unknown)
            ))),
            "{reach:?}: the lost reply is the bump's"
        );
        let record = crate::failover::restart::tests::shard_now(&store);
        assert_eq!(record.attempts, 1, "{reach:?}: the unknown bump committed");
        assert_eq!(record.label, None, "{reach:?}");
        let holder = *crate::host::recover_tests::inputs().holder();
        let (role, ..) = survey(
            &mut crate::storage::store_tests::client(&store),
            crate::storage::store_tests::shard(),
            &holder,
        )
        .unwrap();
        assert_eq!(role, Role::Restart, "{reach:?}");
        let (recovery, control) = recovered(&store, (&device, true), &arena);
        let restarted = tenure(recovery);
        assert!(
            restarted.authority.warm().is_none(),
            "the restart builds no warm source"
        );
        let bumped = restarted
            .enrolled
            .clone()
            .expect("the bump's read")
            .read()
            .clone();
        assert_eq!(bumped.value().attempts, 2, "{reach:?}");
        let run = live_from(restarted, &control, &store);
        let id = enrolled(&run);
        assert_eq!(
            run.write_requests, 2,
            "{reach:?}: the pending write and the commit reach the store through the counted client"
        );
        let after = crate::failover::restart::tests::shard_now(&store);
        assert_eq!(after.label, label(LabelState::Committed, id), "{reach:?}");
        assert_eq!(
            (after.generation, after.owner, after.attempts),
            (bumped.value().generation, bumped.value().owner, 2),
            "the label writes keep the bump's tenure"
        );
    }
}

#[test]
fn a_shared_record_s_sequences_hand_the_bring_up_no_label_and_no_enrollment() {
    use crate::host::recover::Role;
    use crate::host::recover_tests::{driver, own_holds, owned, recovered, tenure};
    let arena = arena_with(16, 9);
    let clock = crate::storage::gate_fixture::Ticking::default();
    let (store, _) = owned(false);
    let registry = own_holds();
    let restarted = tenure(recovered(
        Role::Restart,
        &store,
        driver(&registry).0,
        &arena,
        &clock,
    ));
    assert!(
        restarted.enrolled.is_none(),
        "a shared restart enrolls nothing"
    );
    assert_eq!(restarted.authority.label(), Labeled::Shared);
}

fn warm_run(label: Labeled) -> (Run, usize) {
    let (run, residents, _) = warm_run_over(label, |_| {});
    (run, residents)
}

/// `plant` receives the warm volume's device bytes before the bring-up. The third value is true when the device's
/// bytes after the run equal its bytes after `plant`.
fn warm_run_over(label: Labeled, plant: impl FnOnce(&mut [u8])) -> (Run, usize, bool) {
    let (store, device) = crate::host::serve::tests::warm_volume();
    let held = match label {
        Labeled::Pending(id) => self::label(LabelState::Pending, id),
        Labeled::Committed(id) => self::label(LabelState::Committed, id),
        Labeled::Shared | Labeled::Unlabeled => None,
    };
    if held.is_some() {
        crate::failover::takeover::tests::rewrite(&store, |record| ShardRecord {
            label: held,
            ..crate::storage::store_tests::instance_reach(record)
        });
    }
    plant(&mut device.borrow_mut()[..]);
    let before = device.borrow().clone();
    let world = World {
        media: Some(Rc::clone(&device)),
        ..World::over(store)
    };
    let arena = arena_with(16, 9);
    let (mut tenure, control) = super::warm_tenure(&world, &arena);
    tenure.authority = tenure.authority.labeled(label);
    tenure.enrolled = Some(crate::host::recover::Enrollment::planted(
        crate::storage::store_tests::client(&world.store)
            .read::<ShardRecord>(key())
            .expect("the bumped record"),
    ));
    let mut client = world.client();
    let mut renewal = Renewal::new(&mut client);
    let storage = storage(1);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let gate = HostGate::qualified();
    let started = start_up(
        &gate,
        tenure,
        attachment(&storage),
        endpoint(&wire, &receive),
        &mut budget,
        Some(&mut renewal),
    );
    let mut owner =
        started.unwrap_or_else(|unbrought| panic!("the start ended {:?}", unbrought.exit));
    let run = inline(|| {
        if label == Labeled::Unlabeled {
            let crossed = (0..64).any(|_| {
                turn(&mut owner, &control, &gate, Some(&mut renewal), &world);
                control.admissions() > 0
            });
            assert!(crossed, "premise: the gate crosses");
            let waited = world.now() + crate::failover::single_reach::GENERATION_WAIT_US;
            world.clock.set(waited);
        }
        rise_to_end(&mut owner, &control, &gate, &mut renewal, &world)
    });
    let kept = *device.borrow() == before;
    (
        run,
        crate::storage::owner_fixture::residents(&storage),
        kept,
    )
}

#[test]
fn a_warm_open_beside_a_root_at_another_layout_s_position_is_refused_with_nothing_loaded() {
    use crate::storage::volume_fixture::root_of_unit;
    let (shared, _) = warm_run(Labeled::Shared);
    let own = shared.format.expect("the roots' format ID");
    let (clean, restored) = warm_run(Labeled::Committed(own));
    assert_eq!(
        clean.rising,
        Rising::Live,
        "premise: the device's own roots open warm under their label"
    );
    assert!(restored > 0, "premise: the warm open restores entries");
    let stored = label(LabelState::Committed, own);
    assert_eq!(
        clean.label, stored,
        "premise: the shard record stores the committed label"
    );
    let ended = MetadataOutcome::FormatMismatch;
    for format in [FormatId([0x5c; 16]), own] {
        let (run, restored, kept) = warm_run_over(Labeled::Committed(own), |bytes| {
            let root = root_of_unit(16_384, format, 3, crate::storage::Slot::B);
            bytes[16_384..32_768].copy_from_slice(&root);
        });
        assert_eq!(run.outcome, ended, "{run:?}");
        assert!(held_short(&run), "{ended:?}: {run:?}");
        assert_eq!(
            (run.writes, restored),
            (0, 0),
            "{ended:?}: no device write and nothing loaded"
        );
        assert!(kept, "{ended:?}: the device's bytes are unchanged");
        assert_eq!(
            run.label, stored,
            "{ended:?}: the stored label stays as it stood"
        );
        assert_eq!(run.write_requests, 0, "{ended:?}: no label write is issued");
    }
}

#[test]
fn a_warm_open_under_a_committed_label_loads_its_entries_and_a_device_of_another_id_is_refused() {
    let (shared, _) = warm_run(Labeled::Shared);
    assert_eq!(
        shared.rising,
        Rising::Live,
        "premise: the warm volume loads"
    );
    let own = shared.format.expect("the roots' format ID");
    let (committed, resident) = warm_run(Labeled::Committed(own));
    assert_eq!(committed.rising, Rising::Live, "{committed:?}");
    assert_eq!(committed.writes, 0, "a warm open writes nothing");
    assert!(resident > 0, "the open restored the saved entries");
    let other = FormatId([0x5c; 16]);
    let (refused, resident) = warm_run(Labeled::Committed(other));
    assert_eq!(refused.outcome, MetadataOutcome::OtherDevice, "{refused:?}");
    assert_eq!(refused.writes, 0);
    assert_eq!(resident, 0, "a refused device loads nothing");
    assert!(device_refused(&refused));
    for label in [Labeled::Unlabeled, Labeled::Pending(own)] {
        let (run, resident) = warm_run(label);
        assert_eq!(
            run.outcome,
            MetadataOutcome::OtherDevice,
            "{label:?}: no warm source loads"
        );
        assert_eq!((run.writes, resident), (0, 0), "{label:?}");
    }
}

/// For label states `None`, `Pending` and `Committed`, `bring_up` of a single-reach tenure on a foreign-format volume
/// returns [`Exit::Fault`] with `SINGLE_REACH_FOREIGN`. The hand-over's status cell retains the original `Starting`
/// status, the fault ends the process, and the label and the media keep their contents.
#[test]
fn a_single_reach_tenure_over_a_foreign_format_ends_as_a_fault_and_requests_no_flip() {
    use crate::failover::report::Phase;
    use crate::host::link::{Link, Status};
    use crate::host::serve::{Custody, Unbrought};
    let root = crate::host::serve::tests::EARLIER_ROOT;
    let id = FormatId([0x5c; 16]);
    let fault = Exit::Fault(crate::host::serve::SINGLE_REACH_FOREIGN.to_owned());
    for held in [
        None,
        label(LabelState::Pending, id),
        label(LabelState::Committed, id),
    ] {
        let device = media(MEDIA);
        device.borrow_mut()[..root.len()].copy_from_slice(root);
        let before = device.borrow().clone();
        let world = World::first_generation();
        crate::failover::takeover::tests::rewrite(&world.store, |record| ShardRecord {
            label: held,
            attempts: u32::from(held.is_some()),
            ..record
        });
        let arena = arena_with(16, 9);
        let (disk, control) = sim_attached(config_for(7), Rc::clone(&device), facts(BUFFER));
        let mut tenure: Tenure<'_, _, _> =
            tenure_over(&world, &arena, disk, &control, own(), false);
        let read = crate::storage::store_tests::client(&world.store)
            .read::<ShardRecord>(key())
            .expect("the bumped record");
        tenure.authority = tenure
            .authority
            .labeled(crate::host::recover::labeled(read.value()));
        tenure.enrolled = Some(crate::host::recover::Enrollment::planted(read));
        let mut client = world.client();
        let mut renewal = Renewal::new(&mut client);
        let storage = storage(1);
        let wire = Wire::new();
        let receive = wire.pool();
        let mut budget = EngineBudget::new(1 << 26);
        let gate = HostGate::qualified();
        let link = Link::default();
        let handover = crate::host::serve::tests::unread(&link);
        let found = Status::idle(
            handover.shard,
            handover.holder.volume,
            handover.run,
            Phase::Starting,
        );
        assert!(
            link.status.publish(found),
            "premise: the cell holds the incarnation's starting status"
        );
        let polls = Cell::new(0_u32);
        let now = || {
            polls.set(polls.get() + 1);
            assert!(polls.get() < 4_000, "{held:?}: the bring-up never ended");
            world.clock.set(world.now() + STEP);
            control.tick(64);
            world.now()
        };
        let ended = inline(|| {
            crate::host::serve::bring_up(
                (&gate, &Source::INITIAL),
                tenure,
                attachment(&storage),
                endpoint(&wire, &receive),
                &mut budget,
                Some(&mut renewal),
                now,
                handover,
            )
        });
        let Err(unbrought) = ended else {
            panic!("{held:?}: the bring-up reached Live")
        };
        let Unbrought {
            exit,
            custody,
            unpublished,
            withheld,
            ..
        } = *unbrought;
        let Custody::Owner(owner) = custody else {
            panic!("{held:?}: the bring-up ended {exit:?} with no owner")
        };
        assert!(
            matches!(
                owner.volume_metadata_outcome(),
                MetadataOutcome::ForeignFormat { .. }
            ),
            "{held:?}: {exit:?}"
        );
        assert_eq!(
            exit, fault,
            "{held:?}: a single-reach tenure ends with no retirement request"
        );
        assert!(!exit.parks(), "{held:?}: the fault ends the process");
        assert_eq!(
            owner.authority_flip(),
            None,
            "{held:?}: the authority requests no flip"
        );
        assert_eq!(
            (*link.status.hold(), link.status.waiting()),
            (Some(found), true),
            "{held:?}: the hand-over leaves the cell as the case found it"
        );
        assert_eq!(
            (unpublished, withheld),
            (None, None),
            "{held:?}: the fault builds no final status"
        );
        assert_eq!(
            shard_now(&world.store).1.label,
            held,
            "{held:?}: the label stands as it was"
        );
        assert_eq!(control.accepted(Operation::Write), 0, "{held:?}");
        assert!(
            *device.borrow() == before,
            "{held:?}: the media is unchanged"
        );
    }
}

#[test]
fn a_single_reach_bring_up_s_last_turn_entry_over_a_recorded_view_reads_foreign_format_and_recovering_beside_the_fault()
 {
    use crate::failover::records::VolumeRecord;
    use crate::failover::report::{Metadata, Observed};
    use crate::failover::serving::State;
    use crate::storage::store::Key;
    let root = crate::host::serve::tests::EARLIER_ROOT;
    let id = FormatId([0x5c; 16]);
    for held in [
        None,
        label(LabelState::Pending, id),
        label(LabelState::Committed, id),
    ] {
        let device = media(MEDIA);
        device.borrow_mut()[..root.len()].copy_from_slice(root);
        let world = World::first_generation();
        crate::failover::takeover::tests::rewrite(&world.store, |record| ShardRecord {
            label: held,
            attempts: u32::from(held.is_some()),
            ..record
        });
        let arena = arena_with(16, 9);
        let (disk, control) = sim_attached(config_for(7), Rc::clone(&device), facts(BUFFER));
        let mut tenure: Tenure<'_, _, _> =
            tenure_over(&world, &arena, disk, &control, own(), false);
        let read = crate::storage::store_tests::client(&world.store)
            .read::<ShardRecord>(key())
            .expect("the bumped record");
        tenure.authority = tenure
            .authority
            .labeled(crate::host::recover::labeled(read.value()));
        tenure.enrolled = Some(crate::host::recover::Enrollment::planted(read));
        let mut client = world.client();
        let mut renewal = Renewal::new(&mut client);
        let storage = storage(1);
        let wire = Wire::new();
        let receive = wire.pool();
        let mut budget = EngineBudget::new(1 << 26);
        let gate = HostGate::qualified();
        let started = start_up(
            &gate,
            tenure,
            attachment(&storage),
            endpoint(&wire, &receive),
            &mut budget,
            Some(&mut renewal),
        );
        let mut owner =
            started.unwrap_or_else(|unbrought| panic!("the start ended {:?}", unbrought.exit));
        let mut reads = crate::storage::store_tests::client(&world.store);
        let shard = reads.read::<ShardRecord>(key()).expect("the shard record");
        let active = shard.value().active;
        let volume = reads
            .read::<VolumeRecord>(Key::Volume(active))
            .expect("the active volume's record");
        owner.observe_shard_view(active, Some(&shard), Some(&volume), None, world.now());
        let (rising, built) = inline(|| {
            let mut built = Vec::new();
            for _ in 0..4_000 {
                let rising = turn(&mut owner, &control, &gate, Some(&mut renewal), &world);
                built.push(owner.report_entry(world.now(), &Observed::UNAVAILABLE));
                if rising != Rising::Initializing {
                    return (rising, built);
                }
            }
            panic!("{held:?}: the bring-up never ended")
        });
        assert_eq!(
            rising,
            Rising::Short(Exit::Fault(
                crate::host::serve::SINGLE_REACH_FOREIGN.to_owned()
            )),
            "{held:?}"
        );
        assert_eq!(
            owner.authority_state(),
            State::Recovering,
            "{held:?}: the authority stands"
        );
        let (last, earlier) = built.split_last().expect("a turn");
        assert!(
            !earlier.is_empty(),
            "{held:?}: premise: turns ahead of the last one"
        );
        for entry in earlier {
            let entry = entry.as_ref().expect("an entry over the recorded view");
            assert!(
                entry.metadata != Some(Metadata::ForeignFormat) && !entry.flip,
                "{held:?}: an entry before the last turn: {entry:?}"
            );
        }
        let last = last
            .as_ref()
            .expect("the last turn's entry over the recorded view");
        assert_eq!(
            (last.volume, last.volume_state),
            (active, Some(crate::failover::records::VolumeState::Active)),
            "{held:?}: the entry is built over the view of the active volume's record"
        );
        assert_eq!(
            (last.serving, last.metadata, last.flip),
            (
                Some(State::Recovering),
                Some(Metadata::ForeignFormat),
                false
            ),
            "{held:?}"
        );
        assert_eq!(control.accepted(Operation::Write), 0, "{held:?}");
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Opened {
    readiness: Readiness,
    outcome: MetadataOutcome,
    label: Option<LabelState>,
    roots_carry_the_label: bool,
    writes: usize,
    residents: usize,
}

fn opened(store: &crate::storage::store::sim::Shared, device: &Media, stepped: bool) -> Opened {
    use crate::host::recover_reach_tests::{recovered, tenure};
    use crate::host::serve::tests::turns;
    let arena = arena_with(16, 9);
    let (recovery, control) = recovered(store, (device, true), &arena);
    let tenure = tenure(recovery);
    let world = stepped.then(|| World::over(store.clone()));
    let mut counted = world.as_ref().map(World::client);
    let mut raw = crate::storage::store_tests::client(store);
    let mut renewal = match counted.as_mut() {
        Some(client) => Renewal::new(client),
        None => Renewal::new(&mut raw),
    };
    let storage = storage(1);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let gate = HostGate::qualified();
    let owner = if let Some(world) = &world {
        let started = start_up(
            &gate,
            tenure,
            attachment(&storage),
            endpoint(&wire, &receive),
            &mut budget,
            Some(&mut renewal),
        );
        let mut owner =
            started.unwrap_or_else(|unbrought| panic!("the start ended {:?}", unbrought.exit));
        let run = inline(|| rise_to_end(&mut owner, &control, &gate, &mut renewal, world));
        assert_eq!(run.rising, Rising::Live, "{run:?}");
        owner
    } else {
        inline(|| {
            crate::host::serve::bring_up(
                (&gate, &Source::INITIAL),
                tenure,
                attachment(&storage),
                endpoint(&wire, &receive),
                &mut budget,
                Some(&mut renewal),
                turns(&control),
                crate::host::serve::tests::unread(&crate::host::link::Link::default()),
            )
        })
        .unwrap_or_else(|unbrought| panic!("the bring-up ended {:?}", unbrought.exit))
    };
    let label = shard_now(store).1.label;
    let written = crate::storage::volume_fixture::root_formats(device, 4096);
    Opened {
        readiness: owner.readiness(),
        outcome: owner.volume_metadata_outcome(),
        label: label.map(|label| label.state),
        roots_carry_the_label: label.is_some_and(|label| written == [Some(label.id); 2]),
        writes: control.accepted(Operation::Write),
        residents: crate::storage::owner_fixture::residents(&storage),
    }
}

fn warm_single_reach() -> (crate::storage::store::sim::Shared, Media) {
    let (shared, _) = warm_run(Labeled::Shared);
    let own = shared.format.expect("the roots' format ID");
    let (store, device) = crate::host::serve::tests::warm_volume();
    crate::failover::takeover::tests::rewrite(&store, |record| ShardRecord {
        label: label(LabelState::Committed, own),
        ..crate::storage::store_tests::instance_reach(record)
    });
    (store, device)
}

#[test]
fn a_stepped_single_reach_bring_up_ends_where_the_whole_one_does_on_a_blank_and_a_warm_device() {
    let blank = |stepped| opened(&single_store(), &media(MEDIA), stepped);
    let whole = blank(false);
    assert_eq!(
        (whole.readiness, whole.label, whole.roots_carry_the_label),
        (Readiness::Live, Some(LabelState::Committed), true),
        "premise: the whole bring-up enrolls a blank device"
    );
    assert_eq!(blank(true), whole, "a blank device");
    let warm = |stepped| {
        let (store, device) = warm_single_reach();
        opened(&store, &device, stepped)
    };
    let whole = warm(false);
    assert_eq!(
        (whole.readiness, whole.writes, whole.roots_carry_the_label),
        (Readiness::Live, 0, true),
        "premise: the whole bring-up loads the warm device"
    );
    assert!(
        whole.residents > 0,
        "premise: the warm open restores entries"
    );
    assert_eq!(warm(true), whole, "a warm device");
    let store = single_store();
    let device = media(MEDIA);
    let arm = crate::storage::store::sim::Arm::Timeout { commit: false };
    let cut = enroll_through(&store, &device, Some((2, arm)));
    let pending = cut.label.expect("the pending label");
    assert_eq!(
        pending.state,
        LabelState::Pending,
        "premise: the commit was lost"
    );
    let restarted = |stepped| {
        let store = store_copy(&store);
        let opened = opened(&store, &cut_with(&device, None), stepped);
        (opened, shard_now(&store).1.label)
    };
    let (whole, label) = restarted(false);
    assert_eq!(
        (whole.readiness, whole.roots_carry_the_label, label),
        (
            Readiness::Live,
            true,
            Some(Label {
                state: LabelState::Committed,
                ..pending
            })
        ),
        "premise: the whole restart commits the pending ID over its own roots"
    );
    assert_eq!(
        restarted(true),
        (whole, label),
        "a restart over pending roots"
    );
}

#[test]
fn an_earlier_session_s_write_landing_in_a_restored_extent_under_a_stored_committed_label_reads_as_a_miss()
 {
    use crate::host::recover_reach_tests::{recovered, tenure};
    use crate::host::serve::tests::{content, endpoint_on};
    use crate::net::link::{Faults, network};
    use crate::net::owner_tests::{collect, sourced_client};
    use crate::net::{Outcome as Fetched, Releases, SessionState};
    use crate::storage::warm_sim::{object_key, replacement_unit, tenure_replacing};
    use crate::storage::{IO_UNIT, WorkBudget};
    use std::cell::{Cell, RefCell};
    let (earlier, replaced) = tenure_replacing(
        crate::storage::session_at(2, 0),
        2,
        |n| content(n, n),
        Some((1, content(1, 0x77))),
    );
    let target = replacement_unit(&replaced.expect("the replacement's record"));
    let late = (earlier.attempts.iter())
        .rfind(|attempt| attempt.covers(u64::from(target)))
        .expect("the earlier session's write of its replacement")
        .clone();
    let at = u64::from(target) * IO_UNIT as u64;
    assert!(
        late.start >= at && late.start + late.bytes.len() as u64 <= at + IO_UNIT as u64,
        "premise: the recorded write lies inside the unit it targeted"
    );
    let (shared, _) = warm_run(Labeled::Shared);
    let own = shared.format.expect("the roots' format ID");
    let (store, device) = crate::host::serve::tests::warm_volume();
    crate::failover::takeover::tests::rewrite(&store, |record| ShardRecord {
        label: label(LabelState::Committed, own),
        ..crate::storage::store_tests::instance_reach(record)
    });
    let arena = arena_with(16, 9);
    let (recovery, control) = recovered(&store, (&device, true), &arena);
    let tenure = tenure(recovery);
    assert_eq!(
        tenure.authority.label(),
        Labeled::Committed(own),
        "recover maps the stored committed label"
    );
    let mut client = crate::storage::store_tests::client(&store);
    let mut renewal = Renewal::new(&mut client);
    let storage = storage(1);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let gate = HostGate::qualified();
    let client_wire = Wire::new();
    let client_pool = client_wire.pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (client_end, owner_end, net) = network(64, 8400, 21, [Faults::default(); 2]);
    let client = RefCell::new(sourced_client(
        0,
        &client_pool,
        &releases,
        client_end,
        Box::default(),
        |nonce: &mut [u8; 16]| {
            nonce[0] = 2;
            Ok(())
        },
    ));
    let turn = Cell::new(0_u64);
    let round = || {
        let now = turn.get() * 100;
        assert!(turn.get() < 20_000, "the tenure never ended");
        net.borrow_mut().advance(turn.get());
        let _ = client.borrow_mut().poll(now);
        control.tick(64);
        turn.set(turn.get() + 1);
        now
    };
    let mut owner = inline(|| {
        crate::host::serve::bring_up(
            (&gate, &Source::INITIAL),
            tenure,
            attachment(&storage),
            endpoint_on(&wire, &receive, owner_end),
            &mut budget,
            Some(&mut renewal),
            &round,
            crate::host::serve::tests::unread(&crate::host::link::Link::default()),
        )
    })
    .unwrap_or_else(|unbrought| panic!("the warm open ended {:?}", unbrought.exit));
    assert_eq!(owner.readiness(), Readiness::Live);
    assert_eq!(
        control.accepted(Operation::Write),
        0,
        "a warm open writes nothing"
    );
    let restored = {
        let mut reader = storage.register().expect("a registration");
        let mut facts = Vec::new();
        storage.slot_facts_into(&mut facts).expect("a live pool");
        let lease = (reader.lookup(&object_key(3), 4, &mut WorkBudget::new(1 << 16)))
            .expect("a restored entry");
        facts[lease.id().slot_index()].device_unit
    };
    assert_eq!(
        restored,
        u64::from(target),
        "premise: the earlier session's write targeted the unit the warm open restored for object 3"
    );
    client.borrow_mut().session(turn.get() * 100);
    let mut get = |n: u8| {
        while client.borrow().state() != SessionState::Active {
            owner.poll(round());
        }
        let before = owner.report().false_positives;
        let now = turn.get() * 100;
        let id = (client.borrow_mut())
            .get(object_key(n), 1 << 16, 1 << 20, now, 30_000_000)
            .expect("an admitted GET");
        let mut bytes = Vec::new();
        let outcome = loop {
            owner.poll(round());
            let mut client = client.borrow_mut();
            collect(&mut client, id, &mut bytes);
            if let Some(outcome) = client.outcome(id) {
                let _ = client.retire(id);
                break outcome;
            }
        };
        (outcome, bytes, owner.report().false_positives - before)
    };
    assert_eq!(
        get(3),
        (Fetched::Complete, content(3, 3), 0),
        "premise: the restored object serves its own bytes"
    );
    let start = usize::try_from(late.start).unwrap();
    assert_ne!(
        control.device(start, late.bytes.len()),
        late.bytes,
        "premise: the landing changes the restored unit"
    );
    control.land_attempt(&late);
    for (n, own_bytes) in [
        (1, content(1, 1)),
        (2, content(2, 0xee)),
        (4, content(4, 4)),
    ] {
        assert_eq!(
            get(n),
            (Fetched::Complete, own_bytes, 0),
            "{n}: the restored entry's own bytes"
        );
    }
    assert_eq!(
        get(3),
        (Fetched::Missing, Vec::new(), 1),
        "the landed unit's header names another key, and the GET reads a miss with no byte"
    );
}

const ROOT_SLOTS: usize = 8192;

/// `AtShardWrites` copies the root slots of `media` before each write on the shard key, and schedules `arm.1` for
/// the shard write numbered `arm.0`, counted from 1.
struct AtShardWrites {
    inner: crate::storage::store::sim::Shared,
    media: Media,
    seen: Rc<std::cell::RefCell<Vec<Vec<u8>>>>,
    arm: Option<(usize, crate::storage::store::sim::Arm)>,
}

impl crate::storage::store::Store for AtShardWrites {
    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }

    fn read(
        &mut self,
        key: &crate::storage::store::Key,
    ) -> Result<Option<crate::storage::store::Item>, crate::storage::store::Unavailable> {
        self.inner.read(key)
    }

    fn write(
        &mut self,
        key: &crate::storage::store::Key,
        write: &crate::storage::store::Write,
    ) -> Outcome {
        if *key == super::key() {
            let mut seen = self.seen.borrow_mut();
            seen.push(self.media.borrow()[..ROOT_SLOTS].to_vec());
            if let Some((at, arm)) = self.arm
                && at == seen.len()
            {
                self.inner.schedule(arm);
            }
        }
        self.inner.write(key, write)
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

struct Enrolled {
    live: bool,
    seen: Vec<Vec<u8>>,
    writes: usize,
    label: Option<Label>,
    readiness: Option<Readiness>,
}

fn enroll_through(
    store: &crate::storage::store::sim::Shared,
    device: &Media,
    arm: Option<(usize, crate::storage::store::sim::Arm)>,
) -> Enrolled {
    use crate::host::recover_reach_tests::{recovered, tenure};
    use crate::host::serve::tests::turns;
    let arena = arena_with(16, 9);
    let (recovery, control) = recovered(store, (device, true), &arena);
    let tenure = tenure(recovery);
    assert!(
        tenure.enrolled.is_some(),
        "premise: the fresh sequence's read"
    );
    let seen = Rc::default();
    let watch = AtShardWrites {
        inner: store.clone(),
        media: Rc::clone(device),
        seen: Rc::clone(&seen),
        arm,
    };
    let mut client =
        crate::storage::store::Client::open(watch, crate::storage::store::sim::MemLog::default())
            .expect("a client");
    let mut renewal = Renewal::new(&mut client);
    let storage = storage(1);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let gate = HostGate::qualified();
    let brought = inline(|| {
        crate::host::serve::bring_up(
            (&gate, &Source::INITIAL),
            tenure,
            attachment(&storage),
            endpoint(&wire, &receive),
            &mut budget,
            Some(&mut renewal),
            turns(&control),
            crate::host::serve::tests::unread(&crate::host::link::Link::default()),
        )
    });
    let (live, readiness) = match brought {
        Ok(owner) => (
            owner.readiness() == Readiness::Live,
            Some(owner.readiness()),
        ),
        Err(unbrought) => {
            assert!(
                matches!(unbrought.exit, Exit::Held { .. }),
                "{:?}",
                unbrought.exit
            );
            let readiness = match &unbrought.custody {
                crate::host::serve::Custody::Owner(owner) => Some(owner.readiness()),
                _ => None,
            };
            (false, readiness)
        }
    };
    Enrolled {
        live,
        seen: seen.take(),
        writes: control.accepted(Operation::Write),
        label: shard_now(store).1.label,
        readiness,
    }
}

fn both_roots(at: &[u8], end: &[u8], blank: &[u8]) -> bool {
    let slot = ROOT_SLOTS / 2;
    at[..ROOT_SLOTS] == end[..ROOT_SLOTS]
        && at[..slot] != blank[..slot]
        && at[slot..ROOT_SLOTS] != blank[slot..ROOT_SLOTS]
}

fn store_copy(store: &crate::storage::store::sim::Shared) -> crate::storage::store::sim::Shared {
    crate::storage::store::sim::Shared(Rc::new(std::cell::RefCell::new(store.0.borrow().clone())))
}

fn rerun(store: &crate::storage::store::sim::Shared, device: &Media) -> Run {
    use crate::host::recover_reach_tests::{recovered, tenure};
    let store = store_copy(store);
    let arena = arena_with(16, 9);
    let (recovery, control) = recovered(&store, (device, true), &arena);
    live_from(tenure(recovery), &control, &store)
}

fn single_store() -> crate::storage::store::sim::Shared {
    use crate::failover::records::Reach;
    use crate::failover::single_reach::tests::{first_generation, fresh_store, single};
    fresh_store(single(
        first_generation(crate::failover::fresh::tests::shard_record(0)),
        Reach::Instance,
    ))
}

#[test]
fn a_driven_enrollment_writes_its_label_pending_over_blank_roots_and_commits_it_over_both_roots() {
    let store = single_store();
    let device = media(MEDIA);
    let blank = device.borrow().clone();
    let enrolled = enroll_through(&store, &device, None);
    assert!(enrolled.live, "premise: the enrollment reaches Live");
    assert_eq!(enrolled.seen.len(), 2, "the pending write and the commit");
    let end = device.borrow().clone();
    assert_eq!(
        enrolled.seen[0][..],
        blank[..ROOT_SLOTS],
        "the pending write precedes every RESET root"
    );
    assert!(
        both_roots(&enrolled.seen[1], &end, &blank),
        "the commit follows both RESET roots"
    );
    let mut first_only = end.clone();
    first_only[ROOT_SLOTS / 2..ROOT_SLOTS].copy_from_slice(&blank[ROOT_SLOTS / 2..ROOT_SLOTS]);
    assert!(
        !both_roots(&first_only, &end, &blank) && !both_roots(&enrolled.seen[0], &end, &blank),
        "control: a commit sent behind one root or none fails the check"
    );
    assert_eq!(
        enrolled.label.map(|label| label.state),
        Some(LabelState::Committed)
    );
    assert_eq!(
        crate::storage::volume_fixture::root_formats(&device, 4096),
        [enrolled.label.map(|label| label.id); 2],
        "each RESET root decodes to the committed label's ID"
    );
}

#[test]
fn an_unanswered_label_write_is_rerun_on_the_same_store_as_its_cut_states() {
    use crate::storage::store::sim::Arm;
    for commit in [true, false] {
        let store = single_store();
        let device = media(MEDIA);
        let cut = enroll_through(&store, &device, Some((1, Arm::Timeout { commit })));
        assert!(!cut.live, "{commit}: the bring-up holds");
        assert_eq!(
            cut.writes, 0,
            "{commit}: no device write behind the pending write"
        );
        let pending = cut.label.filter(|_| commit);
        assert_eq!(
            cut.label.map(|label| label.state),
            commit.then_some(LabelState::Pending),
            "{commit}: the pending write applied only when its arm commits"
        );
        let own = enrolled(&rerun(&store, &cut_with(&device, None)));
        assert_ne!(Some(own), pending.map(|label| label.id), "{commit}");
        let blank = enrolled(&rerun(&store, &media(MEDIA)));
        assert_ne!(Some(blank), pending.map(|label| label.id), "{commit}");
        let other = other_device();
        let run = unchanged(&other, || rerun(&store, &other));
        assert_eq!(run.outcome, MetadataOutcome::OtherDevice, "{commit}");
        assert!(device_refused(&run), "{commit}: {run:?}");
    }
    for commit in [true, false] {
        let store = single_store();
        let device = media(MEDIA);
        let cut = enroll_through(&store, &device, Some((2, Arm::Timeout { commit })));
        assert!(!cut.live, "{commit}: the bring-up holds short of Live");
        assert_eq!(
            (cut.writes, cut.readiness),
            (2, Some(Readiness::Loaded)),
            "{commit}: the two RESET roots, and the held owner loaded short of replay"
        );
        let label = cut.label.expect("the pending label");
        let state = if commit {
            LabelState::Committed
        } else {
            LabelState::Pending
        };
        assert_eq!(label.state, state, "{commit}");
        let own = enrolled(&rerun(&store, &cut_with(&device, None)));
        assert_eq!(own, label.id, "{commit}: the own device keeps its ID");
        let blank = media(MEDIA);
        if commit {
            let run = unchanged(&blank, || rerun(&store, &blank));
            assert_eq!(run.outcome, MetadataOutcome::BlankDevice, "{run:?}");
            assert!(device_refused(&run), "{run:?}");
        } else {
            assert_ne!(enrolled(&rerun(&store, &blank)), label.id);
        }
        let other = other_device();
        let run = unchanged(&other, || rerun(&store, &other));
        assert_eq!(run.outcome, MetadataOutcome::OtherDevice, "{commit}");
        assert!(device_refused(&run), "{commit}: {run:?}");
    }
    for write in [1, 2] {
        use crate::host::recover_reach_tests::{recovered, tenure};
        let store = single_store();
        let device = media(MEDIA);
        let cut = enroll_through(&store, &device, Some((write, Arm::Hold)));
        assert!(!cut.live, "{write}: the bring-up holds on its parked write");
        assert_eq!(
            (cut.label.map(|label| label.state), cut.writes),
            [(None, 0), (Some(LabelState::Pending), 2)][write - 1],
            "{write}: the parked write is unapplied"
        );
        let store = store_copy(&store);
        let own = cut_with(&device, None);
        let arena = arena_with(16, 9);
        let (recovery, control) = recovered(&store, (&own, true), &arena);
        assert_eq!(
            store.release(),
            [Outcome::NotCommitted(Refusal::Condition)],
            "{write}: the parked write lands behind the restart's bump and loses its condition"
        );
        assert_eq!(
            shard_now(&store).1.label,
            cut.label,
            "{write}: the label stands as the cut left it"
        );
        let id = enrolled(&live_from(tenure(recovery), &control, &store));
        if let Some(pending) = cut.label {
            assert_eq!(id, pending.id, "the own device keeps its ID");
        }
    }
}

fn production_tokens(text: &str) -> Vec<&str> {
    let tokens = crate::oracle::guard_tests::tokens(text);
    let mut kept = Vec::new();
    let mut at = 0;
    while at < tokens.len() {
        match test_module_len(&tokens[at..]) {
            Some(len) => at += len,
            None => {
                kept.push(tokens[at]);
                at += 1;
            }
        }
    }
    kept
}

fn closed(tokens: &[&str], open: usize, (left, right): (&str, &str)) -> Option<usize> {
    let mut depth = 0_usize;
    for (at, token) in tokens.iter().enumerate().skip(open) {
        if *token == left {
            depth += 1;
        } else if *token == right {
            depth = depth.checked_sub(1)?;
            if depth == 0 {
                return Some(at + 1);
            }
        }
    }
    None
}

fn test_module_len(rest: &[&str]) -> Option<usize> {
    if !rest.starts_with(&["#", "[", "cfg", "(", "test", ")", "]"]) {
        return None;
    }
    let mut at = 7;
    while rest.get(at) == Some(&"#") {
        at = closed(rest, at + 1, ("[", "]"))?;
    }
    if rest.get(at) == Some(&"pub") {
        at += 1;
        if rest.get(at) == Some(&"(") {
            at = closed(rest, at, ("(", ")"))?;
        }
    }
    if rest.get(at) != Some(&"mod") {
        return None;
    }
    match *rest.get(at + 2)? {
        ";" => Some(at + 3),
        "{" => closed(rest, at + 2, ("{", "}")),
        _ => None,
    }
}

const PLANTED_WITNESS: &str = "    #[cfg(test)]\n    pub(crate) fn planted(read: Read<ShardRecord>) -> Self {\n        Self(read)\n    }";

fn witness_minting(client: &str) -> Result<(), String> {
    if !client.contains("pub struct Enrolled(Read<ShardRecord>);") {
        return Err("the witness's read is private to the store client".to_owned());
    }
    let named = client.matches("Enrolled(").count() + client.matches("map(Enrolled)").count();
    if named != 5 {
        return Err(format!(
            "{named} constructions of Enrolled by name, against 5"
        ));
    }
    let code = crate::oracle::guard_tests::tokens(client);
    let braced = (code.windows(3))
        .filter(|window| matches!(window, ["Enrolled", "{", "0"]))
        .count();
    if braced != 0 {
        return Err(format!("{braced} braced constructions of Enrolled by name"));
    }
    let blocks = client.matches("impl Enrolled {").count();
    let traits = (client.lines())
        .filter(|line| line.starts_with("impl") && line.contains(" for Enrolled"))
        .count();
    if (blocks, traits) != (1, 0) {
        return Err(format!(
            "{blocks} impl Enrolled blocks and {traits} trait implementations, against 1 and 0"
        ));
    }
    let start = client
        .find("impl Enrolled {")
        .ok_or("no impl Enrolled block")?;
    let end = (client[start..].find("\n}\n")).ok_or("an impl Enrolled block with no end")?;
    let block = &client[start..start + end];
    let selves = block.matches("Self(").count();
    if selves != 1 {
        return Err(format!(
            "{selves} Self( constructions in impl Enrolled, against 1"
        ));
    }
    let code = crate::oracle::guard_tests::tokens(block);
    let values = (code.windows(2))
        .filter(|window| window[0] != ">" && window[1] == "Self")
        .count();
    if values != 1 {
        return Err(format!(
            "{values} uses of Self as a value in impl Enrolled, against 1"
        ));
    }
    if !block.contains(PLANTED_WITNESS) {
        return Err("the store client's planted constructor is the test build's".to_owned());
    }
    Ok(())
}

#[test]
fn only_an_acknowledged_write_mints_the_witness_and_an_enrollment_is_made_from_a_witness_alone() {
    use crate::oracle::guard_tests::{test_source, workspace};
    let sources: Vec<(&str, &str)> = (workspace().iter())
        .filter(|(path, _)| !test_source(path))
        .filter_map(|(path, text)| Some((path.strip_prefix("crates/kestrike/src/")?, &**text)))
        .collect();
    assert!(sources.len() > 100, "premise: the crate's sources are read");
    let planted = "struct Held {\n    #[cfg(test)]\n    seen: bool,\n}\nmod live {\n    fn a() { label_pending(); }\n}\n#[cfg(test)]\nmod tests {\n    fn b() { label_commit(); { } }\n}\nfn c() { label_committed(); }\n#[cfg(test)]\n#[path = \"x.rs\"]\npub(crate) mod more;\nfn d() { label_pending(); }\n";
    let kept = production_tokens(planted);
    let kept = |word: &str| kept.iter().filter(|token| **token == word).count();
    assert_eq!(
        (
            kept("label_pending"),
            kept("label_commit"),
            kept("label_committed")
        ),
        (2, 0, 1),
        "control: a test-only field skips nothing, and each test module is skipped to its own end"
    );
    let source = |path: &str| {
        let found = sources.iter().find(|(name, _)| *name == path);
        found.expect("the source file").1
    };
    let client = source("storage/store/client.rs");
    witness_minting(client).unwrap_or_else(|error| panic!("{error}"));
    let attribute = "    #[cfg(test)]\n    pub(crate) fn planted(read: Read<ShardRecord>) -> Self {\n        Self(read)";
    let unattributed = client.replacen(attribute, &attribute["    #[cfg(test)]\n".len()..], 1);
    assert_ne!(
        unattributed, client,
        "premise: the control takes the attribute off"
    );
    assert!(
        witness_minting(&unattributed).is_err(),
        "control: the planted constructor without the test build's attribute fails the check"
    );
    for built in [
        "Self(read)",
        "Self { 0: read }",
        "Enrolled { 0: read }",
        "Some(read).map(Self).unwrap()",
    ] {
        let mint = format!(
            "impl Enrolled {{\n    pub(crate) fn mint(read: Read<ShardRecord>) -> Self {{\n        {built}\n    }}\n\n"
        );
        let minted = client.replacen("impl Enrolled {\n", &mint, 1);
        assert_ne!(minted, client, "premise: the control adds a constructor");
        assert!(
            witness_minting(&minted).is_err(),
            "control: a second constructor that builds the witness as {built} fails the check"
        );
    }
    let recover = source("host/recover.rs");
    assert!(
        recover.contains("pub(crate) struct Enrollment(Enrolled);")
            && recover.contains("pub(crate) fn of(enrolled: Enrolled) -> Self {"),
        "an enrollment holds a witness and is made from one"
    );
    assert!(
        recover.contains(
            "    #[cfg(test)]\n    pub(crate) fn planted(read: Read<ShardRecord>) -> Self {"
        ),
        "the planted constructor is the test build's"
    );
    let renewal = source("host/renewal.rs");
    assert_eq!(renewal.matches("fn enroll(").count(), 1);
    assert!(
        renewal.contains(
            "pub(crate) fn enroll(&mut self, enrollment: Option<super::recover::Enrollment>) {"
        ),
        "the handle enrolls an Enrollment alone"
    );
    for &(name, text) in &sources {
        let code = production_tokens(text);
        let named = ["label_pending", "label_commit", "label_committed"]
            .map(|word| code.iter().filter(|token| **token == word).count());
        let expected = [
            ("host/renewal.rs", [1, 1, 0]),
            ("storage/store/client.rs", [3, 1, 2]),
            ("failover/flip.rs", [1, 0, 1]),
            ("failover/flip_kani.rs", [2, 0, 2]),
        ]
        .iter()
        .find(|(file, _)| name == *file)
        .map_or([0; 3], |&(_, count)| count);
        assert_eq!(
            named, expected,
            "{name}: the tokens label_pending, label_commit and label_committed outside comments and test modules"
        );
        if name != "storage/store/client.rs" {
            assert!(
                !text.contains("Enrolled(") && !text.contains("map(Enrolled)"),
                "{name}: a witness is minted in the store client alone"
            );
        }
        assert!(
            !text.contains("Enrollment::planted"),
            "{name}: the planted enrollment is the test build's"
        );
        let planted = ["host/recover.rs", "failover/single_reach.rs"]
            .iter()
            .filter(|file| name == **file)
            .count();
        assert_eq!(
            text.matches("Enrolled::planted").count(),
            planted,
            "{name}: the planted witness is reached from the planted enrollment and the planted bump alone"
        );
    }
}

#[path = "serve_generation_tests.rs"]
pub(crate) mod generation_tests;
