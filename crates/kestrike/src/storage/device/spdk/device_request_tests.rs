use std::time::{Duration, Instant};

use super::super::super::ledger::EngineBudget;
use super::super::disk::{Completion, CompletionSink, Disk, QuiesceStatus};
use super::super::{
    CommandTable, DeviceRange, Operation, PoolKind, QuiesceProgress, Quiesced, Refusal, Terminal,
};
use super::attach_tests::{CONFIG, Live, own, recorded_attach, stop};
use super::disk::{CanaryError, PICKS_PER_REMOVAL_READ, SCRIPTED_DEVICE, SpdkDisk, attached};
use super::disk_tests::{
    Call, SCRIPT, Scripted, calls, count, device_handle, limits, refuse_submit_as_gone,
};
use super::stop_tests::unproven_registers;
use crate::native::{Environment, registration_tests};
use crate::storage::ControllerEvent;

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

    let mut full: Vec<Completion> = Vec::with_capacity(1);
    for _ in 0..2 * PICKS + 1 {
        disk.pick_completions(&mut CompletionSink::new(&mut full, 0));
    }
    assert_eq!(
        count(Call::Requested),
        2,
        "a pick whose sink is full reads no flag"
    );
    assert_eq!(pick_with_room(&mut disk, PICKS - 1), 0);
    assert_eq!(
        count(Call::Requested),
        2,
        "the picks whose sink was full counted toward no read"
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
    assert!(
        format!("{latched:?}").contains("state: Gone(None)"),
        "premise: the request turned the driver gone with no code: {latched:?}"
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
