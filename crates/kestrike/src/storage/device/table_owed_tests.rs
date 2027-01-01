//! The command table's view of the commands its device owes an answer, `CommandTable::owed`, over the
//! simulated disk.
//!
//! The view names a command from the driver's acceptance of it until the device's answer reaches the table,
//! whatever a cancel made of the command in between, and it names no command whose driver call never
//! returned. The arena, the device configuration, the table's construction and `block` are the ones
//! `storage::device::table_tests` builds; the table here has four slots, so a view is four values in slot
//! order.
//!
//! - The first test follows one read from its acceptance through its cancel to its late answer.
//! - The second makes the driver's submit unwind, which leaves the read's record pending in the table's
//!   report.

use super::sim::{SimDisk, Unwind};
use super::table_tests::{arena, block, config, table_with};
use super::{Admission, CommandTable, DeviceRange, PoolKind, Terminal};

/// An accepted read stands in the view at its slot, a cancel leaves it there, and the answer that arrives
/// behind the cancel takes it out.
#[test]
fn the_view_names_a_cancelled_read_until_its_late_answer() {
    let (arena, _log) = arena();
    let (mut table, control) = table_with(&arena, config(8), 4);
    let buffer = arena.acquire(PoolKind::Maintenance).unwrap();
    let unit = DeviceRange::new(0, 4096).unwrap();
    let token = table.submit_read(buffer, unit).unwrap();
    // The view names a command by its slot. A view of attached commands alone would lose this one at its cancel.
    let owed = |table: &CommandTable<'_, SimDisk>| table.owed().collect::<Vec<_>>();
    assert_eq!(owed(&table), [Some(token), None, None, None]);
    assert_eq!(table.cancel(token), Ok(()));
    assert_eq!(
        owed(&table),
        [Some(token), None, None, None],
        "the device still owes a detached command its answer"
    );
    control.post(token);
    let mut out = Vec::with_capacity(1);
    table.poll(&mut out);
    assert!(matches!(out.pop(), Some(Terminal::Abandoned { token: t, .. }) if t == token));
    assert_eq!(owed(&table), [None; 4], "the late answer ends the debt");
    drop((out, table));
    assert!(arena.release().is_ok());
}

/// A read whose driver call unwound keeps its record, which the table's report counts as pending, and stands
/// in no slot of the view.
#[test]
fn the_view_leaves_out_a_read_whose_driver_call_never_returned() {
    let (arena, _log) = arena();
    let (mut table, control) = table_with(&arena, config(8), 4);
    control.unwind_next(Some(Unwind::Submit));
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = table.submit_read(buffer, block(0));
    }));
    assert!(caught.is_err());
    let report = table.report();
    assert_eq!(
        (report.pending, report.free_slots, report.admission),
        (1, 3, Admission::Lost)
    );
    // The device may never have had the command, so the view of owed commands leaves it out. A view of every
    // record that holds a command, which the report counts as pending, would name it.
    assert_eq!(table.owed().collect::<Vec<_>>(), [None; 4]);
    drop(table);
    assert!(arena.release().is_err());
}
