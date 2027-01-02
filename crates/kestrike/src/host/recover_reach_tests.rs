use std::rc::Rc;

use super::fencer::{Fencer, Release};
use super::recover::{Reached, Recovery, Role, Sources, Tenure, recover, survey};
use super::recover_tests::{inputs, role_pair};
use super::{Exit, HostGate, Rerun};
use crate::bind::DeviceKind;
use crate::failover::fresh::Refusals;
use crate::failover::fresh::tests as fresh_tests;
use crate::failover::poll::Holder;
use crate::failover::records::ShardRecord;
use crate::failover::report::{RecoveryCheck, RecoveryKind, RecoveryNext};
use crate::failover::restart::{self, Check};
use crate::failover::single_reach::SingleReachCheck;
use crate::failover::single_reach::tests::{
    execution_bytes, fenced_under, fresh_store, instance, reaches, restart_store, single,
};
use crate::host::time_namespace::Source;
use crate::storage::BufferArena;
use crate::storage::device::sim::{Media, SimControl, SimDisk, media, sim_attached};
use crate::storage::gate_fixture::{ZeroClock, arena_with, limits, medium};
use crate::storage::store::sim::Shared;
use crate::storage::store_tests::{client, shard};
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume_fixture::{BUFFER, MEDIA, config_for, facts};

/// The mapped device of the mappings fixture, recorded as `kind` with the PCI identity of that kind's first
/// single-reach row: `Instance` for `nvme` and `Attached` for `hdd`.
pub(super) fn mapped(kind: DeviceKind) -> crate::bind::NvmeBinding {
    let nvme = crate::bind::mappings_tests::sample(None).nvme.unwrap();
    let pci = match kind {
        DeviceKind::Nvme => (0x1d0f, 0xcd01),
        _ => nvme.pci,
    };
    crate::bind::NvmeBinding { kind, pci, ..nvme }
}

/// The mapped device whose kind and PCI identity classify as `reach`.
pub(crate) fn mapped_at(reach: crate::failover::records::Reach) -> crate::bind::NvmeBinding {
    match reach {
        crate::failover::records::Reach::Attached => mapped(DeviceKind::Hdd),
        _ => mapped(DeviceKind::Nvme),
    }
}

/// An admission that passes.
pub(crate) fn compared() -> crate::storage::device::connect::Compared {
    crate::storage::device::connect::Compared::assumed()
}

pub(super) fn admitted<'a>() -> super::fencer::Admit<'a> {
    Box::new(|reach| Ok(admission_of(mapped_at(reach))))
}

fn spdk_config() -> crate::storage::SpdkConfig {
    crate::storage::SpdkConfig {
        queue_depth: 8,
        queue_pairs: 1,
        timeout_io_us: Some(1_000_000),
        timeout_admin_us: 1_000_000,
        slice: None,
    }
}

pub(crate) fn parked_on_device(
    key: (
        &crate::failover::poll::Holder,
        crate::net::ownership::Shard,
        super::link::Run,
    ),
    exit: &super::Exit,
) -> Option<super::link::Status> {
    super::recover::device_status(key, exit)
}

pub(super) fn admission_of(
    entry: crate::bind::NvmeBinding,
) -> crate::storage::device::connect::FreshAdmission {
    admission_on(fresh_tests::local_record(), entry)
}

pub(crate) fn admission_on(
    record: crate::failover::record::LocalRecord,
    entry: crate::bind::NvmeBinding,
) -> crate::storage::device::connect::FreshAdmission {
    let authority = crate::bind::AttachAuthority::of(record, entry);
    crate::storage::device::connect::FreshAdmission::of(authority, spdk_config())
}

fn single_fencer<'a, D, C>(
    gate: &HostGate,
    mapped: &crate::bind::NvmeBinding,
    parts: (C, super::fencer::Admit<'a>),
    arena: &'a BufferArena<TestPlatform>,
) -> Result<Fencer<'a, TestPlatform, D, C>, SingleReachCheck>
where
    D: crate::storage::Disk,
    C: super::fencer::Connect<D>,
{
    let _assumed = crate::storage::device::assume_supplies(mapped.kind);
    Fencer::single_reach(gate, mapped, parts, arena)
}

fn disk_over(
    store: &Media,
    stated: Option<crate::failover::records::Reach>,
    own: crate::failover::evidence::Pair,
) -> (SimDisk, SimControl) {
    let (disk, control) = sim_attached(config_for(7), Rc::clone(store), facts(BUFFER));
    if let Some(reach) = stated {
        control.state_single_reach(own, reach);
    }
    (disk, control)
}

pub(crate) fn local_for(
    role: Role,
    store: &Shared,
    log: &fresh_tests::Log,
) -> fresh_tests::Records {
    match role {
        Role::Fresh => fresh_tests::records(log),
        _ if role_pair(role, store) == fresh_tests::own() => {
            fresh_tests::holding(log, fresh_tests::local_record())
        }
        _ => fresh_tests::holding(log, crate::failover::assignment_tests::record()),
    }
}

pub(crate) fn recovered<'a>(
    store: &Shared,
    device: (&Media, bool),
    arena: &'a BufferArena<TestPlatform>,
) -> (Recovery<'a, TestPlatform, SimDisk>, SimControl) {
    let log = fresh_tests::Log::default();
    let sources = (&inputs(), |role| local_for(role, store, &log));
    recovered_under(store, device, (arena, Box::new(ZeroClock)), sources)
}

pub(crate) fn recovered_under<'a, R>(
    store: &Shared,
    (device, stated): (&Media, bool),
    clocked: (
        &'a BufferArena<TestPlatform>,
        Box<dyn crate::storage::ServingClock>,
    ),
    (inputs, local): (&super::Inputs, impl FnOnce(Role) -> R),
) -> (Recovery<'a, TestPlatform, SimDisk>, SimControl)
where
    R: crate::failover::single_reach::HoldSource + crate::failover::single_reach::HoldRecords,
{
    let (role, _, record) = survey(&mut client(store), shard(), inputs.holder()).unwrap();
    let own = role_pair(role, store);
    let (disk, control) = disk_over(device, stated.then_some(record.reach), own);
    let connect = super::fencer::Admitted(move |_| Ok((disk, own, compared())));
    let mut local = local(role);
    let selected = (role, record);
    let recovery = recovered_clocked(store, selected, (inputs, &mut local), connect, clocked);
    (recovery, control)
}

struct PastWait {
    inner: Box<dyn crate::storage::ServingClock>,
    disk: Rc<std::cell::OnceCell<SimControl>>,
}

impl crate::storage::ServingClock for PastWait {
    fn now_us(&self) -> Option<u64> {
        let crossed = self.disk.get().is_some_and(|disk| disk.admissions() > 0);
        let waited = u64::from(crossed) * (crate::failover::single_reach::GENERATION_WAIT_US + 1);
        self.inner.now_us().map(|now| now + waited)
    }
}

pub(crate) fn past_the_wait(
    inner: Box<dyn crate::storage::ServingClock>,
    disk: SimControl,
) -> Box<dyn crate::storage::ServingClock> {
    Box::new(PastWait {
        inner,
        disk: Rc::new(std::cell::OnceCell::from(disk)),
    })
}

pub(crate) fn recovered_past_the_wait<'a, R>(
    store: &Shared,
    device: (&Media, bool),
    (arena, inner): (
        &'a BufferArena<TestPlatform>,
        Box<dyn crate::storage::ServingClock>,
    ),
    sources: (&super::Inputs, impl FnOnce(Role) -> R),
) -> (Recovery<'a, TestPlatform, SimDisk>, SimControl)
where
    R: crate::failover::single_reach::HoldSource + crate::failover::single_reach::HoldRecords,
{
    let disk = Rc::<std::cell::OnceCell<_>>::default();
    let clock = PastWait {
        inner,
        disk: Rc::clone(&disk),
    };
    let clocked: (_, Box<dyn crate::storage::ServingClock>) = (arena, Box::new(clock));
    let (recovery, control) = recovered_under(store, device, clocked, sources);
    assert!(disk.set(control.clone()).is_ok(), "the control is set once");
    (recovery, control)
}

fn recovered_over<'a, C, R>(
    store: &Shared,
    selected: (Role, ShardRecord),
    sources: (&super::Inputs, &mut R),
    connect: C,
    arena: &'a BufferArena<TestPlatform>,
) -> Recovery<'a, TestPlatform, SimDisk>
where
    C: super::fencer::Connect<SimDisk>,
    R: crate::failover::single_reach::HoldSource + crate::failover::single_reach::HoldRecords,
{
    recovered_clocked(
        store,
        selected,
        sources,
        connect,
        (arena, Box::new(ZeroClock)),
    )
}

pub(super) fn recovered_clocked<'a, C, R>(
    store: &Shared,
    (role, record): (Role, ShardRecord),
    (inputs, local): (&super::Inputs, &mut R),
    connect: C,
    (arena, serving): (
        &'a BufferArena<TestPlatform>,
        Box<dyn crate::storage::ServingClock>,
    ),
) -> Recovery<'a, TestPlatform, SimDisk>
where
    C: super::fencer::Connect<SimDisk>,
    R: crate::failover::single_reach::HoldSource + crate::failover::single_reach::HoldRecords,
{
    let gate = HostGate::qualified();
    let fencer = single_fencer(
        &gate,
        &mapped_at(record.reach),
        (connect, admitted()),
        arena,
    )
    .expect("nvme is recorded as single-reach");
    recover(
        (&gate, &Source::INITIAL),
        (role, Reached::of(&record, execution_bytes())),
        (inputs, &[]),
        Sources {
            client: &mut client(store),
            local,
            plane: &mut fresh_tests::plane(),
            refusals: &mut Refusals::default(),
        },
        fencer,
        serving,
        (
            &mut crate::failover::report::RecoveryStatus::NO_ATTEMPT.clone(),
            0,
        ),
    )
}

pub(crate) fn tenure<'a>(
    recovery: Recovery<'a, TestPlatform, SimDisk>,
) -> Tenure<'a, TestPlatform, SimDisk> {
    match recovery {
        Recovery::Tenure(tenure) => *tenure,
        Recovery::Ended(ended) => panic!("the sequence ended {:?} {:?}", ended.exit, ended.refusal),
        Recovery::Waits => panic!("the role waits"),
    }
}

fn ended(recovery: Recovery<'_, TestPlatform, SimDisk>) -> Exit {
    match recovery {
        Recovery::Ended(ended) => {
            assert!(matches!(
                ended.device,
                Release::Driver(_) | Release::Unconnected
            ));
            assert!(ended.refusal.is_some(), "the refusal's class is kept");
            ended.exit
        }
        Recovery::Tenure(_) => panic!("the sequence took a tenure"),
        Recovery::Waits => panic!("the role waits"),
    }
}

fn shard_now(store: &Shared) -> ShardRecord {
    crate::failover::restart::tests::shard_now(store)
}

#[test]
fn a_single_reach_owner_restarts_and_crashes_back_to_the_fencing_boundary_with_no_operator() {
    for reach in reaches() {
        owner_restarts_back_to_the_boundary(reach);
    }
}

fn owner_restarts_back_to_the_boundary(reach: crate::failover::records::Reach) {
    let record = single(crate::failover::restart::tests::shard_record(3), reach);
    let store = restart_store(record);
    let device = media(MEDIA);
    let arena = arena_with(16, 9);
    let (unstated, control) = recovered(&store, (&device, false), &arena);
    assert_eq!(
        ended(unstated),
        Exit::Held {
            recovery: crate::failover::retire::Target::of(&record)
        }
    );
    assert_eq!(
        shard_now(&store),
        record,
        "no bump behind the refused statement"
    );
    assert_eq!(medium(&control), 0);
    let mut sessions = Vec::new();
    for incarnation in 0..2 {
        let (recovery, control) = recovered(&store, (&device, true), &arena);
        let tenure = tenure(recovery);
        let session = tenure.authority.session();
        assert_eq!(session.target().attempts, 4 + incarnation, "{incarnation}");
        assert_eq!(
            shard_now(&store).binding.map(|bound| bound.execution),
            Some(execution_bytes())
        );
        assert!(
            fenced_under(&store, session),
            "{incarnation}: every page fenced again"
        );
        assert_eq!(
            medium(&control),
            0,
            "{incarnation}: no medium command before the gate"
        );
        sessions.push(session.get());
    }
    assert!(sessions[0] < sessions[1], "sessions rise strictly");
}

#[test]
fn a_single_reach_fresh_owner_reaches_the_boundary_and_a_stop_behind_its_bump_restarts() {
    for reach in reaches() {
        fresh_owner_reaches_the_boundary(reach);
    }
}

fn fresh_owner_reaches_the_boundary(reach: crate::failover::records::Reach) {
    let arena = arena_with(16, 9);
    let record = single(fresh_tests::shard_record(0), reach);
    let store = fresh_store(record);
    let device = media(MEDIA);
    let (recovery, control) = recovered(&store, (&device, true), &arena);
    let first = tenure(recovery);
    assert_eq!(first.authority.session().target().attempts, 1);
    assert!(fenced_under(&store, first.authority.session()));
    assert_eq!(medium(&control), 0);
    let stopped = fresh_store(record);
    let (unstated, _) = recovered(&stopped, (&device, false), &arena);
    assert_eq!(ended(unstated), Exit::Rerun(Rerun::Unactivated));
    assert_eq!(shard_now(&stopped).attempts, 1);
    let holder: Holder = *inputs().holder();
    let (role, ..) = survey(&mut client(&stopped), shard(), &holder).unwrap();
    assert_eq!(role, Role::Restart);
    let (recovery, _) = recovered(&stopped, (&device, true), &arena);
    let restarted = tenure(recovery);
    assert_eq!(restarted.authority.session().target().attempts, 2);
    assert!(fenced_under(&stopped, restarted.authority.session()));
}

/// One host-local source serves both recoveries, so the hold the fresh recovery wrote reaches the restart
/// recovery through `recover`'s dispatch.
#[test]
fn a_restart_recovery_behind_an_unconfirmed_fresh_recovery_refuses_a_raced_name_before_its_connect_until_the_hold_s_release()
 {
    for reach in reaches() {
        restart_recovery_under_the_carried_hold(reach);
    }
}

#[test]
#[should_panic(expected = "the refusal precedes the connect")]
fn negative_control_a_restart_recovery_that_ignores_the_carried_hold() {
    use crate::failover::single_reach::tests::{Plant, with_plant};
    with_plant(Plant::IgnoresHold, || {
        restart_recovery_under_the_carried_hold(instance())
    });
}

fn restart_recovery_under_the_carried_hold(reach: crate::failover::records::Reach) {
    use crate::failover::single_reach::HoldSource;
    use crate::failover::single_reach::tests::{Locals, named_checkpoint};
    let arena = arena_with(16, 9);
    let store = fresh_store(single(fresh_tests::shard_record(0), reach));
    let device = media(MEDIA);
    let holder: Holder = *inputs().holder();
    let mut local = Locals::default();
    let recover_over = |local: &mut Locals, stated: bool| {
        let (role, _, record) = survey(&mut client(&store), shard(), &holder).unwrap();
        let own = role_pair(role, &store);
        let (disk, control) = disk_over(&device, stated.then_some(record.reach), own);
        let connected = Rc::new(std::cell::Cell::new(false));
        let reached = Rc::clone(&connected);
        let connect = super::fencer::Admitted(move |_| {
            reached.set(true);
            Ok((disk, own, compared()))
        });
        let recovery = recovered_over(&store, (role, record), (&inputs(), local), connect, &arena);
        (role, recovery, control, connected)
    };

    let (role, stopped, ..) = recover_over(&mut local, false);
    assert_eq!(role, Role::Fresh);
    assert_eq!(ended(stopped), Exit::Rerun(Rerun::Unactivated));
    assert_eq!(shard_now(&store).attempts, 1, "{reach:?}: the fresh bump");
    assert!(
        local.stands(),
        "{reach:?}: the fresh recovery's hold stands behind its stop"
    );
    let mut other = client(&store);
    let read = other
        .read::<ShardRecord>(crate::storage::store::Key::Shard(shard()))
        .unwrap();
    let named = ShardRecord {
        checkpoint: Some(named_checkpoint()),
        cut: 5,
        ..*read.value()
    };
    other.replace(&read, named).unwrap();

    let (role, refused, control, connected) = recover_over(&mut local, true);
    assert_eq!(role, Role::Restart);
    let Recovery::Ended(parked) = refused else {
        panic!("{reach:?}: the restart under the hold took a tenure or waits");
    };
    assert!(
        !connected.get() && matches!(parked.device, Release::Unconnected),
        "{reach:?}: the refusal precedes the connect"
    );
    assert_eq!(
        parked.exit,
        Exit::Refused(super::Refusal::SingleReach(SingleReachCheck::Unconfirmed)),
        "{reach:?}: the incarnation parks"
    );
    let unconfirmed = crate::storage::OpenReason::SingleReach(SingleReachCheck::Unconfirmed);
    assert_eq!(
        parked.cause,
        Some(super::cause::Cause::Open(unconfirmed)),
        "{reach:?}: the refusal's cause is the single-reach check"
    );
    assert_eq!(shard_now(&store), named, "{reach:?}: no bump");
    assert_eq!(medium(&control), 0, "{reach:?}");
    assert!(local.stands(), "{reach:?}: the hold stands");

    local.release_held(&fresh_tests::local_record()).unwrap();
    let (role, recovery, _, connected) = recover_over(&mut local, true);
    assert_eq!(role, Role::Restart);
    let restarted = tenure(recovery);
    assert!(
        connected.get(),
        "{reach:?}: the restart connects once the hold is released"
    );
    assert_eq!(restarted.authority.session().target().attempts, 2);
    assert_eq!(
        shard_now(&store).checkpoint,
        named.checkpoint,
        "{reach:?}: the restart's bump keeps the name"
    );
}

#[test]
fn a_shared_record_over_a_single_reach_driver_runs_todays_restart_whose_ready_wait_refuses() {
    let record = crate::failover::restart::tests::shard_record(3);
    let store = restart_store(record);
    let device = media(MEDIA);
    let arena = arena_with(16, 9);
    let own = crate::failover::restart::tests::own();
    let (disk, control) = disk_over(&device, Some(instance()), own);
    let log = fresh_tests::Log::default();
    let mut local = fresh_tests::holding(&log, crate::failover::assignment_tests::record());
    let gate = HostGate::qualified();
    let clock = ZeroClock;
    let fencer = Fencer::new(&gate, move || Ok((disk, own)), limits(), &arena, &clock);
    let recovery = recover(
        (&gate, &Source::INITIAL),
        (Role::Restart, Reached::of(&record, execution_bytes())),
        (&inputs(), &[]),
        Sources {
            client: &mut client(&store),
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
        panic!("the restart refuses");
    };
    assert_eq!(
        ended.exit,
        Exit::Held {
            recovery: crate::failover::retire::Target::of(&record)
        }
    );
    let class = crate::failover::report::RecoveryRefusal::from(&restart::Refused {
        check: Check::Ready(restart::Failed(None)),
        flip: None,
        recovery: Some(crate::failover::retire::Target::of(&record)),
    });
    assert_eq!(
        ended.refusal,
        Some(class),
        "today's restart refuses its ready wait"
    );
    assert_eq!(shard_now(&store), record);
    assert_eq!(medium(&control), 0);
}

#[test]
fn an_unnamed_attach_error_is_the_single_reach_refusal_s_code() {
    let record = single(crate::failover::restart::tests::shard_record(3), instance());
    let store = restart_store(record);
    let arena = arena_with(16, 9);
    let gate = HostGate::qualified();
    let mut fencer: Fencer<'_, TestPlatform, SimDisk, _> = single_fencer(
        &gate,
        &mapped(DeviceKind::Nvme),
        (
            super::fencer::Admitted(|_| {
                Err(crate::storage::device::connect::ConnectError::Attach(
                    crate::storage::SpdkAttachError::Config,
                ))
            }),
            admitted(),
        ),
        &arena,
    )
    .expect("nvme is recorded as single-reach");
    let refused = super::inputs::single_restart(&inputs(), &[], (instance(), execution_bytes()))
        .run(
            &mut client(&store),
            &crate::failover::restart::tests::sample(),
            &mut fencer,
        )
        .map(drop)
        .unwrap_err();
    assert_eq!(
        refused.check,
        SingleReachCheck::Attach(crate::storage::SpdkAttachError::Config)
    );
    assert_eq!(
        crate::storage::OpenReason::SingleReach(refused.check.clone()).to_string(),
        "SpdkAttachError::Config"
    );
    assert!(matches!(fencer.release(), Release::Refused));
    assert_eq!(shard_now(&store), record);
}

/// A single-reach restart whose connect returns an attach error ends with the sequence's check, which wraps the
/// error, as its cause: the copy the fencer kept replaces no check that names the refusal.
#[test]
fn a_single_reach_restart_s_attach_error_stays_the_cause_its_check_wraps() {
    let record = single(crate::failover::restart::tests::shard_record(3), instance());
    let store = restart_store(record);
    let arena = arena_with(16, 9);
    let log = fresh_tests::Log::default();
    let mut local = local_for(Role::Restart, &store, &log);
    let connect = super::fencer::Admitted(|_| {
        Err(crate::storage::device::connect::ConnectError::Attach(
            crate::storage::SpdkAttachError::Config,
        ))
    });
    let selected = (Role::Restart, record);
    let recovery = recovered_over(&store, selected, (&inputs(), &mut local), connect, &arena);
    let Recovery::Ended(ended) = recovery else {
        panic!("the restart acquired a tenure or waits");
    };
    let check = SingleReachCheck::Attach(crate::storage::SpdkAttachError::Config);
    assert_eq!(
        ended.cause,
        Some(super::cause::Cause::Open(
            crate::storage::OpenReason::SingleReach(check)
        ))
    );
    assert!(matches!(ended.device, Release::Refused));
    assert_eq!(shard_now(&store), record);
}

/// A single-reach fencer whose connect returned an attach error that names no driver condition answers each later
/// start with that error and runs its connect once. A restart that is given such a fencer refuses on the attach
/// its check wraps, whichever error the fencer kept: `Config` parks, and a refused device lock holds at the
/// record's tenure with no bump. A later start that read as success would end the restart on the ready step, with
/// a cause that names nothing.
#[test]
fn a_refused_single_reach_fencer_answers_each_later_start_with_its_attach_error() {
    use crate::failover::single_reach::{Device as _, Start};
    use crate::storage::SpdkAttachError::{Config, DeviceLock};
    for kept in [Config, DeviceLock(std::io::ErrorKind::PermissionDenied)] {
        let record = single(crate::failover::restart::tests::shard_record(3), instance());
        let store = restart_store(record);
        let arena = arena_with(16, 9);
        let log = fresh_tests::Log::default();
        let mut local = local_for(Role::Restart, &store, &log);
        let runs = std::cell::Cell::new(0);
        let refusal = kept.clone();
        let connect = super::fencer::Admitted(|_| {
            runs.set(runs.get() + 1);
            Err(crate::storage::device::connect::ConnectError::Attach(
                refusal,
            ))
        });
        let gate = HostGate::qualified();
        let mapped = mapped_at(record.reach);
        let mut fencer: Fencer<'_, TestPlatform, SimDisk, _> =
            single_fencer(&gate, &mapped, (connect, admitted()), &arena)
                .expect("nvme is recorded as single-reach");
        for _ in 0..2 {
            let started = fencer.start(record.reach);
            assert_eq!(started, Err(Start::Attach(kept.clone())));
        }
        assert_eq!(fencer.refused_attach(), Some(&kept));
        let recovery = recover(
            (&gate, &Source::INITIAL),
            (Role::Restart, Reached::of(&record, execution_bytes())),
            (&inputs(), &[]),
            Sources {
                client: &mut client(&store),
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
            panic!("the restart acquired a tenure or waits");
        };
        assert_eq!(runs.get(), 1, "{kept:?}: the connect ran once");
        let check = SingleReachCheck::Attach(kept.clone());
        match kept {
            Config => {
                let parks = Exit::Refused(super::Refusal::SingleReach(check.clone()));
                assert_eq!(ended.exit, parks);
            }
            _ => assert!(
                matches!(ended.exit, Exit::Held { recovery } if recovery.attempts == record.attempts),
                "{kept:?}: {:?}",
                ended.exit
            ),
        }
        assert_eq!(
            ended.cause,
            Some(super::cause::Cause::Open(
                crate::storage::OpenReason::SingleReach(check)
            )),
            "{kept:?}"
        );
        assert!(matches!(ended.device, Release::Refused), "{kept:?}");
        assert_eq!(shard_now(&store), record, "{kept:?}: no bump");
    }
}

/// A fresh first acquisition admits ahead of its bump and connects behind it. Given a single-reach fencer whose
/// connect already returned an attach error, it refuses at the admission with that error and commits no bump:
/// the shard record stays as it was at `E = 0`, the connect ran once, and the cause is the attach error the
/// fencer kept, whichever it is.
#[test]
fn a_refused_single_reach_fencer_refuses_a_fresh_admission_ahead_of_the_bump() {
    use crate::failover::records::Reach;
    use crate::failover::single_reach::{Device as _, Start};
    use crate::storage::SpdkAttachError::{Config, DeviceLock};
    for kept in [Config, DeviceLock(std::io::ErrorKind::PermissionDenied)] {
        let record = single(fresh_tests::shard_record(0), Reach::Instance);
        let store = fresh_store(record);
        let arena = arena_with(16, 9);
        let log = fresh_tests::Log::default();
        let mut local = local_for(Role::Fresh, &store, &log);
        let runs = std::cell::Cell::new(0);
        let refusal = kept.clone();
        let connect = super::fencer::Admitted(|_| {
            runs.set(runs.get() + 1);
            Err(crate::storage::device::connect::ConnectError::Attach(
                refusal,
            ))
        });
        let gate = HostGate::qualified();
        let mapped = mapped_at(record.reach);
        let mut fencer: Fencer<'_, TestPlatform, SimDisk, _> =
            single_fencer(&gate, &mapped, (connect, admitted()), &arena)
                .expect("nvme is recorded as single-reach");
        let started = fencer.start(record.reach);
        assert_eq!(started, Err(Start::Attach(kept.clone())));
        let recovery = recover(
            (&gate, &Source::INITIAL),
            (Role::Fresh, Reached::of(&record, execution_bytes())),
            (&inputs(), &[]),
            Sources {
                client: &mut client(&store),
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
            panic!("the fresh acquisition acquired a tenure or waits");
        };
        assert_eq!(runs.get(), 1, "{kept:?}: the connect ran once");
        let check = SingleReachCheck::Attach(kept.clone());
        assert_eq!(
            ended.cause,
            Some(super::cause::Cause::Open(
                crate::storage::OpenReason::SingleReach(check)
            )),
            "{kept:?}"
        );
        assert!(matches!(ended.device, Release::Refused), "{kept:?}");
        assert_eq!(shard_now(&store), record, "{kept:?}: no bump");
    }
}

#[test]
fn each_single_reach_refusal_ends_its_incarnation_with_one_exit_and_one_next_step() {
    use crate::failover::report::{RecoveryKind, RecoveryNext, RecoveryStatus};
    use crate::failover::single_reach::tests::single_exit_samples;
    use crate::storage::store::StoreError;
    let shard = crate::failover::restart::tests::shard_record(3);
    let read = crate::failover::retire::Target::of(&shard);
    let rereads = [
        (StoreError::Unknown, "reruns"),
        (StoreError::Withdrawn, "parks"),
        (StoreError::Log, "parks"),
        (StoreError::Namespace, "parks"),
        (
            StoreError::Successor(crate::failover::records::SuccessorRule::PageCap),
            "parks",
        ),
    ]
    .map(|(error, class)| (SingleReachCheck::Reread(error), class));
    let mut parked = 0;
    for (check, class) in single_exit_samples().into_iter().chain(rereads) {
        // The `Role::Fresh` rows refuse before the bump (`E = 0`) and after its acknowledgment (`E = 1`).
        // `Rerun::Unactivated` names a stop at `E = 0` and the same-host restart at `E = 1`.
        for (role, attempts) in [
            (Role::Restart, read.attempts),
            (Role::Fresh, 0),
            (Role::Fresh, 1),
        ] {
            let target = crate::failover::retire::Target { attempts, ..read };
            let refused = crate::failover::single_reach::Refused {
                check: check.clone(),
                recovery: Some(target),
            };
            let (exit, refusal) = super::recover::single_exit(&refused, role);
            let bumped = attempts > 0;
            let (expected, next) = match (class, role) {
                ("deposed", _) => (Exit::Deposed, RecoveryNext::Stop),
                ("records", _) if check == SingleReachCheck::Restart => {
                    (Exit::Rerun(Rerun::Records), RecoveryNext::Restart)
                }
                ("records", _) => (Exit::Rerun(Rerun::Records), RecoveryNext::Stop),
                ("parks", _) => (
                    Exit::Refused(super::Refusal::SingleReach(check.clone())),
                    RecoveryNext::Stop,
                ),
                (_, Role::Restart) => (Exit::Held { recovery: target }, RecoveryNext::Hold),
                _ if bumped => (Exit::Rerun(Rerun::Unactivated), RecoveryNext::Restart),
                _ => (Exit::Rerun(Rerun::Unactivated), RecoveryNext::Stop),
            };
            let context = format!("{check:?} {role:?} E = {attempts}");
            assert_eq!(exit, expected, "{context}");
            parked += usize::from(exit.parks());
            let mut status = RecoveryStatus::NO_ATTEMPT;
            status.start(RecoveryKind::Restart, 0);
            status.refuse(refusal.expect("the refusal's class"));
            assert_eq!(status.recovery(0).next, Some(next), "{context}");
        }
    }
    assert!(parked > 0);
}

#[test]
fn a_single_reach_restart_over_a_reserving_fencer_refuses_its_statement_before_the_bump() {
    let record = single(crate::failover::restart::tests::shard_record(3), instance());
    let store = restart_store(record);
    let device = media(MEDIA);
    let arena = arena_with(16, 9);
    let own = crate::failover::restart::tests::own();
    let (disk, control) = disk_over(&device, Some(instance()), own);
    let gate = HostGate::qualified();
    let clock = ZeroClock;
    let mut fencer = Fencer::new(&gate, move || Ok((disk, own)), limits(), &arena, &clock);
    let refused = super::inputs::single_restart(&inputs(), &[], (instance(), execution_bytes()))
        .run(
            &mut client(&store),
            &crate::failover::restart::tests::sample(),
            &mut fencer,
        )
        .map(drop)
        .unwrap_err();
    assert_eq!(
        refused.check,
        SingleReachCheck::Statement(crate::failover::single_reach::Statement::Limits)
    );
    assert_eq!(shard_now(&store), record, "no bump");
    assert!(matches!(fencer.release(), Release::Unconnected));
    assert_eq!(medium(&control), 0);
}

#[test]
fn a_single_reach_fencer_over_a_kind_recorded_as_reserving_refuses_before_any_bump_or_device_command()
 {
    let device = media(MEDIA);
    let arena = arena_with(16, 9);
    let own = crate::failover::restart::tests::own();
    let (disk, control) = disk_over(&device, Some(instance()), own);
    let connected = Rc::new(std::cell::Cell::new(false));
    let called = Rc::clone(&connected);
    let gate = HostGate::qualified();
    let built = single_fencer(
        &gate,
        &mapped(DeviceKind::Ebs),
        (
            move || {
                called.set(true);
                Ok((disk, own))
            },
            admitted(),
        ),
        &arena,
    );
    let refused = built.map(drop).unwrap_err();
    assert_eq!(
        refused,
        SingleReachCheck::Statement(crate::failover::single_reach::Statement::Limits)
    );
    assert!(
        !connected.get(),
        "the connect never runs, and with no fencer no sequence runs, so no bump"
    );
    assert_eq!(medium(&control), 0, "no device command");
    assert_eq!(refused_construction(&mapped(DeviceKind::Ebs)), refused);
    for kind in [DeviceKind::Nvme, DeviceKind::Hdd] {
        let _assumed = crate::storage::device::assume_supplies(kind);
        let built = Fencer::<'_, TestPlatform, SimDisk, fn() -> _>::single_reach(
            &gate,
            &mapped(kind),
            (
                || unreachable!("the constructor runs no connect"),
                admitted(),
            ),
            &arena,
        );
        assert!(built.is_ok(), "{kind:?} is recorded as single-reach");
    }
}

#[test]
fn a_later_attach_whose_bump_is_unacknowledged_receives_no_authority_and_its_medium_stays_closed() {
    use crate::storage::device::{CommandToken, DeviceRange, Disk, DmaRange, RefusalReason};
    let record = single(crate::failover::restart::tests::shard_record(3), instance());
    let store = restart_store(record);
    let device = media(MEDIA);
    let arena = arena_with(16, 9);
    let (first, _) = recovered(&store, (&device, true), &arena);
    let first = tenure(first);
    let earlier = first.authority.session().get();
    assert_eq!(first.authority.session().target().attempts, 4);
    drop(first);
    for _ in 0..4 {
        store.schedule(crate::storage::store::sim::Arm::Pass);
    }
    store.schedule(crate::storage::store::sim::Arm::Unavailable);
    let (refused, control) = recovered(&store, (&device, true), &arena);
    let Recovery::Ended(ended) = refused else {
        panic!("a later attach whose bump returned no acknowledgment takes no tenure");
    };
    assert!(matches!(ended.exit, Exit::Held { .. }), "{:?}", ended.exit);
    assert_eq!(
        shard_now(&store).attempts,
        4,
        "the later attach holds no session of its own"
    );
    let Release::Driver(mut disk) = ended.device else {
        panic!("the later attach's driver comes back");
    };
    let mut page = [0u8; 4096];
    let memory = DmaRange::new(std::ptr::NonNull::from(&mut page).cast(), 0, 4096);
    let range = DeviceRange::new(0, 4096).unwrap();
    // SAFETY: the driver refuses the read before it reaches `page`, which outlives the driver.
    let read = unsafe { disk.submit_read(CommandToken::from_raw(1), range, memory) };
    assert_eq!(
        read.map_err(|refusal| refusal.reason),
        Err(RefusalReason::NotVerified),
        "the later attach's medium stays closed"
    );
    assert_eq!(
        control.refused(crate::storage::device::sim::Origin::Model),
        1
    );
    drop(disk);
    let (third, _) = recovered(&store, (&device, true), &arena);
    let third = tenure(third);
    assert_eq!(third.authority.session().target().attempts, 5);
    assert!(third.authority.session().get() > earlier);
    assert!(fenced_under(&store, third.authority.session()));
}

#[test]
fn a_non_shared_record_reaches_no_plain_bump_through_the_dispatch_with_or_without_a_stored_binding()
{
    use crate::failover::records::{Execution, TenureBinding};
    use crate::storage::store::Key;
    let holder: Holder = *inputs().holder();
    let ours = TenureBinding {
        instance: holder.instance,
        execution: execution_bytes(),
    };
    let earlier = TenureBinding {
        execution: Execution::new(*b"earlier!"),
        ..ours
    };
    let arena = arena_with(16, 9);
    for reach in reaches() {
        for stored in [None, Some(earlier)] {
            for attempts in [3, 0] {
                let record = ShardRecord {
                    binding: stored,
                    ..match attempts {
                        0 => single(fresh_tests::shard_record(0), reach),
                        _ => single(
                            crate::failover::restart::tests::shard_record(attempts),
                            reach,
                        ),
                    }
                };
                let store = match attempts {
                    0 => fresh_store(record),
                    _ => restart_store(record),
                };
                let commits = || store.0.borrow().commit_count(&Key::Shard(shard()));
                let before = commits();
                let device = media(MEDIA);
                let (recovery, _) = recovered(&store, (&device, true), &arena);
                let tenure = tenure(recovery);
                let committed = shard_now(&store);
                let case = format!("{reach:?} {stored:?} E = {attempts}");
                assert_eq!(
                    committed.binding,
                    Some(ours),
                    "{case}: the caller's binding"
                );
                assert_eq!(committed.attempts, attempts + 1, "{case}");
                assert_eq!(
                    tenure.authority.session().target(),
                    crate::failover::retire::Target::of(&committed),
                    "{case}"
                );
                let writes = if attempts == 0 { 2 } else { 1 };
                assert_eq!(
                    commits() - before,
                    writes,
                    "{case}: the bound bump alone moved E"
                );
            }
        }
    }
}

#[test]
fn a_fresh_owner_whose_volume_awaits_its_attach_event_reruns_and_reaches_the_boundary_after_record_attach()
 {
    use crate::failover::records::{VolumeRecord, VolumeState};
    use crate::storage::store::Key;
    let arena = arena_with(16, 9);
    let device = media(MEDIA);
    let record = single(fresh_tests::shard_record(0), instance());
    let attached = fresh_tests::volume_record();
    let pending = VolumeRecord {
        state: VolumeState::Provisioning,
        events: Vec::new(),
        next: 0,
        pairs: Vec::new(),
        ..attached.clone()
    };
    let store = crate::failover::single_reach::tests::created(record, |shared| {
        fresh_tests::store(shared, pending)
    });
    let holder: Holder = *inputs().holder();
    let (role, ..) = survey(&mut client(&store), shard(), &holder).unwrap();
    assert_eq!(role, Role::Fresh);
    let (waiting, control) = recovered(&store, (&device, true), &arena);
    let Recovery::Ended(ended) = waiting else {
        panic!("a volume with no attach event takes no tenure");
    };
    assert_eq!(ended.exit, Exit::Rerun(Rerun::Unactivated));
    assert_eq!(shard_now(&store), record, "no bump");
    assert_eq!(medium(&control), 0);
    let mut status = crate::failover::report::RecoveryStatus::NO_ATTEMPT;
    status.start(crate::failover::report::RecoveryKind::Fresh, 0);
    status.refuse(ended.refusal.expect("the refusal's class"));
    assert_eq!(
        status.recovery(0).next,
        Some(crate::failover::report::RecoveryNext::Stop),
        "the record stays at E = 0, so the next start runs the fresh sequence and no same-host restart"
    );
    assert!(
        !status.holds_slot(),
        "an owner that awaits its first attach event holds no recovery slot"
    );
    let mut steps = crate::failover::reconcile::Reconciler::new(
        crate::storage::store::Client::open(
            crate::storage::store::sim::AsReconciler(store.clone()),
            crate::storage::store::sim::MemLog::default(),
        )
        .unwrap(),
    );
    let era = attached.events[0].era;
    steps
        .record_attach(attached.volume, holder.host, era)
        .unwrap();
    let stored = client(&store)
        .read::<VolumeRecord>(Key::Volume(attached.volume))
        .unwrap();
    assert_eq!(stored.value().events.len(), 1, "the attach event landed");
    let (role, ..) = survey(&mut client(&store), shard(), &holder).unwrap();
    assert_eq!(role, Role::Fresh, "the owner stays fresh");
    let (recovery, control) = recovered(&store, (&device, true), &arena);
    let first = tenure(recovery);
    assert_eq!(first.authority.session().target().attempts, 1);
    assert!(fenced_under(&store, first.authority.session()));
    assert_eq!(medium(&control), 0);
}

fn reported(
    kind: RecoveryKind,
    refusal: Option<crate::failover::report::RecoveryRefusal>,
) -> (
    Option<RecoveryCheck>,
    Option<RecoveryNext>,
    Option<crate::failover::report::StoreClass>,
) {
    let mut status = crate::failover::report::RecoveryStatus::NO_ATTEMPT;
    status.start(kind, 0);
    status.refuse(refusal.expect("the refusal's class"));
    let read = status.recovery(0);
    (read.check, read.next, read.store)
}

/// Runs `role`'s reservation sequence through `recover` with a selector built from `selector`, over `store`, whose
/// shard record is `stored`, and returns how it ended with the fencer's release and the device's medium count.
fn shared_dispatch_over(
    role: Role,
    store: &Shared,
    (stored, selector): (ShardRecord, ShardRecord),
) -> (
    Exit,
    Option<crate::failover::report::RecoveryRefusal>,
    bool,
    usize,
) {
    let device = media(MEDIA);
    let arena = arena_with(16, 9);
    let own = role_pair(role, store);
    let (disk, control) = disk_over(&device, None, own);
    let log = fresh_tests::Log::default();
    let mut local = match role {
        Role::Fresh => fresh_tests::records(&log),
        _ => fresh_tests::holding(&log, crate::failover::assignment_tests::record()),
    };
    let gate = HostGate::qualified();
    let clock = ZeroClock;
    let fencer = Fencer::new(&gate, move || Ok((disk, own)), limits(), &arena, &clock);
    let version = store
        .0
        .borrow()
        .commit_count(&crate::storage::store::Key::Shard(shard()));
    let recovery = recover(
        (&gate, &Source::INITIAL),
        (role, Reached::of(&selector, execution_bytes())),
        (&inputs(), &[]),
        Sources {
            client: &mut client(store),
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
        panic!("{role:?}: the reservation sequence refuses");
    };
    assert_eq!(shard_now(store), stored, "{role:?}: the record stays");
    assert_eq!(
        store
            .0
            .borrow()
            .commit_count(&crate::storage::store::Key::Shard(shard())),
        version,
        "{role:?}: the record's version stays"
    );
    assert!(log.borrow().is_empty(), "{role:?}: no local-record effect");
    let unconnected = matches!(ended.device, Release::Unconnected);
    (ended.exit, ended.refusal, unconnected, medium(&control))
}

/// The reach the reservation sequence of `role` names in its own refusal over `store`, run directly over a fencer
/// whose connect never runs, so a test reads the variant's reach and not only its report class.
fn refused_reach(role: Role, store: &Shared) -> Option<crate::failover::records::Reach> {
    let arena = arena_with(16, 9);
    let gate = HostGate::qualified();
    let clock = ZeroClock;
    let connect = || -> crate::storage::device::connect::Connected<SimDisk> {
        unreachable!("the sequence refuses before its first device call")
    };
    let mut fencer = Fencer::new(&gate, connect, limits(), &arena, &clock);
    let log = fresh_tests::Log::default();
    match role {
        Role::Fresh => {
            let refused = super::inputs::fresh(&inputs())
                .run(
                    &mut client(store),
                    &mut fresh_tests::plane(),
                    &mut fresh_tests::records(&log),
                    &mut fencer,
                    &mut Refusals::default(),
                )
                .map(drop)
                .unwrap_err();
            match refused.check {
                crate::failover::fresh::Check::Reach(reach) => Some(reach),
                _ => None,
            }
        }
        _ => {
            let local = fresh_tests::holding(&log, crate::failover::assignment_tests::record());
            let refused = super::inputs::restart(&inputs(), &[])
                .run(&mut client(store), &local, &mut fencer)
                .map(drop)
                .unwrap_err();
            match refused.check {
                Check::Reach(reach) => Some(reach),
                _ => None,
            }
        }
    }
}

#[test]
fn a_restart_dispatched_as_shared_over_a_record_of_single_reach_refuses_its_reach_before_any_bump()
{
    use crate::failover::records::Reach;
    let selector = crate::failover::restart::tests::shard_record(3);
    for reach in [Reach::Instance, Reach::Attached] {
        let stored = single(crate::failover::restart::tests::shard_record(3), reach);
        let store = restart_store(stored);
        let (exit, refusal, unconnected, medium) =
            shared_dispatch_over(Role::Restart, &store, (stored, selector));
        assert_eq!(exit, Exit::Rerun(Rerun::Records), "{reach:?}");
        assert_eq!(refused_reach(Role::Restart, &store), Some(reach));
        assert_eq!(
            reported(RecoveryKind::Restart, refusal),
            (Some(RecoveryCheck::Records), Some(RecoveryNext::Stop), None),
            "{reach:?}: the report reads the records label, next stop and no store class"
        );
        assert!(unconnected, "{reach:?}: no device call");
        assert_eq!(medium, 0, "{reach:?}");
    }
}

#[test]
fn a_fresh_sequence_dispatched_as_shared_over_a_record_of_single_reach_refuses_its_reach_before_any_write()
 {
    use crate::failover::records::{Reach, VolumeRecord};
    let selector = fresh_tests::shard_record(0);
    for reach in [Reach::Instance, Reach::Attached] {
        let stored = single(fresh_tests::shard_record(0), reach);
        let store = fresh_store(stored);
        let volume = crate::storage::store::Key::Volume(fresh_tests::volume_record().volume);
        let before = client(&store).read::<VolumeRecord>(volume).unwrap();
        let (exit, refusal, unconnected, medium) =
            shared_dispatch_over(Role::Fresh, &store, (stored, selector));
        assert_eq!(exit, Exit::Rerun(Rerun::Records), "{reach:?}");
        assert_eq!(refused_reach(Role::Fresh, &store), Some(reach));
        assert_eq!(
            reported(RecoveryKind::Fresh, refusal),
            (Some(RecoveryCheck::Records), Some(RecoveryNext::Stop), None),
            "{reach:?}: the report reads the records label, next stop and no store class"
        );
        let after = client(&store).read::<VolumeRecord>(volume).unwrap();
        assert_eq!(after, before, "{reach:?}: no enrollment");
        assert!(unconnected, "{reach:?}: no device call");
        assert_eq!(medium, 0, "{reach:?}");
    }
}

#[test]
fn a_checkpoint_named_behind_the_fresh_bump_parks_at_e_one() {
    use crate::failover::single_reach::tests::{Locals, Script, fresh_for, named_checkpoint};
    use std::sync::atomic::{AtomicBool, Ordering};
    let store = fresh_store(single(fresh_tests::shard_record(0), instance()));
    let writer = store.clone();
    let mut script = Script::new(fresh_tests::own()).on("mint", move || {
        let mut other = client(&writer);
        let read = other
            .read::<ShardRecord>(crate::storage::store::Key::Shard(shard()))
            .unwrap();
        let named = ShardRecord {
            checkpoint: Some(named_checkpoint()),
            cut: 5,
            ..*read.value()
        };
        other.replace(&read, named).unwrap();
    });
    let refused = fresh_for(instance())
        .run(&mut client(&store), &mut Locals::default(), &mut script)
        .map(drop)
        .unwrap_err();
    assert_eq!(refused.check, SingleReachCheck::Named);
    assert_eq!(shard_now(&store).attempts, 1);
    let (exit, refusal) = super::recover::single_exit(&refused, Role::Fresh);
    assert_eq!(
        exit,
        Exit::Refused(super::Refusal::SingleReach(SingleReachCheck::Named)),
        "a Named refusal at E = 1 parks"
    );
    assert!(refusal.is_some());
    let holder = fresh_tests::holder();
    assert_eq!(
        super::recover::role(&mut client(&store), shard(), &holder),
        Ok(Role::Restart),
        "the record names the restart role the park waits under"
    );
    let stop = AtomicBool::new(false);
    let mut periods = 0;
    let waited = super::serve::wait(
        &HostGate::qualified(),
        Role::Restart,
        (shard(), &holder),
        &mut client(&store),
        &stop,
        || {
            periods += 1;
            stop.store(periods > 2, Ordering::Release);
        },
    );
    assert_eq!(
        waited,
        Exit::Stopped,
        "the park holds across its role reads"
    );
    let at_zero = crate::failover::single_reach::Refused {
        check: SingleReachCheck::Named,
        recovery: Some(crate::failover::retire::Target::of(
            &fresh_tests::shard_record(0),
        )),
    };
    assert_eq!(
        super::recover::single_exit(&at_zero, Role::Fresh).0,
        Exit::Refused(super::Refusal::SingleReach(SingleReachCheck::Named)),
        "a step-1 Named at E = 0 parks"
    );
}

#[test]
fn a_fresh_record_that_names_a_checkpoint_at_e_zero_parks_with_no_write() {
    use crate::failover::single_reach::tests::named_checkpoint;
    for reach in reaches() {
        let record = ShardRecord {
            checkpoint: Some(named_checkpoint()),
            cut: 5,
            ..single(fresh_tests::shard_record(0), reach)
        };
        let store = fresh_store(record);
        let version = |store: &Shared| {
            let key = crate::storage::store::Key::Shard(shard());
            store.0.borrow().commit_count(&key)
        };
        let before = version(&store);
        let device = media(MEDIA);
        let arena = arena_with(16, 9);
        let (recovery, control) = recovered(&store, (&device, true), &arena);
        assert_eq!(
            ended(recovery),
            Exit::Refused(super::Refusal::SingleReach(SingleReachCheck::Named)),
            "{reach:?}: the incarnation parks"
        );
        assert_eq!(shard_now(&store), record, "{reach:?}: E stays 0");
        assert_eq!(version(&store), before, "{reach:?}: no shard write");
        assert_eq!(medium(&control), 0, "{reach:?}");
    }
}

#[test]
fn a_single_reach_restart_over_a_chain_past_the_last_lsn_parks_with_no_write_and_no_device_command()
{
    use crate::failover::records::{Label, LabelState, Reach};
    use crate::failover::restart::tests::{past_limit, writes};
    use crate::storage::FormatId;
    use crate::storage::store_tests::{
        NARROW_LIMIT as LSN_LIMIT, ending_at, narrow_writer, plant_chain,
    };
    let narrow = narrow_writer();
    let committed = Label {
        state: LabelState::Committed,
        id: FormatId([0x5a; 16]),
    };
    let record = ShardRecord {
        label: Some(committed),
        ..single(restart::tests::shard_record(3), Reach::Instance)
    };
    let store = restart_store(record);
    let past = ending_at(record, LSN_LIMIT + 9);
    plant_chain(&store, &past);
    let unwritten = writes(&store);
    let device = media(MEDIA);
    let arena = arena_with(16, 9);
    let (recovery, control) = recovered(&store, (&device, true), &arena);
    assert!(
        matches!(&recovery, Recovery::Ended(ended) if matches!(ended.device, Release::Unconnected)),
        "the restart refuses ahead of its connect"
    );
    let exit = ended(recovery);
    assert_eq!(
        exit,
        Exit::Refused(super::Refusal::SingleReach(SingleReachCheck::PastLimit(
            crate::failover::records::PastLimit {
                version: 7,
                ..past_limit(3)
            }
        )))
    );
    assert!(exit.parks(), "the process parks");
    assert_eq!(shard_now(&store), past, "the record is unchanged");
    assert_eq!(
        writes(&store),
        unwritten,
        "no bump and no page write is sent"
    );
    assert_eq!(medium(&control), 0, "no device command");

    plant_chain(&store, &ending_at(record, LSN_LIMIT + 1));
    let (recovery, _control) = recovered(&store, (&device, true), &arena);
    let taken = tenure(recovery);
    assert_eq!(
        (
            taken.authority.session().target().attempts,
            shard_now(&store).attempts
        ),
        (4, 4),
        "a chain that ends at the last LSN's successor bumps and acquires its tenure"
    );

    drop(narrow);
    let store = restart_store(record);
    plant_chain(&store, &past);
    let (recovery, _control) = recovered(&store, (&device, true), &arena);
    let taken = tenure(recovery);
    let bumped = shard_now(&store);
    assert_eq!(
        (taken.authority.session().target().attempts, bumped.attempts),
        (4, 4),
        "this build bumps the same chain and acquires its tenure"
    );
    assert_eq!(
        (bumped.version(), bumped.cut, bumped.ancestry),
        (7, past.cut, past.ancestry),
        "the bump stores the chain in the wide version of its length"
    );
}

#[test]
fn the_fencer_mints_only_from_a_statement_of_the_reach_its_sequence_checked() {
    use crate::failover::records::Reach;
    use crate::failover::single_reach::{Device, Statement};
    let own = fresh_tests::own();
    let device = media(MEDIA);
    let (disk, control) = disk_over(&device, Some(Reach::Instance), own);
    let arena = arena_with(16, 9);
    let gate = HostGate::qualified();
    let mut fencer = single_fencer(
        &gate,
        &mapped(DeviceKind::Nvme),
        (
            super::fencer::Admitted(move |_| Ok((disk, own, compared()))),
            admitted(),
        ),
        &arena,
    )
    .expect("nvme is recorded as single-reach");
    Device::start(&mut fencer, Reach::Instance).unwrap();
    assert_eq!(
        Device::ready(&mut fencer, own),
        Ok((Statement::SingleReach, Some(Reach::Instance)))
    );
    let session = crate::storage::session_at(3, 1);
    assert!(
        Device::mint(&fencer, &session, own, Reach::Instance).is_some(),
        "the checked reach mints"
    );
    assert!(
        Device::mint(&fencer, &session, own, Reach::Attached).is_none(),
        "a caller's reach other than the fencer's mapped reach mints nothing"
    );
    control.state_single_reach(own, Reach::Attached);
    assert!(
        Device::mint(&fencer, &session, own, Reach::Instance).is_none(),
        "a statement of another reach than the checked one mints nothing"
    );
    assert!(
        Device::mint(&fencer, &session, own, Reach::Attached).is_none(),
        "a fencer mapped and readied as Instance mints nothing for a later Attached statement"
    );
    control.state_single_reach(own, Reach::Instance);
    assert!(
        Device::mint(&fencer, &session, own, Reach::Instance).is_some(),
        "a statement of the kept reach mints"
    );
    control.state_single_reach(crate::storage::gate_fixture::foreign(), Reach::Instance);
    assert!(
        Device::mint(&fencer, &session, own, Reach::Instance).is_none(),
        "a statement of another pair mints nothing"
    );
    control.state_single_reach(own, Reach::Instance);
    control.set_gone();
    assert!(
        Device::mint(&fencer, &session, own, Reach::Instance).is_none(),
        "an ended statement mints nothing"
    );
    assert_eq!(medium(&control), 0);
}

#[test]
fn a_fencer_readied_over_a_statement_of_another_reach_mints_nothing_for_a_later_statement_of_its_own()
 {
    use crate::failover::records::Reach;
    use crate::failover::single_reach::{Device, Statement};
    let own = fresh_tests::own();
    let device = media(MEDIA);
    let (disk, control) = disk_over(&device, Some(Reach::Attached), own);
    let arena = arena_with(16, 9);
    let gate = HostGate::qualified();
    let mut fencer = single_fencer(
        &gate,
        &mapped(DeviceKind::Nvme),
        (
            super::fencer::Admitted(move |_| Ok((disk, own, compared()))),
            admitted(),
        ),
        &arena,
    )
    .expect("nvme is recorded as single-reach");
    Device::start(&mut fencer, Reach::Instance).unwrap();
    assert_eq!(
        Device::ready(&mut fencer, own),
        Ok((Statement::SingleReach, Some(Reach::Attached))),
        "the ready wait returns the reach the driver states"
    );
    control.state_single_reach(own, Reach::Instance);
    let session = crate::storage::session_at(3, 1);
    assert!(
        Device::mint(&fencer, &session, own, Reach::Instance).is_none(),
        "the ready wait observed another reach than the fencer's mapping, so the fencer is not stated"
    );
    assert_eq!(
        Device::ready(&mut fencer, own),
        Ok((Statement::SingleReach, Some(Reach::Instance)))
    );
    assert!(
        Device::mint(&fencer, &session, own, Reach::Instance).is_some(),
        "a ready wait that observes the mapping's reach states the fencer"
    );
    control.state_single_reach(own, Reach::Attached);
    assert_eq!(
        Device::ready(&mut fencer, own),
        Ok((Statement::SingleReach, Some(Reach::Attached)))
    );
    control.state_single_reach(own, Reach::Instance);
    assert!(
        Device::mint(&fencer, &session, own, Reach::Instance).is_none(),
        "a later ready wait over another reach returns the fencer to its connected state"
    );
    assert_eq!(medium(&control), 0);
}

#[test]
fn a_single_reach_fencer_refuses_a_start_for_another_reach_than_its_mapping_before_its_connect() {
    use crate::failover::records::Reach;
    use crate::failover::single_reach::{Device, Start};
    let own = fresh_tests::own();
    let device = media(MEDIA);
    let arena = arena_with(16, 9);
    let gate = HostGate::qualified();
    for (mapping, record) in [
        (Reach::Instance, Reach::Attached),
        (Reach::Attached, Reach::Instance),
    ] {
        let (disk, control) = disk_over(&device, Some(mapping), own);
        let connected = Rc::new(std::cell::Cell::new(false));
        let called = Rc::clone(&connected);
        let mut fencer = single_fencer(
            &gate,
            &mapped_at(mapping),
            (
                move || {
                    called.set(true);
                    Ok((disk, own))
                },
                admitted(),
            ),
            &arena,
        )
        .expect("a single-reach mapping");
        assert_eq!(
            Device::start(&mut fencer, record),
            Err(Start::Attach(crate::storage::SpdkAttachError::Authority(
                crate::failover::admission::AdmissionError::Binding
            ))),
            "{mapping:?} {record:?}"
        );
        assert!(
            !connected.get(),
            "{mapping:?} {record:?}: the connect never runs"
        );
        assert!(matches!(fencer.release(), Release::Unconnected));
        assert_eq!(medium(&control), 0);
    }
}

#[test]
fn a_single_reach_fencer_over_a_kind_and_identity_of_shared_reach_refuses_at_construction() {
    let mut off_table = mapped(DeviceKind::Nvme);
    off_table.pci = (0x1d0f, 0x8061);
    let arena = arena_with(16, 9);
    let built = Fencer::<'_, TestPlatform, SimDisk, fn() -> _>::single_reach(
        &HostGate::qualified(),
        &off_table,
        (
            || unreachable!("the constructor runs no connect"),
            admitted(),
        ),
        &arena,
    );
    assert_eq!(
        built.map(drop).unwrap_err(),
        SingleReachCheck::Statement(crate::failover::single_reach::Statement::Neither)
    );
    assert_eq!(
        refused_construction(&off_table),
        SingleReachCheck::Statement(crate::failover::single_reach::Statement::Neither)
    );
}

#[test]
fn a_fresh_record_of_attached_reach_over_an_instance_mapping_refuses_its_admission_before_the_bump()
{
    use crate::failover::admission::AdmissionError;
    use crate::failover::records::Reach;
    use crate::failover::single_reach::tests::{Locals, fresh_for};
    use crate::storage::SpdkAttachError;
    let record = single(fresh_tests::shard_record(0), Reach::Attached);
    let store = fresh_store(record);
    let own = fresh_tests::own();
    let device = media(MEDIA);
    let arena = arena_with(16, 9);
    let gate = HostGate::qualified();
    let fresh = |mapping: Reach, admission: Result<(), SpdkAttachError>| {
        let (disk, control) = disk_over(&device, Some(mapping), own);
        let (connected, admitted) = (
            Rc::new(std::cell::Cell::new(false)),
            Rc::new(std::cell::Cell::new(false)),
        );
        let (called, asked) = (Rc::clone(&connected), Rc::clone(&admitted));
        let mut fencer = single_fencer(
            &gate,
            &mapped_at(mapping),
            (
                move || {
                    called.set(true);
                    Ok((disk, own))
                },
                Box::new(move |reach| {
                    asked.set(true);
                    admission.clone().map(|()| admission_of(mapped_at(reach)))
                }),
            ),
            &arena,
        )
        .expect("a single-reach mapping");
        let refused = fresh_for(Reach::Attached)
            .run(&mut client(&store), &mut Locals::default(), &mut fencer)
            .map(drop)
            .unwrap_err();
        assert!(!connected.get(), "{mapping:?}: no connect");
        assert_eq!(medium(&control), 0, "{mapping:?}");
        (refused.check, admitted.get())
    };
    let binding = SpdkAttachError::Authority(AdmissionError::Binding);
    assert_eq!(
        fresh(Reach::Instance, Ok(())),
        (SingleReachCheck::Attach(binding), false),
        "an instance mapping under an attached record refuses before its admission runs"
    );
    assert_eq!(shard_now(&store).attempts, 0, "no bump");
    let deletion = SpdkAttachError::Authority(AdmissionError::DeleteOnTermination);
    assert_eq!(
        fresh(Reach::Attached, Err(deletion.clone())),
        (SingleReachCheck::Attach(deletion), true),
        "an attached mapping evaluates the attach's admission, its deletion rule, before any bump"
    );
    assert_eq!(shard_now(&store).attempts, 0, "no bump");
}

#[test]
fn a_fresh_admission_over_a_locked_mapping_of_another_reach_than_the_record_refuses_before_the_bump()
 {
    use crate::bind::authority_tests::{Placement, owner_setup};
    use crate::failover::admission::AdmissionError;
    use crate::failover::records::Reach;
    use crate::failover::single_reach::tests::{Locals, fresh_for};
    use crate::storage::SpdkAttachError;
    use crate::storage::device::connect::admit_fresh;
    let own = fresh_tests::own();
    let device = media(MEDIA);
    let arena = arena_with(16, 9);
    let gate = HostGate::qualified();
    let fresh = |record: Reach, locked: Reach| {
        let store = fresh_store(single(fresh_tests::shard_record(0), record));
        let setup = owner_setup();
        let mut written = crate::bind::mappings_tests::sample(None);
        let bdf = mapped_at(locked).bdf;
        written.nvme = Some(mapped_at(locked));
        written.write(&setup.state.join("mappings")).unwrap();
        std::fs::remove_file(setup.host().pci(&bdf).join("driver")).unwrap();
        crate::storage::device::bind_driver(setup.host(), &bdf, crate::bind::VFIO);
        let (disk, control) = disk_over(&device, Some(locked), own);
        let connected = Rc::new(std::cell::Cell::new(false));
        let called = Rc::clone(&connected);
        let mut fencer = single_fencer(
            &gate,
            &mapped_at(record),
            (
                super::fencer::Admitted(move |_| {
                    called.set(true);
                    Ok((disk, own, compared()))
                }),
                Box::new(|reach| {
                    admit_fresh(setup.host(), &setup.lock, &Placement, spdk_config(), reach)
                }),
            ),
            &arena,
        )
        .expect("a single-reach mapping");
        let _assumed = crate::storage::device::assume_supplies(mapped_at(locked).kind);
        let refused = fresh_for(record)
            .run(&mut client(&store), &mut Locals::default(), &mut fencer)
            .map(drop)
            .err()
            .map(|refused| refused.check);
        assert_eq!(medium(&control), 0, "{locked:?}");
        (refused, shard_now(&store).attempts, connected.get())
    };
    let binding = SpdkAttachError::Authority(AdmissionError::Binding);
    let admission = |record: Reach, locked: Reach| {
        let setup = owner_setup();
        let bdf = mapped_at(locked).bdf;
        let mut written = crate::bind::mappings_tests::sample(None);
        written.nvme = Some(mapped_at(locked));
        written.write(&setup.state.join("mappings")).unwrap();
        std::fs::remove_file(setup.host().pci(&bdf).join("driver")).unwrap();
        crate::storage::device::bind_driver(setup.host(), &bdf, crate::bind::VFIO);
        let _assumed = crate::storage::device::assume_supplies(mapped_at(locked).kind);
        admit_fresh(setup.host(), &setup.lock, &Placement, spdk_config(), record).map(drop)
    };
    for (record, other) in [
        (Reach::Attached, Reach::Instance),
        (Reach::Instance, Reach::Attached),
    ] {
        assert_eq!(
            (admission(record, record), admission(record, other)),
            (Ok(()), Err(binding.clone())),
            "the admission itself, apart from the fencer's comparison: a locked mapping of {record:?} reach is admitted for {record:?}, and one of {other:?} reach is refused"
        );
        let (refusal, attempts, connected) = fresh(record, record);
        assert_eq!(
            (refusal, attempts, connected),
            (None, 1, true),
            "premise: the admission passes over a locked mapping of the record's reach {record:?}, and the bump and connect follow"
        );
        assert_eq!(
            fresh(record, other),
            (Some(SingleReachCheck::Attach(binding.clone())), 0, false),
            "the locked mappings name a device of {other:?} reach under a record of {record:?} reach: no bump and no connect"
        );
    }
}

#[test]
fn the_fencer_s_ready_wait_counts_a_statement_for_the_local_record_s_pair_alone_and_its_mint_needs_that_wait()
 {
    use crate::failover::records::Reach;
    use crate::failover::single_reach::{Device, Statement};
    let own = fresh_tests::own();
    let foreign = crate::storage::gate_fixture::foreign();
    let device = media(MEDIA);
    let arena = arena_with(16, 9);
    let gate = HostGate::qualified();
    let session = crate::storage::session_at(3, 1);
    let fencer_over = |stated_for, connected_as| {
        let (disk, control) = disk_over(&device, Some(Reach::Instance), stated_for);
        let fencer = single_fencer(
            &gate,
            &mapped(DeviceKind::Nvme),
            (
                super::fencer::Admitted(move |_| Ok((disk, connected_as, compared()))),
                admitted(),
            ),
            &arena,
        )
        .expect("nvme is recorded as single-reach");
        (fencer, control)
    };
    let single = Ok((Statement::SingleReach, Some(Reach::Instance)));
    let neither = Ok((Statement::Neither, None));

    let (mut fencer, control) = fencer_over(own, own);
    Device::start(&mut fencer, Reach::Instance).unwrap();
    assert!(
        Device::mint(&fencer, &session, own, Reach::Instance).is_none(),
        "a connected fencer whose ready wait read no statement mints nothing"
    );
    assert_eq!(Device::ready(&mut fencer, own), single);
    assert!(Device::mint(&fencer, &session, own, Reach::Instance).is_some());
    control.state_single_reach(foreign, Reach::Instance);
    assert!(
        Device::mint(&fencer, &session, foreign, Reach::Instance).is_none(),
        "a statement for another pair than the connected one mints nothing for that pair"
    );
    assert_eq!(Device::ready(&mut fencer, own), neither);
    control.state_single_reach(own, Reach::Instance);
    assert!(
        Device::mint(&fencer, &session, own, Reach::Instance).is_none(),
        "a statement that returns behind a refused ready wait mints nothing until a ready wait reads it"
    );
    assert_eq!(Device::ready(&mut fencer, own), single);
    assert!(Device::mint(&fencer, &session, own, Reach::Instance).is_some());
    assert_eq!(medium(&control), 0);

    let (mut fencer, control) = fencer_over(foreign, own);
    Device::start(&mut fencer, Reach::Instance).unwrap();
    assert_eq!(
        Device::ready(&mut fencer, own),
        neither,
        "a statement made for another pair than the local record's"
    );
    assert!(Device::mint(&fencer, &session, own, Reach::Instance).is_none());
    assert_eq!(medium(&control), 0);

    let (mut fencer, control) = fencer_over(own, foreign);
    Device::start(&mut fencer, Reach::Instance).unwrap();
    assert_eq!(
        Device::ready(&mut fencer, own),
        neither,
        "a connect that returned another pair than the local record's"
    );
    assert!(Device::mint(&fencer, &session, own, Reach::Instance).is_none());
    assert_eq!(medium(&control), 0);
}

#[test]
fn a_restart_over_a_fencer_whose_driver_states_another_pair_refuses_its_statement_before_the_bump()
{
    use crate::failover::records::Reach;
    use crate::failover::single_reach::Statement;
    use crate::failover::single_reach::tests::restart_for;
    let record = single(restart::tests::shard_record(3), Reach::Instance);
    let own = restart::tests::own();
    let foreign = crate::storage::gate_fixture::foreign();
    let device = media(MEDIA);
    let arena = arena_with(16, 9);
    let gate = HostGate::qualified();
    for (stated_for, connected_as) in [(own, own), (foreign, own), (own, foreign)] {
        let store = restart_store(record);
        let (disk, control) = disk_over(&device, Some(Reach::Instance), stated_for);
        let mut fencer = single_fencer(
            &gate,
            &mapped(DeviceKind::Nvme),
            (
                super::fencer::Admitted(move |_| Ok((disk, connected_as, compared()))),
                admitted(),
            ),
            &arena,
        )
        .expect("nvme is recorded as single-reach");
        let run = restart_for(restart::tests::restart().holder, Reach::Instance).run(
            &mut client(&store),
            &restart::tests::sample(),
            &mut fencer,
        );
        let context = format!("stated for {stated_for:?}, connected as {connected_as:?}");
        if (stated_for, connected_as) == (own, own) {
            let (restarted, _) = run.expect("the local record's pair reaches FB");
            assert_eq!(restarted.session().target().attempts, 4, "{context}");
        } else {
            let refused = run.map(drop).unwrap_err();
            assert_eq!(
                refused.check,
                SingleReachCheck::Statement(Statement::Neither),
                "{context}"
            );
            assert_eq!(shard_now(&store), record, "{context}: no bump");
        }
        assert_eq!(medium(&control), 0, "{context}");
    }
}

#[test]
fn a_driver_that_states_reservation_limits_beside_single_reach_reads_both_and_mints_nothing() {
    use crate::failover::records::Reach;
    use crate::failover::single_reach::tests::restart_for;
    use crate::failover::single_reach::{Device, Statement};
    let own = restart::tests::own();
    let arena = arena_with(16, 9);
    let gate = HostGate::qualified();
    let session = crate::storage::session_at(3, 1);
    let both = |stated: bool| {
        let registry = super::fencer_tests::shared_table(Vec::new());
        let (disk, control) = super::fencer_tests::host(&registry, own, 1);
        if stated {
            control.state_single_reach(own, Reach::Instance);
        }
        let fencer = single_fencer(
            &gate,
            &mapped(DeviceKind::Nvme),
            (
                super::fencer::Admitted(move |_| Ok((disk, own, compared()))),
                admitted(),
            ),
            &arena,
        )
        .expect("nvme is recorded as single-reach");
        (fencer, control, registry)
    };
    let (mut fencer, control, registry) = both(true);
    Device::start(&mut fencer, Reach::Instance).unwrap();
    assert_eq!(
        Device::ready(&mut fencer, own),
        Ok((Statement::Both, Some(Reach::Instance)))
    );
    assert!(
        Device::mint(&fencer, &session, own, Reach::Instance).is_none(),
        "a driver that also states reservation limits mints nothing"
    );
    assert!(super::fencer_tests::commands(&registry).is_empty());
    assert_eq!(medium(&control), 0);

    let (mut fencer, _, _) = both(false);
    Device::start(&mut fencer, Reach::Instance).unwrap();
    assert_eq!(
        Device::ready(&mut fencer, own),
        Ok((Statement::Limits, None))
    );

    let record = single(restart::tests::shard_record(3), Reach::Instance);
    let store = restart_store(record);
    let (mut fencer, control, registry) = both(true);
    let refused = restart_for(restart::tests::restart().holder, Reach::Instance)
        .run(&mut client(&store), &restart::tests::sample(), &mut fencer)
        .map(drop)
        .unwrap_err();
    assert_eq!(refused.check, SingleReachCheck::Statement(Statement::Both));
    assert_eq!(shard_now(&store), record, "no bump");
    assert!(super::fencer_tests::commands(&registry).is_empty());
    assert_eq!(medium(&control), 0);
}

/// A kind the build attaches no device of refuses at construction, `Unsupplied`, with neither closure called.
/// The constructor drops the two closures it was given, each once and outside the other's unwind, so the check
/// returns where a closure's capture unwinds as it drops.
#[test]
fn single_reach_check_unsupplied_for_a_kind_the_build_attaches_no_device_of() {
    for kind in [DeviceKind::Nvme, DeviceKind::Hdd] {
        let entry = mapped(kind);
        let arena = arena_with(16, 9);
        let gate = HostGate::qualified();
        assert_eq!(
            refused_construction(&entry),
            SingleReachCheck::Unsupplied,
            "{kind:?}: a supply slot of the kind names no mechanism in this build"
        );
        let supplied = single_fencer(
            &gate,
            &entry,
            (
                || -> super::fencer::Connected<SimDisk> {
                    Err(crate::storage::device::connect::ConnectError::Attach(
                        crate::storage::SpdkAttachError::Config,
                    ))
                },
                admitted(),
            ),
            &arena,
        );
        assert!(
            supplied.is_ok(),
            "{kind:?}: the same mapping builds once the supply is assumed"
        );
    }
}

fn widened(source: &str) -> Vec<String> {
    let mut found = Vec::new();
    let field = source
        .split("pub struct Acquired<T>(")
        .nth(1)
        .and_then(|rest| rest.split(')').next());
    if field.map(str::trim) != Some("T") {
        found.push(format!("Acquired: {field:?}"));
    }
    let body = source
        .split("pub struct Tenure<")
        .nth(1)
        .and_then(|rest| rest.split_once('{'))
        .and_then(|(_, rest)| rest.split_once("\n}"))
        .map(|(body, _)| body);
    let fields: Vec<&str> = body
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("//"))
        .collect();
    if fields.is_empty() {
        found.push("Tenure: no field read".to_owned());
    }
    for line in fields {
        if !line.starts_with("pub(super) ") {
            found.push(format!("Tenure: {line}"));
        }
    }
    found
}

#[test]
fn the_single_reach_result_s_field_is_private_and_the_tenure_s_parts_stay_inside_host() {
    let source = include_str!("recover.rs");
    assert_eq!(widened(source), Vec::<String>::new());
    let plants = [
        (
            "pub struct Acquired<T>(T);",
            "pub struct Acquired<T>(pub(crate) T);",
        ),
        (
            "pub struct Acquired<T>(T);",
            "pub struct Acquired<T>(pub T);",
        ),
        ("    pub(super) disk: D,", "    pub(crate) disk: D,"),
        (
            "    pub(super) authority: ServingAuthority,",
            "    pub authority: ServingAuthority,",
        ),
        ("    pub(super) fencing: Fencing,", "    fencing: Fencing,"),
    ];
    for (declared, widened_to) in plants {
        assert_eq!(source.matches(declared).count(), 1, "{declared}");
        let planted = source.replace(declared, widened_to);
        assert_eq!(widened(&planted).len(), 1, "{widened_to}");
    }
}

#[test]
fn a_fencer_whose_admission_returned_an_entry_refuses_a_connector_that_takes_none() {
    use crate::failover::admission::AdmissionError;
    use crate::failover::records::Reach;
    use crate::failover::single_reach::tests::{Locals, fresh_for};
    use crate::storage::SpdkAttachError;
    let own = fresh_tests::own();
    let device = media(MEDIA);
    let arena = arena_with(16, 9);
    let gate = HostGate::qualified();
    let store = fresh_store(single(fresh_tests::shard_record(0), Reach::Instance));
    let (disk, control) = disk_over(&device, Some(Reach::Instance), own);
    let connected = Rc::new(std::cell::Cell::new(false));
    let called = Rc::clone(&connected);
    let mut fencer = single_fencer(
        &gate,
        &mapped_at(Reach::Instance),
        (
            move || {
                called.set(true);
                Ok((disk, own))
            },
            admitted(),
        ),
        &arena,
    )
    .expect("nvme is recorded as single-reach");
    let refused = fresh_for(Reach::Instance)
        .run(&mut client(&store), &mut Locals::default(), &mut fencer)
        .map(drop)
        .unwrap_err();
    assert_eq!(
        refused.check,
        SingleReachCheck::Attach(SpdkAttachError::Authority(AdmissionError::Binding)),
        "the connector takes no entry, so it cannot compare the admitted one"
    );
    assert!(!connected.get(), "the connector stays uncalled");
    assert!(matches!(fencer.release(), Release::Unconnected));
    assert_eq!(medium(&control), 0);
    assert_eq!(
        shard_now(&store).attempts,
        0,
        "the admission refuses ahead of the bump"
    );
}

#[test]
fn a_single_reach_restart_s_connector_takes_the_entry_the_fencer_was_built_from() {
    use crate::failover::admission::AdmissionError;
    use crate::failover::single_reach::tests::restart_for;
    use crate::storage::SpdkAttachError;
    let record = single(crate::failover::restart::tests::shard_record(3), instance());
    let device = media(MEDIA);
    let arena = arena_with(16, 9);
    let own = crate::failover::restart::tests::own();
    let gate = HostGate::qualified();
    let holder = crate::failover::restart::tests::restart().holder;
    let entry = mapped_at(instance());

    let store = restart_store(record);
    let (disk, control) = disk_over(&device, Some(instance()), own);
    let handed = Rc::new(std::cell::RefCell::new(None));
    let seen = Rc::clone(&handed);
    let mut fencer = single_fencer(
        &gate,
        &entry,
        (
            super::fencer::Admitted(move |kept| {
                *seen.borrow_mut() = Some(match kept {
                    super::fencer::Kept::Built(built) => Ok(built),
                    super::fencer::Kept::Admission(_) => Err("an admission"),
                });
                Ok((disk, own, compared()))
            }),
            admitted(),
        ),
        &arena,
    )
    .expect("nvme is recorded as single-reach");
    restart_for(holder, instance())
        .run(
            &mut client(&store),
            &crate::failover::restart::tests::sample(),
            &mut fencer,
        )
        .map(drop)
        .expect("the restart reaches the fencing boundary");
    assert_eq!(
        handed.borrow().clone(),
        Some(Ok(entry.clone())),
        "the restart runs no admission, so its connector takes the fencer's own entry"
    );
    assert_eq!(medium(&control), 0);

    let store = restart_store(record);
    let (disk, control) = disk_over(&device, Some(instance()), own);
    let connected = Rc::new(std::cell::Cell::new(false));
    let called = Rc::clone(&connected);
    let mut fencer = single_fencer(
        &gate,
        &entry,
        (
            move || {
                called.set(true);
                Ok((disk, own))
            },
            admitted(),
        ),
        &arena,
    )
    .expect("nvme is recorded as single-reach");
    let refused = restart_for(holder, instance())
        .run(
            &mut client(&store),
            &crate::failover::restart::tests::sample(),
            &mut fencer,
        )
        .map(drop)
        .unwrap_err();
    assert_eq!(
        refused.check,
        SingleReachCheck::Attach(SpdkAttachError::Authority(AdmissionError::Binding)),
        "a connector that takes no entry cannot compare the mapping it attaches with the fencer's"
    );
    assert!(!connected.get(), "the connector stays uncalled");
    assert!(matches!(fencer.release(), Release::Unconnected));
    assert_eq!(shard_now(&store), record, "no bump");
    assert_eq!(medium(&control), 0);
}

#[test]
fn an_admitted_connector_handed_no_entry_refuses_and_stays_uncalled() {
    use super::fencer::Connect;
    use crate::failover::admission::AdmissionError;
    use crate::storage::SpdkAttachError;
    use crate::storage::device::connect::ConnectError;
    let called = std::cell::Cell::new(false);
    let connect = super::fencer::Admitted(
        |_| -> crate::storage::device::connect::SingleConnected<SimDisk> {
            called.set(true);
            Err(ConnectError::Attach(SpdkAttachError::Config))
        },
    );
    let refused = connect.connect(None);
    assert!(
        matches!(
            refused,
            Err(ConnectError::Attach(SpdkAttachError::Authority(
                AdmissionError::Binding
            )))
        ),
        "a fencer that keeps no entry hands none"
    );
    assert!(!called.get());
}

#[test]
fn recover_refuses_a_single_reach_fencer_that_an_earlier_sequence_connected() {
    use crate::failover::single_reach::tests::restart_for;
    let record = single(crate::failover::restart::tests::shard_record(3), instance());
    let store = restart_store(record);
    let device = media(MEDIA);
    let arena = arena_with(16, 9);
    let own = crate::failover::restart::tests::own();
    let (disk, control) = disk_over(&device, Some(instance()), own);
    let gate = HostGate::qualified();
    let mut fencer = single_fencer(
        &gate,
        &mapped_at(instance()),
        (
            super::fencer::Admitted(move |_| Ok((disk, own, compared()))),
            admitted(),
        ),
        &arena,
    )
    .expect("nvme is recorded as single-reach");
    let holder = crate::failover::restart::tests::restart().holder;
    restart_for(holder, instance())
        .run(
            &mut client(&store),
            &crate::failover::restart::tests::sample(),
            &mut fencer,
        )
        .map(drop)
        .expect("the earlier sequence reaches the fencing boundary over the fencer");
    assert_eq!(shard_now(&store).attempts, 4);
    let log = fresh_tests::Log::default();
    let mut local = fresh_tests::holding(&log, crate::failover::assignment_tests::record());
    let recovery = recover(
        (&gate, &Source::INITIAL),
        (
            Role::Restart,
            Reached::of(&shard_now(&store), execution_bytes()),
        ),
        (&inputs(), &[]),
        Sources {
            client: &mut client(&store),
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
        panic!("recover takes no tenure over an earlier sequence's connection");
    };
    assert!(matches!(ended.exit, Exit::Fault(_)), "{:?}", ended.exit);
    assert!(matches!(ended.device, Release::Driver(_)));
    assert_eq!(shard_now(&store).attempts, 4, "no second bump");
    assert_eq!(medium(&control), 0);
}

#[test]
fn a_window_above_the_ceiling_parks_each_single_reach_role_under_its_own_word() {
    use crate::failover::report::RecoveryStatus;
    use crate::failover::restart::tests::writes;
    let fixed = inputs();
    let bounds = crate::storage::gate_fixture::bounds_with(limits(), 10_000_001, 0);
    let over =
        super::Inputs::new(fixed.shard(), *fixed.holder(), bounds, limits(), 4).expect("inputs");
    for (role, reach) in [
        (Role::Restart, instance()),
        (Role::Fresh, crate::failover::records::Reach::Attached),
    ] {
        let store = match role {
            Role::Fresh => fresh_store(single(fresh_tests::shard_record(0), reach)),
            _ => restart_store(single(restart::tests::shard_record(3), reach)),
        };
        let (record, received) = (shard_now(&store), writes(&store));
        let own = role_pair(role, &store);
        let (disk, control) = disk_over(&media(MEDIA), Some(reach), own);
        let connected = Rc::new(std::cell::Cell::new(false));
        let called = Rc::clone(&connected);
        let connect = super::fencer::Admitted(move |_| {
            called.set(true);
            Ok((disk, own, compared()))
        });
        let (gate, arena) = (HostGate::qualified(), arena_with(16, 9));
        let fencer = single_fencer(&gate, &mapped_at(reach), (connect, admitted()), &arena);
        let log = fresh_tests::Log::default();
        let mut local = local_for(role, &store, &log);
        let mut status = RecoveryStatus::NO_ATTEMPT;
        let recovery = recover(
            (&gate, &Source::INITIAL),
            (role, Reached::of(&record, execution_bytes())),
            (&over, &[]),
            Sources {
                client: &mut client(&store),
                local: &mut local,
                plane: &mut fresh_tests::plane(),
                refusals: &mut Refusals::default(),
            },
            fencer.expect("a single-reach mapping"),
            Box::new(ZeroClock),
            (&mut status, 0),
        );
        let Recovery::Ended(ended) = recovery else {
            panic!("{role:?}: a window above the ceiling started")
        };
        let check = SingleReachCheck::Window(10_000_001);
        assert_eq!(
            ended.exit,
            Exit::Refused(super::Refusal::SingleReach(check.clone())),
            "{role:?}"
        );
        assert!(ended.exit.parks(), "{role:?}");
        assert_eq!(
            ended.cause,
            Some(super::cause::Cause::Open(
                crate::storage::OpenReason::SingleReach(check)
            )),
            "{role:?}"
        );
        let part = status.recovery(0);
        assert_eq!(
            (part.check, part.next, part.store),
            (Some(RecoveryCheck::Window), Some(RecoveryNext::Stop), None),
            "{role:?}"
        );
        assert_eq!(writes(&store), received, "{role:?}: no store write");
        assert!(!connected.get(), "{role:?}: no connect");
        assert_eq!(medium(&control), 0, "{role:?}: no device command");
        assert!(log.borrow().is_empty(), "{role:?}: no host-local record");
    }
}

#[test]
fn an_invalid_configuration_refused_by_the_fresh_admission_parks_with_no_bump() {
    use crate::storage::SpdkAttachError;
    for reach in reaches() {
        let record = single(fresh_tests::shard_record(0), reach);
        let store = fresh_store(record);
        let key = crate::storage::store::Key::Shard(shard());
        let commits = store.0.borrow().commit_count(&key);
        let device = media(MEDIA);
        let arena = arena_with(16, 9);
        let own = fresh_tests::own();
        let (disk, control) = disk_over(&device, Some(reach), own);
        let log = fresh_tests::Log::default();
        let mut local = fresh_tests::records(&log);
        let gate = HostGate::qualified();
        let connected = Rc::new(std::cell::Cell::new(false));
        let called = Rc::clone(&connected);
        let fencer = single_fencer(
            &gate,
            &mapped_at(reach),
            (
                super::fencer::Admitted(move |_| {
                    called.set(true);
                    Ok((disk, own, compared()))
                }),
                Box::new(|_| Err(SpdkAttachError::Config)),
            ),
            &arena,
        )
        .expect("a single-reach mapping");
        let recovery = recover(
            (&gate, &Source::INITIAL),
            (Role::Fresh, Reached::of(&record, execution_bytes())),
            (&inputs(), &[]),
            Sources {
                client: &mut client(&store),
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
        assert_eq!(
            ended(recovery),
            Exit::Refused(super::Refusal::SingleReach(SingleReachCheck::Attach(
                SpdkAttachError::Config
            ))),
            "{reach:?}: the incarnation parks"
        );
        assert!(!connected.get(), "{reach:?}: no connect");
        assert_eq!(
            store.0.borrow().commit_count(&key),
            commits,
            "{reach:?}: no shard write"
        );
        assert_eq!(shard_now(&store), record, "{reach:?}: E stays 0");
        assert_eq!(medium(&control), 0, "{reach:?}");
    }
}

#[test]
fn an_admission_that_returns_another_entry_than_the_fencer_was_built_from_refuses_before_the_bump()
{
    use crate::failover::admission::AdmissionError;
    use crate::failover::records::Reach;
    use crate::failover::single_reach::tests::{Locals, fresh_for};
    use crate::storage::SpdkAttachError;
    let own = fresh_tests::own();
    let device = media(MEDIA);
    let arena = arena_with(16, 9);
    let gate = HostGate::qualified();
    let built = mapped(DeviceKind::Nvme);
    let rewritten = crate::bind::NvmeBinding {
        kind: DeviceKind::Hdd,
        pci: (0x1d0f, 0xcd02),
        ..built.clone()
    };
    assert_eq!(
        crate::bind::identity_reach(rewritten.kind, rewritten.pci),
        Reach::Instance,
        "premise: the rewritten entry is another kind of the same reach"
    );
    let run = |returned: crate::bind::NvmeBinding| {
        let store = fresh_store(single(fresh_tests::shard_record(0), Reach::Instance));
        let (disk, control) = disk_over(&device, Some(Reach::Instance), own);
        let connected = Rc::new(std::cell::Cell::new(false));
        let called = Rc::clone(&connected);
        let mut fencer = single_fencer(
            &gate,
            &built,
            (
                super::fencer::Admitted(move |_| {
                    called.set(true);
                    Ok((disk, own, compared()))
                }),
                Box::new(move |_| Ok(admission_of(returned.clone()))),
            ),
            &arena,
        )
        .expect("nvme is recorded as single-reach");
        let refused = fresh_for(Reach::Instance)
            .run(&mut client(&store), &mut Locals::default(), &mut fencer)
            .map(drop)
            .err()
            .map(|refused| refused.check);
        assert_eq!(medium(&control), 0);
        (refused, shard_now(&store).attempts, connected.get())
    };
    assert_eq!(
        run(built.clone()),
        (None, 1, true),
        "premise: the entry the fencer was built from passes"
    );
    let binding = SpdkAttachError::Authority(AdmissionError::Binding);
    assert_eq!(
        run(rewritten),
        (Some(SingleReachCheck::Attach(binding)), 0, false),
        "another kind of the same reach refuses with no bump and no connect"
    );
}

struct LostShardWrite {
    store: Shared,
    left: usize,
    apply: bool,
    after: Option<Box<dyn FnOnce()>>,
}

impl crate::storage::store::Store for LostShardWrite {
    fn read(
        &mut self,
        key: &crate::storage::store::Key,
    ) -> Result<Option<crate::storage::store::Item>, crate::storage::store::Unavailable> {
        self.store.read(key)
    }

    fn write(
        &mut self,
        key: &crate::storage::store::Key,
        write: &crate::storage::store::Write,
    ) -> crate::storage::store::Outcome {
        if *key == crate::storage::store::Key::Shard(shard()) {
            self.left = self.left.saturating_sub(1);
            if self.left == 0
                && let Some(after) = self.after.take()
            {
                if self.apply {
                    let _ = self.store.write(key, write);
                }
                after();
                return crate::storage::store::Outcome::Unknown;
            }
        }
        self.store.write(key, write)
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.store.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.store.request_us()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Withdraws {
    Log,
    Regression,
    Namespace,
    /// The log refuses the raise of the confirming write itself, so the write's own error withdraws the client and
    /// the reread behind it runs no request.
    Confirm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unjudged {
    Nothing,
    Checkpoint,
    Suffix,
}

type Parked = (
    Shared,
    crate::storage::store::sim::MemLog,
    crate::storage::store::Client<LostShardWrite, crate::storage::store::sim::MemLog>,
    crate::failover::single_reach::Refused,
    crate::failover::single_reach::tests::Locals,
);

fn stored_under_its_namespace(store: &Shared) -> ShardRecord {
    let flipped = store.0.borrow().namespace;
    store.0.borrow_mut().namespace = crate::storage::store::sim::NAMESPACE;
    let record = shard_now(store);
    store.0.borrow_mut().namespace = flipped;
    record
}

fn other_namespace() -> crate::failover::records::Namespace {
    crate::failover::records::Namespace::new(*b"another-store-01").expect("a nonzero namespace")
}

fn reread_that_withdraws(class: Withdraws, raced: Unjudged) -> Parked {
    use crate::failover::single_reach::tests::{Locals, Script, fresh_for};
    use crate::storage::store::sim::{Arm, MemLog};
    use crate::storage::store::{Client, Key};
    let store = fresh_store(single(fresh_tests::shard_record(0), instance()));
    let log = MemLog::default();
    let (fail, stale, flipped) = (Rc::clone(&log.fail), store.clone(), store.clone());
    let refuses_the_confirm = (class == Withdraws::Confirm).then(|| Rc::clone(&log.fail));
    let (apply, after): (bool, Option<Box<dyn FnOnce()>>) = match class {
        Withdraws::Confirm => (true, None),
        Withdraws::Log => (true, Some(Box::new(move || fail.set(true)))),
        Withdraws::Regression => (
            false,
            Some(Box::new(move || stale.schedule(Arm::StaleCurrentRead))),
        ),
        Withdraws::Namespace => (
            true,
            Some(Box::new(move || {
                flipped.0.borrow_mut().namespace = other_namespace()
            })),
        ),
    };
    let writer = store.clone();
    let mut script = Script::new(fresh_tests::own()).on("mint", move || {
        if let Some(fail) = refuses_the_confirm {
            fail.set(true);
        }
        let mut other = client(&writer);
        let read = other.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        let held = *read.value();
        let generation = held.generation.get() as u32;
        let next = match raced {
            Unjudged::Nothing => return,
            Unjudged::Checkpoint => ShardRecord {
                checkpoint: Some(crate::failover::records::NamedCheckpoint {
                    slot: 1,
                    session: crate::net::ownership::session_of(generation, 2),
                    capture: 1,
                    units: 2,
                }),
                cut: 5,
                ..held
            },
            Unjudged::Suffix => ShardRecord {
                ancestry: crate::failover::records::Ancestry::new(&[
                    crate::failover::records::Suffix {
                        session: crate::net::ownership::session_of(generation, 2),
                        start: 0,
                        certified: 3,
                        end: 3,
                    },
                ])
                .unwrap(),
                ..held
            },
        };
        if raced == Unjudged::Suffix {
            return crate::storage::store_tests::overwrite(&writer, &read, &next);
        }
        other.replace(&read, next).unwrap();
    });
    let lost = LostShardWrite {
        store: store.clone(),
        left: 2,
        apply,
        after,
    };
    let mut parked = Client::open(lost, log.clone()).unwrap();
    let mut local = Locals::default();
    let refused = fresh_for(instance())
        .run(&mut parked, &mut local, &mut script)
        .map(drop)
        .unwrap_err();
    (store, log, parked, refused, local)
}

#[test]
fn a_confirming_write_whose_raise_of_the_watermark_is_refused_ends_its_park_with_a_rerun_request_in_the_first_period()
 {
    parks_until_its_first_role_read(Withdraws::Confirm);
}

#[test]
fn a_reread_whose_raise_of_the_watermark_is_refused_ends_its_park_with_a_rerun_request_in_the_first_period()
 {
    parks_until_its_first_role_read(Withdraws::Log);
}

#[test]
fn a_reread_that_reads_a_regression_ends_its_park_with_a_rerun_request_in_the_first_period() {
    parks_until_its_first_role_read(Withdraws::Regression);
}

#[test]
fn a_reread_that_reads_another_namespace_ends_its_park_with_a_rerun_request_in_the_first_period() {
    parks_until_its_first_role_read(Withdraws::Namespace);
}

fn parks_until_its_first_role_read(class: Withdraws) {
    use crate::storage::store::StoreError;
    use std::sync::atomic::AtomicBool;
    {
        let (store, _log, mut parked, refused, local) =
            reread_that_withdraws(class, Unjudged::Nothing);
        assert!(
            local.stands(),
            "{class:?}: no confirming write was acknowledged, so the hold stands"
        );
        let withdrew = matches!(
            (&refused.check, class),
            (SingleReachCheck::Reread(StoreError::Log), Withdraws::Log)
                | (
                    SingleReachCheck::Reread(StoreError::Withdrawn),
                    Withdraws::Confirm
                )
                | (
                    SingleReachCheck::Reread(StoreError::Regression(_)),
                    Withdraws::Regression
                )
                | (
                    SingleReachCheck::Reread(StoreError::Namespace),
                    Withdraws::Namespace
                )
        );
        assert!(withdrew, "{class:?}: {:?}", refused.check);
        assert_eq!(
            super::recover::single_exit(&refused, Role::Fresh).0,
            Exit::Refused(super::Refusal::SingleReach(refused.check.clone())),
            "{class:?}: the incarnation parks"
        );
        assert_eq!(stored_under_its_namespace(&store).attempts, 1, "{class:?}");
        let holder = fresh_tests::holder();
        let stop = AtomicBool::new(false);
        let mut periods = 0;
        let waited = super::serve::wait(
            &HostGate::qualified(),
            Role::Restart,
            (shard(), &holder),
            &mut parked,
            &stop,
            || periods += 1,
        );
        assert_eq!(
            (waited, periods),
            (Exit::Rerun(Rerun::Records), 1),
            "{class:?}: the first role read fails on the withdrawn client"
        );
    }
}

#[test]
fn the_restart_behind_a_refused_raise_refuses_the_unjudged_checkpoint_unconfirmed_before_its_connect()
 {
    restarts_over_the_unjudged_record(Unjudged::Checkpoint);
}

#[test]
fn the_restart_behind_a_refused_raise_refuses_unjudged_ancestry_before_its_connect() {
    restarts_over_the_unjudged_record(Unjudged::Suffix);
}

#[test]
fn the_restart_behind_a_refused_raise_opens_a_record_that_names_nothing_cold_and_releases_the_hold()
{
    restarts_over_the_unjudged_record(Unjudged::Nothing);
}

#[test]
fn a_role_read_that_still_reads_a_regression_runs_no_sequence() {
    reads_no_role(Withdraws::Regression);
}

#[test]
fn a_role_read_that_still_reads_another_namespace_runs_no_sequence() {
    reads_no_role(Withdraws::Namespace);
}

fn restarts_over_the_unjudged_record(raced: Unjudged) {
    use crate::failover::single_reach::tests::{Script, restart_for};
    use crate::storage::store::{Client, StoreError};
    let holder = fresh_tests::holder();
    {
        let (store, log, parked, fresh, local) = reread_that_withdraws(Withdraws::Log, raced);
        assert!(
            matches!(fresh.check, SingleReachCheck::Reread(StoreError::Log)),
            "{raced:?}: the fresh run stops at its reread, whose raise the log refused: {:?}",
            fresh.check
        );
        assert_eq!(
            super::recover::single_exit(&fresh, Role::Fresh).0,
            Exit::Refused(super::Refusal::SingleReach(fresh.check.clone())),
            "{raced:?}: the fresh incarnation parks"
        );
        assert_eq!(local.record, Some(fresh_tests::local_record()));
        assert!(local.stands(), "the fresh run's hold stands");
        drop(parked);
        log.fail.set(false);
        let mut next = Client::open(store.clone(), log.clone()).unwrap();
        assert_eq!(
            super::recover::role(&mut next, shard(), &holder),
            Ok(Role::Restart),
            "{raced:?}: the client opened from the durable watermark reads the restart role"
        );
        let mut script = Script::new(fresh_tests::own());
        let restart = crate::failover::single_reach::Restart {
            execution: crate::failover::single_reach::tests::rerun_execution(),
            ..restart_for(holder, instance())
        };
        let run = restart.run(&mut next, &local, &mut script);
        if raced == Unjudged::Nothing {
            let (restarted, _) = run.expect("the restart runs at E = 1");
            assert!(restarted.warm().is_none(), "a clean record opens cold");
            assert!(script.calls().contains(&"mint"), "{:?}", script.calls());
            assert_eq!(shard_now(&store).attempts, 2, "its own bump");
            assert!(!local.stands(), "released behind its own bump");
            return;
        }
        let refused = run.map(drop).unwrap_err();
        let expected = match raced {
            Unjudged::Checkpoint => SingleReachCheck::Unconfirmed,
            _ => SingleReachCheck::SuffixOnly,
        };
        assert_eq!(
            refused.check, expected,
            "{raced:?}: the restart refuses what the reread did not judge"
        );
        assert!(script.calls().is_empty(), "refused before the connect");
        assert_eq!(shard_now(&store).attempts, 1, "no bump");
        assert!(local.stands(), "the hold stands");
    }
}

fn reads_no_role(class: Withdraws) {
    use crate::storage::store::sim::Arm;
    use crate::storage::store::{Client, StoreError};
    let holder = fresh_tests::holder();
    {
        let (store, log, parked, _, _) = reread_that_withdraws(class, Unjudged::Nothing);
        drop(parked);
        let before = stored_under_its_namespace(&store);
        let mut next = Client::open(store.clone(), log.clone()).unwrap();
        if class == Withdraws::Regression {
            store.schedule(Arm::Pass);
            store.schedule(Arm::StaleCurrentRead);
        }
        let role = super::recover::role(&mut next, shard(), &holder);
        let failed = matches!(
            (&role, class),
            (Err(StoreError::Regression(_)), Withdraws::Regression)
                | (Err(StoreError::Namespace), Withdraws::Namespace)
        );
        assert!(failed, "{class:?}: {role:?}: with no role no sequence runs");
        assert_eq!(
            stored_under_its_namespace(&store),
            before,
            "{class:?}: the record stays"
        );
    }
}

/// A single-reach fencer with an admitted connector passes the plain-connector guard of its start, so its reach
/// check alone refuses a start under the other single reach: with `Binding` and no connect. Under the mapping's own
/// reach the same fencer runs its connect.
#[test]
fn a_single_reach_fencer_with_an_admitted_connector_refuses_a_start_under_the_other_reach_before_its_connect()
 {
    use crate::failover::admission::AdmissionError;
    use crate::failover::records::Reach;
    use crate::failover::single_reach::{Device, Start};
    use crate::storage::SpdkAttachError;
    let own = fresh_tests::own();
    let device = media(MEDIA);
    let arena = arena_with(16, 9);
    let gate = HostGate::qualified();
    let started = |mapping: Reach, start: Reach| {
        let (disk, control) = disk_over(&device, Some(mapping), own);
        let connected = Rc::new(std::cell::Cell::new(false));
        let called = Rc::clone(&connected);
        let mut fencer = single_fencer(
            &gate,
            &mapped_at(mapping),
            (
                super::fencer::Admitted(move |_| {
                    called.set(true);
                    Ok((disk, own, compared()))
                }),
                admitted(),
            ),
            &arena,
        )
        .expect("a single-reach mapping");
        let start = Device::start(&mut fencer, start);
        assert_eq!(medium(&control), 0, "{mapping:?}");
        (start, connected.get())
    };
    for (mapping, other) in [
        (Reach::Instance, Reach::Attached),
        (Reach::Attached, Reach::Instance),
    ] {
        assert_eq!(
            started(mapping, mapping),
            (Ok(()), true),
            "premise: under its mapping's reach {mapping:?} the fencer runs its connect"
        );
        assert_eq!(
            started(mapping, other),
            (
                Err(Start::Attach(SpdkAttachError::Authority(
                    AdmissionError::Binding
                ))),
                false
            ),
            "a mapping of {mapping:?} reach started under {other:?}: no connect"
        );
    }
}

/// What a case's admission closure holds, watched as a connector's capture is
/// ([`WatchedCapture`](super::recover_tests::WatchedCapture)). A single-reach fencer keeps its admission closure
/// whether or not a sequence called it, so the closure drops with what it holds as the fencer's sequence ends.
struct WatchedAdmission {
    watch: super::recover_tests::Watch,
    unwinds: bool,
}

impl Drop for WatchedAdmission {
    fn drop(&mut self) {
        let panicking = std::thread::panicking();
        self.watch.borrow_mut().push(("admission", panicking));
        if self.unwinds && !panicking {
            std::panic::resume_unwind(Box::new("the admission's capture unwound"));
        }
    }
}

/// The calls of the two closures a case lent a single-reach fencer: the connects and the admissions.
pub(super) type Calls = Rc<std::cell::Cell<(u32, u32)>>;

/// The two closures a case lends a single-reach fencer, each over a watched capture that unwinds as it drops
/// where its flag of `unwinds` is set: a connector that returns `disk` connected as `own`, and an admission
/// that passes where `admits` and returns an invalid configuration otherwise. Each call of either is counted.
pub(super) fn lent<'a>(
    watch: &super::recover_tests::Watch,
    (connector_unwinds, admission_unwinds): (bool, bool),
    (disk, own): (SimDisk, crate::failover::evidence::Pair),
    admits: bool,
) -> (
    (
        impl super::fencer::Connect<SimDisk>,
        super::fencer::Admit<'a>,
    ),
    Calls,
) {
    let calls = Calls::default();
    let connector = super::recover_tests::WatchedCapture {
        watch: Rc::clone(watch),
        unwinds: connector_unwinds,
    };
    let admission = WatchedAdmission {
        watch: Rc::clone(watch),
        unwinds: admission_unwinds,
    };
    let (connects, admissions) = (Rc::clone(&calls), Rc::clone(&calls));
    let connect = super::fencer::Admitted(move |_| {
        let _held = &connector;
        let (connected, admitted) = connects.get();
        connects.set((connected + 1, admitted));
        Ok((disk, own, compared()))
    });
    let admit: super::fencer::Admit<'a> = Box::new(move |reach| {
        let _held = &admission;
        let (connected, admitted) = admissions.get();
        admissions.set((connected, admitted + 1));
        match admits {
            true => Ok(admission_of(mapped_at(reach))),
            false => Err(crate::storage::SpdkAttachError::Config),
        }
    });
    ((connect, admit), calls)
}

/// The check of a single-reach construction over `entry` that the constructor refuses, given a connector and an
/// admission that each hold a watched capture whose drop unwinds where its thread is not panicking. The
/// constructor owns both closures at the refusal: each drops once, outside the other's unwind, the connector
/// first, and neither was called. An unwind that leaves the constructor fails the case, and so does a fencer.
fn refused_construction(entry: &crate::bind::NvmeBinding) -> SingleReachCheck {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    let watch = super::recover_tests::Watch::default();
    let (device, arena) = (media(MEDIA), arena_with(16, 9));
    let own = crate::failover::restart::tests::own();
    let (disk, _) = disk_over(&device, Some(instance()), own);
    let (parts, calls) = lent(&watch, (true, true), (disk, own), true);
    let gate = HostGate::qualified();
    let built = catch_unwind(AssertUnwindSafe(|| {
        Fencer::single_reach(&gate, entry, parts, &arena).err()
    }));
    let refused = built.unwrap_or_else(|payload| {
        panic!(
            "an unwind left the constructor with {:?} behind the drops {:?}",
            payload.downcast_ref::<&str>(),
            watch.borrow()
        )
    });
    assert_eq!(calls.get(), (0, 0), "no connect and no admission");
    assert_eq!(
        *watch.borrow(),
        [("connector", false), ("admission", false)],
        "each closure dropped once, outside the other's unwind"
    );
    refused.expect("the constructor built a fencer")
}

fn fresh_refused_at_its_admission(admit: Option<super::fencer::Admit<'_>>) {
    let record = single(fresh_tests::shard_record(0), instance());
    let store = fresh_store(record);
    let (device, arena) = (media(MEDIA), arena_with(16, 9));
    let own = role_pair(Role::Fresh, &store);
    let (disk, _control) = disk_over(&device, Some(instance()), own);
    let connects = std::cell::Cell::new(0);
    let connect = super::fencer::Admitted(|_| {
        connects.set(connects.get() + 1);
        Ok((disk, own, compared()))
    });
    let gate = HostGate::qualified();
    let emptied = admit.is_none();
    let parts = (connect, admit.unwrap_or_else(admitted));
    let mut fencer = single_fencer(&gate, &mapped_at(instance()), parts, &arena)
        .expect("nvme is recorded as single-reach");
    if emptied {
        drop(fencer.admission());
    }
    let log = fresh_tests::Log::default();
    let recovery = recover(
        (&gate, &Source::INITIAL),
        (Role::Fresh, Reached::of(&record, execution_bytes())),
        (&inputs(), &[]),
        Sources {
            client: &mut client(&store),
            local: &mut local_for(Role::Fresh, &store, &log),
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
    assert_eq!(shard_now(&store), record, "no bump behind the admission");
    assert_eq!(connects.get(), 0, "no connect behind the admission");
    let Recovery::Ended(ended) = recovery else {
        panic!("the fresh acquisition acquired a tenure or waits");
    };
    let binding = crate::failover::admission::AdmissionError::Binding;
    let check = SingleReachCheck::Attach(crate::storage::SpdkAttachError::Authority(binding));
    let open = crate::storage::OpenReason::SingleReach(check);
    assert_eq!(ended.cause, Some(super::cause::Cause::Open(open)));
}

#[test]
fn a_fresh_start_of_a_single_reach_fencer_with_no_admission_is_refused_ahead_of_its_bump() {
    fresh_refused_at_its_admission(None);
}

#[test]
fn a_fresh_admission_that_read_another_host_id_than_the_enrolled_one_is_refused_ahead_of_the_bump()
{
    let enrolled = fresh_tests::local_record();
    let mut other = enrolled.pair().exhid.bytes();
    other[0] ^= 1;
    let key = crate::failover::records::attachment_key(0).unwrap();
    let binding = enrolled.binding().clone();
    let replaced = crate::failover::record::LocalRecord::fresh(binding, key, || Some(other));
    let replaced = replaced.expect("a record of the same binding and key");
    assert_eq!(replaced.binding(), enrolled.binding());
    assert_eq!(replaced.pair().key, enrolled.pair().key);
    assert_ne!(replaced.pair(), enrolled.pair());
    fresh_refused_at_its_admission(Some(Box::new(move |reach| {
        let authority = crate::bind::AttachAuthority::of(replaced.clone(), mapped_at(reach));
        let admission = crate::storage::device::connect::FreshAdmission::of;
        Ok(admission(authority, spdk_config()))
    })));
}

/// A release of a single-reach fencer by `recover`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Releasing {
    /// A fresh sequence whose admission returns an invalid configuration: it refuses ahead of its bump and of
    /// its connect, and its fencer releases nothing connected.
    Admission,
    /// A restart whose driver states no single reach: it refuses its statement behind its connect, and its
    /// fencer releases the driver.
    Statement,
    /// A restart that reaches the fencing boundary: its fencer releases the driver for the tenure.
    Success,
    /// A restart role given a fencer that an earlier sequence connected: `recover` runs no sequence and its
    /// fencer releases the driver.
    Connected,
}

/// What a case reads of one `recover` over a single-reach fencer.
#[derive(Debug, Clone, PartialEq)]
struct Lent {
    /// The exit, the cause and the refusal's class of an end, and `None` for a tenure.
    end: Option<(
        Exit,
        Option<super::cause::Cause>,
        Option<super::recover_tests::Class>,
    )>,
    /// What reached the caller: `driver`, in a tenure or in an end, `outstanding`, `unconnected` or `refused`.
    device: &'static str,
    /// The connects and the admissions that ran.
    calls: (u32, u32),
}

/// One `recover` on `path` over a single-reach fencer whose connector and admission hold watched captures,
/// under a watched serving clock; each of the three unwinds as it drops where its flag of `unwinds` is set, in
/// the order clock, connector, admission. Returns what `recover` returned and the watched drops as they stood
/// when it did. An unwind that leaves `recover` fails the case.
fn lent_recovery(
    path: Releasing,
    (clock_unwinds, connector_unwinds, admission_unwinds): (bool, bool, bool),
) -> (Lent, Vec<(&'static str, bool)>) {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use super::recover_tests::{Watch, WatchedClock, class_of};
    use crate::failover::single_reach::tests::restart_for;
    let reach = instance();
    let watch = Watch::default();
    let (device, arena) = (media(MEDIA), arena_with(16, 9));
    let (gate, log) = (HostGate::qualified(), fresh_tests::Log::default());
    let (role, store) = match path {
        Releasing::Admission => {
            let record = single(fresh_tests::shard_record(0), reach);
            (Role::Fresh, fresh_store(record))
        }
        _ => {
            let record = single(restart::tests::shard_record(3), reach);
            (Role::Restart, restart_store(record))
        }
    };
    let own = role_pair(role, &store);
    let stated = (path != Releasing::Statement).then_some(reach);
    let (disk, control) = disk_over(&device, stated, own);
    let unwinds = (connector_unwinds, admission_unwinds);
    let admits = path != Releasing::Admission;
    let (parts, calls) = lent(&watch, unwinds, (disk, own), admits);
    let mut fencer = single_fencer(&gate, &mapped_at(reach), parts, &arena)
        .expect("nvme is recorded as single-reach");
    if path == Releasing::Connected {
        restart_for(restart::tests::restart().holder, reach)
            .run(&mut client(&store), &restart::tests::sample(), &mut fencer)
            .map(drop)
            .expect("the earlier sequence reaches the fencing boundary over the fencer");
    }
    let mut local = local_for(role, &store, &log);
    let serving = Box::new(WatchedClock {
        watch: Rc::clone(&watch),
        unwinds: clock_unwinds,
    });
    let reached = Reached::of(&shard_now(&store), execution_bytes());
    let run = AssertUnwindSafe(|| {
        recover(
            (&gate, &Source::INITIAL),
            (role, reached),
            (&inputs(), &[]),
            Sources {
                client: &mut client(&store),
                local: &mut local,
                plane: &mut fresh_tests::plane(),
                refusals: &mut Refusals::default(),
            },
            fencer,
            serving,
            (
                &mut crate::failover::report::RecoveryStatus::NO_ATTEMPT.clone(),
                0,
            ),
        )
    });
    let recovery = catch_unwind(run).unwrap_or_else(|payload| {
        panic!(
            "{path:?}: an unwind left `recover` with {:?} behind the drops {:?}",
            payload.downcast_ref::<&str>(),
            watch.borrow()
        )
    });
    let drops = watch.borrow().clone();
    assert_eq!(medium(&control), 0, "{path:?}: no medium command");
    let (end, device) = match recovery {
        Recovery::Tenure(_) => (None, "driver"),
        Recovery::Ended(ended) => {
            let super::recover::Ended {
                exit,
                device,
                refusal,
                cause,
                ..
            } = *ended;
            let device = match device {
                Release::Driver(_) => "driver",
                Release::Outstanding(_) => "outstanding",
                Release::Unconnected => "unconnected",
                Release::Refused => "refused",
            };
            (Some((exit, cause, class_of(refusal))), device)
        }
        Recovery::Waits => panic!("{path:?}: the role waits"),
    };
    let lent = Lent {
        end,
        device,
        calls: calls.get(),
    };
    (lent, drops)
}

/// A single-reach fencer holds two closures of its caller: the connector, which a call consumes, and the
/// admission, which stays in the fencer whether or not its sequence called it. On each release of the fencer
/// `recover` takes a connector that was never called and then the admission out of it and drops each once,
/// inside an unwind boundary of its own, apart from the clock's, and calls neither to dispose of it. So beside
/// an admission whose capture unwinds as it drops, alone and with a clock and an uncalled connector that unwind
/// too, no unwind leaves `recover`, no value drops while its thread is panicking, and each release keeps what
/// it carries where all three drop in quiet but its exit:
///
/// - a fresh admission that returns an invalid configuration refuses ahead of its bump and of its connect. The
///   clock drops first, then the connector, never called, then the admission, which ran once. The end keeps
///   the refusal's class, its cause and its unconnected release, and its exit reads `Rerun(Unwound)` where it
///   read the parked refusal;
/// - a restart that refuses its statement behind its connect, which consumed the connector, drops the clock and
///   then the admission, and its end keeps the class, the cause and the driver;
/// - a restart given a fencer an earlier sequence connected drops the clock and then the admission, each ahead
///   of its fencer's release of the driver, and its end keeps the driver and takes the fault it read as its
///   cause;
/// - a restart that reaches the boundary takes its tenure where the admission drops in quiet. Where that drop
///   unwinds it takes none: the end reads `Rerun(Unwound)` with the driver for the caller's stop, and the clock
///   drops with the authority the sequence built, behind the admission.
///
/// An admission left in the fencer drops in the frame of the fencer's release: its unwind leaves `recover` and
/// takes the released driver with it.
#[test]
fn each_release_of_a_single_reach_fencer_keeps_its_end_beside_an_admission_whose_drop_unwinds() {
    use super::cause::Cause;
    use crate::storage::{OpenReason, SpdkAttachError};
    let unwound = Exit::Rerun(Rerun::Unwound);
    let (clock, connector, admission) =
        (("clock", false), ("connector", false), ("admission", false));
    let config = SingleReachCheck::Attach(SpdkAttachError::Config);
    let taker = "a single-reach sequence took a fencer that had connected";
    let paths = [
        (
            Releasing::Admission,
            &[clock, connector, admission][..],
            (0, 1),
        ),
        (
            Releasing::Statement,
            &[connector, clock, admission][..],
            (1, 0),
        ),
        (
            Releasing::Connected,
            &[connector, clock, admission][..],
            (1, 0),
        ),
    ];
    for (path, order, calls) in paths {
        let (quiet, drops) = lent_recovery(path, (false, false, false));
        assert_eq!(drops, order, "{path:?}: the quiet drops");
        assert_eq!(
            quiet.calls, calls,
            "{path:?}: the connects and the admissions"
        );
        let (exit, cause, class) = quiet.end.clone().expect("a release with no tenure ends");
        let (parked, device) = match path {
            Releasing::Admission => {
                let parked = Exit::Refused(super::Refusal::SingleReach(config.clone()));
                let open = Cause::Open(OpenReason::SingleReach(config.clone()));
                assert_eq!(cause, Some(open), "{path:?}");
                assert!(class.is_some(), "{path:?}: the refusal's class");
                (parked, "unconnected")
            }
            Releasing::Statement => {
                assert!(
                    matches!(cause, Some(Cause::Open(OpenReason::SingleReach(_))))
                        && class.is_some(),
                    "{path:?}: {cause:?} {class:?}"
                );
                (exit.clone(), "driver")
            }
            _ => {
                assert_eq!((&cause, class), (&None, None), "{path:?}");
                (Exit::Fault(taker.to_owned()), "driver")
            }
        };
        assert_eq!(
            (&exit, quiet.device),
            (&parked, device),
            "{path:?}: the quiet end"
        );
        assert_ne!(exit, unwound, "{path:?}: the quiet end's exit");
        // The connector of a sequence that connected was consumed by that call, inside the sequence.
        let uncalled = path == Releasing::Admission;
        for unwinds in [(false, false, true), (true, uncalled, true)] {
            let (burst, drops) = lent_recovery(path, unwinds);
            assert_eq!(drops, order, "{path:?} {unwinds:?}");
            let kept = Lent {
                end: Some((
                    unwound.clone(),
                    cause.clone().or(Some(Cause::Exit(exit.clone()))),
                    class,
                )),
                ..quiet.clone()
            };
            assert_eq!(burst, kept, "{path:?} {unwinds:?}: the exit alone changes");
        }
    }
    let (quiet, drops) = lent_recovery(Releasing::Success, (false, false, false));
    assert_eq!(drops, [connector, admission], "the tenure holds the clock");
    assert_eq!(
        (quiet.end, quiet.device, quiet.calls),
        (None, "driver", (1, 0))
    );
    for unwinds in [(false, false, true), (true, false, true)] {
        let (burst, drops) = lent_recovery(Releasing::Success, unwinds);
        assert_eq!(drops, [connector, admission, clock], "{unwinds:?}");
        let end = Some((unwound.clone(), Some(Cause::Exit(unwound.clone())), None));
        assert_eq!(
            (burst.end, burst.device, burst.calls),
            (end, "driver", (1, 0)),
            "{unwinds:?}: no tenure, and the driver for the stop"
        );
    }
}

/// The wait of a standby calls its caller's signals outside its unwind boundary, with the fencer unconnected.
/// Behind an unwind of one of them `stand_by` drops the serving clock, then the connector, which was never
/// called, then the admission, then the rest of the fencer, each inside an unwind boundary of its own, and
/// resumes the unwind with its own payload. So beside a connector and an admission whose captures both unwind
/// as they drop, under a clock that drops in quiet and under one whose drop unwinds, the caller of `stand_by`
/// receives the view period's own payload, each of the three values drops once and in that order while its
/// thread is not panicking, and neither closure was called. Where the two closures drop inside one boundary,
/// the admission drops as the connector's unwind passes it: it enters its drop while its thread is panicking,
/// which a capture whose drop always unwinds turns into a second panic.
#[test]
fn an_unwind_inside_a_wait_reaches_the_caller_behind_the_separate_drop_of_each_lent_closure() {
    use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
    use std::sync::atomic::AtomicBool;

    use super::recover::{Signals, stand_by};
    use super::recover_tests::{Watch, WatchedClock};
    use crate::failover::reconcile::StandbyGate;
    for clock_unwinds in [false, true] {
        let reach = instance();
        let watch = Watch::default();
        let (device, arena) = (media(MEDIA), arena_with(16, 9));
        let store = restart_store(single(restart::tests::shard_record(3), reach));
        let own = restart::tests::own();
        let (disk, control) = disk_over(&device, Some(reach), own);
        let (parts, calls) = lent(&watch, (true, true), (disk, own), true);
        let gate = HostGate::qualified();
        let fencer = single_fencer(&gate, &mapped_at(reach), parts, &arena)
            .expect("nvme is recorded as single-reach");
        let serving = Box::new(WatchedClock {
            watch: Rc::clone(&watch),
            unwinds: clock_unwinds,
        });
        let (stop, link) = (AtomicBool::new(false), super::Link::default());
        let mut attempts = crate::failover::report::RecoveryStatus::NO_ATTEMPT;
        let run = AssertUnwindSafe(|| {
            stand_by(
                (&gate, &StandbyGate::qualified(), &Source::INITIAL),
                (&inputs(), &|_| None, &mut |_, _, _, _| Ok(())),
                (
                    &mut client(&store),
                    &mut crate::failover::sim::Plane::default(),
                ),
                &restart::tests::sample(),
                (
                    |_| panic!("a wait whose first view period unwinds persists nothing"),
                    &mut || panic!("a wait whose first view period unwinds asks for no device"),
                ),
                fencer,
                serving,
                Signals {
                    stop: &stop,
                    period: |_| -> bool { resume_unwind(Box::new("the view period unwound")) },
                    nominations: || None,
                    now: || 0,
                    status: &link.status,
                    run: crate::host::link::tests::run(7),
                    window_us: 2 * super::duties::STATUS_US,
                    recovery: &mut attempts,
                    settling: &mut crate::host::Settling::new(false),
                },
            )
            .map(drop)
            .map_err(drop)
        });
        let payload = catch_unwind(run).expect_err("the view period's unwind leaves `stand_by`");
        assert_eq!(
            payload.downcast_ref::<&str>(),
            Some(&"the view period unwound"),
            "{clock_unwinds}: the unwind leaves with its own payload"
        );
        assert_eq!(
            *watch.borrow(),
            [("clock", false), ("connector", false), ("admission", false)],
            "{clock_unwinds}"
        );
        assert_eq!(calls.get(), (0, 0), "{clock_unwinds}: neither closure ran");
        assert_eq!(medium(&control), 0, "{clock_unwinds}");
    }
}

#[test]
fn a_fresh_single_reach_acquisition_refused_at_its_admission_on_every_start_fires_fresh_refused_alone_among_the_entry_rows()
 {
    use super::recover::fresh_rerun_status;
    use crate::failover::report::alarm_tests::{
        catalog, entry_rows, fired_on_entries, row, window_of,
    };
    use crate::failover::report::{RecoveryOutcome, RecoveryStatus};
    use crate::storage::SpdkAttachError;
    let refusal = SpdkAttachError::KernelBinding;
    for reach in reaches() {
        let record = single(fresh_tests::shard_record(0), reach);
        let store = fresh_store(record);
        let arena = arena_with(16, 9);
        let gate = HostGate::qualified();
        let own = fresh_tests::own();
        let log = fresh_tests::Log::default();
        let mut local = fresh_tests::records(&log);
        let mut start = || {
            let device = media(MEDIA);
            let (disk, control) = disk_over(&device, Some(reach), own);
            let refused = refusal.clone();
            let fencer = single_fencer(
                &gate,
                &mapped_at(reach),
                (
                    super::fencer::Admitted(move |_| Ok((disk, own, compared()))),
                    Box::new(move |_| Err(refused.clone())),
                ),
                &arena,
            )
            .expect("a single-reach mapping");
            let mut status = RecoveryStatus::NO_ATTEMPT;
            let recovery = recover(
                (&gate, &Source::INITIAL),
                (Role::Fresh, Reached::of(&record, execution_bytes())),
                (&inputs(), &[]),
                Sources {
                    client: &mut client(&store),
                    local: &mut local,
                    plane: &mut fresh_tests::plane(),
                    refusals: &mut Refusals::default(),
                },
                fencer,
                Box::new(ZeroClock),
                (&mut status, 0),
            );
            let exit = ended(recovery);
            assert_eq!(medium(&control), 0, "{reach:?}: no medium command");
            assert_eq!(shard_now(&store), record, "{reach:?}: E stays 0");
            (exit, status)
        };
        let (exit, status) = start();
        assert_eq!(
            start(),
            (exit.clone(), status),
            "{reach:?}: the next start, over the host-local records the first start left, refuses alike"
        );
        assert!(
            !local.refused,
            "{reach:?}: the refused admission retains no refusal marker in the host-local records"
        );
        let part = status.recovery(0);
        assert_eq!(
            (exit.clone(), part.kind, part.outcome, part.check, part.next),
            (
                Exit::Rerun(Rerun::Unactivated),
                Some(RecoveryKind::Fresh),
                Some(RecoveryOutcome::Refused),
                Some(RecoveryCheck::Driver),
                Some(RecoveryNext::Stop)
            ),
            "{reach:?}: the refused admission reruns and reads driver with next stop"
        );
        let key = (
            &fresh_tests::holder(),
            shard(),
            crate::host::link::tests::run(7),
        );
        let handed = fresh_rerun_status(key, &exit, &status, 0);
        let entry = handed.and_then(|status| status.entry);
        let entry = entry.expect("the rerun's final status holds an entry");
        let (counted, timed) = entry_rows();
        let longest = counted.iter().map(|id| window_of(id)).max();
        let longest = longest.expect("a counted row");
        let history = vec![entry; longest + 1];
        let fired: Vec<(&str, usize)> = (counted.iter())
            .map(|id| (id.as_str(), fired_on_entries(id, &history)))
            .filter(|(_, count)| *count != 0)
            .collect();
        assert_eq!(
            fired,
            [("fresh-refused", 1)],
            "{reach:?}: the entry-scoped rows that count reports, over {} reports of the entry the rerun's final status holds",
            longest + 1
        );
        let timed: Vec<(&str, &str)> = (timed.iter())
            .map(|(id, signal)| (id.as_str(), signal.as_str()))
            .collect();
        assert_eq!(
            timed,
            [
                ("store-unknown-rate", "entries.store.unknown"),
                ("store-refused-rate", "entries.store.refused"),
                ("store-unavailable-rate", "entries.store.unavailable"),
            ],
            "{reach:?}: each timed entry-scoped row reads a store count, which the entry holds unchanged"
        );
        assert_eq!(
            row(&catalog(), "fresh-refused")["runbook"],
            "RB-blocker",
            "the row's runbook"
        );
    }
}

#[test]
fn a_single_reach_tenure_carries_the_head_its_inputs_state_and_none_where_they_state_none() {
    use crate::storage::{FormatId, Head, HeadSlots};
    let head = Head {
        slots: HeadSlots::Roots(FormatId([0x22; 16]), None),
        first: crate::storage::Labeled::Committed(FormatId([0x44; 16])),
    };
    for reach in reaches() {
        for stated in [None, Some(head)] {
            let record = single(crate::failover::restart::tests::shard_record(3), reach);
            let store = restart_store(record);
            let (device, arena) = (media(MEDIA), arena_with(16, 9));
            let log = fresh_tests::Log::default();
            let given = match stated {
                Some(head) => inputs().headed(head),
                None => inputs(),
            };
            let sources = (&given, |role| local_for(role, &store, &log));
            let clocked = (
                &arena,
                Box::new(ZeroClock) as Box<dyn crate::storage::ServingClock>,
            );
            let (recovery, _) = recovered_under(&store, (&device, true), clocked, sources);
            assert_eq!(tenure(recovery).authority.head(), stated, "{reach:?}");
        }
    }
}
