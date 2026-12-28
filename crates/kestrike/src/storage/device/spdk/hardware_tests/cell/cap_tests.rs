//! The cap wrapper's limit as the command table sees it, and the limits [`Capped::new`] refuses.

use super::cap::{CapRefusal, Capped};
use crate::storage::device::sim::QuiesceMode;
use crate::storage::volume_fixture::{arena, attached, config_for};
use crate::storage::{
    CommandTable, CommandToken, CompletionSink, DeviceRange, Disk, EngineBudget, Fenced, IO_UNIT,
    Operation, PoolKind, QuiesceStatus, Refusal, RefusalReason, ReportError, ReservationCommand,
    Terminal, gate_fixture,
};

const UNIT: u64 = IO_UNIT as u64;

/// The command table accepts a write that ends at the cap and refuses `OutOfCapacity` one that reaches the block behind it, which the inner device holds.
#[test]
fn the_table_refuses_a_range_past_the_cap() {
    let (disk, control) = attached(config_for(7));
    let device = disk.geometry().capacity;
    let cap = device - UNIT;
    let capped = Capped::new(disk, cap).map_err(|(error, _)| error).unwrap();
    assert_eq!(capped.geometry().capacity, cap);
    assert!(capped.attach_facts().is_some());
    let arena = arena();
    let mut table = CommandTable::new(capped, &arena, 4, &mut EngineBudget::new(usize::MAX))
        .map_err(|(error, _)| error)
        .unwrap();
    let buffer = || arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let past = table
        .submit_write(buffer(), DeviceRange::new(cap, UNIT as u32).unwrap())
        .map_err(|rejected| rejected.refusal);
    assert_eq!(past, Err(Refusal::OutOfCapacity));
    let last = table.submit_write(buffer(), DeviceRange::new(cap - UNIT, UNIT as u32).unwrap());
    assert!(last.is_ok());
    let mut out = Vec::with_capacity(4);
    control.tick(64);
    table.poll(&mut out);
    assert!(matches!(out.as_slice(), [Terminal::Written { .. }]));
}

/// `Capped` returns `InvalidRange` before forwarding reads or writes that extend past `cap`. It forwards a write ending at `cap`. After `quiesce()` returns `Stopped`, `DeviceGone` takes precedence over `InvalidRange`.
#[test]
fn the_wrapper_refuses_a_range_past_the_cap_itself() {
    let (disk, control) = attached(config_for(7));
    let cap = disk.geometry().capacity - UNIT;
    let mut capped = Capped::new(disk, cap).map_err(|(error, _)| error).unwrap();
    let arena = arena();
    let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let marker = control.device(cap as usize, UNIT as usize);
    let submit = |capped: &mut Capped<_>, op: Operation, raw: u64, start: u64, len: u64| {
        let device = DeviceRange::new(start, len as u32).unwrap();
        let memory = buffer.range(device.byte_len()).unwrap();
        let token = CommandToken::from_raw(raw);
        // SAFETY: the simulated device reaches `buffer` only on this thread inside driver and control calls, so an unwind from a failed assertion leaves no access in flight.
        let refused = unsafe {
            match op {
                Operation::Read => capped.submit_read(token, device, memory),
                Operation::Write => capped.submit_write(token, device, memory),
            }
        };
        refused.map_err(|refusal| refusal.reason)
    };
    let invalid = Err(RefusalReason::InvalidRange);
    assert_eq!(submit(&mut capped, Operation::Write, 1, cap, UNIT), invalid);
    assert_eq!(submit(&mut capped, Operation::Read, 2, cap, UNIT), invalid);
    let straddle = submit(&mut capped, Operation::Write, 3, cap - UNIT, 2 * UNIT);
    assert_eq!(straddle, invalid);
    let accepted = |op| control.accepted(op);
    assert_eq!(
        (accepted(Operation::Read), accepted(Operation::Write)),
        (0, 0)
    );
    control.tick(64);
    let mut picked = Vec::with_capacity(4);
    capped.pick_completions(&mut CompletionSink::new(&mut picked, 4));
    assert_eq!(picked.len(), 0);
    assert_eq!(
        submit(&mut capped, Operation::Write, 4, cap - UNIT, UNIT),
        Ok(())
    );
    assert_eq!(accepted(Operation::Write), 1);
    control.set_quiesce(QuiesceMode::Failed(None));
    assert_ne!(capped.quiesce(), QuiesceStatus::Stopped);
    assert_eq!(submit(&mut capped, Operation::Write, 6, cap, UNIT), invalid);
    control.set_quiesce(QuiesceMode::Reset);
    assert_eq!(capped.quiesce(), QuiesceStatus::Stopped);
    let gone = Err(RefusalReason::DeviceGone);
    assert_eq!(submit(&mut capped, Operation::Write, 5, cap, UNIT), gone);
    capped.pick_completions(&mut CompletionSink::new(&mut picked, 4));
    assert_eq!(picked.len(), 0);
    assert_eq!(control.device(cap as usize, UNIT as usize), marker);
}

fn a_list_lands_at_the_cap_and_none_past_it<D: Disk>(
    disk: D,
    control: &crate::storage::device::sim::SimControl,
) {
    let cap = disk.geometry().capacity - UNIT;
    let mut capped = Capped::new(disk, cap).map_err(|(error, _)| error).unwrap();
    let arena = arena();
    let filled = |byte: u8| {
        let mut buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
        buffer.bytes_mut().fill(byte);
        buffer
    };
    let (first, second) = (filled(0xA1), filled(0xB2));
    let unit = |buffer: &crate::storage::Buffer<'_>| buffer.range(UNIT as u32).unwrap();
    let pieces = [unit(&first), unit(&second)];
    let mut submit = |raw: u64, start: u64| {
        let device = DeviceRange::new(start, 2 * UNIT as u32).unwrap();
        let token = CommandToken::from_raw(raw);
        // SAFETY: The simulated device accesses `first` and `second` only during driver and control calls on this thread. Both buffers remain live and unchanged during those calls.
        let refused = unsafe { capped.submit_write_list(token, device, &pieces) };
        refused.map_err(|refusal| refusal.reason)
    };
    assert_eq!(submit(1, cap - UNIT), Err(RefusalReason::InvalidRange));
    assert_eq!(control.accepted(Operation::Write), 0);
    assert_eq!(submit(2, cap - 2 * UNIT), Ok(()));
    assert_eq!(control.accepted(Operation::Write), 1);
    control.tick(64);
    let expected = [[0xA1; IO_UNIT], [0xB2; IO_UNIT]].concat();
    assert!(
        control.device((cap - 2 * UNIT) as usize, 2 * IO_UNIT) == expected,
        "the device holds the first piece, then the second"
    );
}

#[test]
fn the_wrapper_forwards_a_write_list_that_ends_at_the_cap_and_refuses_one_past_it() {
    let (disk, control) = attached(config_for(7));
    a_list_lands_at_the_cap_and_none_past_it(disk, &control);
}

#[test]
fn the_wrapper_and_the_gate_double_pass_a_write_sent_apart_on_within_the_cap() {
    let (disk, control) = attached(config_for(7));
    control.set_apart(true);
    let cap = disk.geometry().capacity - UNIT;
    let (disk, registry) = gate_fixture::reserving(disk);
    let mut capped = Capped::new(disk.with_medium_open(), cap)
        .map_err(|(error, _)| error)
        .unwrap();
    assert!(
        capped.writes_apart(),
        "the wrappers answer as the device does"
    );
    let arena = arena();
    let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let mut submit = |raw: u64, start: u64| {
        let device = DeviceRange::new(start, UNIT as u32).unwrap();
        let memory = buffer.range(UNIT as u32).unwrap();
        let token = CommandToken::from_raw(raw);
        // SAFETY: The simulated device accesses `buffer` only during driver and control calls on this thread. The buffer remains live and unchanged during those calls.
        let refused = unsafe { capped.submit_write_apart(token, device, memory) };
        refused.map_err(|refusal| refusal.reason)
    };
    assert_eq!(submit(1, cap), Err(RefusalReason::InvalidRange));
    assert_eq!((control.apart_writes(), registry.borrow().medium), (0, 0));
    assert_eq!(submit(2, cap - UNIT), Ok(()));
    assert_eq!((control.apart_writes(), registry.borrow().medium), (1, 1));
    control.tick(64);
}

#[test]
fn the_gate_double_forwards_a_write_list_to_an_open_medium_and_counts_it_once() {
    let (disk, control) = attached(config_for(7));
    let (disk, registry) = gate_fixture::reserving(disk);
    a_list_lands_at_the_cap_and_none_past_it(disk.with_medium_open(), &control);
    assert_eq!(
        registry.borrow().medium,
        1,
        "the double counts the one list the cap passed on"
    );
}

#[test]
fn the_wrapper_meets_the_disk_contract_under_a_cap_below_the_device() {
    let (disk, control) = attached(config_for(7));
    let cap = disk.geometry().capacity - UNIT;
    let mut capped = Capped::new(disk, cap).map_err(|(error, _)| error).unwrap();
    let depth = capped.geometry().queue_depth;
    let arena = crate::storage::volume_fixture::arena_with(depth, 4);
    control.set_quiesce(QuiesceMode::Reset);
    // SAFETY: the simulated device reaches the buffers only on this thread inside driver and control calls, so an unwind leaves no access in flight.
    unsafe {
        crate::storage::device::disk_contract::meets_the_disk_contract(
            &mut capped,
            &arena,
            std::time::Duration::ZERO,
            || control.tick(u32::MAX),
        );
    }
    assert!(arena.release().is_ok());
}

#[test]
fn the_wrapper_forwards_the_reservation_methods_to_the_inner_driver() {
    let (disk, _control) = attached(config_for(7));
    let cap = disk.geometry().capacity - UNIT;
    let (disk, registry) = gate_fixture::reserving(disk);
    let mut capped = Capped::new(disk, cap).map_err(|(error, _)| error).unwrap();
    assert_eq!(capped.reservation_limits(), Some(gate_fixture::limits()));
    registry.borrow_mut().report_check = Some(ReportError::DuplicateKey);
    assert_eq!(
        capped.check_reservation_report(&[]),
        Err(ReportError::DuplicateKey)
    );
    registry.borrow_mut().report_check = None;
    capped.service();
    capped.admit_medium(&Fenced::assumed());
    let seen = |registry: &gate_fixture::Control| {
        let registry = registry.borrow();
        (
            registry.services,
            registry.admissions.len(),
            registry.log.clone(),
        )
    };
    assert_eq!(seen(&registry), (1, 1, Vec::new()));
    let arena = gate_fixture::arena();
    let mut table = CommandTable::new(capped, &arena, 4, &mut EngineBudget::new(usize::MAX))
        .map_err(|(error, _)| error)
        .unwrap();
    let report = ReservationCommand::Report { not_before: 0 };
    let token = table.submit_reservation(report, 0).unwrap();
    assert_eq!(registry.borrow().log, [report]);
    let mut out = Vec::with_capacity(4);
    table.poll(&mut out);
    assert!(
        matches!(out.as_slice(), [Terminal::Reservation { token: ended, status: Some(_), .. }] if *ended == token),
        "{out:?}"
    );
}

/// A cap of zero, one off the unit and one above the device are refused with the driver handed back; the device's own capacity is accepted.
#[test]
fn a_cap_is_a_positive_multiple_of_the_unit_within_the_device() {
    let (disk, _control) = attached(config_for(7));
    let device = disk.geometry().capacity;
    let (refusal, disk) = Capped::new(disk, 0).unwrap_err();
    assert_eq!(refusal, CapRefusal::Unaligned { bytes: 0 });
    let (refusal, disk) = Capped::new(disk, UNIT + 1).unwrap_err();
    assert_eq!(refusal, CapRefusal::Unaligned { bytes: UNIT + 1 });
    let (refusal, disk) = Capped::new(disk, device + UNIT).unwrap_err();
    let past = CapRefusal::PastDevice {
        bytes: device + UNIT,
        capacity: device,
    };
    assert_eq!(refusal, past);
    assert!(Capped::new(disk, device).is_ok());
}
