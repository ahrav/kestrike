//! The command table forwards the volume's gate pass to the driver while the table still
//! reaches it; a stopped table forwards nothing.
//!
//! A command table runs on the simulated disk, which counts the driver's calls. `admit_medium`
//! on the open table adds one driver call. One read is then submitted and a quiesce proves the
//! stop by a reset. The judgment is the count of driver calls each later `admit_medium` adds:
//! none while the quiesced command is still undelivered, and none after it was delivered. The
//! contrast runs the same steps with the stop moved after the two later admissions: the table
//! is open at each, and each adds one driver call.
//!
//! Each run gathers what it saw into plain values, ends the scene, and the test judges the
//! values. The arena and the table are the ones `storage::device::table_tests` builds.

use super::sim::{QuiesceMode, SimControl, SimDisk};
use super::table_tests::{LEN, arena, table};
use super::{CommandTable, DeviceRange, PoolKind, QuiesceProgress, Quiesced, Terminal};
use crate::storage::Fenced;

/// The driver calls one `admit_medium` on `table` adds.
fn admitted(table: &mut CommandTable<'_, SimDisk>, control: &SimControl) -> usize {
    let before = control.driver_calls();
    table.admit_medium(&Fenced::assumed());
    control.driver_calls() - before
}

/// What one run saw, in the order it happened.
#[derive(Debug)]
struct Seen {
    /// Driver calls the admission on the open table added, before any command.
    open: usize,
    /// Driver calls the admission with the one command outstanding added.
    undelivered: usize,
    /// Driver calls the last admission added.
    last: usize,
    /// The quiesce that proved the stop, with no output room.
    stopping: QuiesceProgress,
    /// The quiesce with room for one record, and whether it delivered the command's quiesced terminal.
    stopped: (QuiesceProgress, bool),
    /// Whether the arena released once the table was dropped.
    released: bool,
}

/// Admits the medium on a new table, submits one read and admits the medium twice more. When `stop_first`, a reset quiesce proves the stop before the second admission and delivers the command's terminal before the third; otherwise both come after the third admission.
fn run(stop_first: bool) -> Seen {
    let (arena, _log) = arena();
    let (mut table, control) = table(&arena, 22);
    let open = admitted(&mut table, &control);
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    let token = table
        .submit_read(buffer, DeviceRange::new(0, LEN).unwrap())
        .unwrap();
    control.set_quiesce(QuiesceMode::Reset);
    let mut none = Vec::new();
    let mut out = Vec::with_capacity(1);

    let (undelivered, last, stopping, progress);
    if stop_first {
        stopping = table.quiesce(&mut none);
        undelivered = admitted(&mut table, &control);
        progress = table.quiesce(&mut out);
        last = admitted(&mut table, &control);
    } else {
        undelivered = admitted(&mut table, &control);
        last = admitted(&mut table, &control);
        stopping = table.quiesce(&mut none);
        progress = table.quiesce(&mut out);
    }
    let delivered = matches!(out.pop(), Some(Terminal::Quiesced { token: t, .. }) if t == token);
    drop((none, out, table));
    let released = arena.release().is_ok();
    Seen {
        open,
        undelivered,
        last,
        stopping,
        stopped: (progress, delivered),
        released,
    }
}

#[unit_fixture]
/// The premises both runs share: the open table forwarded its admission, the reset proved the stop with the command undelivered, and the next quiesce delivered it.
fn premises(seen: &Seen) {
    assert_eq!(
        seen.open, 1,
        "premise: an open table forwards the admission as one driver call: {seen:?}"
    );
    assert_eq!(
        seen.stopping,
        QuiesceProgress::Delivering { remaining: 1 },
        "premise: the reset proved the stop with the one command undelivered: {seen:?}"
    );
    assert_eq!(
        seen.stopped,
        (QuiesceProgress::Quiesced(Quiesced::DeviceStopped), true),
        "premise: the next quiesce delivered the command's quiesced terminal: {seen:?}"
    );
    assert!(
        seen.released,
        "premise: every buffer came back and the arena released: {seen:?}"
    );
}

/// A stopped table forwards no medium admission, with a quiesced command undelivered and after its delivery.
#[test]
fn a_stopped_table_forwards_no_medium_admission() {
    let seen = run(true);
    premises(&seen);

    // The judgment.
    assert_eq!(
        seen.undelivered, 0,
        "a stopped table with a quiesced command undelivered forwards nothing to the driver: {seen:?}"
    );
    assert_eq!(
        seen.last, 0,
        "a stopped table whose commands were delivered forwards nothing to the driver: {seen:?}"
    );
}

/// The contrast: with the stop after them, the same admissions find the table open and each adds one driver call.
#[test]
fn an_open_table_forwards_each_medium_admission() {
    let seen = run(false);
    premises(&seen);

    assert_eq!(
        (seen.undelivered, seen.last),
        (1, 1),
        "a table that still reaches its driver forwards each admission as one driver call: {seen:?}"
    );
}
