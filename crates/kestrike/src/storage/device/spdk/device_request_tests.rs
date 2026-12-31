use std::time::{Duration, Instant};

use super::super::super::ledger::EngineBudget;
use super::super::disk::{Completion, CompletionSink, Disk, QuiesceStatus};
use super::super::{
    CommandTable, DeviceRange, Operation, PoolKind, QuiesceProgress, Quiesced, Refusal, Terminal,
};
use super::attach_tests::{CONFIG, Live, own, recorded_attach, stop};
use super::connect_tests::isolated;
use super::disk::{
    CanaryError, PICKS_PER_REMOVAL_READ, SCRIPTED_DEVICE, SpdkAttachError, SpdkDisk, attached,
};
use super::disk_tests::{
    Call, Kind, SCRIPT, Script, Scripted, calls, count, device_handle, limits, ready_masks,
    refuse_submit_as_gone, submit_kind,
};
use super::stop_tests::unproven_registers;
use crate::native::{ArenaRegistration, Environment, registration_tests};
use crate::storage::device::disk::RefusalReason;
use crate::storage::device::status::DeviceStatus;
use crate::storage::owner_fixture::{TestPlatform, heap_storage_on};
use crate::storage::volume_fixture::{TICK, close_and_release, facts_for, open_polled, pools_with};
use crate::storage::writable_tests::{bytes, reserve};
use crate::storage::{
    ControllerEvent, FillPublishError, ReadRefusal, Readiness, ReservationLimits, ServingAuthority,
    Volume, WorkBudget, WritableFill,
};

const LEN: u32 = 4096;
const PICKS: usize = PICKS_PER_REMOVAL_READ as usize;

fn pick_with_room(disk: &mut SpdkDisk<'_, Scripted>, picks: usize) -> usize {
    let mut out: Vec<Completion> = Vec::with_capacity(picks.max(1));
    for _ in 0..picks {
        disk.pick_completions(&mut CompletionSink::new(&mut out, 1));
    }
    out.len()
}

fn request() {
    SCRIPT.with_borrow_mut(|script| script.requested = true);
}

fn handles_of(named: Call) -> Vec<usize> {
    let calls = calls();
    SCRIPT.with_borrow(|script| {
        (calls.iter().zip(&script.handles))
            .filter(|(call, _)| **call == named)
            .map(|(_, handle)| *handle)
            .collect()
    })
}

/// When the driver reads the set removal flag, it records `DeviceRequest` as the cause of device loss.
#[test]
fn a_device_request_ends_the_driver_by_the_lost_device_end_and_its_stop_releases_the_controller() {
    const ADDRESS: &str = "scripted:device-request";
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    SCRIPT.take();
    let mut disk = SpdkDisk::<Scripted>::scripted_leased(ADDRESS, limits(4), &mut registration);
    let word = disk.loss_word().expect("the driver exposes its loss word");
    let probe = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    disk.mark_verified(probe.range(LEN).unwrap());
    drop(probe);
    let mut table = CommandTable::new(disk, &arena, 4, &mut EngineBudget::new(usize::MAX))
        .map_err(|(error, _)| error)
        .unwrap();
    let range = |block: u64| DeviceRange::new(block * u64::from(LEN), LEN).unwrap();
    let read = table
        .submit_read(arena.acquire(PoolKind::ReadResponse).unwrap(), range(0))
        .expect("premise: the driver accepted the read");
    let write = table
        .submit_write(arena.acquire(PoolKind::ReceiveWrite).unwrap(), range(1))
        .expect("premise: the driver accepted the write");
    let tokens = [read, write];
    let evidence = tokens.map(|token| table.evidence(token));
    assert!(
        evidence.iter().all(Option::is_some),
        "premise: the table holds both commands"
    );
    let held = || {
        (
            arena.report(PoolKind::ReadResponse).storage,
            arena.report(PoolKind::ReceiveWrite).storage,
        )
    };
    assert_eq!(held(), (1, 1), "premise: storage holds one buffer of each");

    request();
    SCRIPT.with_borrow_mut(|script| script.poll.extend([(0, false); PICKS]));
    let mut out = Vec::with_capacity(4);
    for poll in 1..PICKS {
        let polls = count(Call::Poll);
        assert_eq!(table.poll(&mut out).delivered, 0, "poll {poll}");
        assert_eq!(
            (count(Call::Poll) - polls, count(Call::Requested)),
            (1, 0),
            "poll {poll}: the pick polls the device and reads no flag"
        );
        assert!(
            !table.lost() && !word.is_lost() && table.driver().controller_event().is_none(),
            "poll {poll}: the driver runs on"
        );
    }

    let before = calls().len();
    assert_eq!(table.poll(&mut out).delivered, 0);
    assert_eq!(
        (calls()[before..].to_vec(), handles_of(Call::Requested)),
        (vec![Call::Requested], vec![SCRIPTED_DEVICE]),
        "the pick that reads the set flag makes that one native call, on the device the driver holds"
    );
    assert!(table.recorded_loss(), "the poll records the loss");
    assert!(word.is_lost(), "the loss word reads the loss");
    assert_eq!(
        table.driver().controller_event(),
        Some(ControllerEvent::DeviceRequest),
        "the driver's event names the request"
    );
    assert_eq!(
        (tokens.map(|token| table.evidence(token)), held()),
        (evidence, (1, 1)),
        "both commands keep their evidence and their buffers until the stop"
    );
    let before = calls().len();
    let refused = table
        .submit_read(arena.acquire(PoolKind::ReadResponse).unwrap(), range(2))
        .expect_err("a lost table accepts no command");
    assert_eq!(
        (refused.refusal, calls().len() - before),
        (Refusal::DeviceLost, 0),
        "the refusal reaches no native call"
    );
    drop(refused);

    let before = calls().len();
    assert_eq!(
        table.quiesce(&mut out),
        QuiesceProgress::Draining { outstanding: 2 },
        "the first stop call starts the disable"
    );
    assert!(out.is_empty(), "an unproven stop ends no command: {out:?}");
    assert_eq!(
        table.quiesce(&mut out),
        QuiesceProgress::Quiesced(Quiesced::DeviceStopped),
        "the register read proves the disable"
    );
    let mut ended: Vec<_> = out
        .drain(..)
        .map(|terminal| match terminal {
            Terminal::Quiesced { token, op, .. } => (token, op),
            other => panic!("the proven stop ends a command as {other:?}"),
        })
        .collect();
    ended.sort_unstable_by_key(|(token, _)| token.raw());
    let mut expected = vec![(read, Operation::Read), (write, Operation::Write)];
    expected.sort_unstable_by_key(|(token, _)| token.raw());
    assert_eq!(ended, expected, "each command ends once as Quiesced");
    assert_eq!(held(), (0, 0), "the stop returns every buffer");
    let Ok(mut disk) = table.release_idle() else {
        panic!("the quiesced table holds no command");
    };
    registration
        .device_stopped(
            disk.stop_proof()
                .expect("the stopped driver gives its proof"),
        )
        .unwrap();
    assert!(
        attached().contains(ADDRESS),
        "premise: the address is attached until the detach"
    );
    assert!(
        disk.detach(&registration_tests::undone(registration))
            .is_ok()
    );
    assert_eq!(
        calls()[before..].to_vec(),
        [
            Call::Disconnect,
            Call::Admin,
            Call::Registers,
            Call::Free,
            Call::Detach
        ],
        "the stop disables the controller, proves it and frees the qpair, and the detach follows the undone registration"
    );
    assert!(
        !attached().contains(ADDRESS),
        "the detach frees the address"
    );
}

/// The driver first reads the removal flag on pick `PICKS_PER_REMOVAL_READ`, counting only picks with room in the sink.
#[test]
fn a_running_driver_reads_the_removal_flag_once_in_every_count_of_picks_with_room() {
    SCRIPT.take();
    let mut disk = SpdkDisk::<Scripted>::scripted("scripted:request-cadence", limits(4));
    assert_eq!(pick_with_room(&mut disk, PICKS - 1), 0);
    assert_eq!(
        calls(),
        Vec::<Call>::new(),
        "the picks before the read make no native call"
    );
    assert_eq!(pick_with_room(&mut disk, 1), 0);
    assert_eq!(calls(), [Call::Requested], "the read falls on pick {PICKS}");
    assert_eq!(pick_with_room(&mut disk, PICKS - 1), 0);
    assert_eq!(count(Call::Requested), 1, "the next count runs whole");
    assert_eq!(pick_with_room(&mut disk, 1), 0);
    assert_eq!(
        (calls(), handles_of(Call::Requested)),
        (vec![Call::Requested; 2], vec![SCRIPTED_DEVICE; 2]),
        "each read names the device handle the driver holds"
    );

    assert_eq!(pick_with_room(&mut disk, 1), 0);
    let mut full: Vec<Completion> = Vec::with_capacity(1);
    for _ in 0..2 * PICKS + 1 {
        disk.pick_completions(&mut CompletionSink::new(&mut full, 0));
    }
    assert_eq!(
        count(Call::Requested),
        2,
        "a pick whose sink is full reads no flag"
    );
    assert_eq!(pick_with_room(&mut disk, PICKS - 2), 0);
    assert_eq!(
        count(Call::Requested),
        2,
        "the picks whose sink was full left the count where the pick with room ahead of them put it"
    );
    disk.pick_completions(&mut CompletionSink::new(&mut full, 0));
    assert_eq!(
        count(Call::Requested),
        2,
        "a pick whose sink is full reads no flag where the read is due"
    );
    assert_eq!(pick_with_room(&mut disk, 1), 0);
    assert_eq!(count(Call::Requested), 3, "the next pick with room reads");
    assert!(
        !disk.lost() && disk.controller_event().is_none(),
        "a clear flag leaves the driver running with no event"
    );
}

#[test]
fn a_driver_that_left_running_reads_no_flag() {
    SCRIPT.take();
    let mut gone = SpdkDisk::<Scripted>::scripted("scripted:request-gone", limits(4));
    refuse_submit_as_gone(&mut gone);
    assert_eq!(
        (gone.lost(), gone.controller_event()),
        (true, Some(ControllerEvent::Reset)),
        "premise: the refused submit turned the driver gone"
    );
    request();
    assert_eq!(pick_with_room(&mut gone, 2 * PICKS), 0);
    assert_eq!(
        (count(Call::Requested), gone.controller_event()),
        (0, Some(ControllerEvent::Reset)),
        "a gone driver reads no flag and keeps its first event"
    );

    SCRIPT.take();
    let mut latched = SpdkDisk::<Scripted>::scripted("scripted:request-latched", limits(4));
    request();
    assert_eq!(pick_with_room(&mut latched, PICKS), 0);
    assert_eq!(
        (count(Call::Requested), latched.controller_event()),
        (1, Some(ControllerEvent::DeviceRequest)),
        "premise: the read of the set flag ended the driver"
    );
    let mut page = [0u8; 4096];
    assert_eq!(
        (
            latched.lost(),
            submit_kind(&mut latched, Kind::Read, 0, &mut page)
        ),
        (true, Err((RefusalReason::DeviceGone, None))),
        "premise: the request turned the driver gone with no code"
    );
    assert_eq!(pick_with_room(&mut latched, 2 * PICKS), 0);
    assert_eq!(
        (count(Call::Requested), latched.controller_event()),
        (1, Some(ControllerEvent::DeviceRequest)),
        "a driver gone with no code reads no flag and keeps its first event"
    );

    SCRIPT.take();
    let mut stopping = SpdkDisk::<Scripted>::scripted("scripted:request-stopping", limits(4));
    request();
    SCRIPT.with_borrow_mut(|script| script.registers.extend(unproven_registers()));
    assert_eq!(stopping.quiesce(), QuiesceStatus::Pending);
    assert_eq!(pick_with_room(&mut stopping, 2 * PICKS), 0);
    assert_eq!(
        (count(Call::Requested), stopping.controller_event()),
        (0, None),
        "a driver whose disable is pending reads no flag"
    );
    for _ in unproven_registers() {
        assert_eq!(stopping.quiesce(), QuiesceStatus::Pending);
    }
    assert_eq!(stopping.quiesce(), QuiesceStatus::Stopped);
    assert_eq!(pick_with_room(&mut stopping, 2 * PICKS), 0);
    assert_eq!(
        (count(Call::Requested), stopping.controller_event()),
        (0, None),
        "a stopped driver reads no flag"
    );
}

#[test]
fn the_scripted_driver_s_word_reads_the_loss_a_device_request_latches_behind_its_stop() {
    let mut made = 0;
    super::super::loss_pairing::reports::<SpdkDisk<'_, Scripted>>(|| {
        SCRIPT.take();
        made += 1;
        let address = format!("scripted:request-pairing-{made}");
        let disk = SpdkDisk::<Scripted>::scripted(&address, limits(4));
        super::super::loss_pairing::Subject::new(
            disk,
            |disk| {
                request();
                assert_eq!(pick_with_room(disk, PICKS), 0);
                assert_eq!(
                    disk.controller_event(),
                    Some(ControllerEvent::DeviceRequest),
                    "the request turned the driver gone"
                );
            },
            |disk| disk.quiesce(),
        )
    });
}

#[test]
fn an_attached_driver_reads_the_flag_of_the_device_its_attach_read() {
    let mut devices = Vec::new();
    for bdf in ["0000:5e:15.0", "0000:5e:15.1"] {
        let setup = recorded_attach(0, Live::Recorded, bdf);
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut registration = registration_tests::ready(&env, &arena);
        let mut disk = SpdkDisk::<Scripted>::attach_without_authority(
            setup.host(),
            &setup.lock,
            &mut registration,
            CONFIG,
            own(),
            crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap(),
        )
        .expect("premise: the scripted controller attaches");
        let connected = SCRIPT
            .with_borrow(|script| script.connected_ctrlr)
            .expect("premise: the scripted connect returned a controller");
        assert_eq!(
            handles_of(Call::Pci),
            [connected],
            "{bdf}: the attach reads the PCI device of the controller it connected, once"
        );
        let device = device_handle(connected);
        assert!(
            device != SCRIPTED_DEVICE && !devices.contains(&device),
            "premise: {bdf}: the device handle differs from the scripted constructors' and from each earlier connection's"
        );
        let attached_calls = calls().len();
        assert_eq!(pick_with_room(&mut disk, PICKS - 1), 0);
        assert_eq!(
            calls().len(),
            attached_calls,
            "{bdf}: the picks before the first read make no native call"
        );
        assert_eq!(pick_with_room(&mut disk, 1), 0);
        assert_eq!(
            (
                calls()[attached_calls..].to_vec(),
                handles_of(Call::Requested)
            ),
            (vec![Call::Requested], vec![device]),
            "{bdf}: pick {PICKS} reads the flag of the device the attach read"
        );
        stop(disk, registration);
        assert!(
            !attached().contains(bdf),
            "{bdf}: the detach frees the address"
        );
        devices.push(device);
    }
}

#[test]
fn a_canary_ends_as_lost_at_the_pick_that_reads_the_set_flag_and_holds_its_buffer() {
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    SCRIPT.take();
    let mut disk = SpdkDisk::<Scripted>::scripted_leased(
        "scripted:canary-request",
        limits(2),
        &mut registration,
    );
    request();
    SCRIPT.with_borrow_mut(|script| script.poll.extend([(0, false); PICKS]));
    let before = arena.report(PoolKind::ReceiveWrite).application;
    let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let (start, deadline) = (Instant::now(), Duration::from_secs(60));
    assert_eq!(
        disk.canary(&registration, buffer, deadline).unwrap_err(),
        CanaryError::Lost,
        "the canary names the loss"
    );
    assert!(
        start.elapsed() < deadline,
        "the canary returned ahead of its deadline"
    );
    assert_eq!(
        (count(Call::Poll), count(Call::Requested)),
        (PICKS - 1, 1),
        "the canary polled for its terminal up to the pick that read the flag"
    );
    assert_eq!(
        disk.controller_event(),
        Some(ControllerEvent::DeviceRequest),
        "the driver keeps the request as its event"
    );
    assert_eq!(
        arena.report(PoolKind::ReceiveWrite).application,
        before + 1,
        "the controller may still write the canary's buffer, so it stays held"
    );
}

pub(super) fn attach_under_one_controller<'l>(
    setup: &'l crate::bind::authority_tests::Setup,
    registration: &mut ArenaRegistration<'_>,
) -> Result<SpdkDisk<'l, Scripted>, SpdkAttachError> {
    SCRIPT.with_borrow_mut(|script| script.one_controller = true);
    SpdkDisk::<Scripted>::attach_without_authority(
        setup.host(),
        &setup.lock,
        registration,
        CONFIG,
        own(),
        crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap(),
    )
}

#[test]
fn a_one_controller_layer_refuses_a_second_address_before_any_native_call_while_the_first_is_attached()
 {
    isolated(
        "storage::device::spdk::device_request_tests::a_one_controller_layer_refuses_a_second_address_before_any_native_call_while_the_first_is_attached",
        refused_until_the_detach,
    );
}

fn refused_until_the_detach() {
    assert!(
        <super::native::Spdk as super::native::Native>::one_controller(),
        "the SPDK layer takes one controller address a process at a time"
    );
    let (first, second) = ("0000:5e:16.0", "0000:5e:16.1");
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let setup = recorded_attach(0, Live::Recorded, first);
    let mut held = attach_under_one_controller(&setup, &mut registration)
        .expect("premise: the first address attaches");
    let (other_env, other_arena) = (Environment::detached(), registration_tests::new_arena());
    let mut other_registration = registration_tests::ready(&other_env, &other_arena);
    let other = recorded_attach(0, Live::Recorded, second);
    request();
    let mut refused = |stage: &str| {
        let before = calls().len();
        let refused = attach_under_one_controller(&other, &mut other_registration).err();
        assert_eq!(
            (refused, calls().len() - before),
            (Some(SpdkAttachError::OtherController), 0),
            "{stage}: the attach names the other controller and reaches no native call"
        );
        let first_marked = attached().contains(first);
        let second_marked = attached().contains(second);
        assert_eq!(
            (first_marked, second_marked),
            (true, false),
            "{stage}: the refusal marks no address and keeps the first"
        );
    };
    refused("the first controller runs with its removal flag set");
    assert!(
        !held.lost() && held.controller_event().is_none(),
        "premise: the first driver has read no flag and runs"
    );
    let before = calls().len();
    assert_eq!(held.quiesce(), QuiesceStatus::Pending);
    assert_eq!(
        calls()[before..].to_vec(),
        [Call::Disconnect],
        "the first controller's disconnect starts its disable"
    );
    refused("the first controller's disable is pending");
    assert_eq!(held.quiesce(), QuiesceStatus::Stopped);
    refused("the first controller is stopped and attached");
    registration
        .device_stopped(
            held.stop_proof()
                .expect("the stopped driver gives its proof"),
        )
        .unwrap();
    let undone = registration_tests::undone(registration);
    SCRIPT.with_borrow_mut(|script| script.detach.push_back(-libc::EBUSY));
    let Err(held) = held.detach(&undone) else {
        panic!("premise: the scripted detach is refused");
    };
    refused("the first controller's detach was refused");
    assert!(
        held.detach(&undone).is_ok(),
        "the first controller detaches"
    );
    let first_marked = attached().contains(first);
    assert!(!first_marked, "the detach frees the first address");
}

#[test]
fn a_one_controller_layer_connects_another_address_behind_each_release_of_the_first() {
    isolated(
        "storage::device::spdk::device_request_tests::a_one_controller_layer_connects_another_address_behind_each_release_of_the_first",
        connected_behind_each_release,
    );
}

fn connected_behind_each_release() {
    let connected =
        || SCRIPT.with_borrow(|script| script.connected.clone().map(|(_, address)| address));
    let marked = |bdf: &str| attached().contains(bdf);

    let unanswered = "0000:5e:17.0";
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let setup = recorded_attach(0, Live::Recorded, unanswered);
    SCRIPT.with_borrow_mut(|script| script.controller = None);
    assert_eq!(
        attach_under_one_controller(&setup, &mut registration).err(),
        Some(SpdkAttachError::Connect),
        "premise: the scripted connect answers no controller"
    );
    assert!(!marked(unanswered), "the refused connect frees its address");

    let mismatched = "0000:5e:17.1";
    let setup = recorded_attach(0, Live::Serial("vol0000000000000000f"), mismatched);
    let refused = attach_under_one_controller(&setup, &mut registration).err();
    assert!(
        matches!(refused, Some(SpdkAttachError::Identity(_))),
        "premise: the attach refuses the live serial behind its connect: {refused:?}"
    );
    assert_eq!(
        (
            connected().as_deref(),
            count(Call::Detach),
            marked(mismatched)
        ),
        (Some(mismatched), 1, false),
        "the connect behind the null answer reached the native layer, and its rollback detach frees the address"
    );

    let first = "0000:5e:17.2";
    let setup = recorded_attach(0, Live::Recorded, first);
    let disk = attach_under_one_controller(&setup, &mut registration)
        .expect("the connect behind the rollback's detach attaches");
    assert_eq!(connected().as_deref(), Some(first));
    stop(disk, registration);
    assert!(!marked(first), "the detach frees the first address");

    let second = "0000:5e:17.3";
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let setup = recorded_attach(0, Live::Recorded, second);
    let disk = attach_under_one_controller(&setup, &mut registration)
        .expect("the connect behind the first controller's detach attaches");
    assert_eq!(
        (connected().as_deref(), count(Call::Connect), marked(second)),
        (Some(second), 1, true),
        "the second address reached the native connect and is marked attached"
    );
    stop(disk, registration);
    assert!(!marked(second), "the detach frees the second address");
}

/// A kept reservation lasts as long as the process, so each caller runs in a child process.
fn a_kept_controller_refuses_another_address(
    (first, second): (&str, &str),
    (refusal, disconnects, detaches): (SpdkAttachError, usize, usize),
    plant: impl FnOnce(&mut Script),
) {
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let setup = recorded_attach(0, Live::Recorded, first);
    SCRIPT.with_borrow_mut(|script| {
        script.namespace_data = None;
        script.one_controller = true;
        plant(script);
    });
    let refused = SpdkDisk::<Scripted>::attach_without_authority(
        setup.host(),
        &setup.lock,
        &mut registration,
        super::disk::SpdkConfig {
            timeout_admin_us: 1,
            slice: None,
            ..CONFIG
        },
        own(),
        crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap(),
    )
    .err();
    assert_eq!(
        (
            refused,
            count(Call::Disconnect),
            count(Call::Detach),
            attached().contains(first)
        ),
        (Some(refusal), disconnects, detaches, true),
        "premise: the refused attach keeps the first controller attached"
    );

    let (other_env, other_arena) = (Environment::detached(), registration_tests::new_arena());
    let mut other_registration = registration_tests::ready(&other_env, &other_arena);
    let other = recorded_attach(0, Live::Recorded, second);
    let refused = attach_under_one_controller(&other, &mut other_registration).err();
    assert_eq!(
        (refused, calls()),
        (Some(SpdkAttachError::OtherController), vec![]),
        "the kept controller keeps its reservation"
    );
}

#[test]
fn a_rollback_that_proves_no_disable_keeps_the_one_controller_reservation() {
    isolated(
        "storage::device::spdk::device_request_tests::a_rollback_that_proves_no_disable_keeps_the_one_controller_reservation",
        || {
            a_kept_controller_refuses_another_address(
                ("0000:5e:18.0", "0000:5e:18.1"),
                (SpdkAttachError::Capture, 1, 0),
                |script| {
                    let enabled = std::iter::repeat_n(ready_masks(), 4096);
                    script.registers.extend(enabled);
                },
            );
        },
    );
}

#[test]
fn a_rollback_whose_detach_is_refused_keeps_the_one_controller_reservation() {
    isolated(
        "storage::device::spdk::device_request_tests::a_rollback_whose_detach_is_refused_keeps_the_one_controller_reservation",
        || {
            a_kept_controller_refuses_another_address(
                ("0000:5e:19.0", "0000:5e:19.1"),
                (SpdkAttachError::Capture, 1, 1),
                |script| {
                    script.detach.push_back(-libc::ENOMEM);
                },
            );
        },
    );
}

#[test]
fn a_null_connect_whose_controller_the_library_kept_keeps_the_one_controller_reservation() {
    isolated(
        "storage::device::spdk::device_request_tests::a_null_connect_whose_controller_the_library_kept_keeps_the_one_controller_reservation",
        || {
            a_kept_controller_refuses_another_address(
                ("0000:5e:1a.0", "0000:5e:1a.1"),
                (SpdkAttachError::Connect, 0, 0),
                |script| {
                    script.controller = None;
                    script.keeps = true;
                },
            );
        },
    );
}

/// What one canary left: its error, the driver's event, the completion polls it made and the buffers of its pool
/// the application holds beyond those it held ahead of the canary's acquire.
#[derive(Debug, PartialEq, Eq)]
struct CanaryEnd {
    error: Option<CanaryError>,
    event: Option<ControllerEvent>,
    polls: usize,
    held: u32,
}

/// Runs one canary over a fresh leased scripted driver at `address` under `script`, then `after` on the driver.
fn canary_under(
    address: &str,
    deadline: Duration,
    script: impl FnOnce(&mut Script),
    after: impl FnOnce(&mut SpdkDisk<'_, Scripted>),
) -> CanaryEnd {
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    SCRIPT.take();
    let mut disk = SpdkDisk::<Scripted>::scripted_leased(address, limits(2), &mut registration);
    SCRIPT.with_borrow_mut(script);
    let before = arena.report(PoolKind::ReceiveWrite).application;
    let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let error = disk.canary(&registration, buffer, deadline).err();
    let end = CanaryEnd {
        error,
        event: disk.controller_event(),
        polls: count(Call::Poll),
        held: arena.report(PoolKind::ReceiveWrite).application - before,
    };
    after(&mut disk);
    end
}

/// A loss the canary's own accepted submit recorded ends the canary as `Lost` at any deadline.
#[test]
fn a_canary_names_a_loss_its_accepted_submit_recorded_before_it_reads_its_deadline() {
    let end = canary_under(
        "scripted:canary-submit-loss",
        Duration::ZERO,
        |script| script.failed.push_back(true),
        |disk| {
            let witness = disk.witness();
            assert_eq!(
                (count(Call::Submit), witness.accepted, witness.staged),
                (1, 1, 0),
                "premise: the native layer accepted the read, which has no terminal"
            );
        },
    );
    assert_eq!(
        end,
        CanaryEnd {
            error: Some(CanaryError::Lost),
            event: Some(ControllerEvent::Reset),
            polls: 0,
            held: 1,
        },
        "the canary names the loss, keeps the submit's event, polls nothing and holds its buffer"
    );
}

/// A terminal that the pick which turns the driver gone delivers ends the canary with that terminal's status.
#[test]
fn a_canary_whose_read_ends_with_an_abort_status_returns_the_status_and_its_buffer() {
    let aborted = 0x07u16 << 1;
    let end = canary_under(
        "scripted:canary-abort",
        Duration::from_secs(60),
        |script| script.status.push_back(aborted),
        |disk| assert!(disk.lost(), "the abort status turned the driver gone"),
    );
    assert_eq!(
        end,
        CanaryEnd {
            error: Some(CanaryError::Status(DeviceStatus::Nvme(aborted))),
            event: Some(ControllerEvent::Abort),
            polls: 1,
            held: 0,
        },
        "the healthy poll certified the terminal, so the canary returns its raw status and gives the buffer back"
    );
}

/// A poll that fails leaves the canary's read without a certified terminal, so the canary ends as `Lost` at that
/// poll and holds its buffer: for a negative poll result, and for a failure flag read behind a poll that ran the
/// read's callback.
#[test]
fn a_canary_ends_as_lost_at_a_failed_poll_and_holds_its_buffer() {
    let lost = |code: Option<i32>| {
        move |disk: &mut SpdkDisk<'_, Scripted>| {
            let mut page = [0u8; 4096];
            assert_eq!(
                submit_kind(disk, Kind::Read, 1, &mut page),
                Err((RefusalReason::DeviceGone, code)),
                "a later submit is refused with the code the poll left"
            );
        }
    };
    let expected = CanaryEnd {
        error: Some(CanaryError::Lost),
        event: Some(ControllerEvent::Reset),
        polls: 1,
        held: 1,
    };
    let refused = canary_under(
        "scripted:canary-poll-enxio",
        Duration::from_secs(60),
        |script| script.poll.push_back((-libc::ENXIO, false)),
        lost(Some(libc::ENXIO)),
    );
    assert_eq!(
        refused, expected,
        "a negative poll result ends the canary at that poll"
    );
    let flagged = canary_under(
        "scripted:canary-poll-flag",
        Duration::from_secs(60),
        |script| script.failed.extend([false, true]),
        |disk| {
            let witness = disk.witness();
            assert_eq!(
                (witness.accepted, witness.staged, witness.certified),
                (1, 1, 0),
                "premise: the failed poll staged the read's terminal and certified none"
            );
            lost(None)(disk);
        },
    );
    assert_eq!(
        flagged, expected,
        "a terminal staged in a poll whose failure flag read set leaves the buffer held"
    );
}

/// An unwind out of a pick leaves the canary's accepted read outstanding, so the buffer stays out of its pool.
#[test]
fn a_canary_whose_pick_unwinds_keeps_the_buffer_of_its_accepted_read_out_of_the_pool() {
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    SCRIPT.take();
    let mut disk = SpdkDisk::<Scripted>::scripted_leased(
        "scripted:canary-unwind",
        limits(2),
        &mut registration,
    );
    SCRIPT.with_borrow_mut(|script| script.poll_unwinds = true);
    let before = arena.report(PoolKind::ReceiveWrite).application;
    let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        disk.canary(&registration, buffer, Duration::from_secs(60))
            .err()
    }));
    assert!(
        unwound.is_err(),
        "premise: the scripted poll unwound out of the canary: {unwound:?}"
    );
    let witness = disk.witness();
    assert_eq!(
        (
            count(Call::Submit),
            count(Call::Poll),
            witness.accepted,
            witness.staged
        ),
        (1, 1, 1, 0),
        "premise: the native layer accepted the read, and the poll that unwound delivered no terminal"
    );
    assert_eq!(
        arena.report(PoolKind::ReceiveWrite).application,
        before + 1,
        "the controller may still write the buffer, so the unwind keeps it out of its pool"
    );
}

const METADATA: usize = 40;

fn written<'s, 'a>(
    volume: &mut Volume<'s, 'a, TestPlatform, SpdkDisk<'a, Scripted>>,
    key: [u8; 32],
    payload: &[u8],
) -> WritableFill<'s, 'a, TestPlatform> {
    let body = payload.len() - METADATA;
    let mut fill = reserve(volume.storage(), &key, METADATA, body).expect("a fill");
    let (mut taken, mut out) = (0, Vec::with_capacity(8));
    for _ in 0..64 {
        let progress = fill.progress(volume);
        assert!(!progress.failed, "every write succeeds");
        if progress.is_ready() {
            return fill;
        }
        let mut budget = WorkBudget::with_io(0, usize::MAX, usize::MAX);
        if let Ok(count) = fill.receive(volume, &payload[taken..], &mut budget) {
            taken += count;
        }
        volume.poll_storage(0, &mut out);
    }
    panic!(
        "the fill's writes stay unfinished: {taken} of {} bytes taken, {:?}",
        payload.len(),
        fill.progress(volume)
    );
}

#[test]
fn a_device_request_ends_serving_and_publication_ahead_of_the_controller_s_release() {
    const ADDRESS: &str = "scripted:device-request-volume";
    const BUFFER: u32 = 16384;
    let (env, arena) = (
        Environment::detached(),
        pools_with(
            TestPlatform::heap(4096),
            (16, BUFFER),
            (5, BUFFER),
            BUFFER,
            2,
        ),
    );
    let mut registration = registration_tests::ready(&env, &arena);
    let storage = heap_storage_on(512 << 10, 3 * 16384);
    SCRIPT.take();
    let mut disk = SpdkDisk::<Scripted>::scripted_leased(ADDRESS, limits(8), &mut registration);
    let probe = arena.acquire(PoolKind::ReadResponse).unwrap();
    disk.mark_verified(probe.range(BUFFER).unwrap());
    drop(probe);
    let geometry = disk.geometry();
    disk.set_facts(facts_for(geometry.capacity, geometry.max_transfer));
    let mut volume = Volume::attach(
        &storage,
        &arena,
        disk,
        crate::storage::portable::scripted::ScriptedClock::trusted(),
        ServingAuthority::fixture_limits(ReservationLimits::new(2, 2, 10, 10).unwrap()),
        8,
        TICK,
        &mut EngineBudget::new(1 << 24),
    )
    .map_err(|(error, _)| error)
    .unwrap();
    open_polled(&mut volume, 64);
    let mut budget = WorkBudget::new(1 << 16);
    let published = written(&mut volume, [8; 32], &bytes(METADATA + 16384, 1))
        .publish(&mut volume, u64::MAX, 4, &mut budget)
        .expect("published");
    let written = written(&mut volume, [9; 32], &bytes(METADATA + 16384, 2));
    assert_eq!(
        (volume.is_lost(), volume.readiness()),
        (false, Readiness::Live),
        "premise: the volume serves"
    );

    request();
    let mut out = Vec::with_capacity(8);
    let mut polls = 0;
    while volume.table_mut().driver().controller_event().is_none() {
        assert!(
            polls < PICKS_PER_REMOVAL_READ,
            "the volume's driver reads the request within one count of picks"
        );
        volume.poll_storage(0, &mut out);
        polls += 1;
    }
    assert_eq!(
        volume.readiness(),
        Readiness::Withheld,
        "the poll that read the request withheld service"
    );
    assert_eq!(
        volume.table_mut().driver().controller_event(),
        Some(ControllerEvent::DeviceRequest),
        "the driver's event names the request"
    );
    assert!(volume.is_lost(), "the volume reads the loss");
    let Err(refused) = volume.read(published, u64::MAX) else {
        panic!("a lost volume starts no read");
    };
    assert_eq!(refused.refusal, ReadRefusal::Lost);
    drop(refused);
    assert_eq!(
        written.publish(&mut volume, u64::MAX, 4, &mut budget).err(),
        Some(FillPublishError::Lost),
        "a lost volume publishes no record"
    );
    let stop_calls = [Call::Disconnect, Call::Free, Call::Detach];
    assert!(
        attached().contains(ADDRESS) && !calls().iter().any(|call| stop_calls.contains(call)),
        "serving and publication ended with the controller attached and enabled: {:?}",
        calls()
    );

    let ended = calls().len();
    let (_, disk) = close_and_release(
        volume,
        |polls| polls < 64,
        |volume| {
            volume.poll_storage(0, &mut out);
            out.clear();
        },
    );
    stop(disk, registration);
    assert_eq!(
        calls()[ended..].to_vec(),
        [
            Call::Disconnect,
            Call::Admin,
            Call::Registers,
            Call::Free,
            Call::Detach
        ],
        "the stop proves the disable and the detach closes the device"
    );
    assert!(!attached().contains(ADDRESS));
}
