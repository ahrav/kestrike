//! The driver's Host Identifier commands on a running controller, over the scripted native layer: a Set Features
//! of the 128-bit identifier with the I/O qpair allocated, and the Get Features that reads it.
//!
//! Each case builds a fresh scripted driver (`SpdkDisk::<Scripted>`), which holds no authority and no pair and
//! connected with no identifier, as a withheld attachment before its install, runs `SpdkDisk::host_id_command`
//! and reads the calls the scripted layer logged and the
//! identifiers it was sent. The scripted controller holds the all-zero identifier until a set completes with a
//! success status.

use std::ptr::NonNull;
use std::time::Duration;

use super::admin::AdminRequest;
use super::disk::{FREED, HostIdFailure, SCRIPTED_CTRLR, SpdkDisk, host_id_request};
use super::disk_tests::{Call, SCRIPT, Scripted, calls, limits};
use crate::native::{Environment, Unregistered, registration_tests};
use crate::storage::device::disk::{CommandToken, DmaRange};
use crate::storage::{DeviceRange, Disk, PoolKind, QuiesceStatus};

const SET: [u8; 16] = *b"a-test-host-id-1";
const TIMEOUT: Duration = Duration::from_secs(1);

#[unit_fixture]
/// A scripted driver at `name`'s address over a fresh script, with no pair.
fn driver(name: &str) -> SpdkDisk<'static, Scripted> {
    SCRIPT.take();
    SpdkDisk::<Scripted>::scripted(&format!("scripted:host-id:{name}"), limits(8)).without_pair()
}

#[unit_fixture]
/// Quiesces `disk` to `Stopped` and detaches it, and returns the cleanup branches its drop ran.
fn detached(mut disk: SpdkDisk<'_, Scripted>) -> usize {
    let freed = FREED.get();
    while disk.quiesce() != QuiesceStatus::Stopped {}
    assert!(disk.detach(&Unregistered::scripted()).is_ok());
    FREED.get() - freed
}

#[test]
fn a_set_with_the_qpair_allocated_completes_and_the_next_read_returns_the_identifier_set() {
    let mut disk = driver("set-and-read");
    let before = disk.host_id_command(None, TIMEOUT);
    let set = disk.host_id_command(Some(SET), TIMEOUT);
    let after = disk.host_id_command(None, TIMEOUT);
    assert_eq!((before, set, after), (Ok([0; 16]), Ok(SET), Ok(SET)));
    assert_eq!(
        calls(),
        [
            Call::GetFeature,
            Call::Admin,
            Call::Failed,
            Call::SetFeature,
            Call::Admin,
            Call::Failed,
            Call::GetFeature,
            Call::Admin,
            Call::Failed,
        ],
        "each command is one submit and one admin poll, with the failure flag read behind it"
    );
    assert_eq!(
        SCRIPT.with_borrow(|script| script.set_host_ids.clone()),
        [SET]
    );
    assert!(
        !disk.lost(),
        "a completed command leaves the driver running"
    );
    assert_eq!(
        detached(disk),
        1,
        "every request was freed at its completion"
    );
}

/// The Host Identifier command is a driver's that holds no pair: a driver that holds one refuses the set and the
/// read alike, ahead of the native layer. A second set would leave its pair naming an identity the controller no
/// longer holds, and either command's admin polls can serve a namespace notice with no read of the namespace
/// behind them. The installed driver's case of `withheld_tests` holds the same over a pair an install gave.
#[test]
fn a_driver_that_holds_a_pair_refuses_every_host_identifier_command_ahead_of_the_native_layer() {
    SCRIPT.take();
    let mut disk = SpdkDisk::<Scripted>::scripted("scripted:host-id:paired", limits(8));
    assert!(disk.pair().is_some(), "premise: the driver holds a pair");
    for command in [Some(SET), None] {
        assert_eq!(
            disk.host_id_command(command, TIMEOUT),
            Err(HostIdFailure::Submit(-libc::ENXIO)),
            "{command:?}"
        );
    }
    assert!(calls().is_empty(), "no refusal makes a native call");
    assert!(SCRIPT.with_borrow(|script| script.set_host_ids.is_empty()));
    assert!(!disk.lost());
    detached(disk);
}

/// A request is submitted once: the wait reads any status as its command's completion, so a request that
/// already holds one is refused by the helper's own check, in a build with debug assertions, ahead of the
/// native layer: the scripted layer logs no call for it.
#[test]
#[cfg(debug_assertions)]
fn a_host_identifier_request_that_already_holds_a_status_is_refused_ahead_of_the_native_layer() {
    SCRIPT.take();
    let mut request = AdminRequest::<16>::new();
    request.status = Some(0);
    let ctrlr = NonNull::new(std::ptr::without_provenance_mut(SCRIPTED_CTRLR)).unwrap();
    let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: the request is live through the call and no admin command of a driver is outstanding. The
        // case breaks the contract in one thing, the status the request already holds, which the helper's own
        // check refuses ahead of every native call.
        unsafe { host_id_request::<Scripted>(ctrlr, false, NonNull::from(&mut request), TIMEOUT) }
    }))
    .expect_err("the helper refuses a request that holds a status");
    let message = refused
        .downcast_ref::<&str>()
        .map(|text| (*text).to_owned())
        .or_else(|| refused.downcast_ref::<String>().cloned())
        .unwrap_or_default();
    assert!(
        message.contains("a Host Identifier request is submitted once"),
        "{message}"
    );
    assert!(calls().is_empty(), "the refusal makes no native call");
    assert_eq!(request.status, Some(0));
}

#[test]
fn a_set_the_controller_refuses_reports_its_status_and_leaves_the_identifier() {
    let mut disk = driver("refused-status");
    SCRIPT.with_borrow_mut(|script| script.set_feature_status = 4);
    assert_eq!(
        disk.host_id_command(Some(SET), TIMEOUT),
        Err(HostIdFailure::Status(4))
    );
    assert_eq!(disk.host_id_command(None, TIMEOUT), Ok([0; 16]));
    detached(disk);
}

#[test]
fn a_set_spdk_refuses_reports_the_submit_and_frees_its_request() {
    let mut disk = driver("refused-submit");
    SCRIPT.with_borrow_mut(|script| script.set_feature_rc = -12);
    assert_eq!(
        disk.host_id_command(Some(SET), TIMEOUT),
        Err(HostIdFailure::Submit(-12))
    );
    assert_eq!(calls(), [Call::SetFeature, Call::Failed], "no poll follows");
    assert_eq!(detached(disk), 1, "the refused request was freed");
}

/// A set that outlasts the admin timeout stays outstanding: the controller may still take it, and SPDK may still
/// run its callback. The driver keeps the request allocated until the detach and refuses every later Host
/// Identifier command ahead of the native layer.
#[test]
fn a_set_that_outlasts_the_admin_timeout_keeps_its_request_until_the_detach() {
    let mut disk = driver("timeout");
    SCRIPT.with_borrow_mut(|script| script.set_feature_held = true);
    assert_eq!(
        disk.host_id_command(Some(SET), Duration::ZERO),
        Err(HostIdFailure::Timeout)
    );
    let logged = calls().len();
    assert_eq!(
        disk.host_id_command(None, TIMEOUT),
        Err(HostIdFailure::Submit(-libc::ENXIO))
    );
    assert_eq!(calls().len(), logged, "the refusal makes no native call");
    assert_eq!(
        detached(disk),
        2,
        "the detach completes the command, and the drop frees the slots and the request"
    );
}

#[test]
fn a_failed_admin_poll_turns_the_driver_gone_with_the_request_kept() {
    let mut disk = driver("failed-poll");
    SCRIPT.with_borrow_mut(|script| script.admin_rc.push_back(-5));
    assert_eq!(
        disk.host_id_command(Some(SET), TIMEOUT),
        Err(HostIdFailure::Poll(-5))
    );
    assert!(disk.lost(), "a failed admin poll ends the incarnation");
    assert_eq!(detached(disk), 2);
}

#[test]
fn a_driver_that_holds_an_accepted_command_refuses_a_host_identifier_command() {
    let mut disk = driver("busy");
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let _registration = registration_tests::ready(&env, &arena);
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    let memory: DmaRange = buffer.range(4096).unwrap();
    disk.mark_verified(memory);
    // SAFETY: the scripted native layer never touches `memory`, and the buffer outlives the driver's stop.
    unsafe {
        disk.submit_read(
            CommandToken::from_raw(1),
            DeviceRange::new(0, 4096).unwrap(),
            memory,
        )
    }
    .unwrap();
    let logged = calls().len();
    assert_eq!(
        disk.host_id_command(Some(SET), TIMEOUT),
        Err(HostIdFailure::Submit(-libc::ENXIO))
    );
    assert_eq!(calls().len(), logged, "the refusal makes no native call");
    assert!(SCRIPT.with_borrow(|script| script.set_host_ids.is_empty()));
    detached(disk);
}

#[test]
fn a_driver_that_left_the_running_state_refuses_a_host_identifier_command_ahead_of_the_native_layer()
 {
    let mut disk = driver("gone");
    SCRIPT.with_borrow_mut(|script| script.failed.push_back(true));
    assert_eq!(disk.host_id_command(None, TIMEOUT), Ok([0; 16]));
    assert!(
        disk.lost(),
        "premise: the failure flag read behind the command turned the driver gone"
    );
    let logged = calls().len();
    assert_eq!(
        disk.host_id_command(Some(SET), TIMEOUT),
        Err(HostIdFailure::Submit(-libc::ENXIO))
    );
    assert_eq!(calls().len(), logged, "the refusal makes no native call");
    assert!(SCRIPT.with_borrow(|script| script.set_host_ids.is_empty()));
    detached(disk);
}

#[test]
fn a_driver_with_a_statistics_command_outstanding_refuses_a_host_identifier_command_ahead_of_the_native_layer()
 {
    let mut disk = driver("statistics");
    let handle = disk.statistics();
    handle.request();
    disk.service();
    assert_eq!(
        handle.latest(),
        None,
        "premise: the log-page command is outstanding"
    );
    assert!(!disk.lost(), "premise: the driver is running");
    let logged = calls().len();
    assert_eq!(
        disk.host_id_command(Some(SET), TIMEOUT),
        Err(HostIdFailure::Submit(-libc::ENXIO))
    );
    assert_eq!(calls().len(), logged, "the refusal makes no native call");
    assert!(SCRIPT.with_borrow(|script| script.set_host_ids.is_empty()));
    detached(disk);
}

/// A Host Identifier command latches the controller's loss as the statistics path does. Behind a command that
/// completed with an abort status or a queue-deletion status, and behind a submit SPDK refused as gone, the
/// driver is gone with the event of that end, and a further command is refused ahead of the native layer: the
/// call log holds the first command's calls and no more. A driver left running there would send its next
/// command to a controller that ended the last one.
#[test]
fn a_host_identifier_command_that_ends_with_the_controller_s_loss_turns_the_driver_gone() {
    use crate::storage::ControllerEvent;
    let generic = |code: u16| code << 1;
    type Fault = fn(&mut super::disk_tests::Script);
    let rows: [(&str, Fault, HostIdFailure, ControllerEvent); 3] = [
        (
            "abort",
            |script| script.feature_status = 0x07 << 1,
            HostIdFailure::Status(generic(0x07)),
            ControllerEvent::Abort,
        ),
        (
            "queue-deletion",
            |script| script.feature_status = 0x08 << 1,
            HostIdFailure::Status(generic(0x08)),
            ControllerEvent::QueueDelete,
        ),
        (
            "gone-submit",
            |script| script.feature_rc = -libc::ENXIO,
            HostIdFailure::Submit(-libc::ENXIO),
            ControllerEvent::Reset,
        ),
    ];
    for (name, fault, ended, event) in rows {
        let mut disk = driver(name);
        SCRIPT.with_borrow_mut(fault);
        assert_eq!(disk.host_id_command(None, TIMEOUT), Err(ended), "{name}");
        assert!(disk.lost(), "{name}: the driver is gone");
        assert_eq!(disk.controller_event(), Some(event), "{name}");
        let sent = calls();
        assert_eq!(
            disk.host_id_command(Some(SET), TIMEOUT),
            Err(HostIdFailure::Submit(-libc::ENXIO)),
            "{name}: a further command"
        );
        assert_eq!(calls(), sent, "{name}: no native call follows");
        assert!(
            SCRIPT.with_borrow(|script| script.set_host_ids.is_empty()),
            "{name}"
        );
        detached(disk);
    }
}
