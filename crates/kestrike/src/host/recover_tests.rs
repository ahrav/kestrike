use super::cause::Cause;
use super::fencer::{Fencer, Release};
use super::fencer_tests::{commands, connected, fencer_of, shared_table, stop};
use super::inputs::peers;
use super::inputs_tests::{inputs_of, inputs_over};
use super::recover::{
    Reached, Recovery, Role, Sources, Tenure, fresh_exit, fresh_rerun_status, held_status, recover,
    restart_exit, role, uncompletable, uncompletable_status,
};
use super::time_namespace::{PROC_TIME_INIT_INO, Refused, Source};
use super::{Exit, HostGate, Inputs, Refusal, Rerun};
use crate::failover::admission::AdmissionError;
use crate::failover::attachments::Peer;
use crate::failover::fresh::tests::{self as fresh_tests, registrant};
use crate::failover::fresh::{self, LocalRecords, Refusals};
use crate::failover::identity::Key as ReservationKey;
use crate::failover::poll::Holder;
use crate::failover::record::LocalRecord;
use crate::failover::records::CodecError;
use crate::failover::records::{Record, ShardRecord, VolumeId, VolumeRecord, VolumeState};
use crate::failover::report::{
    RecoveryCheck, RecoveryKind, RecoveryNext, RecoveryRefusal, RecoveryStatus,
};
use crate::failover::restart::tests::{host as owner_host, shard_record, store, volume_id};
use crate::failover::restart::tests::{own, shard_now};
use crate::failover::restart::{self as restart_seq, Check, Local, LocalSource};
use crate::failover::retire::Target;
use crate::failover::single_reach::tests::execution_bytes;
use crate::failover::single_reach::{HoldRecords, HoldSource};
use crate::failover::takeover::tests::{
    b_host, b_pair, c_host, c_pair, holder_of, holder_on, instance_of, lineage, with_c,
    with_c_and_b,
};
use crate::net::ownership::session_of;
use crate::storage::BufferArena;
use crate::storage::PoolKind;
use crate::storage::device::connect::Connected;
use crate::storage::device::sim::SimControl;
use crate::storage::gate_fixture::{
    Control, GEOMETRY_UNWINDS, LIMITS_UNWIND_BEHIND, Reserving, ZeroClock, arena_with, foreign,
};
use crate::storage::gate_fixture::{Ticking, limits};
use crate::storage::page_coverage::{FenceRefused, FencingRefusal, Withdraw};
use crate::storage::store::sim::{Arm, MemLog, Recorder, Shared};
use crate::storage::store::{Client, Key, StoreError};
use crate::storage::store_tests::{client, shard};
use crate::storage::test_platform::TestPlatform;
use crate::storage::{Bomb, Dropped};

/// A client over `store` and the recorder of every request it issues.
fn traced_client(store: &Shared) -> (Client<Recorder, MemLog>, Recorder) {
    let recorder = Recorder::new(store);
    let client = Client::open(recorder.clone(), MemLog::default()).unwrap();
    (client, recorder)
}

/// The role `holder` reads from `store`, with every store request in issue order as `(write, key)`.
fn traced_role(store: &Shared, holder: &Holder) -> (Result<Role, StoreError>, Vec<(bool, Key)>) {
    let (mut client, recorder) = traced_client(store);
    let role = role(&mut client, shard(), holder);
    (role, super::wait_tests::keyed(&recorder))
}

/// When the volume read succeeds, `role` issues exactly two requests: the volume read followed by the shard read
/// (READ-ORDER, ROLE-LICENSES-NOTHING).
pub(super) fn two_reads() -> Vec<(bool, Key)> {
    reads_of(volume_id())
}

/// The two requests of a role read for the host of `volume`: its volume read followed by the shard read.
pub(super) fn reads_of(volume: crate::failover::records::VolumeId) -> Vec<(bool, Key)> {
    vec![(false, Key::Volume(volume)), (false, Key::Shard(shard()))]
}

/// A, the owner, holds `Restart` at `E > 0`, `E = 1` included, and `Fresh` at `E = 0`, on a volume record in state
/// active and in state fresh, as the flip leaves it; C, the owner a takeover made, holds `Restart` though A attached
/// first; C, the record's standby, holds `Standby` at the record's `(g, owner, E)`; B's attachment and enrollment alone
/// yield `Unnamed`. Each tested role resolution issues exactly two requests: the volume read followed by the shard
/// read.
#[test]
fn the_records_name_each_role_with_two_reads_and_no_write() {
    let named = ShardRecord {
        standby: Some(c_host()),
        ..shard_record(4)
    };
    let taken = ShardRecord {
        owner: c_host(),
        ..shard_record(5)
    };
    let flipped = VolumeRecord {
        state: VolumeState::Fresh,
        ..with_c_and_b()
    };
    let flipped_c = flipped.clone();
    let cases = [
        (shard_record(4), with_c_and_b(), owner_host(), Role::Restart),
        (shard_record(1), with_c_and_b(), owner_host(), Role::Restart),
        (shard_record(0), with_c_and_b(), owner_host(), Role::Fresh),
        (
            shard_record(1),
            flipped.clone(),
            owner_host(),
            Role::Restart,
        ),
        (shard_record(0), flipped, owner_host(), Role::Fresh),
        (taken, with_c_and_b(), c_host(), Role::Restart),
        (
            named,
            with_c_and_b(),
            c_host(),
            Role::Standby {
                target: Target::of(&named),
            },
        ),
        (named, with_c_and_b(), b_host(), Role::Unnamed),
        (
            named,
            flipped_c,
            c_host(),
            Role::Standby {
                target: Target::of(&named),
            },
        ),
    ];
    for (record, volume, host, expected) in cases {
        let store = store(record, volume);
        let (read, calls) = traced_role(&store, &holder_of(host));
        assert_eq!(read, Ok(expected), "{host:?} {record:?}");
        assert_eq!(calls, two_reads(), "{host:?}");
    }
}

/// The host of a spare the shard record names, on a volume in state fresh, reads `Unnamed` before the flip and `Fresh`
/// once the flip names it owner of that volume at `E = 0`, each with the volume read followed by the shard read.
#[test]
fn a_named_spare_reads_unnamed_until_the_flip_names_it_owner() {
    let spare = VolumeRecord {
        state: VolumeState::Fresh,
        ..with_c_and_b()
    };
    let named = ShardRecord {
        active: VolumeId::new("vol-0c").unwrap(),
        spare: Some((volume_id(), b_host())),
        ..shard_record(4)
    };
    let flipped = ShardRecord {
        owner: b_host(),
        spare: None,
        ..shard_record(0)
    };
    for (record, expected) in [(named, Role::Unnamed), (flipped, Role::Fresh)] {
        let store = store(record, spare.clone());
        let (read, calls) = traced_role(&store, &holder_of(b_host()));
        assert_eq!(read, Ok(expected), "{record:?}");
        assert_eq!(calls, two_reads(), "{record:?}");
    }
}

/// A retired or deleted volume record reads `Retired` for the owner whether the shard record still names it active
/// or names another active volume: the volume state takes precedence over shard ownership. A volume record in state
/// active under a shard record that names another active volume reads `Retired` too (`flip::volume_state`). A volume
/// in state fresh or provisioning that the shard record does not name active, a spare's, reads `Unnamed`, for the
/// former owner and for the host the record names standby alike.
#[test]
fn a_retired_or_unnamed_volume_starts_no_sequence() {
    let elsewhere = ShardRecord {
        active: VolumeId::new("vol-0c").unwrap(),
        standby: Some(c_host()),
        ..shard_record(4)
    };
    for state in [VolumeState::Retired, VolumeState::Deleted] {
        let retired = VolumeRecord {
            state,
            ..lineage(&[(c_host(), c_pair())])
        };
        for record in [shard_record(4), elsewhere] {
            let store = store(record, retired.clone());
            let (read, calls) = traced_role(&store, &holder_of(owner_host()));
            assert_eq!(read, Ok(Role::Retired), "{state:?} {record:?}");
            assert_eq!(calls, two_reads(), "{state:?}");
        }
    }
    let displaced = lineage(&[(c_host(), c_pair())]);
    let spare = |state| VolumeRecord {
        state,
        ..displaced.clone()
    };
    for (volume, host, expected) in [
        (displaced.clone(), owner_host(), Role::Retired),
        (displaced.clone(), c_host(), Role::Retired),
        (spare(VolumeState::Fresh), owner_host(), Role::Unnamed),
        (spare(VolumeState::Fresh), c_host(), Role::Unnamed),
        (
            spare(VolumeState::Provisioning),
            owner_host(),
            Role::Unnamed,
        ),
        (spare(VolumeState::Provisioning), c_host(), Role::Unnamed),
    ] {
        let state = volume.state;
        let store = store(elsewhere, volume);
        let (read, calls) = traced_role(&store, &holder_of(host));
        assert_eq!(read, Ok(expected), "{state:?} {host:?}");
        assert_eq!(calls, two_reads(), "{state:?} {host:?}");
    }
}

/// `role` returns the first read error, after one request for a volume read failure or two for a shard read
/// failure; both paths issue reads alone. A missing volume record returns `Absent` after its one request, and a
/// missing shard record returns `Absent` after both.
#[test]
fn a_failed_read_returns_the_store_error_and_no_role() {
    let store = store(shard_record(4), with_c_and_b());
    store.schedule(Arm::Unavailable);
    let (read, calls) = traced_role(&store, &holder_of(owner_host()));
    assert_eq!(read, Err(StoreError::Unavailable));
    assert_eq!(calls, two_reads()[..1]);

    store.schedule(Arm::Pass);
    store.schedule(Arm::Unavailable);
    let (read, calls) = traced_role(&store, &holder_of(owner_host()));
    assert_eq!(read, Err(StoreError::Unavailable));
    assert_eq!(calls, two_reads());

    let (read, calls) = traced_role(&Shared::new(), &holder_of(owner_host()));
    assert_eq!(read, Err(StoreError::Absent));
    assert_eq!(calls, two_reads()[..1]);

    let unsharded = Shared::new();
    client(&unsharded)
        .create(Key::Volume(volume_id()), with_c_and_b())
        .unwrap();
    let (read, calls) = traced_role(&unsharded, &holder_of(owner_host()));
    assert_eq!(read, Err(StoreError::Absent));
    assert_eq!(calls, two_reads());
}

pub(super) fn inputs() -> Inputs {
    let fixed = inputs_of(owner_host());
    let window = crate::failover::single_reach::WINDOW_MAX_US;
    let bounds = crate::storage::gate_fixture::bounds_with(limits(), window, 0);
    Inputs::new(fixed.shard(), *fixed.holder(), bounds, limits(), 4).unwrap()
}

/// The fresh path's own pair, [`fresh_tests::own`]: its local record holds the key of the owner's attach, entry 0
/// of the fresh volume (KEY-PER-ATTACH). A restart over the restart fixtures issues as their [`own`] pair.
pub(super) fn fresh_own() -> crate::failover::evidence::Pair {
    fresh_tests::own()
}

/// The shared reservation with this host's pair holding and C's recorded pair registered.
pub(super) fn own_holds() -> Control {
    shared_table(vec![
        registrant(own(), 1, true),
        registrant(c_pair(), 2, false),
    ])
}

/// The host a test recovery runs as: its host, its pair and the local record its restart finds.
#[derive(Clone, Copy)]
pub(crate) struct Identity {
    pub(crate) host: crate::failover::records::Host,
    pub(crate) pair: crate::failover::evidence::Pair,
    pub(crate) local: fn() -> LocalRecord,
}

impl Identity {
    /// The restart fixtures' owner, `A`.
    pub(crate) fn owner() -> Self {
        Self {
            host: owner_host(),
            pair: own(),
            local: crate::failover::assignment_tests::record,
        }
    }

    /// `C`, the warm volume's named standby and recorded second attach.
    pub(crate) fn standby() -> Self {
        Self {
            host: crate::failover::takeover::tests::c_host(),
            pair: crate::failover::takeover::tests::c_pair(),
            local: crate::failover::takeover::tests::c_record,
        }
    }

    /// `B`, a third host that tests attach and enroll on the warm volume beside `A` and `C`.
    pub(crate) fn third() -> Self {
        Self {
            host: crate::failover::takeover::tests::b_host(),
            pair: crate::failover::takeover::tests::b_pair(),
            local: crate::failover::takeover::tests::b_record,
        }
    }
}

/// The same-host restart of `identity` through a fencer over `disk`, with `serving` as its serving clock.
pub(crate) fn restarted_as<'a>(
    identity: Identity,
    store: &Shared,
    device: (
        Reserving,
        &'a BufferArena<TestPlatform>,
        &'a dyn crate::storage::ServingClock,
    ),
    serving: Box<dyn crate::storage::ServingClock>,
) -> Recovery<'a, TestPlatform, Reserving> {
    let mut attempts = RecoveryStatus::NO_ATTEMPT;
    restarted_over(
        identity,
        (store.clone(), reached_over(store)),
        device,
        serving,
        &mut attempts,
    )
}

/// [`restarted_as`] whose store client reaches the store through `store`, as an incarnation that starts at turn
/// time zero and marks `attempts`, the volume's recovery status.
pub(crate) fn restarted_over<'a, S: crate::storage::store::Store>(
    identity: Identity,
    (store, reached): (S, Reached),
    device: (
        Reserving,
        &'a BufferArena<TestPlatform>,
        &'a dyn crate::storage::ServingClock,
    ),
    serving: Box<dyn crate::storage::ServingClock>,
    attempts: &mut RecoveryStatus,
) -> Recovery<'a, TestPlatform, Reserving> {
    let mut client = Client::open(store, MemLog::default()).unwrap();
    restarted_through(identity, (&mut client, reached), device, serving, attempts)
}

/// The caller can inspect `client`'s watermark and log after recovery returns.
pub(crate) fn restarted_through<'a, S, L>(
    identity: Identity,
    (client, reached): (&mut Client<S, L>, Reached),
    (disk, arena, clock): (
        Reserving,
        &'a BufferArena<TestPlatform>,
        &'a dyn crate::storage::ServingClock,
    ),
    serving: Box<dyn crate::storage::ServingClock>,
    attempts: &mut RecoveryStatus,
) -> Recovery<'a, TestPlatform, Reserving>
where
    S: crate::storage::store::Store,
    L: crate::storage::store::WatermarkLog,
{
    let log = fresh_tests::Log::default();
    let held = (identity.local)();
    let volume = VolumeId::new(&held.binding().volume).unwrap();
    let holder = holder_on(volume, identity.host, instance_of(identity.host));
    let mut local = fresh_tests::holding(&log, held);
    let fencer = fencer_of(disk, identity.pair, arena, clock);
    recover(
        (&HostGate::qualified(), &Source::INITIAL),
        (Role::Restart, reached),
        (&inputs_over(holder), &[]),
        Sources {
            client,
            local: &mut local,
            plane: &mut fresh_tests::plane(),
            refusals: &mut Refusals::default(),
        },
        fencer,
        serving,
        (attempts, 0),
    )
}

/// `recover` of `role` through a fencer over `disk`. A restart finds the restart fixture's local record; the fresh
/// path persists the fresh fixture's, under the key of the owner's attach entry (KEY-PER-ATTACH), and lists the own
/// attachment. A fresh role's `disk` carries [`fresh_tests::own`]. The incarnation starts at turn time zero over a
/// recovery status of its own.
pub(super) fn recovered<'a>(
    role: Role,
    store: &Shared,
    disk: Reserving,
    arena: &'a BufferArena<TestPlatform>,
    clock: &'a dyn crate::storage::ServingClock,
) -> Recovery<'a, TestPlatform, Reserving> {
    let mut attempts = RecoveryStatus::NO_ATTEMPT;
    let serving = Box::new(ZeroClock);
    recovered_on(role, store, disk, arena, clock, serving, (&mut attempts, 0))
}

/// [`recovered`] whose tenure reads `serving` as its serving clock, as an incarnation that starts at turn time
/// `now_us` and marks `attempts`, the volume's recovery status.
pub(super) fn recovered_on<'a>(
    role: Role,
    store: &Shared,
    disk: Reserving,
    arena: &'a BufferArena<TestPlatform>,
    clock: &'a dyn crate::storage::ServingClock,
    serving: Box<dyn crate::storage::ServingClock>,
    (attempts, now_us): (&mut RecoveryStatus, u64),
) -> Recovery<'a, TestPlatform, Reserving> {
    let (device, marks) = ((disk, arena, clock), (attempts, now_us));
    recovered_through(role, (store, &mut client(store)), device, serving, marks)
}

/// Recovery sends store requests through `client`; `store` supplies the role's pair and selector.
fn recovered_through<'a, S: crate::storage::store::Store>(
    role: Role,
    (store, client): (&Shared, &mut Client<S, MemLog>),
    (disk, arena, clock): (
        Reserving,
        &'a BufferArena<TestPlatform>,
        &'a dyn crate::storage::ServingClock,
    ),
    serving: Box<dyn crate::storage::ServingClock>,
    (attempts, now_us): (&mut RecoveryStatus, u64),
) -> Recovery<'a, TestPlatform, Reserving> {
    let log = fresh_tests::Log::default();
    let pair = role_pair(role, store);
    let mut local = match role {
        Role::Fresh => fresh_tests::records(&log),
        _ if pair == fresh_tests::own() => fresh_tests::holding(&log, fresh_tests::local_record()),
        _ => restart_local(&log),
    };
    let fencer = fencer_of(disk, pair, arena, clock);
    recover(
        (&HostGate::qualified(), &Source::INITIAL),
        (role, reached_over(store)),
        (&inputs(), &[]),
        Sources {
            client,
            local: &mut local,
            plane: &mut fresh_tests::plane(),
            refusals: &mut Refusals::default(),
        },
        fencer,
        serving,
        (attempts, now_us),
    )
}

pub(super) fn tenure(
    recovery: Recovery<'_, TestPlatform, Reserving>,
) -> Tenure<'_, TestPlatform, Reserving> {
    match recovery {
        Recovery::Tenure(tenure) => *tenure,
        Recovery::Ended(ended) => panic!("the sequence ended {:?}", ended.exit),
        Recovery::Waits => panic!("the role waits"),
    }
}

/// What a recovery that acquired no tenure ended with, and its sequence's refusal class as a status reads it: the
/// check and the next step.
pub(super) fn ended_with_class(
    recovery: Recovery<'_, TestPlatform, Reserving>,
) -> (Exit, Release<'_, Reserving>, Option<Class>) {
    match recovery {
        Recovery::Ended(ended) => (ended.exit, ended.device, class_of(ended.refusal)),
        Recovery::Tenure(_) => panic!("a refusal built a tenure"),
        Recovery::Waits => panic!("the role waits"),
    }
}

/// A refusal's class as a status reads it: the check that refused and the next step.
pub(super) type Class = (RecoveryCheck, RecoveryNext);

/// The check and the next step a status reads for `refusal`, `None` for no refusal.
pub(super) fn class_of(refusal: Option<RecoveryRefusal>) -> Option<Class> {
    let mut status = RecoveryStatus::NO_ATTEMPT;
    status.start(RecoveryKind::Restart, 0);
    status.refuse(refusal?);
    let recovery = status.recovery(0);
    Some((
        recovery.check.expect("a refused status names its check"),
        recovery.next.expect("a refused status names its next step"),
    ))
}

/// What a recovery that acquired no tenure ended with.
pub(super) fn ended(
    recovery: Recovery<'_, TestPlatform, Reserving>,
) -> (Exit, Release<'_, Reserving>) {
    match recovery {
        Recovery::Ended(ended) => (ended.exit, ended.device),
        Recovery::Tenure(_) => panic!("a refusal built a tenure"),
        Recovery::Waits => panic!("the role waits"),
    }
}

pub(super) fn driver(registry: &Control) -> (Reserving, SimControl) {
    super::fencer_tests::host(registry, own(), 1)
}

/// A driver over `registry` for the fresh path's pair.
fn fresh_driver(registry: &Control) -> (Reserving, SimControl) {
    super::fencer_tests::host(registry, fresh_tests::own(), 1)
}

/// The selector the role read's record gives over `store`, read without consuming the store's scheduled arms. A store
/// whose shard record is absent or fails to decode returns no record to select by, so the selector is
/// [`Reached::unread`], and the reservation sequence's own first read then reports the store's state.
pub(crate) fn reached_over(store: &Shared) -> Reached {
    let stored = store
        .0
        .borrow()
        .current(&Key::Shard(shard()))
        .and_then(|current| ShardRecord::decode(&current.value).ok());
    stored.map_or_else(Reached::unread, |record| {
        Reached::of(&record, execution_bytes())
    })
}

/// The pair `role`'s owner issues as over `store`: a fresh role's is the fresh fixture's, and a restart's is the
/// fresh fixture's when the active volume record records that pair for the owner, as a fresh tenure's enrollment
/// leaves it (KEY-PER-ATTACH), and the restart fixture's otherwise. The read leaves the store's scheduled arms.
pub(crate) fn role_pair(role: Role, store: &Shared) -> crate::failover::evidence::Pair {
    let stored = |key: Key| Some(store.0.borrow().current(&key)?.value.clone());
    let fresh_owner = (stored(Key::Shard(shard())))
        .and_then(|bytes| ShardRecord::decode(&bytes).ok())
        .and_then(|record| stored(Key::Volume(record.active)))
        .and_then(|bytes| VolumeRecord::decode(&bytes).ok())
        .is_some_and(|volume| volume.enrolled(owner_host()) == Some(fresh_tests::own()));
    if role == Role::Fresh || fresh_owner {
        fresh_tests::own()
    } else {
        own()
    }
}

/// The restart fixture's local record, whose pair the restart fixture's volume records hold.
fn restart_local(log: &fresh_tests::Log) -> fresh_tests::Records {
    fresh_tests::holding(log, crate::failover::assignment_tests::record())
}

/// DEVICE-FAILURE-HOLD, NoEpochReuse: a bump whose reply is lost holds at the step-1 target with no device command
/// after Report #1, and returns the driver; whether the bump committed or not, the next incarnation's restart bumps
/// from the record's current `E`. `Exit::Held` retains only the recovery target; the `Ended` preserves the refusal
/// class.
#[test]
fn an_unknown_bump_holds_and_the_next_incarnation_bumps_from_the_current_e() {
    for commit in [false, true] {
        let store = store(shard_record(4), with_c());
        let registry = own_holds();
        let arena = arena_with(16, 9);
        let clock = Ticking::default();
        for arm in [Arm::Pass, Arm::Pass, Arm::Pass, Arm::Timeout { commit }] {
            store.schedule(arm);
        }
        let (exit, device, class) = ended_with_class(recovered(
            Role::Restart,
            &store,
            driver(&registry).0,
            &arena,
            &clock,
        ));
        assert_eq!(
            exit,
            Exit::Held {
                recovery: Target::of(&shard_record(4))
            },
            "commit {commit}"
        );
        assert_eq!(
            class,
            Some((RecoveryCheck::Bump, RecoveryNext::Hold)),
            "commit {commit}: the held exit's refusal class"
        );
        assert_eq!(commands(&registry), ["report"], "commit {commit}");
        assert!(matches!(device, Release::Driver(_)), "commit {commit}");
        drop(device);
        let current = shard_now(&store).attempts;
        assert_eq!(current, 4 + u32::from(commit));

        let next = tenure(recovered(
            Role::Restart,
            &store,
            driver(&registry).0,
            &arena,
            &clock,
        ));
        assert_eq!(next.authority.session().target().attempts, current + 1);
        assert_eq!(shard_now(&store).attempts, current + 1);
        assert!(
            !next.lineage(),
            "a self-preempt restart carries no lineage arm"
        );
    }
}

/// Each refusal class ends in one exit kind with no tenure: an observed unrecorded registrant requests the flip
/// (`Retire`), another owner deposes (`Deposed`), and a suffix-only record and a Report with nobody holding park
/// (`Refused`). A refusal at step 1 leaves the device untouched, one at Report #1 issues nothing after it, and
/// neither bumps `E`. A recorded holder of another host takes the lineage arm
/// (`a_recorded_holder_of_another_host_is_preempted_through_the_fencer`).
#[test]
fn each_restart_refusal_class_ends_in_one_exit_with_no_later_device_command() {
    use crate::failover::records::{Ancestry, Suffix};
    let read = Target::of(&shard_record(4));
    let suffix_only = ShardRecord {
        checkpoint: None,
        ancestry: Ancestry::new(&[Suffix {
            session: session_of(shard_record(4).generation.get() as u32, 4),
            start: 0,
            certified: 3,
            end: 3,
        }])
        .unwrap(),
        ..shard_record(4)
    };
    let deposed = ShardRecord {
        owner: c_host(),
        ..shard_record(4)
    };
    // Each row's `Ended` carries the class of the restart's own refusal: its check, and its next step, which follows
    // its flip request and its hold: a flip requested, no flip and no hold, and a hold.
    use RecoveryCheck as C;
    let (flip, stop, hold) = (RecoveryNext::Flip, RecoveryNext::Stop, RecoveryNext::Hold);
    type Row = (
        &'static str,
        ShardRecord,
        Vec<crate::failover::evidence::Registrant>,
        (Exit, Option<Class>),
        &'static [&'static str],
    );
    let rows: [Row; 4] = [
        (
            "unrecorded registrant",
            shard_record(4),
            vec![registrant(own(), 1, true), registrant(foreign(), 2, false)],
            (Exit::Retire(read), Some((C::NotHolding, flip))),
            &["report"],
        ),
        (
            "deposed",
            deposed,
            vec![registrant(own(), 1, true)],
            (Exit::Deposed, Some((C::Deposed, stop))),
            &[],
        ),
        (
            "suffix only",
            suffix_only,
            vec![registrant(own(), 1, true)],
            (
                Exit::Refused(Refusal::Restart(Check::SuffixOnly)),
                Some((C::SuffixOnly, stop)),
            ),
            &[],
        ),
        (
            "nobody holds",
            shard_record(4),
            vec![registrant(own(), 1, false), registrant(c_pair(), 2, false)],
            // The sequence holds on `Unheld`, and the exit parks it as `Refused`: the class is the sequence's own.
            (
                Exit::Refused(Refusal::Restart(Check::Unheld)),
                Some((C::Unheld, hold)),
            ),
            &["report"],
        ),
    ];
    for (row, record, entries, (expected, class), issued) in rows {
        let store = store(record, with_c());
        let registry = shared_table(entries);
        let arena = arena_with(16, 9);
        let clock = Ticking::default();
        let (exit, device, next) = ended_with_class(recovered(
            Role::Restart,
            &store,
            driver(&registry).0,
            &arena,
            &clock,
        ));
        assert_eq!(exit, expected, "{row}");
        assert_eq!(next, class, "{row}: the refusal's class");
        assert_eq!(commands(&registry), issued, "{row}");
        if issued.is_empty() {
            assert!(matches!(device, Release::Unconnected), "{row}");
        } else {
            assert!(
                matches!(device, Release::Driver(_)),
                "{row}: every command reached its terminal"
            );
        }
        assert_eq!(shard_now(&store), record, "{row}: no bump");
    }
}

#[test]
fn a_restart_over_a_chain_past_the_last_lsn_parks_with_no_bump_and_no_device_command() {
    use crate::failover::restart::tests::{past_limit, writes};
    use crate::storage::store_tests::{
        NARROW_LIMIT as LSN_LIMIT, ending_at, narrow_writer, plant_chain,
    };
    let narrow = narrow_writer();
    let store = store(shard_record(4), with_c());
    let past = ending_at(shard_record(4), LSN_LIMIT + 9);
    plant_chain(&store, &past);
    let unwritten = writes(&store);
    let registry = shared_table(vec![registrant(own(), 1, true)]);
    let arena = arena_with(16, 9);
    let clock = Ticking::default();
    let (exit, device, class) = ended_with_class(recovered(
        Role::Restart,
        &store,
        driver(&registry).0,
        &arena,
        &clock,
    ));
    assert_eq!(
        exit,
        Exit::Refused(Refusal::Restart(Check::PastLimit(past_limit(4))))
    );
    assert!(exit.parks(), "the process parks");
    assert_eq!(
        class,
        Some((RecoveryCheck::Records, RecoveryNext::Stop)),
        "the refusal's class"
    );
    assert_eq!(commands(&registry), [""; 0], "no device command");
    assert!(matches!(device, Release::Unconnected));
    assert_eq!(
        writes(&store),
        unwritten,
        "no bump and no page write is sent"
    );
    assert_eq!(shard_now(&store), past, "the record is unchanged");

    plant_chain(&store, &ending_at(shard_record(4), LSN_LIMIT + 1));
    let next = tenure(recovered(
        Role::Restart,
        &store,
        driver(&registry).0,
        &arena,
        &clock,
    ));
    assert_eq!(
        (
            next.authority.session().target().attempts,
            shard_now(&store).attempts
        ),
        (5, 5),
        "a chain that ends at the last LSN's successor bumps and acquires its tenure"
    );

    drop(narrow);
    let store = self::store(shard_record(4), with_c());
    plant_chain(&store, &past);
    let registry = shared_table(vec![registrant(own(), 1, true)]);
    let next = tenure(recovered(
        Role::Restart,
        &store,
        driver(&registry).0,
        &arena,
        &clock,
    ));
    let bumped = shard_now(&store);
    assert_eq!(
        (next.authority.session().target().attempts, bumped.attempts),
        (5, 5),
        "this build bumps the same chain and acquires its tenure"
    );
    assert_eq!(
        (bumped.version(), bumped.cut, bumped.ancestry),
        (past.version(), past.cut, past.ancestry),
        "the bump stores the chain in its wide version"
    );
    assert!(past.version() > 4, "premise: the chain is wide");
}

/// The lineage arm through the host fencer: Report #1 shows C's recorded pair holding while the record names this
/// host owner, so the restart issues the lineage preempt naming C's key, takes Report #2 with the own pair as the one
/// holder, leaves the record at the bumped `E` and returns a tenure at that `E`. The order of the bump before the
/// preempt is `own_bump_first` of `failover::restart`'s lineage tests, over one trace of the store and the device.
#[test]
fn a_recorded_holder_of_another_host_is_preempted_through_the_fencer() {
    let store = store(shard_record(4), with_c());
    let registry = shared_table(vec![
        registrant(own(), 1, false),
        registrant(c_pair(), 2, true),
    ]);
    let arena = arena_with(16, 9);
    let clock = Ticking::default();
    let tenure = tenure(recovered(
        Role::Restart,
        &store,
        driver(&registry).0,
        &arena,
        &clock,
    ));
    assert_eq!(commands(&registry), ["report", "lineage", "report"]);
    assert!(
        tenure.lineage(),
        "the tenure carries the arm for the recovery report"
    );
    let holders: Vec<_> = (registry.borrow().entries.iter())
        .filter(|entry| entry.holder)
        .map(|entry| entry.pair)
        .collect();
    assert_eq!(holders, [own()]);
    assert!(
        (registry.borrow().entries.iter()).all(|entry| entry.pair != c_pair()),
        "the preempt removed C's registration"
    );
    assert_eq!(shard_now(&store), shard_record(5));
    assert_eq!(
        tenure.authority.session().target(),
        Target::of(&shard_record(5))
    );
}

/// The own Register beside a full table through the host fencer, whose Report buffer has room for one row above
/// `N_reg`: the table lists C's recorded pair holding, `N_reg - 1` registrations under ended attaches' keys and the
/// own pair's registration, holding nothing, `N_reg + 1` rows in all. The restart reads Report #1 as the own
/// Register beside the full table, takes the lineage arm with no Register, preempts C after its own bump and returns
/// a tenure at the bumped `E` with the own pair the one holder.
#[test]
fn the_own_register_beside_a_full_table_is_read_through_the_fencer_and_the_arm_completes() {
    use crate::failover::records::{AttachmentEvent, ERA, EventKind, Host};
    let n_reg = limits().registrants();
    let mut volume = with_c();
    let mut rows = vec![registrant(own(), 1, false), registrant(c_pair(), 2, true)];
    for at in 0..u8::try_from(n_reg - 1).unwrap() {
        let seq = volume.next;
        volume.next += 1;
        let host = Host::new(owner_host().get() + 7 + u64::from(at)).unwrap();
        volume.events.push(AttachmentEvent {
            seq,
            kind: EventKind::Ended,
            host,
            era: ERA,
            instance: Some(crate::failover::sim::instance_of_host(host)),
        });
        rows.push(registrant(
            crate::failover::evidence::Pair {
                exhid: crate::failover::identity::Exhid::new([0x70 + at; 16]).unwrap(),
                key: crate::failover::records::attachment_key(seq).unwrap(),
            },
            3 + u16::from(at),
            false,
        ));
    }
    assert_eq!(rows.len(), n_reg as usize + 1);
    let store = store(shard_record(4), volume);
    let registry = shared_table(rows);
    let arena = arena_with(16, 9);
    let clock = Ticking::default();
    let tenure = tenure(recovered(
        Role::Restart,
        &store,
        driver(&registry).0,
        &arena,
        &clock,
    ));
    assert_eq!(commands(&registry), ["report", "lineage", "report"]);
    assert!(tenure.lineage());
    let entries = registry.borrow().entries.clone();
    assert_eq!(
        entries.len(),
        n_reg as usize,
        "the preempt removed C's registration"
    );
    assert!(
        entries
            .iter()
            .all(|entry| entry.holder == (entry.pair == own())),
        "the own pair alone holds"
    );
    assert_eq!(shard_now(&store), shard_record(5));
}

/// FULL-ABOVE-HOLDS through the host fencer, whose restart reads the Report bytes the driver's identity check
/// refused for their count. The shard record names this host owner after its takeover over an earlier successor, and
/// the table lists C's recorded pair holding, `N_reg - 1` registrations under ended attaches' keys and B's recorded
/// pair registered and holding nothing, the registration an interrupted takeover leaves: `N_reg + 1` rows in all and
/// none of this host's. Each row ends before the bump with Report #1 as the one command and the table unchanged.
/// Every row admitted refuses `Lineage(Full)`: the host ends `Held` at the step-1 target and the status reads the
/// recorded-holder check with the next step hold. This host's own pair holding beside admitted rows refuses
/// `Unobserved` and ends `Held` as well. Nobody holding parks on `Unheld`. An unknown registrant, beside C's
/// holding and beside this host's own pair holding, an unrecorded holder, an own-host row under another key and a
/// count two above the bound request the flip.
#[test]
fn a_table_one_above_the_bound_is_judged_through_the_fencer_and_holds_only_over_admitted_rows() {
    use crate::failover::evidence::{Pair, Registrant};
    use crate::failover::records::{AttachmentEvent, ERA, EventKind, Host};
    let n_reg = limits().registrants();
    let read = Target::of(&shard_record(4));
    let ended_key = |seq| crate::failover::records::attachment_key(seq).unwrap();
    let (flip, hold) = (RecoveryNext::Flip, RecoveryNext::Hold);
    type Row = (
        &'static str,
        u32,
        fn(&mut Vec<Registrant>),
        (Exit, Option<Class>),
    );
    let rows: [Row; 8] = [
        (
            "every row admitted",
            n_reg - 1,
            |_| {},
            (
                Exit::Held { recovery: read },
                Some((RecoveryCheck::RecordedHolder, hold)),
            ),
        ),
        (
            "the own pair holding",
            n_reg - 1,
            |rows| {
                rows.iter_mut().for_each(|entry| entry.holder = false);
                let last = rows.last_mut().unwrap();
                (last.pair, last.holder) = (own(), true);
            },
            (
                Exit::Held { recovery: read },
                Some((RecoveryCheck::Unobserved, hold)),
            ),
        ),
        (
            "nobody holding",
            n_reg - 1,
            |rows| rows.iter_mut().for_each(|entry| entry.holder = false),
            (
                Exit::Refused(Refusal::Restart(Check::Unheld)),
                Some((RecoveryCheck::Unheld, hold)),
            ),
        ),
        (
            "an unknown registrant",
            n_reg - 1,
            |rows| rows.last_mut().unwrap().pair = foreign(),
            (Exit::Retire(read), Some((RecoveryCheck::NotHolding, flip))),
        ),
        (
            "the own pair holding beside an unknown registrant",
            n_reg - 1,
            |rows| {
                rows.iter_mut().for_each(|entry| entry.holder = false);
                rows[0].pair = foreign();
                let last = rows.last_mut().unwrap();
                (last.pair, last.holder) = (own(), true);
            },
            (Exit::Retire(read), Some((RecoveryCheck::NotHolding, flip))),
        ),
        (
            "an unrecorded holder",
            n_reg - 1,
            |rows| rows.iter_mut().find(|entry| entry.holder).unwrap().pair = foreign(),
            (Exit::Retire(read), Some((RecoveryCheck::NotHolding, flip))),
        ),
        (
            "an own-host row under another key",
            n_reg - 1,
            |rows| {
                let last = rows.last_mut().unwrap();
                last.pair = Pair {
                    key: last.pair.key,
                    ..own()
                };
            },
            (Exit::Retire(read), Some((RecoveryCheck::NotHolding, flip))),
        ),
        (
            "two above the bound",
            n_reg,
            |_| {},
            (Exit::Retire(read), Some((RecoveryCheck::NotHolding, flip))),
        ),
    ];
    for (row, ended, change, (expected, class)) in rows {
        let mut volume = with_c_and_b();
        let mut entries = vec![
            registrant(b_pair(), 1, false),
            registrant(c_pair(), 2, true),
        ];
        for at in 0..u8::try_from(ended).unwrap() {
            let seq = volume.next;
            volume.next += 1;
            let host = Host::new(owner_host().get() + 7 + u64::from(at)).unwrap();
            volume.events.push(AttachmentEvent {
                seq,
                kind: EventKind::Ended,
                host,
                era: ERA,
                instance: Some(crate::failover::sim::instance_of_host(host)),
            });
            entries.push(registrant(
                Pair {
                    exhid: crate::failover::identity::Exhid::new([0x70 + at; 16]).unwrap(),
                    key: ended_key(seq),
                },
                3 + u16::from(at),
                false,
            ));
        }
        change(&mut entries);
        assert_eq!(entries.len(), ended as usize + 2, "{row}: the table's rows");
        let store = store(shard_record(4), volume);
        let registry = shared_table(entries.clone());
        let arena = arena_with(16, 9);
        let clock = Ticking::default();
        let (exit, device, next) = ended_with_class(recovered(
            Role::Restart,
            &store,
            driver(&registry).0,
            &arena,
            &clock,
        ));
        assert_eq!(exit, expected, "{row}");
        assert_eq!(next, class, "{row}: the refusal's class");
        assert!(matches!(device, Release::Driver(_)), "{row}");
        assert_eq!(commands(&registry), ["report"], "{row}");
        assert_eq!(
            registry.borrow().entries,
            entries,
            "{row}: the table is unchanged"
        );
        assert_eq!(shard_now(&store), shard_record(4), "{row}: no bump");
    }
}

/// `recover` of `role` through `fencer`, with the host-local records `local`, the peers `peers` and the refusal
/// tally `refusals`, over a client that traces `store`: the recovery and every store request in issue order.
pub(super) fn traced_recovery<'a, C, R>(
    role: Role,
    store: &Shared,
    fencer: Fencer<'a, TestPlatform, Reserving, C>,
    (local, peers, refusals): (&mut R, &[Peer], &mut Refusals),
) -> (Recovery<'a, TestPlatform, Reserving>, Vec<(bool, Key)>)
where
    C: FnOnce() -> Connected<Reserving>,
    R: HoldSource + HoldRecords,
{
    traced_recovery_on(
        role,
        store,
        fencer,
        (local, peers, refusals),
        Box::new(ZeroClock),
    )
}

/// [`traced_recovery`] whose tenure would read `serving` as its serving clock.
pub(super) fn traced_recovery_on<'a, C, R>(
    role: Role,
    store: &Shared,
    fencer: Fencer<'a, TestPlatform, Reserving, C>,
    (local, peers, refusals): (&mut R, &[Peer], &mut Refusals),
    serving: Box<dyn crate::storage::ServingClock>,
) -> (Recovery<'a, TestPlatform, Reserving>, Vec<(bool, Key)>)
where
    C: FnOnce() -> Connected<Reserving>,
    R: HoldSource + HoldRecords,
{
    let (mut client, recorder) = traced_client(store);
    let recovery = recover(
        (&HostGate::qualified(), &Source::INITIAL),
        (role, reached_over(store)),
        (&inputs(), peers),
        Sources {
            client: &mut client,
            local,
            plane: &mut fresh_tests::plane(),
            refusals,
        },
        fencer,
        serving,
        (&mut RecoveryStatus::NO_ATTEMPT.clone(), 0),
    );
    (recovery, super::wait_tests::keyed(&recorder))
}

/// A fresh path whose Acquire a foreign holder refuses requests the empty spare's flip and parks as `Retire` after
/// its bump. Register and Acquire reached their terminals, so the driver comes back, and the fresh path's tally counts
/// one flip request before FB.
#[test]
fn a_fresh_refusal_retires_the_spare_and_returns_the_driver() {
    let store = fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record());
    let registry = shared_table(vec![registrant(foreign(), 9, true)]);
    let arena = arena_with(16, 9);
    let clock = Ticking::default();
    let log = fresh_tests::Log::default();
    let mut refusals = Refusals::default();
    let fencer = fencer_of(
        fresh_driver(&registry).0,
        fresh_tests::own(),
        &arena,
        &clock,
    );
    let (recovery, _) = traced_recovery(
        Role::Fresh,
        &store,
        fencer,
        (&mut fresh_tests::records(&log), &[], &mut refusals),
    );
    let (exit, device, next) = ended_with_class(recovery);
    let flip = Target {
        attempts: 1,
        ..Target::of(&fresh_tests::shard_record(0))
    };
    assert_eq!(exit, Exit::Retire(flip));
    assert_eq!(
        next,
        Some((RecoveryCheck::Acquire, RecoveryNext::Flip)),
        "the fresh refusal's class"
    );
    assert_eq!(commands(&registry), ["register", "acquire"]);
    assert_eq!(registry.borrow().medium, 0, "no medium command");
    assert!(matches!(device, Release::Driver(_)));
    assert_eq!(
        (refusals.before_fb, refusals.flip_requests),
        (1, 1),
        "the tally counts the Acquire's refusal"
    );
}

/// RecordsBeforeDevice, ROLE-LICENSES-NOTHING: a standby and an unnamed host wait and a retired volume parks with no
/// store request and no connect. A waiting role given a fencer that had connected ends `Fault` and returns the
/// driver for the proven stop.
#[test]
fn the_roles_without_a_sequence_read_nothing_and_never_connect() {
    let store = fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record());
    let arena = arena_with(16, 9);
    let clock = Ticking::default();
    let log = fresh_tests::Log::default();
    let unused = || -> Connected<Reserving> { panic!("a role without a sequence connected") };
    let roles = [
        Role::Unnamed,
        Role::Standby {
            target: Target::of(&fresh_tests::shard_record(1)),
        },
        Role::Retired,
    ];
    for role in roles {
        let fencer = Fencer::new(&HostGate::qualified(), unused, limits(), &arena, &clock);
        let (recovery, calls) = traced_recovery(
            role,
            &store,
            fencer,
            (&mut restart_local(&log), &[], &mut Refusals::default()),
        );
        assert!(calls.is_empty(), "{role:?}: no store request");
        match recovery {
            Recovery::Waits => assert_ne!(role, Role::Retired),
            Recovery::Ended(ended) => {
                assert_eq!((role, &ended.exit), (Role::Retired, &Exit::Retired));
                assert!(matches!(ended.device, Release::Unconnected));
                assert_eq!(ended.refusal, None, "no sequence refused");
            }
            Recovery::Tenure(_) => panic!("{role:?} built a tenure"),
        }
    }

    // A connected idle fencer returns its driver; a fencer whose Report never completed returns the table that still
    // owns the Report, which `stop` drains.
    for role in [roles[0], roles[1]] {
        for outstanding in [false, true] {
            let registry = shared_table(vec![registrant(own(), 1, true)]);
            let (disk, control) = driver(&registry);
            let mut fencer = fencer_of(disk, own(), &arena, &clock);
            restart_seq::Device::start(&mut fencer).unwrap();
            if outstanding {
                registry.borrow_mut().budget = Some(0);
                restart_seq::Device::ready(&mut fencer).unwrap();
                assert!(restart_seq::Device::report(&mut fencer).is_err());
            }
            let issued = commands(&registry);
            let (recovery, calls) = traced_recovery(
                role,
                &store,
                fencer,
                (&mut restart_local(&log), &[], &mut Refusals::default()),
            );
            let (exit, device, next) = ended_with_class(recovery);
            assert!(matches!(exit, Exit::Fault(_)), "{role:?}: {exit:?}");
            assert_eq!(next, None, "{role:?}: no sequence refused");
            assert!(calls.is_empty(), "{role:?}: no store request");
            assert_eq!(commands(&registry), issued, "{role:?}: no device command");
            match (outstanding, device) {
                (false, Release::Driver(_)) => {}
                (true, Release::Outstanding(table)) => drop(stop(table, &control)),
                _ => panic!("{role:?}, outstanding {outstanding}: another release"),
            }
        }
    }
}

/// RecordsBeforeDevice: the fresh path connects only after its acknowledged bump.
#[test]
fn the_fresh_path_connects_only_after_its_acknowledged_bump() {
    let arena = arena_with(16, 9);
    let clock = Ticking::default();
    for commit in [false, true] {
        let store = fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record());
        (0..3).for_each(|_| store.schedule(Arm::Pass));
        fresh_tests::lose_first_bump(&store, Arm::Timeout { commit });
        let log = fresh_tests::Log::default();
        let unused = || -> Connected<Reserving> { panic!("a lost bump reply connected") };
        let fencer = Fencer::new(&HostGate::qualified(), unused, limits(), &arena, &clock);
        let (recovery, _) = traced_recovery(
            Role::Fresh,
            &store,
            fencer,
            (
                &mut fresh_tests::records(&log),
                &[],
                &mut Refusals::default(),
            ),
        );
        let (exit, device) = ended(recovery);
        assert!(matches!(exit, Exit::Retire(_)), "commit {commit}: {exit:?}");
        assert!(matches!(device, Release::Unconnected), "commit {commit}");
        assert_eq!(
            fresh_tests::shard_now(&store).attempts,
            u32::from(commit),
            "commit {commit}"
        );
    }

    let store = fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record());
    let registry = shared_table(Vec::new());
    let (disk, control) = fresh_driver(&registry);
    let driving = super::fencer_tests::Driving::new(&control, []);
    let bumped = &store;
    let connect = move || {
        assert_eq!(
            fresh_tests::shard_now(bumped).attempts,
            1,
            "the bump committed before the connect"
        );
        connected(disk, fresh_tests::own())()
    };
    let log = fresh_tests::Log::default();
    let fencer = Fencer::new(&HostGate::qualified(), connect, limits(), &arena, &driving);
    let (recovery, _) = traced_recovery(
        Role::Fresh,
        &store,
        fencer,
        (
            &mut fresh_tests::records(&log),
            &[],
            &mut Refusals::default(),
        ),
    );
    assert_eq!(tenure(recovery).authority.session().target().attempts, 1);
}

/// A serving clock that unwinds at its first read after a reservation command was submitted. When `bomb` is
/// `Some(dropped)`, the unwind's payload is a [`Bomb`] that records its drop in `dropped`.
pub(super) struct UnwindsAfterSubmit {
    registry: Control,
    now: std::cell::Cell<u64>,
    bomb: Option<Dropped>,
}

impl UnwindsAfterSubmit {
    pub(super) fn over(registry: &Control, bomb: Option<Dropped>) -> Self {
        Self {
            registry: registry.clone(),
            now: std::cell::Cell::new(0),
            bomb,
        }
    }
}

impl crate::storage::ServingClock for UnwindsAfterSubmit {
    fn now_us(&self) -> Option<u64> {
        let submitted = !self.registry.borrow().log.is_empty();
        if let (true, Some(dropped)) = (submitted, &self.bomb) {
            std::panic::panic_any(Bomb(dropped.clone()));
        }
        assert!(!submitted, "a serving clock that unwinds");
        let now = self.now.get();
        self.now.set(now + 1);
        Some(now)
    }
}

/// A sequence that unwinds after submitting its first Report ends `Rerun(Unwound)` before the bump and returns the
/// fencer's table, which still owns the Report, for the proven stop.
#[test]
fn a_sequence_that_unwinds_returns_the_table_that_owns_its_report() {
    unwound_restart(None);
}

/// When the unwind's payload panics again as it drops, `recover` returns `Rerun(Unwound)` with the fencer's table.
#[test]
fn a_sequence_whose_unwind_payload_panics_on_drop_returns_the_table() {
    let dropped = Dropped::default();
    unwound_restart(Some(dropped.clone()));
    assert_eq!(*dropped.lock().unwrap(), ["bomb"]);
}

/// After the restart submits its first Report, the clock unwinds, with a [`Bomb`] payload when `bomb` is `Some`.
/// `recover` returns `Rerun(Unwound)` before the bump. The fencer's table still owns the first Report.
fn unwound_restart(bomb: Option<Dropped>) {
    let store = store(shard_record(4), with_c());
    let registry = own_holds();
    registry.borrow_mut().budget = Some(0);
    let (disk, control) = driver(&registry);
    let arena = arena_with(16, 9);
    let clock = UnwindsAfterSubmit::over(&registry, bomb);
    let log = fresh_tests::Log::default();
    let fencer = fencer_of(disk, own(), &arena, &clock);
    let (recovery, _) = traced_recovery(
        Role::Restart,
        &store,
        fencer,
        (&mut restart_local(&log), &[], &mut Refusals::default()),
    );
    let (exit, device, next) = ended_with_class(recovery);
    assert_eq!(exit, Exit::Rerun(Rerun::Unwound));
    assert_eq!(next, None, "an unwound sequence made no refusal");
    assert_eq!(commands(&registry), ["report"]);
    let Release::Outstanding(table) = device else {
        panic!("the pending Report keeps its table");
    };
    drop(stop(table, &control));
    assert_eq!(shard_now(&store).attempts, 4);
}

/// When the driver's loss query unwinds during the pick that delivers the restart's last command, the restart exits
/// with `Rerun(Unwound)`.
#[test]
fn a_restart_whose_last_loss_query_unwinds_ends_unwound_with_no_tenure() {
    let run = |unwinds_at: Option<usize>| {
        let store = store(shard_record(4), with_c());
        let registry = own_holds();
        registry.borrow_mut().lost_unwinds_at = unwinds_at;
        let arena = arena_with(16, 9);
        let clock = Ticking::default();
        let recovery = recovered(Role::Restart, &store, driver(&registry).0, &arena, &clock);
        let ending = match recovery {
            Recovery::Tenure(_) => None,
            Recovery::Ended(ended) => Some((
                ended.exit,
                matches!(ended.device, Release::Driver(_)),
                class_of(ended.refusal),
            )),
            Recovery::Waits => panic!("the role waits"),
        };
        let queries = registry.borrow().lost_queries;
        (ending, commands(&registry), queries)
    };
    let (acquired, issued, queries) = run(None);
    assert_eq!(
        (acquired, issued.len(), queries),
        (None, 3, 6),
        "premise: the restart acquires its tenure over three commands, each with one loss query behind its accepted submit and one behind the pick that delivers it: {issued:?}"
    );
    let (unwound, issued_unwound, asked) = run(Some(queries));
    assert_eq!(
        (issued_unwound, asked),
        (issued, queries),
        "premise: the unwinding query is the last of the same sequence"
    );
    assert_eq!(
        unwound,
        Some((Exit::Rerun(Rerun::Unwound), true, None)),
        "the unwound query ends the recovery with no tenure and no refusal, and the idle table gives its driver back"
    );
}

/// A driver that unwinds at a read the command table's build makes, behind the connect that attached it, stays
/// the fencer's: the ready step reads the driver through a borrow for all that the build needs of it and moves
/// it out for an assembly that calls nothing. The restart ends `Rerun(Unwound)` ahead of its bump with no
/// refusal and no reservation command, and the fencer releases the driver, so the caller's stop still has the
/// connect's controller to stop. Where the build reads a driver it took by value, the unwind drops the driver
/// in the build's frame and the fencer releases as unconnected. Two plants reach the build. The geometry
/// unwinds at its first read, which is the build's: the ready step reads no geometry ahead of it. The
/// reservation limits answer six reads, the fixture's for the limits it builds the fencer with, the step's two
/// and the build's first three, and unwind at the seventh, the build's last, which stands behind the charge
/// and the acquisition of the reservation buffers: the unwound end with the count at zero shows that read was
/// reached, the pool's high-water mark shows that the build had taken both reservation buffers, where the
/// geometry's unwind took none, and the arena holds every reservation buffer again behind the unwind. Neither
/// planted run reads the fencer's step clock, which the first reservation step reads ahead of its submit, so
/// each unwind stood ahead of that step: an unwind one read of the limits later, in the first Report's submit,
/// would have read it. The same recovery with no plant acquires its tenure.
#[test]
fn a_restart_whose_driver_unwinds_inside_the_table_s_build_ends_unwound_with_the_driver_released() {
    let run = |geometry: bool, limits: Option<u32>| {
        let store = store(shard_record(4), with_c());
        let registry = own_holds();
        let arena = arena_with(16, 9);
        let clock = Ticking::default();
        let (disk, _) = driver(&registry);
        let reserve = |arena: &BufferArena<TestPlatform>| arena.report(PoolKind::Reservation);
        let free = reserve(&arena).free;
        GEOMETRY_UNWINDS.set(geometry);
        LIMITS_UNWIND_BEHIND.set(limits);
        let recovery = recovered(Role::Restart, &store, disk, &arena, &clock);
        GEOMETRY_UNWINDS.set(false);
        let reads_left = LIMITS_UNWIND_BEHIND.replace(None);
        let ending = match &recovery {
            Recovery::Tenure(_) => None,
            Recovery::Ended(ended) => Some((
                ended.exit.clone(),
                matches!(ended.device, Release::Driver(_)),
                class_of(ended.refusal),
            )),
            Recovery::Waits => panic!("the role waits"),
        };
        let pool = reserve(&arena);
        let returned = (pool.held_high_water, pool.free == free);
        let issued = commands(&registry);
        (
            ending,
            issued,
            shard_now(&store).attempts,
            reads_left,
            returned,
            clock.0.get(),
        )
    };
    let (acquired, issued, bumped, _, _, ticks) = run(false, None);
    assert_eq!(
        (acquired, issued.is_empty(), bumped, ticks > 0),
        (None, false, 5, true),
        "premise: with no plant the restart bumps, issues its commands behind a read of its step clock and \
         acquires its tenure"
    );
    let unwound = Some((Exit::Rerun(Rerun::Unwound), true, None));
    assert_eq!(
        run(true, None),
        (unwound.clone(), Vec::new(), 4, None, (0, true), 0),
        "the geometry's unwind ends the recovery ahead of its bump, and the fencer releases the driver"
    );
    assert_eq!(
        run(false, Some(6)),
        (unwound, Vec::new(), 4, Some(0), (2, true), 0),
        "the unwind of the build's last read of the limits ends the recovery the same way, with the buffers \
         the build had taken back in the arena and the step clock unread"
    );
}

/// The fresh arm's own unwind boundary: a fresh path whose clock unwinds after it submitted Register, with the
/// Register outstanding, ends `Rerun(Unwound)` after its acknowledged bump with no refusal, and returns the fencer's
/// table, which still owns the Register, for the proven stop. The same holds when dropping the unwind's payload
/// panics.
#[test]
fn a_fresh_sequence_that_unwinds_returns_the_table_that_owns_its_register() {
    for bomb in [None, Some(Dropped::default())] {
        let store = fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record());
        let registry = shared_table(Vec::new());
        registry.borrow_mut().budget = Some(0);
        let (disk, control) = fresh_driver(&registry);
        let arena = arena_with(16, 9);
        let clock = UnwindsAfterSubmit::over(&registry, bomb.clone());
        let log = fresh_tests::Log::default();
        let fencer = fencer_of(disk, fresh_tests::own(), &arena, &clock);
        let (recovery, _) = traced_recovery(
            Role::Fresh,
            &store,
            fencer,
            (
                &mut fresh_tests::records(&log),
                &[],
                &mut Refusals::default(),
            ),
        );
        let (exit, device, next) = ended_with_class(recovery);
        assert_eq!(exit, Exit::Rerun(Rerun::Unwound));
        assert_eq!(next, None, "an unwound sequence made no refusal");
        assert_eq!(commands(&registry), ["register"]);
        let Release::Outstanding(table) = device else {
            panic!("the pending Register keeps its table");
        };
        drop(stop(table, &control));
        assert_eq!(
            fresh_tests::shard_now(&store).attempts,
            1,
            "the bump committed"
        );
        if let Some(dropped) = bomb {
            assert_eq!(*dropped.lock().unwrap(), ["bomb"]);
        }
    }
}

/// Each seeded coverage page ends both sequences through `recover` in one exit: entries past the interval bound, a
/// record that does not decode and a fence that is no activated session park as `Refused`, and a later tenure's
/// session deposes. The fresh path at `E = 0` refuses after its bump with nothing retained, and the restart at
/// `E = 1`, over the same host-local records, refuses after its bump; each leaves the page as it was, issues no
/// medium command after the refusal, and returns its driver.
#[test]
fn each_coverage_page_refusal_ends_both_sequences_in_its_one_exit() {
    use crate::failover::records::CoveragePage;
    use crate::storage::CacheVersion;
    use crate::storage::page_coverage::{ENTRY_LEN, Interval, encode_entries};
    use crate::storage::store::{Outcome, Store, Write};
    enum Seed {
        Entries(Vec<u8>),
        Record(Vec<u8>),
        Fence(u64),
    }
    let one = |version| Interval::new(CacheVersion(version), CacheVersion(version)).unwrap();
    let past_bound = encode_entries(&[1, 3, 5, 7, 9].map(|version| ([0; 32], one(version))));
    assert!(past_bound.len() / ENTRY_LEN > 4);
    let generation = fresh_tests::shard_record(0).generation.get() as u32;
    let later = session_of(generation, 200);
    // `Session::activate` refuses generation `u32::MAX`.
    let exhausted = session_of(u32::MAX, 2);
    let rows = [
        (
            Seed::Entries(past_bound),
            Some(Withdraw::Malformed { page: 0 }),
        ),
        (
            Seed::Record(vec![0; 3]),
            Some(Withdraw::Store(StoreError::Codec(CodecError::Length))),
        ),
        (
            Seed::Fence(u64::MAX),
            Some(Withdraw::NewerFence {
                page: 0,
                fence: u64::MAX,
            }),
        ),
        (
            Seed::Fence(exhausted),
            Some(Withdraw::NewerFence {
                page: 0,
                fence: exhausted,
            }),
        ),
        (Seed::Fence(later), None),
    ];
    for (seed, parked) in rows {
        let store = fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record());
        let key = Key::Page(shard(), 0);
        let stored = || store.0.borrow().current(&key).cloned().unwrap();
        let mut seeder = client(&store);
        let page = seeder.read::<CoveragePage>(key).unwrap();
        match seed {
            Seed::Record(bytes) => {
                let write = Write::Exact {
                    expect: stored().version,
                    value: bytes,
                };
                let written = Store::write(&mut store.clone(), &key, &write);
                assert!(matches!(written, Outcome::Committed(_)));
            }
            Seed::Entries(entries) => {
                let seeded = CoveragePage {
                    entries,
                    ..page.value().clone()
                };
                seeder.replace(&page, seeded).unwrap();
            }
            Seed::Fence(fence) => {
                let seeded = CoveragePage {
                    fence,
                    ..page.value().clone()
                };
                seeder.replace(&page, seeded).unwrap();
            }
        }
        let seeded = stored();
        let registry = shared_table(Vec::new());
        let (disk, control) = fresh_driver(&registry);
        let driving = super::fencer_tests::Driving::new(&control, []);
        let log = fresh_tests::Log::default();
        let mut local = fresh_tests::records(&log);
        let fresh_arena = arena_with(16, 9);
        let fencer = fencer_of(disk, fresh_tests::own(), &fresh_arena, &driving);
        let (recovery, _) = traced_recovery(
            Role::Fresh,
            &store,
            fencer,
            (&mut local, &[], &mut Refusals::default()),
        );
        let bumped = match &recovery {
            Recovery::Ended(ended) => ended.bumped,
            _ => panic!("a coverage refusal ends the recovery"),
        };
        let (exit, device) = ended(recovery);
        let expected = parked.map_or(Exit::Deposed, |withdraw| {
            Exit::Refused(Refusal::Fresh(fresh::Check::Fence(withdraw)))
        });
        assert_eq!(exit, expected, "fresh {parked:?}");
        assert_eq!(exit.parks(), parked.is_some());
        assert_eq!(
            bumped,
            parked.is_some(),
            "fresh {parked:?}: a fence refusal that parks follows the acknowledged bump, so its park waits \
             as the restart role the record names"
        );
        assert!(matches!(device, Release::Driver(_)));
        assert!(!local.refused, "{parked:?}: nothing is retained");
        assert_eq!(fresh_tests::shard_now(&store).attempts, 1);

        let medium = registry.borrow().medium;
        let issued = commands(&registry).len();
        let (disk, _control) = fresh_driver(&registry);
        let restart_arena = arena_with(16, 9);
        let clock = Ticking::default();
        let fencer = fencer_of(disk, fresh_tests::own(), &restart_arena, &clock);
        let (recovery, _) = traced_recovery(
            Role::Restart,
            &store,
            fencer,
            (&mut local, &[], &mut Refusals::default()),
        );
        let (exit, device) = ended(recovery);
        let expected = parked.map_or(Exit::Deposed, |withdraw| {
            Exit::Refused(Refusal::Restart(Check::Coverage(FenceRefused::Fence(
                withdraw,
            ))))
        });
        assert_eq!(exit, expected, "restart {parked:?}");
        assert!(matches!(device, Release::Driver(_)));
        assert_eq!(
            commands(&registry)[issued..],
            ["report", "preempt", "report"]
        );
        assert_eq!(
            registry.borrow().medium,
            medium,
            "{parked:?}: no medium command"
        );
        assert_eq!(fresh_tests::shard_now(&store).attempts, 2);
        let kept = stored();
        assert_eq!(
            (kept.version, kept.value),
            (seeded.version, seeded.value),
            "{parked:?}: the page is unchanged"
        );
    }
}

/// A fresh first acquisition over a record whose page cap lies one byte below the encoded empty page ends through
/// `recover` parked on the sequence's `PageCap` check with its bump read as not acknowledged, where the fence's
/// refusals that park read it acknowledged (`each_coverage_page_refusal_ends_both_sequences_in_its_one_exit`): the
/// client sends its two record reads and no write, no host-local record is laid, no command reaches the device and
/// the record stays at `E = 0`.
#[test]
fn a_fresh_page_cap_refused_at_the_record_checks_parks_ahead_of_its_bump() {
    let narrow = ShardRecord {
        page_cap: restart_seq::tests::below_the_empty_page(),
        ..fresh_tests::shard_record(0)
    };
    let store = fresh_tests::store(narrow, fresh_tests::volume_record());
    let registry = shared_table(Vec::new());
    let (disk, control) = fresh_driver(&registry);
    let driving = super::fencer_tests::Driving::new(&control, []);
    let log = fresh_tests::Log::default();
    let mut local = fresh_tests::records(&log);
    let arena = arena_with(16, 9);
    let fencer = fencer_of(disk, fresh_tests::own(), &arena, &driving);
    let (recovery, requests) = traced_recovery(
        Role::Fresh,
        &store,
        fencer,
        (&mut local, &[], &mut Refusals::default()),
    );
    let bumped = match &recovery {
        Recovery::Ended(ended) => ended.bumped,
        _ => panic!("a page cap below the empty page ends the recovery"),
    };
    let (exit, device) = ended(recovery);
    assert_eq!(exit, Exit::Refused(Refusal::Fresh(fresh::Check::PageCap)));
    assert!(exit.parks());
    assert!(!bumped, "the refusal stands ahead of the bump");
    assert!(matches!(device, Release::Unconnected));
    assert!(commands(&registry).is_empty());
    assert!(log.borrow().is_empty(), "no host-local record");
    assert_eq!(
        requests,
        reads_of(inputs().holder().volume),
        "the two record reads and no write"
    );
    assert_eq!(fresh_tests::shard_now(&store), narrow);
}

/// A host-local source that cannot read its record.
struct Unreadable;

impl LocalSource for Unreadable {
    fn local(&self) -> Result<LocalRecord, Local> {
        Err(Local::Unreadable)
    }
}

impl LocalRecords for Unreadable {
    fn persist(
        &mut self,
        _: &Holder,
        _: u32,
        _: ReservationKey,
    ) -> Result<LocalRecord, AdmissionError> {
        unreachable!("the restart persists no local record")
    }

    fn retain_refusal(&mut self, _: &LocalRecord) -> Result<(), AdmissionError> {
        unreachable!("the restart retains no refusal")
    }
}

impl HoldSource for Unreadable {
    fn held(&self, _: &LocalRecord) -> Result<bool, Local> {
        unreachable!("the restart reads no hold behind an unreadable record")
    }

    fn release_held(&self, _: &LocalRecord) -> Result<(), AdmissionError> {
        unreachable!("the restart releases no hold behind an unreadable record")
    }
}

impl HoldRecords for Unreadable {
    fn hold(&mut self, _: &LocalRecord) -> Result<(), AdmissionError> {
        unreachable!("the restart writes no hold")
    }

    fn release_hold(&mut self, _: &LocalRecord) -> Result<(), AdmissionError> {
        unreachable!("the restart releases no fresh hold")
    }
}

/// NoEpochReuse: a restart that cannot read its host-local record reruns before its first device command and its
/// bump, and the next incarnation, reading the record, bumps from the same `E`.
#[test]
fn an_unreadable_local_record_reruns_with_no_device_command_and_no_bump() {
    let store = store(shard_record(4), with_c());
    let registry = own_holds();
    let arena = arena_with(16, 9);
    let clock = Ticking::default();
    let fencer = fencer_of(driver(&registry).0, own(), &arena, &clock);
    let (recovery, _) = traced_recovery(
        Role::Restart,
        &store,
        fencer,
        (&mut Unreadable, &[], &mut Refusals::default()),
    );
    let (exit, device) = ended(recovery);
    assert_eq!(exit, Exit::Rerun(Rerun::Records));
    assert!(!exit.parks());
    assert!(matches!(device, Release::Unconnected));
    assert!(commands(&registry).is_empty());
    assert_eq!(shard_now(&store).attempts, 4);

    let next = tenure(recovered(
        Role::Restart,
        &store,
        driver(&registry).0,
        &arena,
        &clock,
    ));
    assert_eq!(next.authority.session().target().attempts, 5);
    assert!(
        !next.lineage(),
        "a self-preempt restart carries no lineage arm"
    );
}

/// `recover` binds the restart to the peers it is given: B's live attach, awaiting its pair enrollment, is admitted
/// when B is a peer, and retires the volume as an attachment outside the owner rule when it is not.
#[test]
fn a_restart_admits_the_attach_of_each_peer_it_is_given() {
    let pending = VolumeRecord {
        pairs: crate::failover::restart::tests::volume_record().pairs,
        ..lineage(&[(b_host(), b_pair())])
    };
    let holder = *inputs().holder();
    let bound = peers(&holder, &pending, |host| Some(instance_of(host))).unwrap();
    assert!(!bound.is_empty());
    let arena = arena_with(16, 9);
    let clock = Ticking::default();
    let log = fresh_tests::Log::default();

    let reached = store(shard_record(4), pending.clone());
    let registry = shared_table(vec![registrant(own(), 1, true)]);
    let fencer = fencer_of(driver(&registry).0, own(), &arena, &clock);
    let (recovery, _) = traced_recovery(
        Role::Restart,
        &reached,
        fencer,
        (&mut restart_local(&log), &bound, &mut Refusals::default()),
    );
    assert_eq!(tenure(recovery).authority.session().target().attempts, 5);

    let refusing = store(shard_record(4), pending);
    let registry = shared_table(vec![registrant(own(), 1, true)]);
    let fencer = fencer_of(driver(&registry).0, own(), &arena, &clock);
    let (recovery, _) = traced_recovery(
        Role::Restart,
        &refusing,
        fencer,
        (&mut restart_local(&log), &[], &mut Refusals::default()),
    );
    let (exit, device) = ended(recovery);
    assert_eq!(exit, Exit::Retire(Target::of(&shard_record(4))));
    assert!(matches!(device, Release::Unconnected));
    assert!(commands(&registry).is_empty());
}

/// Each refusal class maps to the one exit the host's table names, independently of the sequence's own split: a
/// later tenure's page fence deposes, a failed read and an unreadable host-local record rerun, a page whose record
/// or entries do not decode, a page of format 1 that the tenure's placement would give another meaning and a
/// `C_page` below the encoded empty page park, the latter also where the fresh path's
/// record checks refuse it ahead of the bump, a restart's named checkpoint that the layout cannot hold parks with no
/// recovery target, an unresolved page and a failed page read hold or rerun, and a fresh refusal whose retention
/// failed takes the exit of the refusal it wraps. Of the restart's refusals that park, the park of a record
/// that no host can complete on is that of the named checkpoint and of the page cap alone: no other one, the
/// other refusals of the coverage fence among them, gives its park the status of such a record, and neither does
/// the fresh path's refusal of the page cap.
#[test]
fn each_refusal_maps_to_the_one_exit_its_class_names() {
    let at = Target::of(&shard_record(4));
    let malformed = Withdraw::Malformed { page: 0 };
    let placed = Withdraw::Placement { page: 1 };
    let undecodable = Withdraw::Store(StoreError::Codec(CodecError::Length));
    let generation = shard_record(4).generation.get() as u32;
    let newer = Withdraw::NewerFence {
        page: 0,
        fence: session_of(generation, 200),
    };
    let impossible = Withdraw::NewerFence {
        page: 0,
        fence: u64::MAX,
    };
    // `Session::activate` refuses generation `u32::MAX`.
    let exhausted = Withdraw::NewerFence {
        page: 0,
        fence: session_of(u32::MAX, 2),
    };
    let absent = Withdraw::Store(StoreError::Absent);
    let unavailable = Withdraw::Store(StoreError::Unavailable);
    let page_cap = FencingRefusal::PageCap;
    let held = Exit::Held { recovery: at };
    let records = Exit::Rerun(Rerun::Records);
    let parked = |check: &Check| Exit::Refused(Refusal::Restart(check.clone()));
    let restart_rows = [
        (
            Check::Records(StoreError::Unavailable),
            None,
            None,
            records.clone(),
        ),
        (Check::Fresh, None, None, records.clone()),
        (Check::Local(Local::Unreadable), None, None, records.clone()),
        (Check::Deposed, None, None, Exit::Deposed),
        (
            Check::Coverage(FenceRefused::Fence(newer)),
            None,
            Some(at),
            Exit::Deposed,
        ),
        (
            Check::Local(Local::Retained),
            Some(at),
            None,
            Exit::Retire(at),
        ),
        (
            Check::Bump(StoreError::Unknown),
            None,
            Some(at),
            held.clone(),
        ),
        (Check::Unfenced, None, Some(at), held.clone()),
        (
            Check::Coverage(FenceRefused::Unresolved { page: 0 }),
            None,
            Some(at),
            held.clone(),
        ),
        (
            Check::Coverage(FenceRefused::Fence(unavailable)),
            None,
            Some(at),
            held.clone(),
        ),
    ];
    for (check, flip, recovery, expected) in restart_rows {
        let refused = restart_seq::Refused {
            check: check.clone(),
            flip,
            recovery,
        };
        assert_eq!(restart_exit(&refused), expected, "{check:?}");
    }
    let restart_parks = [
        Check::Unheld,
        Check::Local(Local::Binding),
        // ENDED-GRANTS-NOTHING: a volume record that ends the own attach refuses with no flip and no recovery, and
        // the host requests nothing.
        Check::Local(Local::Ended),
        Check::Coverage(FenceRefused::Fence(malformed)),
        Check::Coverage(FenceRefused::Fence(placed)),
        Check::Coverage(FenceRefused::Fence(undecodable)),
        Check::Coverage(FenceRefused::Fence(impossible)),
        Check::Coverage(FenceRefused::Fence(exhausted)),
        Check::Coverage(FenceRefused::Fence(absent)),
        Check::Coverage(FenceRefused::Fencing(page_cap)),
        // The two other refusals of the fencing, in a form the sequence does not leave: it gives each a hint, and
        // they end held.
        Check::Coverage(FenceRefused::Fencing(FencingRefusal::Shard)),
        Check::Coverage(FenceRefused::Fencing(FencingRefusal::Generation)),
        Check::Named,
        Check::PastLimit(crate::failover::restart::tests::past_limit(4)),
    ];
    let on_the_record = [
        Check::Coverage(FenceRefused::Fencing(page_cap)),
        Check::Named,
    ];
    let holder = *inputs().holder();
    let key = (&holder, inputs().shard(), crate::host::link::tests::run(2));
    for check in restart_parks {
        let unbumped = matches!(
            check,
            Check::Local(_)
                | Check::Named
                | Check::PastLimit(_)
                | Check::Coverage(FenceRefused::Fencing(
                    FencingRefusal::Shard | FencingRefusal::Generation
                ))
        );
        let recovery = (!unbumped).then_some(at);
        let refused = restart_seq::Refused {
            check: check.clone(),
            flip: None,
            recovery,
        };
        let exit = restart_exit(&refused);
        assert_eq!(exit, parked(&check), "{check:?}");
        assert!(exit.parks(), "{check:?}");
        // The recovery status as the sequence leaves it: one restart, refused with this refusal.
        let mut attempt = RecoveryStatus::NO_ATTEMPT;
        attempt.start(RecoveryKind::Restart, 0);
        attempt.refuse(RecoveryRefusal::from(&refused));
        let published = uncompletable_status(key, &exit, &attempt).map(|status| {
            let entry = status.entry.expect("the parked status carries an entry");
            (status.phase, status.ended, entry.recovery.check)
        });
        let on = on_the_record.contains(&check);
        let label = match check {
            Check::Named => RecoveryCheck::Named,
            _ => RecoveryCheck::Coverage,
        };
        let parked_on = (
            crate::failover::report::Phase::Parked,
            Some(crate::failover::report::Ended::Refused),
            Some(label),
        );
        assert_eq!(
            (uncompletable(&exit), published),
            (on, on.then_some(parked_on)),
            "{check:?}: whether the park publishes the status of such a record and ends on a repaired one"
        );
    }
    let fresh_cap = Exit::Refused(Refusal::Fresh(fresh::Check::PageCap));
    assert!(
        !uncompletable(&fresh_cap),
        "the fresh path's refusal parks in the fresh role"
    );

    let volume = inputs().holder().volume;
    let wrapped = |original: fresh::Check| fresh::Check::Retention {
        original: Box::new(original),
        error: AdmissionError::Instance,
    };
    let unactivated = Exit::Rerun(Rerun::Unactivated);
    let fresh_rows = [
        (
            fresh::Check::Records(StoreError::Unavailable),
            records.clone(),
        ),
        (fresh::Check::Restart, records.clone()),
        (fresh::Check::Deposed, Exit::Deposed),
        (fresh::Check::Superseded, Exit::Deposed),
        (fresh::Check::Fence(newer), Exit::Deposed),
        (wrapped(fresh::Check::Superseded), Exit::Deposed),
        (fresh::Check::Unobserved, unactivated.clone()),
        (
            fresh::Check::UnresolvedPage { page: 0 },
            unactivated.clone(),
        ),
        (fresh::Check::Fence(unavailable), unactivated.clone()),
        (wrapped(fresh::Check::Unobserved), unactivated),
    ];
    for (check, expected) in fresh_rows {
        let refused = fresh::Refused {
            check: check.clone(),
            flip: None,
        };
        assert_eq!(fresh_exit(&refused, shard(), volume), expected, "{check:?}");
    }
    // A retirement request comes first, before any wrapper is followed, including a retention that failed after an
    // unknown bump.
    let own = Target { attempts: 1, ..at };
    let late = [
        fresh::Check::Write(crate::failover::restart::Failed(None)),
        fresh::Check::Confirm(StoreError::Codec(CodecError::Length)),
        fresh::Check::Named,
    ];
    let retiring = [
        fresh::Check::Register(crate::failover::restart::Failed(None)),
        wrapped(fresh::Check::Bump(StoreError::Unknown)),
        wrapped(fresh::Check::Fence(malformed)),
    ]
    .into_iter()
    .chain(late.iter().cloned())
    .chain(late.iter().cloned().map(wrapped));
    for check in retiring {
        let refused = fresh::Refused {
            check: check.clone(),
            flip: Some(own),
        };
        assert_eq!(
            fresh_exit(&refused, shard(), volume),
            Exit::Retire(own),
            "{check:?}"
        );
    }
    let fresh_parks = [
        fresh::Check::Fence(malformed),
        fresh::Check::Fence(placed),
        fresh::Check::Fence(undecodable),
        fresh::Check::Fence(impossible),
        fresh::Check::Fence(exhausted),
        fresh::Check::Fence(absent),
        wrapped(wrapped(fresh::Check::Fence(malformed))),
        fresh::Check::Fencing(page_cap),
        fresh::Check::PageCap,
        wrapped(fresh::Check::Fence(malformed)),
        wrapped(fresh::Check::Fencing(page_cap)),
        fresh::Check::PastLimit(crate::failover::restart::tests::past_limit(0)),
        wrapped(fresh::Check::PastLimit(
            crate::failover::restart::tests::past_limit(0),
        )),
    ];
    for check in fresh_parks {
        let refused = fresh::Refused {
            check: check.clone(),
            flip: None,
        };
        let exit = fresh_exit(&refused, shard(), volume);
        assert_eq!(
            exit,
            Exit::Refused(Refusal::Fresh(check.clone())),
            "{check:?}"
        );
        assert!(exit.parks(), "{check:?}");
    }
}

/// Every refusal of the lineage arm after its bump ends the incarnation `Held` at the bumped target, a failed shard
/// reread and a failed volume reread at Report #2 included: outside the arm the same record-read failures rerun as
/// `Rerun(Records)` and an observed Report #2 refusal parks as `Retire`.
#[test]
fn a_failed_step_of_the_lineage_arm_ends_held_at_the_bumped_target() {
    use crate::failover::evidence::NotSole;
    use crate::failover::restart::{Failed, Lineage};
    let bumped = Target::of(&shard_record(6));
    let held = |check: Check| restart_seq::Refused {
        check,
        flip: None,
        recovery: Some(bumped),
    };
    for step in [
        Lineage::Register(Failed(None)),
        Lineage::Superseded,
        Lineage::Reread(StoreError::Unavailable),
        Lineage::Preempt(Failed(None)),
        Lineage::Confirm(Box::new(Check::SecondReport(Failed(None)))),
        Lineage::Confirm(Box::new(Check::NotSole(NotSole::ForeignRegistrant))),
        Lineage::Confirm(Box::new(Check::Records(StoreError::Unavailable))),
    ] {
        let exit = restart_exit(&held(Check::Lineage(step.clone())));
        assert_eq!(exit, Exit::Held { recovery: bumped }, "{step:?}");
    }
    assert_eq!(
        restart_exit(&held(Check::Records(StoreError::Unavailable))),
        Exit::Rerun(Rerun::Records),
        "outside the arm"
    );
    let flip = restart_seq::Refused {
        check: Check::NotSole(NotSole::ForeignRegistrant),
        flip: Some(bumped),
        recovery: None,
    };
    assert_eq!(restart_exit(&flip), Exit::Retire(bumped), "outside the arm");
}

/// A report's next step is the refused sequence's own rule, and the host's exit is a separate classification of the
/// same refusal. Where the host parks or deposes a restart's no-holder or coverage hold, the report still reads
/// `Hold`, a page of format 1 that the tenure's placement refuses reading as a malformed page does, and where it
/// parks a fresh coverage refusal after the bump, the report still reads `Restart`. A fresh
/// refusal that shows a later tenure, a superseding record or a page that tenure's activated session fenced, reads
/// `Stop` beside the host's `Deposed`, and both read that fence through one predicate: a fence above the own
/// session that no tenure can activate reads `Restart` where the host parks.
#[test]
fn a_reports_next_step_keeps_its_sequences_rule_where_the_host_parks_or_deposes() {
    let next = |kind, refusal| {
        let mut status = RecoveryStatus::NO_ATTEMPT;
        status.start(kind, 0);
        status.refuse(refusal);
        status.recovery(0).next
    };
    let at = Target::of(&shard_record(4));
    let malformed = Withdraw::Malformed { page: 0 };
    let newer = Withdraw::NewerFence {
        page: 0,
        fence: session_of(shard_record(4).generation.get() as u32, 200),
    };
    let restart_rows = [
        (Check::Unheld, true),
        (Check::Coverage(FenceRefused::Fence(malformed)), true),
        (
            Check::Coverage(FenceRefused::Fence(Withdraw::Placement { page: 1 })),
            true,
        ),
        (Check::Coverage(FenceRefused::Fence(newer)), false),
    ];
    for (check, parks) in restart_rows {
        let refused = restart_seq::Refused {
            check: check.clone(),
            flip: None,
            recovery: Some(at),
        };
        let exit = restart_exit(&refused);
        assert_eq!(
            next(RecoveryKind::Restart, RecoveryRefusal::from(&refused)),
            Some(RecoveryNext::Hold),
            "{check:?}"
        );
        assert_eq!(exit.parks(), parks, "{check:?}");
        assert!(parks || exit == Exit::Deposed, "{check:?}");
    }
    let volume = inputs().holder().volume;
    let impossible = Withdraw::NewerFence {
        page: 0,
        fence: u64::MAX,
    };
    let exhausted = Withdraw::NewerFence {
        page: 0,
        fence: session_of(u32::MAX, 2),
    };
    let fresh_rows = [
        (fresh::Check::Fence(malformed), RecoveryNext::Restart, true),
        (fresh::Check::Fence(impossible), RecoveryNext::Restart, true),
        (fresh::Check::Fence(exhausted), RecoveryNext::Restart, true),
        (fresh::Check::Fence(newer), RecoveryNext::Stop, false),
        (fresh::Check::Superseded, RecoveryNext::Stop, false),
    ];
    for (check, step, parks) in fresh_rows {
        let refused = fresh::Refused {
            check: check.clone(),
            flip: None,
        };
        let exit = fresh_exit(&refused, shard(), volume);
        assert_eq!(
            next(RecoveryKind::Fresh, RecoveryRefusal::from(&refused)),
            Some(step),
            "{check:?}"
        );
        assert_eq!(exit.parks(), parks, "{check:?}");
        assert!(parks || exit == Exit::Deposed, "{check:?}");
    }
}

pub(super) fn owned(fresh: bool) -> (Shared, fresh_tests::Records) {
    let log = fresh_tests::Log::default();
    match fresh {
        true => (
            fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record()),
            fresh_tests::records(&log),
        ),
        false => (store(shard_record(4), with_c()), restart_local(&log)),
    }
}

#[test]
fn an_owned_single_reach_record_runs_its_single_reach_sequence_which_refuses_a_reserving_fencer_with_no_bump()
 {
    use crate::failover::records::{Execution, Reach, TenureBinding};
    use crate::failover::takeover::tests::rewrite;
    let bound = TenureBinding {
        instance: instance_of(owner_host()),
        execution: Execution::new([7; 8]),
    };
    let arena = arena_with(16, 9);
    let clock = Ticking::default();
    let key = Key::Shard(shard());
    for fresh in [false, true] {
        for reach in [Reach::Instance, Reach::Attached] {
            for binding in [None, Some(bound)] {
                let context = format!("fresh {fresh} {reach:?} bound {}", binding.is_some());
                let (store, mut local) = owned(fresh);
                rewrite(&store, |record| ShardRecord {
                    spare: None,
                    reach,
                    binding,
                    ..record
                });
                let stored = store.0.borrow().current(&key).cloned().unwrap();
                let commits = restart_seq::tests::commits(&store);
                let shard_commits = store.0.borrow().commit_count(&key);
                let (mut client, recorder) = traced_client(&store);
                let read = role(&mut client, shard(), inputs().holder()).unwrap();
                let (registry, pair) = match fresh {
                    true => (shared_table(Vec::new()), fresh_tests::own()),
                    false => (own_holds(), own()),
                };
                let disk = super::fencer_tests::host(&registry, pair, 1).0;
                let fencer = fencer_of(disk, pair, &arena, &clock);
                let recovery = recover(
                    (&HostGate::qualified(), &Source::INITIAL),
                    (read, reached_over(&store)),
                    (&inputs(), &[]),
                    Sources {
                        client: &mut client,
                        local: &mut local,
                        plane: &mut fresh_tests::plane(),
                        refusals: &mut Refusals::default(),
                    },
                    fencer,
                    Box::new(ZeroClock),
                    (
                        &mut crate::failover::report::RecoveryStatus::NO_ATTEMPT.clone(),
                        0,
                    ),
                );
                let Recovery::Ended(ended) = recovery else {
                    panic!("{context}: the recovery did not end");
                };
                let (role, exit, next) = match fresh {
                    true => (
                        Role::Fresh,
                        Exit::Rerun(Rerun::Unactivated),
                        RecoveryNext::Stop,
                    ),
                    false => (
                        Role::Restart,
                        Exit::Held {
                            recovery: Target::of(&shard_now(&store)),
                        },
                        RecoveryNext::Hold,
                    ),
                };
                assert_eq!(read, role, "{context}");
                assert_eq!(ended.exit, exit, "{context}");
                assert_eq!(
                    class_of(ended.refusal),
                    Some((RecoveryCheck::Driver, next)),
                    "{context}"
                );
                assert!(matches!(ended.device, Release::Unconnected), "{context}");
                assert_eq!(commands(&registry), Vec::<&str>::new(), "{context}");
                let keyed = super::wait_tests::keyed(&recorder);
                assert_eq!(
                    keyed[..2],
                    reads_of(inputs().holder().volume)[..],
                    "{context}"
                );
                assert_eq!(
                    store.0.borrow().commit_count(&key),
                    shard_commits,
                    "{context}: no bump"
                );
                let volume_writes = usize::from(fresh);
                assert_eq!(
                    restart_seq::tests::commits(&store),
                    commits + volume_writes,
                    "{context}"
                );
                let now = store.0.borrow().current(&key).cloned().unwrap();
                assert_eq!(
                    (now.version, now.value),
                    (stored.version, stored.value),
                    "{context}"
                );
            }
        }
    }
}

#[test]
fn the_same_owned_records_at_shared_reach_run_their_sequence_to_its_bump() {
    let arena = arena_with(16, 9);
    let clock = Ticking::default();
    let (store, _) = owned(false);
    let read = role(&mut client(&store), shard(), inputs().holder());
    assert_eq!(read, Ok(Role::Restart));
    let registry = own_holds();
    let restarted = recovered(Role::Restart, &store, driver(&registry).0, &arena, &clock);
    assert!(matches!(restarted, Recovery::Tenure(_)));
    assert_eq!(shard_now(&store).attempts, 5);
    let (store, _) = owned(true);
    let read = role(&mut client(&store), shard(), inputs().holder());
    assert_eq!(read, Ok(Role::Fresh));
    let registry = shared_table(Vec::new());
    let started = recovered(
        Role::Fresh,
        &store,
        fresh_driver(&registry).0,
        &arena,
        &clock,
    );
    assert!(!matches!(started, Recovery::Waits));
    assert_eq!(fresh_tests::shard_now(&store).attempts, 1);
}

#[test]
fn a_single_reach_record_keeps_each_role_the_volume_state_gives_ahead_of_its_owner_s_fresh_or_restart_role()
 {
    use crate::failover::records::Reach;
    use crate::failover::takeover::tests::rewrite;
    let elsewhere = VolumeId::new("vol-0c").unwrap();
    let cases = [
        (volume_id(), VolumeState::Retired, Some(Role::Retired)),
        (volume_id(), VolumeState::Deleted, Some(Role::Retired)),
        (elsewhere, VolumeState::Active, Some(Role::Retired)),
        (elsewhere, VolumeState::Retired, Some(Role::Retired)),
        (elsewhere, VolumeState::Fresh, Some(Role::Unnamed)),
        (elsewhere, VolumeState::Provisioning, Some(Role::Unnamed)),
        (volume_id(), VolumeState::Active, None),
        (volume_id(), VolumeState::Fresh, None),
        (volume_id(), VolumeState::Provisioning, None),
    ];
    for reach in [Reach::Instance, Reach::Attached] {
        for attempts in [0, 4] {
            let owned = match attempts {
                0 => Role::Fresh,
                _ => Role::Restart,
            };
            for (active, state, by_state) in cases {
                let expected = by_state.unwrap_or(owned);
                let held = VolumeRecord { state, ..with_c() };
                let named = ShardRecord {
                    active,
                    ..shard_record(attempts)
                };
                let store = store(named, held);
                rewrite(&store, |record| ShardRecord {
                    spare: None,
                    standby: None,
                    reach,
                    ..record
                });
                let (read, calls) = traced_role(&store, &holder_of(owner_host()));
                let context = format!("{reach:?} E {attempts} {active:?} {state:?}");
                assert_eq!(read, Ok(expected), "{context}");
                assert_eq!(calls, two_reads(), "{context}");
                let unnamed = by_state.unwrap_or(Role::Unnamed);
                for other in [b_host(), c_host()] {
                    let (read, calls) = traced_role(&store, &holder_of(other));
                    assert_eq!(read, Ok(unnamed), "{context} {other:?}");
                    assert_eq!(calls, two_reads(), "{context} {other:?}");
                }
            }
            let store = store(shard_record(attempts), with_c());
            rewrite(&store, |record| ShardRecord {
                spare: None,
                standby: Some(c_host()),
                reach,
                ..record
            });
            let (read, calls) = traced_role(&store, &holder_of(c_host()));
            assert_eq!(
                read,
                Err(StoreError::Codec(CodecError::Field)),
                "{reach:?} E {attempts}: a single-reach record that names a standby"
            );
            assert_eq!(calls, two_reads(), "{reach:?} E {attempts}");
        }
    }
}

/// The turn-clock time each marking case starts an incarnation at.
const STARTED_US: u64 = 4_000;
/// The time past [`STARTED_US`] at which a marking case reads the volume's recovery part.
const AGE_US: u64 = 70;

/// How a marking case's incarnation ended.
#[derive(Debug, PartialEq)]
enum Ending {
    /// The target of the tenure the sequence acquired.
    Tenure(Target),
    Exit(Exit),
    Waits,
}

/// One incarnation of `role` over `store`, through a fencer over `disk` that reads `clock`, and the recovery part
/// that `status`, the volume's recovery status, reads [`AGE_US`] after the incarnation's start at [`STARTED_US`]. A
/// table that still owns a command ends through the proven stop.
fn marked(
    role: Role,
    store: &Shared,
    (disk, control): (Reserving, SimControl),
    clock: &dyn crate::storage::ServingClock,
    status: &mut RecoveryStatus,
) -> (Ending, crate::failover::report::Recovery) {
    let stores = (store, &mut client(store));
    marked_through(role, stores, (disk, control), clock, status)
}

type Labels = (
    Option<RecoveryKind>,
    Option<crate::failover::report::RecoveryOutcome>,
    Option<RecoveryCheck>,
    Option<RecoveryNext>,
    Option<crate::failover::report::StoreClass>,
);

fn recovery_labels(part: &crate::failover::report::Recovery) -> Labels {
    (part.kind, part.outcome, part.check, part.next, part.store)
}

/// Recovery sends store requests through the client of `stores`.
fn marked_through<S: crate::storage::store::Store>(
    role: Role,
    stores: (&Shared, &mut Client<S, MemLog>),
    (disk, control): (Reserving, SimControl),
    clock: &dyn crate::storage::ServingClock,
    status: &mut RecoveryStatus,
) -> (Ending, crate::failover::report::Recovery) {
    let arena = arena_with(16, 9);
    let serving = Box::new(ZeroClock);
    let marks = (&mut *status, STARTED_US);
    let device = (disk, &arena, clock);
    let ending = match recovered_through(role, stores, device, serving, marks) {
        Recovery::Tenure(tenure) => Ending::Tenure(tenure.target()),
        Recovery::Ended(ended) => {
            if let Release::Outstanding(table) = ended.device {
                drop(stop(table, &control));
            }
            Ending::Exit(ended.exit)
        }
        Recovery::Waits => Ending::Waits,
    };
    (ending, status.recovery(STARTED_US + AGE_US))
}

/// The recovery part of a completed attempt of `kind`, the `attempts`-th of its status, read [`AGE_US`] after its
/// start.
fn completed(kind: RecoveryKind, attempts: u32) -> crate::failover::report::Recovery {
    crate::failover::report::Recovery {
        kind: Some(kind),
        outcome: Some(crate::failover::report::RecoveryOutcome::Completed),
        attempts: Some(attempts),
        age_us: Some(AGE_US),
        ..crate::failover::report::Recovery::UNAVAILABLE
    }
}

/// A restart that acquires its tenure leaves the volume's recovery status at one completed attempt started at the
/// incarnation's turn time. Its kind is `restart` over a table where the own pair holds, and `lineage` where the
/// restart preempted another host's recorded pair through its lineage arm.
#[test]
fn a_restart_that_acquires_its_tenure_reads_completed_and_names_the_lineage_arm_only_where_it_ran()
{
    let clock = Ticking::default();
    let records = store(shard_record(4), with_c());
    let mut status = RecoveryStatus::NO_ATTEMPT;
    let plain = driver(&own_holds());
    let (ending, part) = marked(Role::Restart, &records, plain, &clock, &mut status);
    assert_eq!(ending, Ending::Tenure(Target::of(&shard_record(5))));
    assert_eq!(part, completed(RecoveryKind::Restart, 1), "the plain arm");

    let records = store(shard_record(4), with_c());
    let held_by_c = shared_table(vec![
        registrant(own(), 1, false),
        registrant(c_pair(), 2, true),
    ]);
    let mut status = RecoveryStatus::NO_ATTEMPT;
    let arm = driver(&held_by_c);
    let (ending, part) = marked(Role::Restart, &records, arm, &clock, &mut status);
    assert_eq!(ending, Ending::Tenure(Target::of(&shard_record(5))));
    assert_eq!(commands(&held_by_c), ["report", "lineage", "report"]);
    assert_eq!(part, completed(RecoveryKind::Lineage, 1), "the lineage arm");
}

/// A fresh first acquisition that acquires its tenure leaves one completed attempt of kind `fresh`.
#[test]
fn a_fresh_acquisition_that_acquires_its_tenure_reads_kind_fresh_completed() {
    let records = fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record());
    let registry = shared_table(Vec::new());
    let (disk, control) = fresh_driver(&registry);
    let driving = super::fencer_tests::Driving::new(&control, []);
    let mut status = RecoveryStatus::NO_ATTEMPT;
    let (ending, part) = marked(
        Role::Fresh,
        &records,
        (disk, control),
        &driving,
        &mut status,
    );
    let Ending::Tenure(target) = ending else {
        panic!("the fresh path acquired no tenure: {ending:?}");
    };
    assert_eq!(target.attempts, 1);
    assert_eq!(part, completed(RecoveryKind::Fresh, 1));
}

/// A refused sequence leaves its attempt refused with the refusal's class, and the status counts each incarnation
/// that ran a sequence. A restart whose bump reply is lost reads the held restart's part. The next incarnation's
/// restart starts a second attempt, which replaces the first as the last one. A restart whose lineage preempt never
/// completes reads kind `lineage` with the arm's own hold, and a fresh acquisition whose Acquire a foreign holder
/// refuses reads kind `fresh` with the flip its refusal requests.
#[test]
fn a_refused_sequence_reads_refused_with_its_class_and_each_incarnation_counts_one_attempt() {
    use crate::failover::report::{Recovery as Part, RecoveryOutcome};
    let clock = Ticking::default();
    let records = store(shard_record(4), with_c());
    let registry = own_holds();
    for arm in [
        Arm::Pass,
        Arm::Pass,
        Arm::Pass,
        Arm::Timeout { commit: true },
    ] {
        records.schedule(arm);
    }
    let mut status = RecoveryStatus::NO_ATTEMPT;
    let lost = driver(&registry);
    let (ending, part) = marked(Role::Restart, &records, lost, &clock, &mut status);
    let held = Exit::Held {
        recovery: Target::of(&shard_record(4)),
    };
    assert_eq!(ending, Ending::Exit(held));
    assert!(part.unknown_bump_hold(), "{part:?}");
    assert_eq!((part.attempts, part.age_us), (Some(1), Some(AGE_US)));
    let next = driver(&registry);
    let (ending, part) = marked(Role::Restart, &records, next, &clock, &mut status);
    assert_eq!(ending, Ending::Tenure(Target::of(&shard_record(6))));
    assert_eq!(part, completed(RecoveryKind::Restart, 2));

    let records = store(shard_record(4), with_c());
    let held_by_c = shared_table(vec![
        registrant(own(), 1, false),
        registrant(c_pair(), 2, true),
    ]);
    held_by_c.borrow_mut().budget = Some(1);
    let mut status = RecoveryStatus::NO_ATTEMPT;
    let arm = driver(&held_by_c);
    let (ending, part) = marked(Role::Restart, &records, arm, &clock, &mut status);
    let bumped = Exit::Held {
        recovery: Target::of(&shard_record(5)),
    };
    assert_eq!(ending, Ending::Exit(bumped));
    assert_eq!(commands(&held_by_c), ["report", "lineage"]);
    let arm_hold = Part {
        kind: Some(RecoveryKind::Lineage),
        outcome: Some(RecoveryOutcome::Refused),
        check: Some(RecoveryCheck::RecordedHolder),
        next: Some(RecoveryNext::Hold),
        attempts: Some(1),
        age_us: Some(AGE_US),
        ..Part::UNAVAILABLE
    };
    assert_eq!(part, arm_hold, "the lineage arm's own hold");

    let records = fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record());
    let foreign_holds = shared_table(vec![registrant(foreign(), 9, true)]);
    let mut status = RecoveryStatus::NO_ATTEMPT;
    let refused = fresh_driver(&foreign_holds);
    let (ending, part) = marked(Role::Fresh, &records, refused, &clock, &mut status);
    assert!(
        matches!(ending, Ending::Exit(Exit::Retire(_))),
        "{ending:?}"
    );
    let flip = Part {
        kind: Some(RecoveryKind::Fresh),
        outcome: Some(RecoveryOutcome::Refused),
        check: Some(RecoveryCheck::Acquire),
        next: Some(RecoveryNext::Flip),
        attempts: Some(1),
        age_us: Some(AGE_US),
        ..Part::UNAVAILABLE
    };
    assert_eq!(part, flip, "the fresh refusal");
}

/// An attempt ends only with a refusal or with the tenure. A restart whose sequence succeeded while its fencer kept
/// a command ends `Held` with no refusal and builds no tenure, and a restart that unwinds ends `Rerun(Unwound)`:
/// each leaves its attempt running, so the volume keeps its recovery slot.
#[test]
fn an_attempt_that_neither_refused_nor_built_its_tenure_stays_running() {
    use crate::failover::report::{Recovery as Part, RecoveryOutcome};
    let running = Part {
        kind: Some(RecoveryKind::Restart),
        outcome: Some(RecoveryOutcome::Running),
        attempts: Some(1),
        age_us: Some(AGE_US),
        ..Part::UNAVAILABLE
    };
    let records = store(shard_record(4), with_c());
    let mut status = RecoveryStatus::NO_ATTEMPT;
    // The device completes the restart's three commands and leaves the Report the release submits pending.
    let registry = own_holds();
    registry.borrow_mut().budget = Some(3);
    super::fencer::KEEPS_COMMAND.with(|keeps| keeps.set(true));
    let kept = driver(&registry);
    let ticking = Ticking::default();
    let (ending, part) = marked(Role::Restart, &records, kept, &ticking, &mut status);
    let untaken = super::fencer::KEEPS_COMMAND.with(std::cell::Cell::get);
    assert!(!untaken, "the release took the kept command");
    assert_eq!(
        commands(&registry),
        ["report", "preempt", "report", "report"]
    );
    let held = Exit::Held {
        recovery: Target::of(&shard_record(5)),
    };
    assert_eq!(ending, Ending::Exit(held), "the bump committed");
    assert_eq!(part, running, "a kept command");
    assert!(status.running() && status.holds_slot());

    let records = store(shard_record(4), with_c());
    let registry = own_holds();
    registry.borrow_mut().budget = Some(0);
    let unwinding = UnwindsAfterSubmit::over(&registry, None);
    let mut status = RecoveryStatus::NO_ATTEMPT;
    let unwound = driver(&registry);
    let (ending, part) = marked(Role::Restart, &records, unwound, &unwinding, &mut status);
    assert_eq!(ending, Ending::Exit(Exit::Rerun(Rerun::Unwound)));
    assert_eq!(part, running, "an unwound sequence");
}

/// A role that runs no sequence starts no attempt and ends none: a standby and an unnamed host wait and a retired
/// volume ends `Retired`, each with the volume's recovery status as the incarnation found it. The incarnation finds
/// the status earlier incarnations of the writer's boot left: no attempt, a second restart refused at a bump whose
/// reply is unknown, and a restart left running, as after a success whose fencer kept a command.
#[test]
fn a_role_that_runs_no_sequence_leaves_the_recovery_status_as_it_found_it() {
    let records = fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record());
    let clock = Ticking::default();
    let read = Target::of(&fresh_tests::shard_record(1));
    let mut refused = RecoveryStatus::NO_ATTEMPT;
    for started_us in [1, 2] {
        refused.start(RecoveryKind::Restart, started_us);
        refused.refuse(crate::host::agent::tests::unknown_bump(read));
    }
    let mut running = refused;
    running.start(RecoveryKind::Restart, 3);
    let roles = [
        (Role::Unnamed, Ending::Waits),
        (
            Role::Standby {
                target: Target::of(&fresh_tests::shard_record(1)),
            },
            Ending::Waits,
        ),
        (Role::Retired, Ending::Exit(Exit::Retired)),
    ];
    for found in [RecoveryStatus::NO_ATTEMPT, refused, running] {
        for (role, ends) in &roles {
            let mut status = found;
            let unused = driver(&shared_table(Vec::new()));
            let (ending, _) = marked(*role, &records, unused, &clock, &mut status);
            assert_eq!(&ending, ends, "{role:?} over {found:?}");
            assert_eq!(status, found, "{role:?}");
        }
    }
}

/// HOLD-UNDER-NAMED-SHARD at the role read, over one volume that A, C and B attach. Where its record names another
/// shard, the read returns `Retired` for the owner at `E = 0` and at `E > 0`, for the record's standby and for an
/// attached host the record names in no role, so the host runs no sequence and its wait enrolls nothing on that
/// volume. Where the record names no shard, as a shard's first volume has it, or its own shard, each host reads the
/// role the shard record gives it. Each read is the volume read followed by the shard read. The holder of a fresh
/// volume the shard record names in no place reads `Retired` the same way where that volume's record names another
/// shard, and `Unnamed` where it names none or its own.
#[test]
fn a_volume_whose_record_names_another_shard_reads_retired_for_every_host() {
    let another = crate::net::ownership::Shard::new(shard().get() + 1).unwrap();
    let named = ShardRecord {
        standby: Some(c_host()),
        ..shard_record(4)
    };
    let standby = Role::Standby {
        target: Target::of(&named),
    };
    let cases = [
        (shard_record(0), owner_host(), Role::Fresh),
        (shard_record(4), owner_host(), Role::Restart),
        (named, c_host(), standby),
        (named, b_host(), Role::Unnamed),
    ];
    for stamp in [None, Some(shard()), Some(another)] {
        for (record, host, by_the_shard_record) in cases {
            let held = VolumeRecord {
                shard: stamp,
                ..with_c_and_b()
            };
            let expected = match stamp == Some(another) {
                true => Role::Retired,
                false => by_the_shard_record,
            };
            let (read, calls) = traced_role(&store(record, held), &holder_of(host));
            assert_eq!(read, Ok(expected), "naming {stamp:?}: {host:?} {record:?}");
            assert_eq!(calls, two_reads(), "naming {stamp:?}: {host:?}");
        }
        let elsewhere = VolumeId::new("vol-0c").unwrap();
        assert_ne!(elsewhere, named.active);
        let held = VolumeRecord {
            volume: elsewhere,
            state: VolumeState::Fresh,
            shard: stamp,
            ..with_c_and_b()
        };
        let holder = Holder {
            volume: elsewhere,
            ..holder_of(b_host())
        };
        let expected = match stamp == Some(another) {
            true => Role::Retired,
            false => Role::Unnamed,
        };
        let (read, calls) = traced_role(&store(named, held), &holder);
        assert_eq!(read, Ok(expected), "naming {stamp:?}: an unnamed volume");
        assert_eq!(calls, reads_of(elsewhere), "naming {stamp:?}");
    }
}

/// `retirement-parked-fresh` and `fresh-refused`: the fresh first acquisition gives each row's control pair. An
/// acquisition whose first check refuses a volume of foreign creation, ahead of its bump, ends with a request to
/// retire that names the record's `E = 0`, with the stored record still at `E = 0`; its label reads `retire`, and
/// its recovery part reads the first row's control. One that acquires its tenure reads the clean twin's. An
/// acquisition whose record read the store fails ends for a rerun with no request and reads the second row's
/// control, `next` `stop`; one whose coverage fence refuses a malformed page behind its acknowledged bump parks with
/// no request and reads the clean twin's, `next` `restart`. Each row fires once on the entry the report contract
/// carries for its state, built here from those values. The request's park publishes the parked status that
/// carries the first row's entry (REQUEST-PARK), and a host agent that receives that status seals the entry. A
/// refusal that reruns hands the second row's entry over in its final status (`fresh_rerun_status`), and the
/// supervisor that hands such a status to a host agent ships on no tree. No shipped build of this tree runs a
/// host agent beside an owner process, so neither row fires in a deployment. The next
/// incarnation behind a parked one carries the label `retire` on its own entry. The acquisitions here run over
/// stores of their own, so two of them stand in for that incarnation and none continues the parked one's records:
/// with the recovery part of one that acquired its tenure, which requests nothing, and with that of one whose
/// record read failed, which reads `next` `stop`, the first row stays silent beside the label. The second row
/// counts consecutive reports: a refusal that stands for one report fewer than three raises nothing, and a report
/// that reads the next attempt in flight, outcome `running`, ends the run, so three more refused reports behind it
/// fire and two do not. An acquisition whose record checks refuse a page cap below the encoded empty page parks
/// with no request ahead of its bump, at `E = 0` with no restart to name: it reads check `fencing` with `next`
/// `stop`, so the second row fires on its third consecutive parked report and not on its second.
#[test]
fn a_fresh_acquisition_s_refusals_give_the_retirement_parked_fresh_and_fresh_refused_rows() {
    use crate::failover::records::{CoveragePage, CreationSource};
    use crate::failover::report::alarm_tests::{controls, fired_on_entries, window_of};
    use crate::failover::report::{Ended, Phase, RecordedRole, Recovery as Part, VolumeEntry};
    use crate::failover::report::{RecoveryOutcome, StoreClass};
    let labels = recovery_labels;
    let plain = || fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record());
    let clock = Ticking::default();
    let mut status = RecoveryStatus::NO_ATTEMPT;
    let foreign_creation = VolumeRecord {
        source: CreationSource::Foreign,
        ..fresh_tests::volume_record()
    };
    let created = fresh_tests::store(fresh_tests::shard_record(0), foreign_creation);
    let idle = fresh_driver(&shared_table(Vec::new()));
    let (ending, retire) = marked(Role::Fresh, &created, idle, &clock, &mut status);
    let request = Exit::Retire(Target::of(&fresh_tests::shard_record(0)));
    assert_eq!(ending, Ending::Exit(request.clone()), "a request at E = 0");
    assert_eq!(shard_now(&created).attempts, 0, "ahead of the bump");
    let acquires = |records: &Shared| {
        let (disk, control) = fresh_driver(&shared_table(Vec::new()));
        let driving = super::fencer_tests::Driving::new(&control, []);
        let mut status = RecoveryStatus::NO_ATTEMPT;
        marked(Role::Fresh, records, (disk, control), &driving, &mut status)
    };
    let (ending, acquired) = acquires(&plain());
    assert!(matches!(ending, Ending::Tenure(_)), "{ending:?}");
    let parked = controls::retirement_parked_fresh();
    assert_eq!(
        (labels(&retire), labels(&acquired)),
        (labels(&parked.fault), labels(&parked.clean)),
        "retirement-parked-fresh"
    );
    let outage = plain();
    outage.schedule(Arm::Unavailable);
    let (ending, stopped) = acquires(&outage);
    let rerun = Exit::Rerun(Rerun::Records);
    assert_eq!(ending, Ending::Exit(rerun.clone()));
    let capped = ShardRecord {
        page_cap: std::num::NonZeroU32::new(1).unwrap(),
        ..fresh_tests::shard_record(0)
    };
    let narrow = fresh_tests::store(capped, fresh_tests::volume_record());
    let (ending, ahead) = acquires(&narrow);
    let capped = Exit::Refused(Refusal::Fresh(fresh::Check::PageCap));
    assert_eq!(
        ending,
        Ending::Exit(capped.clone()),
        "a page cap the record checks refuse parks with no request"
    );
    assert_eq!(shard_now(&narrow).attempts, 0, "ahead of the bump");
    let stop_at_the_record_checks = (
        Some(RecoveryKind::Fresh),
        Some(RecoveryOutcome::Refused),
        Some(RecoveryCheck::Fencing),
        Some(RecoveryNext::Stop),
        None::<StoreClass>,
    );
    assert_eq!(labels(&ahead), stop_at_the_record_checks, "the narrow cap");
    let fenced = plain();
    let mut seeder = client(&fenced);
    let page = seeder.read::<CoveragePage>(Key::Page(shard(), 0)).unwrap();
    let short = CoveragePage {
        entries: vec![0; 7],
        ..page.value().clone()
    };
    seeder.replace(&page, short).unwrap();
    let (ending, behind) = acquires(&fenced);
    let malformed = Exit::Refused(Refusal::Fresh(fresh::Check::Fence(Withdraw::Malformed {
        page: 0,
    })));
    assert_eq!(
        ending,
        Ending::Exit(malformed.clone()),
        "a malformed page behind the bump parks with no request"
    );
    assert_eq!(
        shard_now(&fenced).attempts,
        1,
        "behind the acknowledged bump"
    );
    let refused = controls::fresh_refused();
    assert_eq!(
        (labels(&stopped), labels(&behind)),
        (labels(&refused.fault), labels(&refused.clean)),
        "fresh-refused"
    );
    let entry = |recovery: Part, phase: Phase, exit: &Exit| VolumeEntry {
        role: Some(RecordedRole::Owner),
        recovery,
        phase: Some(phase),
        ended: Some(Ended::from(exit)),
        ..VolumeEntry::unobserved(fresh_tests::holder().volume, shard())
    };
    let parked = entry(retire, Phase::Parked, &request);
    assert_eq!(fired_on_entries("retirement-parked-fresh", &[parked]), 1);
    let successor = entry(acquired, Phase::Serving, &request);
    assert_eq!(
        fired_on_entries("retirement-parked-fresh", &[successor]),
        0,
        "a successor that acquired its tenure behind the label"
    );
    let successor = entry(stopped, Phase::Starting, &request);
    assert_eq!(
        fired_on_entries("retirement-parked-fresh", &[successor]),
        0,
        "a successor whose record read failed behind the label"
    );
    let window = 3;
    assert_eq!(window_of("fresh-refused"), window, "the row's window");
    assert_eq!(fired_on_entries("fresh-refused", &vec![parked; window]), 0);
    let refused = entry(stopped, Phase::Starting, &rerun);
    let reruns = vec![refused; window];
    assert_eq!(fired_on_entries("fresh-refused", &reruns), 1);
    assert_eq!(
        fired_on_entries("fresh-refused", &reruns[..window - 1]),
        0,
        "one report short of the window"
    );
    assert_eq!(fired_on_entries("retirement-parked-fresh", &reruns), 0);
    let mut next = RecoveryStatus::NO_ATTEMPT;
    next.start(RecoveryKind::Fresh, STARTED_US);
    let running = entry(next.recovery(STARTED_US + AGE_US), Phase::Starting, &rerun);
    let mut in_flight = vec![refused, running];
    in_flight.extend([refused; 2]);
    assert_eq!(
        fired_on_entries("fresh-refused", &in_flight),
        0,
        "an attempt in flight ends the run"
    );
    in_flight.push(refused);
    assert_eq!(fired_on_entries("fresh-refused", &in_flight), 1);
    let bumped = vec![entry(behind, Phase::Parked, &malformed); window];
    assert_eq!(fired_on_entries("fresh-refused", &bumped), 0);
    let unbumped = vec![entry(ahead, Phase::Parked, &capped); window];
    assert_eq!(fired_on_entries("fresh-refused", &unbumped), 1);
    assert_eq!(
        fired_on_entries("fresh-refused", &unbumped[..window - 1]),
        0,
        "the narrow cap, one report short of the window"
    );
}

/// On shard write `at`, `Some(refusal)` yields `Outcome::NotCommitted(refusal)`; `None` enables watermark-log
/// failure before `inner.write`.
struct Unconfirmed {
    inner: Shared,
    at: usize,
    refusal: Option<crate::storage::store::Refusal>,
    fail: std::rc::Rc<std::cell::Cell<bool>>,
    shard_writes: usize,
}

impl crate::storage::store::Store for Unconfirmed {
    fn read(
        &mut self,
        key: &Key,
    ) -> Result<Option<crate::storage::store::Item>, crate::storage::store::Unavailable> {
        self.inner.read(key)
    }

    fn write(
        &mut self,
        key: &Key,
        write: &crate::storage::store::Write,
    ) -> crate::storage::store::Outcome {
        self.shard_writes += usize::from(matches!(key, Key::Shard(_)));
        if matches!(key, Key::Shard(_)) && self.shard_writes == self.at {
            match self.refusal {
                Some(refusal) => return crate::storage::store::Outcome::NotCommitted(refusal),
                None => self.fail.set(true),
            }
        }
        self.inner.write(key, write)
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

#[test]
fn a_fresh_confirm_the_store_refuses_reruns_toward_the_restart_under_no_report_row_and_a_restart_held_on_that_refusal_hands_over_a_status_for_an_unsent_bump_alone()
 {
    use crate::failover::report::alarm_tests::{fired_on_entries, report_rows_firing};
    use crate::failover::report::{RecoveryOutcome, StoreClass};
    use crate::storage::store::Refusal as Refused;
    let fixed = inputs();
    let key = (
        fixed.holder(),
        fixed.shard(),
        crate::host::link::tests::run(2),
    );
    let read_us = STARTED_US + AGE_US;
    let rows = [
        (Some(Refused::Denied), StoreClass::Refused),
        (Some(Refused::Rejected), StoreClass::Refused),
        (Some(Refused::Unsent), StoreClass::Refused),
        (None, StoreClass::Log),
    ];
    for (refusal, class) in rows {
        let created = ShardRecord {
            spare: None,
            ..fresh_tests::shard_record(0)
        };
        let store = fresh_tests::store(created, fresh_tests::volume_record());
        let registry = shared_table(Vec::new());
        let incarnation = |role: Role, at: usize, refusal: Option<Refused>| {
            let log = MemLog::default();
            let wire = Unconfirmed {
                inner: store.clone(),
                at,
                refusal,
                fail: log.fail.clone(),
                shard_writes: 0,
            };
            let mut client = Client::open(wire, log).unwrap();
            let (disk, control) = fresh_driver(&registry);
            let driving = super::fencer_tests::Driving::new(&control, []);
            let mut status = RecoveryStatus::NO_ATTEMPT;
            let stores = (&store, &mut client);
            let (ending, _) = marked_through(role, stores, (disk, control), &driving, &mut status);
            (ending, status)
        };
        let (ending, status) = incarnation(Role::Fresh, 2, refusal);
        let rerun = Exit::Rerun(Rerun::Unactivated);
        assert_eq!(ending, Ending::Exit(rerun.clone()), "{refusal:?}");
        assert_eq!(shard_now(&store).attempts, 1, "{refusal:?}");
        let handed = fresh_rerun_status(key, &rerun, &status, read_us);
        let entry = handed.and_then(|status| status.entry);
        let entry = entry.unwrap_or_else(|| panic!("{refusal:?}: the rerun's final status"));
        assert_eq!(
            recovery_labels(&entry.recovery),
            (
                Some(RecoveryKind::Fresh),
                Some(RecoveryOutcome::Refused),
                Some(RecoveryCheck::Confirm),
                Some(RecoveryNext::Restart),
                Some(class),
            ),
            "{refusal:?}: the labels of the final status's entry"
        );
        let (firing, _) = report_rows_firing(entry);
        assert_eq!(
            firing,
            [],
            "{refusal:?}: the report rows that fire on the final status's entry"
        );
        let Some(refusal) = refusal else {
            continue;
        };
        for bump in [refusal, Refused::Condition] {
            let (ending, status) = incarnation(Role::Restart, 1, Some(bump));
            let held = Exit::Held {
                recovery: Target::of(&fresh_tests::shard_record(1)),
            };
            assert_eq!(ending, Ending::Exit(held.clone()), "{refusal:?}, {bump:?}");
            let held_labels = (
                Some(RecoveryKind::Restart),
                Some(RecoveryOutcome::Refused),
                Some(RecoveryCheck::Bump),
                Some(RecoveryNext::Hold),
                Some(StoreClass::Refused),
            );
            assert_eq!(
                recovery_labels(&status.recovery(read_us)),
                held_labels,
                "{refusal:?}, {bump:?}"
            );
            let handed = held_status(key, &held, &status, read_us);
            match bump {
                Refused::Unsent => {
                    let entry = handed.and_then(|status| status.entry);
                    let entry =
                        entry.expect("the final status of a restart held on an unsent bump");
                    assert_eq!(
                        recovery_labels(&entry.recovery),
                        held_labels,
                        "the labels of the final status's entry"
                    );
                    assert_eq!(fired_on_entries("hold-store", &[entry]), 1);
                }
                _ => assert_eq!(
                    handed, None,
                    "{refusal:?}, {bump:?}: a restart held on a bump the store denied, rejected or \
                     refused on its version condition hands over no final status"
                ),
            }
        }
    }
}

/// A serving clock whose drop unwinds, as an end with no tenure drops the clock that no authority took and as the
/// authority of a tenure that is not brought up drops it. It skips its unwind while its thread is panicking, so a
/// clock that drops as an unwind passes it shows as a failing case and not as an abort.
pub(super) struct SourClock;

impl crate::storage::ServingClock for SourClock {
    fn now_us(&self) -> Option<u64> {
        Some(0)
    }
}

impl Drop for SourClock {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            std::panic::resume_unwind(Box::new("the serving clock's drop unwound"));
        }
    }
}

/// A serving clock whose drop unwinds whether or not its thread is panicking: where it drops as an unwind passes
/// it, its drop is a second panic and the process aborts.
pub(super) struct BitterClock;

impl crate::storage::ServingClock for BitterClock {
    fn now_us(&self) -> Option<u64> {
        Some(0)
    }
}

impl Drop for BitterClock {
    fn drop(&mut self) {
        std::panic::resume_unwind(Box::new("the serving clock's drop unwound"));
    }
}

/// A serving clock for one run of a case that compares a clock whose drop unwinds with one that drops in quiet.
pub(super) fn serving_clock(sours: bool) -> Box<dyn crate::storage::ServingClock> {
    match sours {
        true => Box::new(SourClock),
        false => Box::new(ZeroClock),
    }
}

/// What a case of an unused serving clock reads of a recovery that ended with the table its fencer released: the
/// exit, the cause and the refusal's class. The table, which still owns a command, ends through the proven stop.
fn ended_with_its_table(
    recovery: Recovery<'_, TestPlatform, Reserving>,
    control: &SimControl,
) -> (Exit, Option<super::cause::Cause>, Option<Class>) {
    let Recovery::Ended(ended) = recovery else {
        panic!("the recovery did not end");
    };
    let super::recover::Ended {
        exit,
        device,
        refusal,
        cause,
        ..
    } = *ended;
    let Release::Outstanding(table) = device else {
        panic!("the fencer's table did not come back");
    };
    drop(stop(table, control));
    (exit, cause, class_of(refusal))
}

/// A role that takes no fencer and is given one that had connected ends `Fault` with what that fencer released,
/// and the serving clock it never used drops inside an unwind boundary ahead of that release: a waiting role,
/// and a
/// restart over a record of single reach. Where the clock's drop unwinds, no unwind leaves `recover`: the exit
/// reads `Rerun(Unwound)`, the cause is the fault the quiet drop ends with, and the table that still owns its
/// Report comes back for the proven stop, once, with no store request.
#[test]
fn a_connected_fencer_s_table_comes_back_where_the_unused_clock_s_drop_unwinds() {
    use crate::failover::records::Reach;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    let arena = arena_with(16, 9);
    let clock = Ticking::default();
    let log = fresh_tests::Log::default();
    let waiting = fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record());
    let single = store(shard_record(4), with_c());
    crate::failover::takeover::tests::rewrite(&single, |record| {
        crate::failover::single_reach::tests::single(record, Reach::Attached)
    });
    let standby = Role::Standby {
        target: Target::of(&fresh_tests::shard_record(1)),
    };
    for (role, records, taker) in [
        (Role::Unnamed, &waiting, "a waiting role"),
        (standby, &waiting, "a waiting role"),
        (Role::Restart, &single, "a single-reach sequence"),
    ] {
        let [quiet, sour] = [false, true].map(|sours| {
            let registry = shared_table(vec![registrant(own(), 1, true)]);
            let (disk, control) = driver(&registry);
            let mut fencer = fencer_of(disk, own(), &arena, &clock);
            restart_seq::Device::start(&mut fencer).unwrap();
            registry.borrow_mut().budget = Some(0);
            restart_seq::Device::ready(&mut fencer).unwrap();
            assert!(restart_seq::Device::report(&mut fencer).is_err());
            let run = AssertUnwindSafe(|| {
                let sources = (&mut restart_local(&log), &[][..], &mut Refusals::default());
                traced_recovery_on(role, records, fencer, sources, serving_clock(sours))
            });
            let (recovery, calls) = catch_unwind(run).expect("no unwind leaves recover");
            assert!(calls.is_empty(), "{role:?}: no store request");
            ended_with_its_table(recovery, &control)
        });
        let fault = Exit::Fault(format!("{taker} took a fencer that had connected"));
        assert_eq!(quiet, (fault.clone(), None, None), "{role:?}");
        let unwound = Exit::Rerun(Rerun::Unwound);
        let kept = Some(super::cause::Cause::Exit(fault));
        assert_eq!(sour, (unwound, kept, None), "{role:?}: the exit alone");
    }
}

/// A restart whose first Report never completes refuses with its class and its cause, and the serving clock it
/// never took drops behind the record of that refusal, inside an unwind boundary. Where the clock's drop unwinds,
/// the exit alone reads `Rerun(Unwound)`: the refusal's class and its cause stand as beside a quiet clock, the
/// attempt reads refused on the volume's recovery status, and the table that still owns the Report comes back.
#[test]
fn a_refused_restart_keeps_its_class_and_cause_where_the_unused_clock_s_drop_unwinds() {
    use crate::failover::restart::Failed;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    let [quiet, sour] = [false, true].map(|sours| {
        let records = store(shard_record(4), with_c());
        let registry = own_holds();
        registry.borrow_mut().budget = Some(0);
        let (disk, control) = driver(&registry);
        let (arena, ticking) = (arena_with(16, 9), Ticking::default());
        let mut status = RecoveryStatus::NO_ATTEMPT;
        let run = AssertUnwindSafe(|| {
            let marks = (&mut status, STARTED_US);
            let serving = serving_clock(sours);
            recovered_on(
                Role::Restart,
                &records,
                disk,
                &arena,
                &ticking,
                serving,
                marks,
            )
        });
        let recovery = catch_unwind(run).expect("no unwind leaves recover");
        let ended = ended_with_its_table(recovery, &control);
        (ended, status.recovery(STARTED_US + AGE_US))
    });
    let ((exit, cause, class), part) = quiet;
    // The Report passed its deadline, which the cause says behind the check.
    let check = super::cause::Cause::Restart(Check::FirstReport(Failed(None)));
    let withheld = super::cause::Cause::Late(Box::new(check));
    assert_eq!(cause, Some(withheld), "the quiet refusal's cause");
    assert!(class.is_some(), "the quiet refusal's class");
    assert_ne!(
        exit,
        Exit::Rerun(Rerun::Unwound),
        "the quiet refusal's exit"
    );
    let outcome = crate::failover::report::RecoveryOutcome::Refused;
    assert_eq!(part.outcome, Some(outcome), "the attempt ended refused");
    let ((soured, kept_cause, kept_class), kept_part) = sour;
    assert_eq!(soured, Exit::Rerun(Rerun::Unwound), "the exit alone");
    assert_eq!(
        (kept_cause, kept_class, kept_part),
        (cause, class, part),
        "the refusal's cause, its class and the status stand as beside a quiet clock"
    );
}

/// A sequence that unwinds leaves the serving clock out of its unwinding frame: `recover` holds the clock until a
/// success takes it, so a clock whose drop unwinds whether or not its thread is panicking drops behind the end,
/// inside an unwind boundary. The restart that unwinds behind its first Report ends `Rerun(Unwound)` with the
/// table that still owns the Report. Where the clock drops as the sequence's unwind passes it, its drop is a
/// second panic and the process aborts.
#[test]
fn a_sequence_that_unwinds_leaves_the_clock_whose_drop_always_unwinds_for_the_guarded_drop() {
    let records = store(shard_record(4), with_c());
    let registry = own_holds();
    registry.borrow_mut().budget = Some(0);
    let unwinding = UnwindsAfterSubmit::over(&registry, None);
    let (disk, control) = driver(&registry);
    let arena = arena_with(16, 9);
    let mut status = RecoveryStatus::NO_ATTEMPT;
    let marks = (&mut status, STARTED_US);
    let serving = Box::new(BitterClock);
    let recovery = recovered_on(
        Role::Restart,
        &records,
        disk,
        &arena,
        &unwinding,
        serving,
        marks,
    );
    let (exit, cause, class) = ended_with_its_table(recovery, &control);
    let unwound = Exit::Rerun(Rerun::Unwound);
    assert_eq!(exit, unwound);
    let kept = Some(super::cause::Cause::Exit(unwound));
    assert_eq!(
        (cause, class),
        (kept, None),
        "an unwound sequence refused nothing, and the clock's drop keeps its exit as the cause"
    );
    assert!(
        status.running(),
        "an unwound sequence leaves its attempt running"
    );
}

/// The roles that run no sequence leave the serving clock unused, and `recover` drops it inside an unwind
/// boundary. Where its drop unwinds, a retired role ends `Rerun(Unwound)` with the retired exit as its cause, and a
/// waiting role ends `Rerun(Unwound)` with no cause in the place of `Waits`: each with nothing connected, no store
/// request and no unwind out of `recover`. Under a clock that drops in quiet the same roles end `Retired` and wait.
#[test]
fn a_role_without_a_sequence_ends_unwound_with_nothing_connected_where_its_unused_clock_s_drop_unwinds()
 {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    let store = fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record());
    let arena = arena_with(16, 9);
    let clock = Ticking::default();
    let log = fresh_tests::Log::default();
    let unused = || -> Connected<Reserving> { panic!("a role without a sequence connected") };
    let standby = Role::Standby {
        target: Target::of(&fresh_tests::shard_record(1)),
    };
    for role in [Role::Unnamed, standby, Role::Retired] {
        let retired = (role == Role::Retired).then_some(Exit::Retired);
        let [quiet, sour] = [false, true].map(|sours| {
            let fencer = Fencer::new(&HostGate::qualified(), unused, limits(), &arena, &clock);
            let run = AssertUnwindSafe(|| {
                let sources = (&mut restart_local(&log), &[][..], &mut Refusals::default());
                traced_recovery_on(role, &store, fencer, sources, serving_clock(sours))
            });
            let (recovery, calls) = catch_unwind(run).expect("no unwind leaves recover");
            assert!(calls.is_empty(), "{role:?}: no store request");
            match recovery {
                Recovery::Waits => None,
                Recovery::Ended(ended) => {
                    assert!(matches!(ended.device, Release::Unconnected), "{role:?}");
                    assert_eq!(ended.refusal, None, "{role:?}: no sequence refused");
                    Some((ended.exit, ended.cause))
                }
                Recovery::Tenure(_) => panic!("{role:?} built a tenure"),
            }
        });
        assert_eq!(quiet, retired.clone().map(|exit| (exit, None)), "{role:?}");
        let cause = retired.map(super::cause::Cause::Exit);
        assert_eq!(sour, Some((Exit::Rerun(Rerun::Unwound), cause)), "{role:?}");
    }
}

/// A restart whose sequence succeeded while its fencer kept a command builds no tenure, and the authority it built
/// drops inside an unwind boundary behind the end that holds the fencer's table. Where that drop unwinds, through
/// the serving clock the authority owns, the exit reads `Rerun(Unwound)`, the cause is the held exit of the quiet
/// drop, and the table that still owns the command comes back for the proven stop, once, with the attempt left
/// running as the quiet drop leaves it.
#[test]
fn a_kept_command_s_discarded_authority_ends_unwound_with_the_held_exit_as_its_cause_where_its_drop_unwinds()
 {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    let [quiet, sour] = [false, true].map(|sours| {
        let records = store(shard_record(4), with_c());
        // The device completes the restart's three commands and leaves the Report the release submits pending.
        let registry = own_holds();
        registry.borrow_mut().budget = Some(3);
        super::fencer::KEEPS_COMMAND.with(|keeps| keeps.set(true));
        let (disk, control) = driver(&registry);
        let (arena, ticking) = (arena_with(16, 9), Ticking::default());
        let mut status = RecoveryStatus::NO_ATTEMPT;
        let run = AssertUnwindSafe(|| {
            let marks = (&mut status, STARTED_US);
            let serving = serving_clock(sours);
            recovered_on(
                Role::Restart,
                &records,
                disk,
                &arena,
                &ticking,
                serving,
                marks,
            )
        });
        let recovery = catch_unwind(run).expect("no unwind leaves recover");
        let untaken = super::fencer::KEEPS_COMMAND.with(std::cell::Cell::get);
        assert!(!untaken, "the release took the kept command");
        let ended = ended_with_its_table(recovery, &control);
        (ended, commands(&registry), status.running())
    });
    let held = Exit::Held {
        recovery: Target::of(&shard_record(5)),
    };
    let issued = ["report", "preempt", "report", "report"];
    assert_eq!(quiet.0, (held.clone(), None, None), "the quiet drop");
    assert_eq!((&quiet.1[..], quiet.2), (&issued[..], true));
    let kept = Some(super::cause::Cause::Exit(held));
    assert_eq!(sour.0, (Exit::Rerun(Rerun::Unwound), kept, None));
    assert_eq!(
        (&sour.1, sour.2),
        (&quiet.1, quiet.2),
        "the commands and the attempt"
    );
}

/// The drops a case watches of the two values a recovery's caller gives it, in their order: which value dropped,
/// and whether its thread was panicking as it did.
pub(super) type Watch = std::rc::Rc<std::cell::RefCell<Vec<(&'static str, bool)>>>;

/// The watched drops of a recovery that used neither value: the serving clock and then the connector, each
/// while its thread was not panicking.
pub(super) const CLOCK_THEN_CONNECTOR: [(&str, bool); 2] = [("clock", false), ("connector", false)];

/// A serving clock that enters its drop in `watch` and then unwinds where `unwinds` is set and its thread is not
/// panicking. A drop it enters as panicking is the one a clock whose drop always unwinds turns into a second
/// panic, which aborts the process: a case reads the entry and fails as a case.
pub(super) struct WatchedClock {
    pub(super) watch: Watch,
    pub(super) unwinds: bool,
}

impl crate::storage::ServingClock for WatchedClock {
    fn now_us(&self) -> Option<u64> {
        Some(0)
    }
}

impl Drop for WatchedClock {
    fn drop(&mut self) {
        let panicking = std::thread::panicking();
        self.watch.borrow_mut().push(("clock", panicking));
        if self.unwinds && !panicking {
            std::panic::resume_unwind(Box::new("the serving clock's drop unwound"));
        }
    }
}

/// What a case's connect closure holds beside its driver, watched as [`WatchedClock`] is. A connector that was
/// never called drops with what it holds.
pub(super) struct WatchedCapture {
    pub(super) watch: Watch,
    pub(super) unwinds: bool,
}

impl Drop for WatchedCapture {
    fn drop(&mut self) {
        let panicking = std::thread::panicking();
        self.watch.borrow_mut().push(("connector", panicking));
        if self.unwinds && !panicking {
            std::panic::resume_unwind(Box::new("the connector's capture unwound"));
        }
    }
}

/// What `recover` returned to a case of an uncalled connector: `None` for a role that waits, and the exit, the
/// cause and the refusal's class of an end whose fencer released nothing connected.
type Uncalled = Option<(Exit, Option<super::cause::Cause>, Option<Class>)>;

/// One `recover` of `role` over `store` through a fencer whose connector is never called, under a watched
/// serving clock and with a watched capture in the connector, each of which unwinds as it drops where its flag
/// of `unwinds` is set. Returns what `recover` returned and the watched drops. An unwind that leaves `recover`,
/// a connect that ran and a release of anything connected fail the case.
fn recovered_uncalled(
    role: Role,
    store: &Shared,
    (clock_unwinds, connector_unwinds): (bool, bool),
) -> (Uncalled, Vec<(&'static str, bool)>) {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    let watch = Watch::default();
    let arena = arena_with(16, 9);
    let clock = Ticking::default();
    let log = fresh_tests::Log::default();
    let held = WatchedCapture {
        watch: std::rc::Rc::clone(&watch),
        unwinds: connector_unwinds,
    };
    let connect = move || -> Connected<Reserving> {
        let _held = &held;
        panic!("a recovery that reaches no device step connected")
    };
    let fencer = Fencer::new(&HostGate::qualified(), connect, limits(), &arena, &clock);
    let serving = Box::new(WatchedClock {
        watch: std::rc::Rc::clone(&watch),
        unwinds: clock_unwinds,
    });
    let run = AssertUnwindSafe(|| {
        let sources = (&mut restart_local(&log), &[][..], &mut Refusals::default());
        traced_recovery_on(role, store, fencer, sources, serving).0
    });
    let recovery = catch_unwind(run).unwrap_or_else(|payload| {
        panic!(
            "an unwind left `recover` with {:?} behind the drops {:?}",
            payload.downcast_ref::<&str>(),
            watch.borrow()
        )
    });
    let end = match recovery {
        Recovery::Waits => None,
        Recovery::Ended(ended) => {
            let super::recover::Ended {
                exit,
                device,
                refusal,
                cause,
                ..
            } = *ended;
            assert!(
                matches!(device, Release::Unconnected),
                "the fencer released nothing connected"
            );
            Some((exit, cause, class_of(refusal)))
        }
        Recovery::Tenure(_) => panic!("the recovery took a tenure"),
    };
    let drops = watch.borrow().clone();
    (end, drops)
}

/// A restart that its first record read refuses reaches no device step, so its connector is never called.
/// `recover` drops the unused serving clock inside an unwind boundary ahead of the fencer's release, and takes
/// the uncalled connector out of the fencer and drops it inside a boundary of its own. So no unwind leaves
/// `recover` beside a connector whose drop unwinds, with a clock that drops in quiet or one whose drop unwinds:
/// the clock drops first and neither drops while its thread is panicking, the end's exit reads
/// `Rerun(Unwound)` as the rule of a caller's value whose drop unwinds has it, and the end keeps the refusal's
/// class, its cause and its unconnected release as the run with two quiet drops reads them.
#[test]
fn a_restart_refused_ahead_of_its_connect_keeps_its_end_beside_a_connector_whose_drop_unwinds() {
    let refused = |unwinds: (bool, bool)| {
        let records = store(shard_record(4), with_c());
        records.schedule(Arm::Unavailable);
        let (end, drops) = recovered_uncalled(Role::Restart, &records, unwinds);
        assert_eq!(drops, CLOCK_THEN_CONNECTOR, "{unwinds:?}");
        end.expect("a refused restart ends")
    };
    let (exit, cause, class) = refused((false, false));
    assert_ne!(exit, Exit::Rerun(Rerun::Unwound), "the quiet end's exit");
    assert!(
        matches!(cause, Some(super::cause::Cause::Restart(_))) && class.is_some(),
        "the refusal's cause and class: {cause:?} {class:?}"
    );
    for unwinds in [(false, true), (true, true)] {
        let burst = refused(unwinds);
        assert_eq!(
            burst,
            (Exit::Rerun(Rerun::Unwound), cause.clone(), class),
            "{unwinds:?}: the exit alone changes"
        );
    }
}

/// A waiting role runs no sequence, so the connector of the fencer it is given is never called. `recover` drops
/// the unused serving clock inside an unwind boundary ahead of the fencer's release, and takes the uncalled
/// connector out of the fencer and drops it inside a boundary of its own. The role waits where both drop in
/// quiet. Beside a connector whose drop unwinds, with a clock that drops in quiet or one whose drop unwinds, no
/// unwind leaves `recover` and no connect runs: the clock drops first and neither drops while its thread is
/// panicking, and the role ends `Rerun(Unwound)` with nothing connected, no refusal and no cause.
#[test]
fn a_waiting_role_connects_nothing_and_ends_unwound_beside_a_connector_whose_drop_unwinds() {
    let waited = |unwinds: (bool, bool)| {
        let records =
            fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record());
        let (end, drops) = recovered_uncalled(Role::Unnamed, &records, unwinds);
        assert_eq!(drops, CLOCK_THEN_CONNECTOR, "{unwinds:?}");
        end
    };
    assert_eq!(waited((false, false)), None, "the role waits");
    for unwinds in [(false, true), (true, true)] {
        assert_eq!(
            waited(unwinds),
            Some((Exit::Rerun(Rerun::Unwound), None, None)),
            "{unwinds:?}"
        );
    }
}

struct Recovered {
    ended: Option<(Exit, Option<Cause>, Option<RecoveryRefusal>, bool)>,
    calls: Vec<(bool, Key)>,
    commands: Vec<&'static str>,
    connected: bool,
    attempts: RecoveryStatus,
}

fn recovered_under(time: &Source<'_>, role: Role, attempts: RecoveryStatus) -> Recovered {
    recovered_with(time, role, attempts, false)
}

/// [`recovered_under`], with a serving clock whose drop unwinds where `sours`.
fn recovered_with(
    time: &Source<'_>,
    role: Role,
    mut attempts: RecoveryStatus,
    sours: bool,
) -> Recovered {
    let (store, mut local) = owned(role == Role::Fresh);
    let (registry, pair) = match role {
        Role::Fresh => (shared_table(Vec::new()), fresh_tests::own()),
        _ => (own_holds(), own()),
    };
    let (disk, control) = super::fencer_tests::host(&registry, pair, 1);
    let arena = arena_with(16, 9);
    let (driving, ticking) = (
        super::fencer_tests::Driving::new(&control, []),
        Ticking::default(),
    );
    let clock: &dyn crate::storage::ServingClock = match role {
        Role::Fresh => &driving,
        _ => &ticking,
    };
    let connected = std::cell::Cell::new(false);
    let connect = || {
        connected.set(true);
        Ok((disk, pair))
    };
    let fencer = Fencer::new(&HostGate::qualified(), connect, limits(), &arena, clock);
    let (mut client, recorder) = traced_client(&store);
    let recovery = recover(
        (&HostGate::qualified(), time),
        (role, reached_over(&store)),
        (&inputs(), &[]),
        Sources {
            client: &mut client,
            local: &mut local,
            plane: &mut fresh_tests::plane(),
            refusals: &mut Refusals::default(),
        },
        fencer,
        serving_clock(sours),
        (&mut attempts, 7),
    );
    let ended = match recovery {
        Recovery::Tenure(_) => None,
        Recovery::Ended(ended) => {
            let unconnected = matches!(ended.device, Release::Unconnected);
            Some((ended.exit, ended.cause, ended.refusal, unconnected))
        }
        Recovery::Waits => panic!("the role waits"),
    };
    Recovered {
        ended,
        calls: super::wait_tests::keyed(&recorder),
        commands: commands(&registry),
        connected: connected.get(),
        attempts,
    }
}

#[test]
fn a_recovery_in_the_initial_time_namespace_starts_its_attempt_and_acquires_its_tenure() {
    for role in [Role::Fresh, Role::Restart] {
        for time in [Source::INITIAL, Source::SINGLE] {
            let recovered = recovered_under(&time, role, RecoveryStatus::NO_ATTEMPT);
            assert_eq!(recovered.ended, None, "{role:?}");
            assert!(recovered.connected && !recovered.calls.is_empty());
            assert!(!recovered.commands.is_empty(), "{role:?}");
            assert_ne!(recovered.attempts, RecoveryStatus::NO_ATTEMPT);
        }
    }
}

#[test]
fn a_recovery_outside_the_initial_time_namespace_ends_ahead_of_its_attempt_its_store_and_its_device()
 {
    let other = Refused::Other {
        inode: PROC_TIME_INIT_INO + 1,
    };
    let unread = Refused::Unverified {
        kind: std::io::ErrorKind::PermissionDenied,
    };
    let sources = [
        (Source::reading(PROC_TIME_INIT_INO + 1), other),
        (
            Source::unreadable(std::io::ErrorKind::PermissionDenied),
            unread,
        ),
    ];
    let mut earlier = RecoveryStatus::NO_ATTEMPT;
    earlier.start(RecoveryKind::Restart, 3);
    assert_ne!(earlier, RecoveryStatus::NO_ATTEMPT, "premise");
    for role in [Role::Fresh, Role::Restart] {
        for (time, refused) in sources {
            let recovered = recovered_under(&time, role, earlier);
            let exit = Exit::Rerun(Rerun::TimeNamespace);
            let cause = Some(Cause::TimeNamespace(refused));
            assert_eq!(
                recovered.ended,
                Some((exit, cause.clone(), None, true)),
                "{role:?}"
            );
            assert!(!recovered.connected, "{role:?}: no connect");
            assert_eq!(recovered.calls, Vec::new(), "{role:?}: no store request");
            assert!(recovered.commands.is_empty(), "{role:?}: no command");
            assert_eq!(recovered.attempts, earlier, "{role:?}: the earlier attempt");
            // The serving clock that no sequence took unwinds as the end drops it: the unwind stays inside the
            // call, the exit reads that drop, and the namespace's refusal stays the cause, with no refusal of
            // a sequence. An end that took the exit it had as its cause there, or that let the unwind out,
            // fails here.
            let soured = recovered_with(&time, role, earlier, true);
            let exit = Exit::Rerun(Rerun::Unwound);
            assert_eq!(soured.ended, Some((exit, cause, None, true)), "{role:?}");
            assert!(!soured.connected, "{role:?}: no connect");
            assert_eq!(soured.calls, Vec::new(), "{role:?}: no store request");
            assert_eq!(soured.attempts, earlier, "{role:?}: the earlier attempt");
        }
    }
}

#[test]
fn a_volume_record_that_names_another_shard_or_none_refuses_each_shared_sequence_with_no_command_to_a_device_that_holds_two_format_ids()
 {
    use crate::failover::retire::Trigger;
    use crate::failover::takeover::tests::{self as takeover_tests, marked, stored_c, takeover_of};
    use crate::host::serve::tests::{host_over, warm_volume};
    use crate::storage::device::sim::Media;
    use crate::storage::volume_fixture::root_formats;
    use crate::storage::{FormatId, Operation, Slot};
    const LOWER: FormatId = FormatId([0x5c; 16]);
    let another = crate::net::ownership::Shard::new(shard().get() + 1).unwrap();
    let unsent = |media: &Media, planted: &[u8], control: &SimControl, registry: &Control| {
        commands(registry).is_empty()
            && control.accepted(Operation::Read) == 0
            && control.accepted(Operation::Write) == 0
            && *media.borrow() == planted
    };
    for named in [None, Some(another)] {
        let (_, media) = warm_volume();
        crate::storage::place_lower_root(&media, LOWER, Slot::A);
        let [Some(LOWER), Some(kept)] = root_formats(&media, 4096) else {
            panic!("premise: slot A holds the lower root of another ID");
        };
        assert_ne!(kept, LOWER, "premise: two format IDs");
        let planted = media.borrow().clone();
        let arena = arena_with(16, 9);
        let clock = Ticking::default();

        let held = VolumeRecord {
            shard: named,
            ..with_c()
        };
        let records = store(shard_record(4), held);
        let registry = own_holds();
        let (disk, control) = host_over(&registry, &media, own());
        let (exit, _) = ended(recovered(Role::Restart, &records, disk, &arena, &clock));
        let expected = match named {
            None => Exit::Deposed,
            Some(_) => Exit::Retire(Target::of(&shard_record(4))),
        };
        assert_eq!(exit, expected, "naming {named:?}: the restart");
        assert_eq!(shard_now(&records), shard_record(4), "naming {named:?}");
        assert!(
            unsent(&media, &planted, &control, &registry),
            "naming {named:?}: the restart sent its device a command"
        );

        let held = VolumeRecord {
            shard: named,
            ..fresh_tests::volume_record()
        };
        let records = fresh_tests::store(fresh_tests::shard_record(0), held);
        let registry = shared_table(Vec::new());
        let (disk, control) = host_over(&registry, &media, fresh_own());
        let (exit, _) = ended(recovered(Role::Fresh, &records, disk, &arena, &clock));
        let expected = match named {
            None => Exit::Deposed,
            Some(_) => Exit::Retire(Target::of(&fresh_tests::shard_record(0))),
        };
        assert_eq!(exit, expected, "naming {named:?}: the fresh acquisition");
        assert_eq!(
            fresh_tests::shard_now(&records),
            fresh_tests::shard_record(0),
            "naming {named:?}"
        );
        assert!(
            unsent(&media, &planted, &control, &registry),
            "naming {named:?}: the fresh acquisition sent its device a command"
        );

        let held = marked(VolumeRecord {
            shard: named,
            ..with_c()
        });
        let records = store(takeover_tests::shard_record(), held);
        let registry = own_holds();
        let (disk, control) = host_over(&registry, &media, c_pair());
        let mut fencer = fencer_of(disk, c_pair(), &arena, &clock);
        let refused = takeover_of(&records, c_host())
            .run(&mut client(&records), &stored_c(), &mut fencer)
            .expect_err("the takeover over a volume record of another name");
        assert_eq!(
            (refused.check, refused.recovery),
            (
                crate::failover::takeover::Check::Volume(Trigger::VolumeState),
                None
            ),
            "naming {named:?}: the takeover"
        );
        assert_eq!(
            shard_now(&records),
            takeover_tests::shard_record(),
            "naming {named:?}"
        );
        assert!(
            unsent(&media, &planted, &control, &registry),
            "naming {named:?}: the takeover sent its device a command"
        );
    }
}

/// WINDOW-WAIT: the host reads the serving clock behind the `Ok` of a sequence's preempt and never ahead of it.
/// The clock here reads 1 once the owner's registration has left the reservation table and 0 before, so a reading
/// taken at the takeover's write, or anywhere ahead of the preempt, reads 0. A takeover that stops ahead of its
/// preempt leaves no reading, and the attach gate then counts from its own.
#[test]
fn the_host_reads_the_serving_clock_behind_the_ok_of_a_displacing_preempt() {
    use crate::failover::takeover::tests::{
        Card, a_holds_c_registered, c_host, c_pair, fence_owner, stored_c, takeover_of, with_c,
    };
    let shard = crate::failover::takeover::tests::shard_record();
    for stops in [false, true] {
        let records = store(shard, with_c());
        fence_owner(&records);
        let reservation = a_holds_c_registered();
        let read = || {
            let held = reservation.borrow();
            let displaced = !held.entries.iter().any(|entry| entry.pair == own());
            Some(u64::from(displaced))
        };
        let mut card = Card::new(c_pair(), &reservation);
        card.stop_at = stops.then_some(3);
        let mut timed = super::recover::Timed::over(&mut card, &read);
        let mut client = crate::storage::store_tests::client(&records);
        let taken = takeover_of(&records, c_host()).run(&mut client, &stored_c(), &mut timed);
        match stops {
            false => {
                assert!(taken.expect("the takeover").displaced());
                assert_eq!(timed.since, Some(Some(1)), "read behind the preempt");
            }
            true => {
                assert!(taken.is_err(), "the takeover stopped ahead of its preempt");
                assert_eq!(timed.since, None, "no preempt returned `Ok`");
            }
        }
    }
}
