//! The units a write set keeps charged while a write command is at the device.
//!
//! A fill over the simulated device has one of its write commands held by the device
//! (`SimControl::hold`). At every observation the fill's `WriteProgress::outstanding_units`
//! equals the units of the fill's write commands the device accepted and has not delivered a
//! completion for, and it is zero only after a tick applied the last terminal. Those units are
//! counted from the device's capture, each command by the device range the device accepted it
//! with, so the expected charge owes nothing to the set's own counts. The set's submitted and
//! completed units must also differ by the charge.
//!
//! Each test reads the progress into plain values inside the fixtures' scope, lets the fill, the
//! volume, the buffers and the storage go, and asserts afterwards, premises first.

use super::device::sim::{Captured, SimControl};
use super::device::{CommandToken, IO_UNIT, Operation};
use super::owner_fixture::write_tokens;
use super::publish_tests::key;
use super::volume_fixture::{BUFFER, Device, ample_io, arena_with, settle, step};
use super::writable_tests::{bytes, reserve, wide};

/// Ticks observed while the device holds the command.
const HELD_TICKS: usize = 4;

/// One observation of the set: the commands the device has accepted and not posted, the units of
/// the fill's write commands it has not delivered, and the set's write progress as
/// `WritableFill::progress` reported it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Seen {
    device_pending: usize,
    /// `undelivered_units` of the fill's write commands.
    device_units: u64,
    outstanding_commands: u64,
    outstanding_units: u64,
    submitted_units: u64,
    completed_units: u64,
    len_units: u64,
    failed: bool,
}

#[unit_fixture]
/// The units of the write commands among `tokens` that the device accepted and has not delivered
/// a completion for. Each command counts the length of the device range the device accepted it
/// with, read from the device's capture, so the sum owes nothing to the set's progress.
fn undelivered_units(control: &SimControl, tokens: &[CommandToken]) -> u64 {
    let capture = control.capture();
    assert!(
        !capture.overflow,
        "premise not formed: the device's capture holds every event"
    );
    let delivered = |token: CommandToken| {
        capture.events.iter().any(
            |event| matches!(*event, Captured::Delivered { token: ended, .. } if ended == token),
        )
    };
    capture
        .events
        .iter()
        .filter_map(|event| match *event {
            Captured::Submitted {
                token,
                operation: Operation::Write,
                device,
                ..
            } if tokens.contains(&token) && !delivered(token) => Some(device.byte_len() as usize),
            _ => None,
        })
        .map(|bytes| {
            assert_eq!(
                bytes % IO_UNIT,
                0,
                "premise not formed: a write command covers whole units"
            );
            (bytes / IO_UNIT) as u64
        })
        .sum()
}

/// What one fill saw.
#[derive(Debug)]
struct Case {
    /// Which of the fill's write commands the device held, in submit order; `None` in the counterpart.
    held: Option<usize>,
    /// Bytes the fill took of the object's `len`.
    received: Option<usize>,
    len: usize,
    /// Write commands the receive submitted.
    commands: usize,
    /// After the receive, before any tick: every command is pending.
    submitted: Seen,
    /// After each of `HELD_TICKS` ticks with the hold in place.
    ticked: Vec<Seen>,
    /// After the hold ended and the volume applied every terminal.
    ended: Seen,
}

#[unit_fixture]
/// One fill of a three-buffer object over the simulated device. The device holds the fill's
/// `held`th write command through `HELD_TICKS` ticks, each of which lets the volume apply the
/// terminals of the others; then the hold ends and every terminal is applied.
fn fill_holding(held: Option<usize>) -> Case {
    let storage = wide(8, 8);
    let buffers = arena_with(4, 9);
    let len = 2 * BUFFER as usize + 1000;
    let case = {
        let mut dev = Device::new(&storage, &buffers);
        let mut fill = reserve(&storage, &key(3), 0, len).unwrap();
        let before = write_tokens(&dev.control).len();
        let received = fill
            .receive(&mut dev.volume, &bytes(len, 3), &mut ample_io())
            .ok();
        let tokens = write_tokens(&dev.control)[before..].to_vec();
        let read = |fill: &super::WritableFill<'_, '_, _>, dev: &Device<'_, '_>| {
            let progress = fill.progress(&dev.volume);
            Seen {
                device_pending: dev.control.pending(),
                device_units: undelivered_units(&dev.control, &tokens),
                outstanding_commands: progress.outstanding_commands as u64,
                outstanding_units: progress.outstanding_units as u64,
                submitted_units: progress.submitted_units as u64,
                completed_units: progress.completed_units as u64,
                len_units: progress.len_units as u64,
                failed: progress.failed,
            }
        };
        let submitted = read(&fill, &dev);
        let token = held.and_then(|at| tokens.get(at).copied());
        if let Some(token) = token {
            dev.control.hold(token);
        }
        let mut ticked = Vec::with_capacity(HELD_TICKS);
        let mut out = Vec::with_capacity(4);
        for _ in 0..HELD_TICKS {
            step(&mut dev.volume, &dev.control, &mut out);
            out.clear();
            ticked.push(read(&fill, &dev));
        }
        if let Some(token) = token {
            dev.control.release(token);
        }
        settle(&mut dev.volume, &dev.control);
        let ended = read(&fill, &dev);
        drop(fill);
        Case {
            held,
            received,
            len,
            commands: tokens.len(),
            submitted,
            ticked,
            ended,
        }
    };
    drop(buffers);
    drop(storage);
    case
}

#[unit_fixture]
/// The premises every case shares: the fill took the whole object in several commands the device
/// accepted, none failed, and after the hold every command reached its terminal.
fn premises(case: &Case) {
    assert_eq!(
        case.received,
        Some(case.len),
        "premise not formed: the fill received the whole object; {case:?}"
    );
    assert!(
        case.commands >= 3 && case.held.is_none_or(|at| at < case.commands),
        "premise not formed: the fill submitted three write commands or more; {case:?}"
    );
    assert_eq!(
        (
            case.submitted.device_pending,
            case.submitted.outstanding_commands,
            case.submitted.submitted_units,
            case.submitted.completed_units,
        ),
        (
            case.commands,
            case.commands as u64,
            case.submitted.len_units,
            0
        ),
        "premise not formed: before any tick the device holds every command of the set pending; {case:?}"
    );
    assert_eq!(
        (
            case.ended.device_pending,
            case.ended.outstanding_commands,
            case.ended.completed_units,
            case.ended.failed,
        ),
        (0, 0, case.ended.len_units, false),
        "premise not formed: every command was written and reached its terminal; {case:?}"
    );
}

#[unit_fixture]
/// At every observation of `case`: while a command of the set is pending the set charges
/// exactly the units of its pending commands, and it charges nothing once the last terminal is
/// applied.
fn quota_follows_the_pending_commands(case: &Case) {
    let observations = std::iter::once(&case.submitted)
        .chain(&case.ticked)
        .chain(std::iter::once(&case.ended));
    for (at, seen) in observations.enumerate() {
        assert_eq!(
            seen.submitted_units - seen.completed_units,
            seen.outstanding_units,
            "the set's submitted and completed units differ by its charge (observation {at}); {case:?}"
        );
        assert_eq!(
            seen.outstanding_units, seen.device_units,
            "a write quota returned before its command's terminal: at observation {at} the set charges {} units while the device holds its commands of {}; {case:?}",
            seen.outstanding_units, seen.device_units
        );
        assert_eq!(
            seen.outstanding_units == 0,
            seen.outstanding_commands == 0,
            "the charge is zero only after the last terminal (observation {at}); {case:?}"
        );
    }
}

/// A write command the device holds keeps its units charged to its set through every tick that
/// applies the other commands' terminals, whichever command of the fill is held, and the charge
/// ends only with the held command's own terminal.
#[test]
fn a_held_write_command_keeps_its_units_charged_until_its_terminal() {
    let cases: Vec<Case> = (0..3).map(|at| fill_holding(Some(at))).collect();
    let mut held_units = 0;
    for case in &cases {
        premises(case);
        for (tick, seen) in case.ticked.iter().enumerate() {
            assert_eq!(
                (seen.device_pending, seen.outstanding_commands),
                (1, 1),
                "premise not formed: after tick {tick} the held command alone is pending; {case:?}"
            );
            assert!(
                seen.device_units > 0 && seen.device_units < seen.len_units,
                "premise not formed: the other commands' terminals were applied; {case:?}"
            );
        }
        held_units += case.ticked[0].device_units;
    }
    assert_eq!(
        held_units, cases[0].submitted.len_units,
        "premise not formed: the three held commands carry the fill's units between them; {cases:?}"
    );
    for case in &cases {
        quota_follows_the_pending_commands(case);
    }
}

/// The same fill with no command held: the first tick applies every terminal, and the set charges
/// its units from the submits until then and nothing afterwards.
#[test]
fn an_unheld_fill_charges_its_units_until_the_tick_that_ends_its_commands() {
    let case = fill_holding(None);
    premises(&case);
    for (tick, seen) in case.ticked.iter().enumerate() {
        assert_eq!(
            (seen.device_pending, seen.outstanding_commands),
            (0, 0),
            "premise not formed: with no hold, tick {tick} leaves no command pending; {case:?}"
        );
    }
    quota_follows_the_pending_commands(&case);
}
