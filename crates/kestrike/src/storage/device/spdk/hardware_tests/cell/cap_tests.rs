//! The cap wrapper's limit as the command table sees it, and the limits [`Capped::new`] refuses.

use super::cap::{CapRefusal, Capped};
use crate::storage::volume_fixture::{arena, attached, config_for};
use crate::storage::{
    CommandTable, DeviceRange, Disk, EngineBudget, IO_UNIT, PoolKind, Refusal, Terminal,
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
    assert_eq!(capped.reservation_limits(), None);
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
