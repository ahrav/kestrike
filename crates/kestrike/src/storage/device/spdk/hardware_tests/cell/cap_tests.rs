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

/// A capped driver with stated limits ([`Capped::stated`]) states them for a command table's account and takes no
/// reservation call: each of the two panics with the driver's own words, ahead of the inner driver.
///
/// Rejects a driver that states limits and passes a reservation call to an inner driver that takes none, whose
/// refusal a case could read as a device's answer to a registration.
#[test]
fn a_reservation_call_on_a_driver_with_stated_limits_panics_with_the_driver_s_own_words() {
    fn said(call: impl FnOnce()) -> Option<String> {
        let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(call)).err()?;
        ended.downcast_ref::<String>().cloned()
    }
    let (disk, _control) = attached(config_for(7));
    let cap = disk.geometry().capacity;
    let mut capped = Capped::new(disk, cap).map_err(|(error, _)| error).unwrap();
    capped.stated = Some(gate_fixture::limits());
    assert_eq!(capped.reservation_limits(), Some(gate_fixture::limits()));
    let arena = arena();
    let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let memory = buffer.range(UNIT as u32).unwrap();
    let token = CommandToken::from_raw(1);
    let report = ReservationCommand::Report { not_before: 0 };
    // SAFETY: `buffer` outlives the driver, and the simulated device under it takes no reservation command, so no call reaches the memory.
    let submitted = said(|| _ = unsafe { capped.submit_reservation(token, report, memory) });
    let checked = said(|| _ = capped.check_reservation_report(&[]));
    let own = Some("a capped driver with stated limits takes no reservation call".to_owned());
    assert_eq!([submitted, checked], [own.clone(), own]);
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
