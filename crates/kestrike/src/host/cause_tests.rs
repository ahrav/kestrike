use super::Cause;
use crate::failover::fresh::tests::{self as fresh_tests, registrant};
use crate::failover::fresh::{self, Refusals};
use crate::failover::report::alarm_tests::{controls, fired_on_entries, view_of_entry};
use crate::failover::report::{RecoveryKind, RecoveryRefusal, RecoveryStatus, VolumeEntry};
use crate::failover::restart::tests::own;
use crate::failover::restart::{self, Driver, Failed};
use crate::failover::takeover;
use crate::failover::takeover::tests::c_pair;
use crate::host::fencer::{Fencer, Release};
use crate::host::fencer_tests::shared_table;
use crate::host::recover::{Recovery, Role};
use crate::host::recover_tests::{fresh_own, own_holds, recovered, tenure, traced_recovery};
use crate::host::serve::tests::{
    Wire, attachment, endpoint, host_over, turns, unread, warm_volume_with,
};
use crate::host::serve::{Custody, bring_up};
use crate::host::time_namespace::{self, Source};
use crate::host::{Exit, HostGate, Refusal, Rerun};
use crate::storage::device::connect::{ConnectError, Connected, Unready};
use crate::storage::gate_fixture::{Reserving, Ticking, arena_with, foreign, limits};
use crate::storage::store::StoreError;
use crate::storage::store::sim::Shared;
use crate::storage::warm_sim::storage;
use crate::storage::{AttachError, EngineBudget, HostIdFailure, OpenReason, SpdkAttachError};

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
            Cause::Late(Box::new(Cause::Restart(restart::Check::Preempt(Failed(
                None,
            ))))),
            "restart::Check::Preempt failed=Failed(None) deadline=passed",
        ),
        (
            Cause::Open(OpenReason::Driver(SpdkAttachError::Connect)),
            "SpdkAttachError::Connect",
        ),
        (
            Cause::Open(OpenReason::Attach(AttachError::Closed)),
            "AttachError::Closed",
        ),
        (
            Cause::Open(OpenReason::Unfit),
            "OpenReason::Unfit warm plan past the engine budget, cold plan attached",
        ),
        (
            Cause::TimeNamespace(time_namespace::Refused::Other {
                inode: 4_026_532_916,
            }),
            "time_namespace::Refused::Other inode=4026532916 initial=4026531834 rule=ONE-TIME-NAMESPACE",
        ),
        (
            Cause::TimeNamespace(time_namespace::Refused::Unverified {
                kind: std::io::ErrorKind::NotFound,
            }),
            "time_namespace::Refused::Unverified kind=NotFound path=/proc/thread-self/ns rule=ONE-TIME-NAMESPACE",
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
    for (cause, text) in &table {
        let printed = print(cause);
        if printed != *text {
            eprintln!("{cause:?} prints {printed:?}, and its code is {text:?}");
            return Err("a refusal prints another text than its code");
        }
    }
    Ok(())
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

/// A restart its sequence refuses behind its connect and ahead of its bump ends with the sequence's check as its
/// cause, whose first word names the restart. Nobody holds the reservation here, so the restart refuses `Unheld`.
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

/// What a recovery whose connect returned an attach error ended with: its exit, its cause, the class of its
/// refusal and whether its fencer's release says that the connect ran and refused, beside the end's word that
/// no connect of it is unreturned (`(Release::Refused, false)`).
type Refused = (Exit, Option<Cause>, Option<RecoveryRefusal>, bool);

/// A recovery of `role`'s owner over `store` whose connect returns `refused` in place of a driver. With `ahead`
/// the connect ran at a start ahead of the recovery, so the sequence meets a fencer that already kept the error.
fn refused_over(role: Role, store: &Shared, refused: SpdkAttachError, ahead: bool) -> Refused {
    let log = fresh_tests::Log::default();
    let mut local = match role {
        Role::Restart => fresh_tests::holding(&log, crate::failover::assignment_tests::record()),
        _ => fresh_tests::records(&log),
    };
    let (arena, clock, gate) = (arena_with(16, 9), Ticking::default(), HostGate::qualified());
    let kept = refused.clone();
    let connect = move || -> Connected<Reserving> { Err(ConnectError::Attach(refused)) };
    let mut fencer = Fencer::new(&gate, connect, limits(), &arena, &clock);
    if ahead {
        // The reserving start reads an attach error that names no driver condition as `Ok`.
        let _ = restart::Device::start(&mut fencer);
        assert_eq!(fencer.refused_attach(), Some(&kept));
    }
    let sources = (&mut local, &[][..], &mut Refusals::default());
    let Recovery::Ended(ended) = traced_recovery(role, store, fencer, sources).0 else {
        panic!("the {role:?} sequence acquired a tenure or waits");
    };
    // A connect that returned its refusal returned: an end that called it unreturned as well would tell a
    // reader of the end that the controller is unproven, where the refusal's own custody stands.
    let said = matches!((&ended.device, ended.unreturned), (Release::Refused, false));
    (ended.exit, ended.cause, ended.refusal, said)
}

/// [`refused_over`] the warm volume for a restart and a record at `E = 0` for a fresh role, with the connect run
/// by the sequence: its exit, its cause and whether its fencer's release says that the connect ran and refused.
fn refused_at_the_connect(role: Role, refused: SpdkAttachError) -> (Exit, Option<Cause>, bool) {
    let store = match role {
        Role::Fresh => {
            fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record())
        }
        _ => warm_volume_with(false).0,
    };
    let (exit, cause, _, said) = refused_over(role, &store, refused, false);
    (exit, cause, said)
}

/// A check that never reached the device stands over an attach error the fencer kept from an earlier start. The
/// restart here runs over a record at `E = 0`, which it refuses at its record read, behind a start whose connect
/// returned an attach error: the cause is the restart's check, and the kept error replaces only a check that
/// refused behind the failed connect with no cause of its own.
#[test]
fn a_check_ahead_of_the_device_stands_over_an_attach_error_the_fencer_kept() {
    let store = fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record());
    let (_, cause, refusal, said) =
        refused_over(Role::Restart, &store, SpdkAttachError::Connect, true);
    assert_eq!(cause, Some(Cause::Restart(restart::Check::Fresh)));
    assert!(refusal.is_some());
    assert!(said, "the release says that the connect ran and refused");
}

/// An end with no refusal carries no cause, whatever its fencer kept: a retired role runs no sequence, and the
/// attach error of an earlier start is no cause of its exit.
#[test]
fn an_end_with_no_refusal_carries_no_cause_over_a_fencer_that_kept_an_attach_error() {
    let store = fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record());
    let (exit, cause, refusal, said) =
        refused_over(Role::Retired, &store, SpdkAttachError::Connect, true);
    assert_eq!(exit, Exit::Retired);
    assert_eq!((cause, refusal), (None, None));
    assert!(said, "the release says that the connect ran and refused");
}

/// CAUSE-KEPT: an attach error that names no driver condition is the cause of the restart it holds, with its exact
/// text, where the restart's own check names only the ready step that failed behind it. A driver condition stays
/// the restart's check, which names it.
#[test]
fn an_attach_error_that_names_no_driver_condition_is_the_cause_of_the_restart_it_holds() {
    let (exit, cause, said) = refused_at_the_connect(Role::Restart, SpdkAttachError::Connect);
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
    assert!(said, "the release says that the connect ran and refused");

    let (_, cause, _) = refused_at_the_connect(Role::Restart, SpdkAttachError::KernelBinding);
    let cause = cause.expect("a refused sequence names its cause");
    let check = restart::Check::Driver(Driver::KernelBinding);
    assert_eq!(cause, Cause::Restart(check));
    assert_eq!(
        cause.to_string(),
        "restart::Check::Driver driver=KernelBinding"
    );

    // An error whose field neither a default nor a driver class rebuilds reaches the cause whole.
    let locked = SpdkAttachError::DeviceLock(std::io::ErrorKind::PermissionDenied);
    let (_, cause, _) = refused_at_the_connect(Role::Restart, locked.clone());
    assert_eq!(cause, Some(Cause::Open(OpenReason::Driver(locked))));
}

/// CAUSE-KEPT for a connect that attached its driver and whose install refused: the install's attach error is
/// the cause of the restart that refuses behind it, with its exact text, and the fencer releases the attached
/// driver for its stop. A Host Identifier command that did not end in the driver's admin timeout refuses the
/// restart at its host ID step and reads `SpdkAttachError::HostIdUnconfirmed failure=Timeout`; an install that
/// refused on the device's geometry refuses it at its ready step and reads `SpdkAttachError::Geometry`. A
/// readiness sample that failed carries no value, so the restart's check stays the cause there. A fencer that
/// dropped the install's refusal would print `restart::Check::HostId failed=Failed(None)` for the first and
/// `restart::Check::Ready failed=Failed(None)` for the other two.
#[test]
fn an_install_s_attach_error_is_the_cause_of_the_restart_that_refuses_behind_it() {
    // A restart over the warm volume whose connect hands back its attached driver unready: with the install's
    // attach error, or with none for a readiness sample that failed.
    let unready = |install: Option<SpdkAttachError>| {
        let log = fresh_tests::Log::default();
        let mut local = fresh_tests::holding(&log, crate::failover::assignment_tests::record());
        let (arena, clock, gate) = (arena_with(16, 9), Ticking::default(), HostGate::qualified());
        let store = warm_volume_with(false).0;
        let (disk, _control) = crate::host::fencer_tests::host(&own_holds(), own(), 1);
        let connect = move || -> Connected<Reserving> {
            let disk = Box::new(disk);
            Err(match install {
                Some(error) => ConnectError::Unready(disk, Unready::Install(error)),
                None => ConnectError::Controller(disk),
            })
        };
        let fencer = Fencer::new(&gate, connect, limits(), &arena, &clock);
        let sources = (&mut local, &[][..], &mut Refusals::default());
        let Recovery::Ended(ended) = traced_recovery(Role::Restart, &store, fencer, sources).0
        else {
            panic!("the restart acquired a tenure or waits");
        };
        let driver = matches!(ended.device, Release::Driver(_));
        (ended.exit, ended.cause, ended.refusal.is_some(), driver)
    };
    let timed_out = SpdkAttachError::HostIdUnconfirmed(HostIdFailure::Timeout);
    let (exit, cause, refused, driver) = unready(Some(timed_out.clone()));
    assert!(matches!(exit, Exit::Held { .. }), "{exit:?}");
    let cause = cause.expect("the fencer kept the install's attach error");
    assert_eq!(cause, Cause::Open(OpenReason::Driver(timed_out)));
    assert_eq!(
        cause.to_string(),
        "SpdkAttachError::HostIdUnconfirmed failure=Timeout"
    );
    assert!(
        refused && driver,
        "the restart is refused and its driver comes back"
    );

    let (exit, cause, refused, driver) = unready(Some(SpdkAttachError::Geometry));
    assert!(matches!(exit, Exit::Held { .. }), "{exit:?}");
    let geometry = Cause::Open(OpenReason::Driver(SpdkAttachError::Geometry));
    assert_eq!(cause, Some(geometry));
    assert!(refused && driver);

    let (exit, cause, refused, driver) = unready(None);
    assert!(matches!(exit, Exit::Held { .. }), "{exit:?}");
    let sample = Cause::Restart(restart::Check::Ready(Failed(None)));
    assert_eq!(cause, Some(sample));
    assert!(refused && driver);
}

/// DEADLINE-NAMED: a restart whose self Preempt-and-Abort passes its deadline ends held with its check as the
/// cause and ` deadline=passed` behind it, and its fencer hands back the table that still owns the command. The
/// same check behind a submit that the fencer refused, for a connected pair of another key, reads with no such
/// field and gives its driver back. An install whose Host Identifier command timed out reads its attach error
/// ([`an_install_s_attach_error_is_the_cause_of_the_restart_that_refuses_behind_it`]). So the three refusals
/// of a start read three texts. A recovery that dropped the fencer's answer prints the first two alike, and a
/// fencer that answered for every failed step prints the field behind both.
#[test]
fn a_preempt_that_passed_its_deadline_reads_deadline_passed_behind_its_check() {
    // A restart over the warm volume whose connect returns its driver ready under `pair`. With a budget the
    // device answers that many reservation commands and none behind them.
    let preempt = |pair: crate::failover::evidence::Pair, budget: Option<usize>| {
        let log = fresh_tests::Log::default();
        let mut local = fresh_tests::holding(&log, crate::failover::assignment_tests::record());
        let (arena, clock, gate) = (arena_with(16, 9), Ticking::default(), HostGate::qualified());
        let store = warm_volume_with(false).0;
        let registry = own_holds();
        registry.borrow_mut().budget = budget;
        let (disk, control) = crate::host::fencer_tests::host(&registry, own(), 1);
        let connect = move || -> Connected<Reserving> { Ok((disk, pair)) };
        let fencer = Fencer::new(&gate, connect, limits(), &arena, &clock);
        let sources = (&mut local, &[][..], &mut Refusals::default());
        let Recovery::Ended(ended) = traced_recovery(Role::Restart, &store, fencer, sources).0
        else {
            panic!("the restart acquired a tenure or waits");
        };
        let ended = *ended;
        let outstanding = match ended.device {
            Release::Outstanding(table) => {
                crate::host::fencer_tests::stop(table, &control);
                true
            }
            Release::Driver(_) => false,
            Release::Unconnected | Release::Refused => panic!("the restart connected"),
        };
        let commands = crate::host::fencer_tests::commands(&registry);
        (ended.exit, ended.cause, outstanding, commands)
    };
    let check = Cause::Restart(restart::Check::Preempt(Failed(None)));

    let (exit, cause, outstanding, commands) = preempt(own(), Some(1));
    assert!(matches!(exit, Exit::Held { .. }), "{exit:?}");
    let cause = cause.expect("a refused sequence names its cause");
    assert_eq!(cause, Cause::Late(Box::new(check.clone())));
    assert_eq!(
        cause.to_string(),
        "restart::Check::Preempt failed=Failed(None) deadline=passed"
    );
    assert_eq!(commands, ["report", "preempt"]);
    assert!(outstanding, "the pending preempt keeps its table");

    let other_key = crate::failover::evidence::Pair {
        key: foreign().key,
        ..own()
    };
    let (exit, cause, outstanding, commands) = preempt(other_key, None);
    assert!(matches!(exit, Exit::Held { .. }), "{exit:?}");
    let cause = cause.expect("a refused sequence names its cause");
    assert_eq!(cause, check);
    assert_eq!(
        cause.to_string(),
        "restart::Check::Preempt failed=Failed(None)"
    );
    assert_eq!(commands, ["report"]);
    assert!(!outstanding, "a refused submit leaves the table idle");
}

/// An owner entry that carries the recovery part a status reads for a restart that `refusal` ended.
fn held_entry(refusal: RecoveryRefusal) -> VolumeEntry {
    let mut status = RecoveryStatus::NO_ATTEMPT;
    status.start(RecoveryKind::Restart, 0);
    status.refuse(refusal);
    VolumeEntry {
        recovery: status.recovery(0),
        ..controls::owner()
    }
}

/// A restart of the owner its record names, whose attach refuses for a recorded size or sector size other than
/// the volume's, holds, and its report alone names the cause: the entry of the refusal, sealed in a report,
/// accepted and decoded, reads the check `geometry-mismatch` with the next step `hold` and fires `hold-device`
/// once, and the restart's own check is its typed cause. Controls: a kernel binding and a held device lock read `driver`, and a connect that the
/// transport fails reads `ready`, the label of the ready wait that fails behind it; each holds and fires the row
/// once. A sequence that reads the size error as no driver condition reports it as `ready`, and a mapping that
/// gives every driver condition one label reports it as `driver`.
#[test]
fn a_restart_whose_attach_refuses_a_changed_size_holds_and_its_sealed_entry_names_the_mismatch() {
    let rows = [
        (
            SpdkAttachError::KernelBinding,
            "driver",
            "restart::Check::Driver driver=KernelBinding",
        ),
        (
            SpdkAttachError::DeviceLock(std::io::ErrorKind::WouldBlock),
            "driver",
            "restart::Check::Driver driver=LiveQueues",
        ),
        (
            SpdkAttachError::Connect,
            "ready",
            "SpdkAttachError::Connect",
        ),
        (
            SpdkAttachError::Geometry,
            "geometry-mismatch",
            "restart::Check::Driver driver=GeometryMismatch",
        ),
    ];
    for (refused, check, text) in rows {
        let store = warm_volume_with(false).0;
        let (exit, cause, refusal, said) =
            refused_over(Role::Restart, &store, refused.clone(), false);
        assert!(
            matches!(exit, Exit::Held { recovery } if recovery.attempts == 4),
            "{refused:?}: {exit:?}"
        );
        assert!(
            said,
            "{refused:?}: the release says that the connect ran and refused"
        );
        let entry = held_entry(refusal.expect("a refused restart names its class"));
        let view = view_of_entry("a refused restart", entry);
        let part = &view["entries"][0]["recovery"];
        assert_eq!(part["check"], check, "{refused:?}");
        assert_eq!(part["next"], "hold", "{refused:?}");
        assert_eq!(fired_on_entries("hold-device", &[entry]), 1, "{refused:?}");
        let cause = cause.expect("a refused restart names its cause");
        assert_eq!(cause.to_string(), text, "{refused:?}");
    }
}

/// CAUSE-KEPT on the fresh path, whose host-ID step refuses behind every failed connect with no cause of its own:
/// the attach error is the cause, for a driver condition as for any other and with the field it carries, of the
/// acquisition that ends `Exit::Retire` behind its bump.
#[test]
fn an_attach_error_is_the_cause_of_the_fresh_acquisition_whose_host_id_step_it_fails() {
    let locked = SpdkAttachError::DeviceLock(std::io::ErrorKind::WouldBlock);
    for refused in [
        SpdkAttachError::Connect,
        SpdkAttachError::KernelBinding,
        locked,
    ] {
        let (exit, cause, said) = refused_at_the_connect(Role::Fresh, refused.clone());
        assert!(
            matches!(exit, Exit::Retire(target) if target.attempts == 1),
            "{refused:?}: {exit:?}"
        );
        assert_eq!(
            cause,
            Some(Cause::Open(OpenReason::Driver(refused.clone()))),
            "{refused:?}"
        );
        assert!(said, "{refused:?}");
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
    // The foreign holder refuses the Acquire with a reservation conflict, the device's status 262.
    assert_eq!(
        cause.to_string(),
        "fresh::Check::Acquire failed=Failed(Some(Nvme(262)))"
    );
    assert!(matches!(cause, Cause::Fresh(fresh::Check::Acquire(_))));
    assert_eq!(first_word(&cause), "fresh::Check::Acquire");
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
        (&gate, &Source::INITIAL),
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
