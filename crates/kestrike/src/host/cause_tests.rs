use super::Cause;
use crate::failover::fresh::tests::{self as fresh_tests, registrant};
use crate::failover::fresh::{self, Refusals};
use crate::failover::report::RecoveryStatus;
use crate::failover::restart::tests::own;
use crate::failover::restart::{self, Driver, Failed};
use crate::failover::takeover;
use crate::failover::takeover::tests::c_pair;
use crate::host::fencer::{Fencer, Release};
use crate::host::fencer_tests::shared_table;
use crate::host::recover::{Reached, Recovery, Role, Sources, recover};
use crate::host::recover_tests::{fresh_own, inputs, own_holds, reached_over, recovered, tenure};
use crate::host::serve::tests::{
    Wire, attachment, endpoint, host_over, turns, unread, warm_volume_with,
};
use crate::host::serve::{Custody, bring_up};
use crate::host::{Exit, HostGate, Refusal, Rerun};
use crate::storage::device::connect::{ConnectError, Connected};
use crate::storage::gate_fixture::{Reserving, Ticking, ZeroClock, arena_with, foreign, limits};
use crate::storage::store::StoreError;
use crate::storage::store_tests::client;
use crate::storage::warm_sim::storage;
use crate::storage::{AttachError, EngineBudget, OpenReason, SpdkAttachError};

/// The rule of ONE-CODE over `print`: each kind of refusal prints its exact text, whose first word is its code.
fn one_code(print: impl Fn(&Cause) -> String) -> Result<(), &'static str> {
    let target = crate::failover::retire::Target {
        generation: crate::net::ownership::ShardGeneration::new(1).unwrap(),
        owner: crate::failover::records::Host::new(7).unwrap(),
        attempts: 4,
    };
    let table = [
        (
            Cause::Fresh(fresh::Check::Unobserved),
            "fresh::Check::Unobserved",
        ),
        (
            Cause::Fresh(fresh::Check::UnresolvedPage { page: 3 }),
            "fresh::Check::UnresolvedPage page=3",
        ),
        (
            Cause::Restart(restart::Check::Ready(Failed(None))),
            "restart::Check::Ready failed=Failed(None)",
        ),
        (
            Cause::Restart(restart::Check::Records(StoreError::Unavailable)),
            "restart::Check::Records error=Unavailable",
        ),
        (
            Cause::Takeover(takeover::Check::Stale),
            "takeover::Check::Stale",
        ),
        (
            Cause::Open(OpenReason::Driver(SpdkAttachError::Connect)),
            "SpdkAttachError::Connect",
        ),
        (
            Cause::Open(OpenReason::Attach(AttachError::Closed)),
            "AttachError::Closed",
        ),
        (Cause::Exit(Exit::Retired), "Exit::Retired"),
        (Cause::Exit(Exit::Stopped), "Exit::Stopped"),
        (Cause::Exit(Exit::Deposed), "Exit::Deposed"),
        (
            Cause::Exit(Exit::Held { recovery: target }),
            "Exit::Held recovery=Target { generation: ShardGeneration(1), owner: Host(7), attempts: 4 }",
        ),
        (
            Cause::Exit(Exit::Retire(target)),
            "Exit::Retire target=Target { generation: ShardGeneration(1), owner: Host(7), attempts: 4 }",
        ),
        (
            Cause::Exit(Exit::Refused(Refusal::Restart(restart::Check::Unheld))),
            "Exit::Refused refusal=Restart(Unheld)",
        ),
        (
            Cause::Exit(Exit::Rerun(Rerun::Records)),
            "Exit::Rerun rerun=Records",
        ),
        (
            Cause::Exit(Exit::Fault(
                "storage: the facade is already issued".to_owned(),
            )),
            "Exit::Fault storage: the facade is already issued",
        ),
    ];
    match table.iter().all(|(cause, text)| print(cause) == *text) {
        true => Ok(()),
        false => Err("a refusal prints another text than its code"),
    }
}

/// ONE-CODE: each kind of refusal prints its exact text.
#[test]
fn each_kind_of_refusal_prints_its_exact_text() {
    assert_eq!(one_code(Cause::to_string), Ok(()));
}

/// Control of [`one_code`]: the `Debug` form of a cause fails the rule.
#[test]
fn control_the_debug_form_of_a_cause_fails_the_code_rule() {
    let debug = |cause: &Cause| format!("{cause:?}");
    assert_eq!(
        one_code(debug),
        Err("a refusal prints another text than its code")
    );
}

/// The first word of a cause, the text ahead of its first space.
fn first_word(cause: &Cause) -> String {
    let text = cause.to_string();
    text.split(' ').next().unwrap_or_default().to_owned()
}

/// A restart its sequence refuses ahead of the attach ends with the sequence's check as its cause, whose first
/// word names the restart. Nobody holds the reservation here, so the restart refuses `Unheld`.
#[test]
fn a_restart_its_sequence_refuses_ends_with_the_restart_s_check_as_its_cause() {
    let (store, media, _) = warm_volume_with(false);
    let unheld = vec![registrant(own(), 1, false), registrant(c_pair(), 2, false)];
    let registry = shared_table(unheld);
    let (disk, _control) = host_over(&registry, &media, own());
    let (arena, clock) = (arena_with(16, 9), Ticking::default());
    let Recovery::Ended(ended) = recovered(Role::Restart, &store, disk, &arena, &clock) else {
        panic!("the restart acquired a tenure or waits");
    };
    let cause = ended.cause.expect("a refused sequence names its cause");
    assert_eq!(cause, Cause::Restart(restart::Check::Unheld));
    assert_eq!(first_word(&cause), "restart::Check::Unheld");
    assert!(ended.refusal.is_some());
}

/// A recovery of `role`'s owner whose connect returns `refused` in place of a driver, over the warm volume for a
/// restart and over a record at `E = 0` for a fresh role: its exit, its cause and whether its fencer released
/// unconnected.
fn refused_at_the_connect(role: Role, refused: SpdkAttachError) -> (Exit, Option<Cause>, bool) {
    let log = fresh_tests::Log::default();
    let (store, mut local) = match role {
        Role::Fresh => {
            let record = fresh_tests::shard_record(0);
            let store = fresh_tests::store(record, fresh_tests::volume_record());
            (store, fresh_tests::records(&log))
        }
        _ => {
            let local = crate::failover::assignment_tests::record();
            (warm_volume_with(false).0, fresh_tests::holding(&log, local))
        }
    };
    let (arena, clock, gate) = (arena_with(16, 9), Ticking::default(), HostGate::qualified());
    let connect = move || -> Connected<Reserving> { Err(ConnectError::Attach(refused)) };
    let fencer = Fencer::new(&gate, connect, limits(), &arena, &clock);
    let mut status = RecoveryStatus::NO_ATTEMPT;
    let reached: Reached = reached_over(&store);
    let recovered = recover(
        &gate,
        (role, reached),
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
    let Recovery::Ended(ended) = recovered else {
        panic!("the {role:?} sequence acquired a tenure or waits");
    };
    let unconnected = matches!(ended.device, Release::Unconnected);
    (ended.exit, ended.cause, unconnected)
}

/// CAUSE-KEPT: an attach error that names no driver condition is the cause of the restart it holds, with its exact
/// text, where the restart's own check names only the ready step that failed behind it. A driver condition stays
/// the restart's check, which names it.
#[test]
fn an_attach_error_that_names_no_driver_condition_is_the_cause_of_the_restart_it_holds() {
    let (exit, cause, unconnected) =
        refused_at_the_connect(Role::Restart, SpdkAttachError::Connect);
    assert!(
        matches!(exit, Exit::Held { recovery } if recovery.attempts == 4),
        "{exit:?}"
    );
    let cause = cause.expect("the fencer kept the attach error");
    assert_eq!(
        cause,
        Cause::Open(OpenReason::Driver(SpdkAttachError::Connect))
    );
    assert_eq!(cause.to_string(), "SpdkAttachError::Connect");
    assert!(unconnected, "the connect left nothing to stop");

    let (_, cause, _) = refused_at_the_connect(Role::Restart, SpdkAttachError::KernelBinding);
    let cause = cause.expect("a refused sequence names its cause");
    let check = restart::Check::Driver(Driver::KernelBinding);
    assert_eq!(cause, Cause::Restart(check));
    assert_eq!(
        cause.to_string(),
        "restart::Check::Driver driver=KernelBinding"
    );
}

/// CAUSE-KEPT on the fresh path, whose host-ID step refuses behind every failed connect with no cause of its own:
/// the attach error is the cause, for a driver condition as for any other, of the acquisition that retires its
/// spare behind its bump.
#[test]
fn an_attach_error_is_the_cause_of_the_fresh_acquisition_whose_host_id_step_it_fails() {
    for refused in [SpdkAttachError::Connect, SpdkAttachError::KernelBinding] {
        let (exit, cause, unconnected) = refused_at_the_connect(Role::Fresh, refused.clone());
        assert!(
            matches!(exit, Exit::Retire(target) if target.attempts == 1),
            "{refused:?}: {exit:?}"
        );
        assert_eq!(
            cause,
            Some(Cause::Open(OpenReason::Driver(refused.clone()))),
            "{refused:?}"
        );
        assert!(unconnected, "{refused:?}");
    }
}

/// A fresh first acquisition its sequence refuses ends with the sequence's check as its cause, whose first word
/// names the fresh path. A foreign pair holds the reservation here.
#[test]
fn a_fresh_acquisition_its_sequence_refuses_ends_with_the_fresh_check_as_its_cause() {
    let record = fresh_tests::shard_record(0);
    let store = fresh_tests::store(record, fresh_tests::volume_record());
    let registry = shared_table(vec![registrant(foreign(), 9, true)]);
    let (disk, _control) = crate::host::fencer_tests::host(&registry, fresh_own(), 1);
    let (arena, clock) = (arena_with(16, 9), Ticking::default());
    let Recovery::Ended(ended) = recovered(Role::Fresh, &store, disk, &arena, &clock) else {
        panic!("the fresh acquisition acquired a tenure or waits");
    };
    let cause = ended.cause.expect("a refused sequence names its cause");
    assert!(matches!(cause, Cause::Fresh(_)), "{cause:?}");
    assert!(first_word(&cause).starts_with("fresh::Check::"), "{cause}");
    assert!(ended.refusal.is_some());
}

/// CAUSE-KEPT: a refused volume attach returns its `AttachError` as the bring-up's cause, beside the fault, whose
/// text keeps the error's `Debug` form. The storage is closed, so the attach refuses `Closed` and hands the driver
/// back.
#[test]
fn a_refused_volume_attach_is_the_bring_up_s_cause_beside_its_fault() {
    let (store, media, _) = warm_volume_with(false);
    let registry = own_holds();
    let (disk, control) = host_over(&registry, &media, own());
    let (arena, clock) = (arena_with(16, 9), Ticking::default());
    let tenure = tenure(recovered(Role::Restart, &store, disk, &arena, &clock));
    let volume = storage(1);
    volume.close();
    let (wire, link) = (Wire::new(), crate::host::link::Link::default());
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let (attached, ended) = (attachment(&volume), endpoint(&wire, &receive));
    let (gate, now) = (HostGate::qualified(), turns(&control));
    let brought = bring_up(
        &gate,
        tenure,
        attached,
        ended,
        &mut budget,
        None,
        now,
        unread(&link),
    );
    let Err(unbrought) = brought else {
        panic!("a closed storage attached");
    };
    let fault = "volume attach: Closed".to_owned();
    assert_eq!(unbrought.exit, Exit::Fault(fault));
    let cause = Cause::Open(OpenReason::Attach(AttachError::Closed));
    assert_eq!(unbrought.cause, Some(cause));
    assert!(matches!(unbrought.custody, Custody::Driver { .. }));
}
