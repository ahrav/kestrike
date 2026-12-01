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
use crate::failover::restart::{self, Check};
use crate::failover::single_reach::SingleReachCheck;
use crate::failover::single_reach::tests::{
    execution_bytes, fenced_under, fresh_store, instance, reaches, restart_store, single,
};
use crate::storage::BufferArena;
use crate::storage::device::sim::{Media, SimControl, SimDisk, media, sim_attached};
use crate::storage::gate_fixture::{ZeroClock, arena_with, limits, medium};
use crate::storage::store::sim::Shared;
use crate::storage::store_tests::{client, shard};
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume_fixture::{BUFFER, MEDIA, config_for, facts};

/// The mapped device of the mappings fixture, recorded as `kind`.
fn mapped(kind: DeviceKind) -> crate::bind::NvmeBinding {
    let nvme = crate::bind::mappings_tests::sample(None).nvme.unwrap();
    crate::bind::NvmeBinding { kind, ..nvme }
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

fn local_for(role: Role, store: &Shared, log: &fresh_tests::Log) -> fresh_tests::Records {
    match role {
        Role::Fresh => fresh_tests::records(log),
        _ if role_pair(role, store) == fresh_tests::own() => {
            fresh_tests::holding(log, fresh_tests::local_record())
        }
        _ => fresh_tests::holding(log, crate::failover::assignment_tests::record()),
    }
}

fn recovered<'a>(
    store: &Shared,
    (device, stated): (&Media, bool),
    arena: &'a BufferArena<TestPlatform>,
) -> (Recovery<'a, TestPlatform, SimDisk>, SimControl) {
    let holder: Holder = *inputs().holder();
    let (role, _, record) = survey(&mut client(store), shard(), &holder).unwrap();
    let own = role_pair(role, store);
    let (disk, control) = disk_over(device, stated.then_some(record.reach), own);
    let log = fresh_tests::Log::default();
    let mut local = local_for(role, store, &log);
    let gate = HostGate::qualified();
    let fencer = Fencer::single_reach(
        &gate,
        &mapped(DeviceKind::Nvme),
        move || Ok((disk, own)),
        arena,
    )
    .expect("nvme is recorded as single-reach");
    let recovery = recover(
        &gate,
        (role, Reached::of(&record, execution_bytes())),
        (&inputs(), &[]),
        Sources {
            client: &mut client(store),
            local: &mut local,
            plane: &mut fresh_tests::plane(),
            refusals: &mut Refusals::default(),
        },
        fencer,
        Box::new(ZeroClock),
    );
    (recovery, control)
}

fn tenure<'a>(recovery: Recovery<'a, TestPlatform, SimDisk>) -> Tenure<'a, TestPlatform, SimDisk> {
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
        &gate,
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
    let mut fencer: Fencer<'_, TestPlatform, SimDisk, _> = Fencer::single_reach(
        &gate,
        &mapped(DeviceKind::Nvme),
        || {
            Err(crate::storage::device::connect::ConnectError::Attach(
                crate::storage::SpdkAttachError::Config,
            ))
        },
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
    assert!(matches!(fencer.release(), Release::Unconnected));
    assert_eq!(shard_now(&store), record);
}

#[test]
fn each_single_reach_refusal_ends_its_incarnation_with_one_exit_and_one_next_step() {
    use crate::failover::report::{RecoveryKind, RecoveryNext, RecoveryStatus};
    use crate::failover::single_reach::tests::single_exit_samples;
    let shard = crate::failover::restart::tests::shard_record(3);
    let target = crate::failover::retire::Target::of(&shard);
    let mut parked = 0;
    for (check, class) in single_exit_samples() {
        for role in [Role::Restart, Role::Fresh] {
            let refused = crate::failover::single_reach::Refused {
                check: check.clone(),
                recovery: Some(target),
            };
            let (exit, refusal) = super::recover::single_exit(&refused, role);
            let (expected, next) = match (class, role) {
                ("deposed", _) => (Exit::Deposed, RecoveryNext::Stop),
                ("records", _) => (Exit::Rerun(Rerun::Records), RecoveryNext::Stop),
                ("parks", _) => (
                    Exit::Refused(super::Refusal::SingleReach(check.clone())),
                    RecoveryNext::Stop,
                ),
                (_, Role::Restart) => (Exit::Held { recovery: target }, RecoveryNext::Hold),
                _ => (Exit::Rerun(Rerun::Unactivated), RecoveryNext::Restart),
            };
            assert_eq!(exit, expected, "{check:?} {role:?}");
            parked += usize::from(exit.parks());
            let mut status = RecoveryStatus::NO_ATTEMPT;
            status.start(RecoveryKind::Restart, 0);
            status.refuse(refusal.expect("the refusal's class"));
            assert_eq!(status.recovery(0).next, Some(next), "{check:?} {role:?}");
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
    let record = single(crate::failover::restart::tests::shard_record(3), instance());
    let store = restart_store(record);
    let device = media(MEDIA);
    let arena = arena_with(16, 9);
    let own = crate::failover::restart::tests::own();
    let (disk, control) = disk_over(&device, Some(instance()), own);
    let connected = Rc::new(std::cell::Cell::new(false));
    let called = Rc::clone(&connected);
    let gate = HostGate::qualified();
    let built = Fencer::single_reach(
        &gate,
        &mapped(DeviceKind::Ebs),
        move || {
            called.set(true);
            Ok((disk, own))
        },
        &arena,
    );
    let refused = built.map(drop).unwrap_err();
    assert_eq!(
        refused,
        SingleReachCheck::Statement(crate::failover::single_reach::Statement::Limits)
    );
    assert!(!connected.get(), "the connect never runs");
    assert_eq!(shard_now(&store), record, "no bound bump");
    assert_eq!(medium(&control), 0, "no device command");
    for kind in [DeviceKind::Nvme, DeviceKind::Hdd] {
        let built = Fencer::<'_, TestPlatform, SimDisk, fn() -> _>::single_reach(
            &gate,
            &mapped(kind),
            || unreachable!("the constructor runs no connect"),
            &arena,
        );
        assert!(built.is_ok(), "{kind:?} is recorded as single-reach");
    }
}

#[test]
fn a_fence_minted_for_one_attach_admits_nothing_on_a_later_attach_of_the_same_pair() {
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
        "the earlier attach's fence opens nothing on the later attach"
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
