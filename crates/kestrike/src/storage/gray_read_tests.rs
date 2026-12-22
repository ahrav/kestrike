//! Gray read: a read whose command is delayed past its deadline ends
//! `TimedOut` while the device still holds its buffer, and keeps its right and
//! the buffer until the delayed command terminates normally at the time the
//! device reports as next due; that terminal delivers nothing more.
//!
//! The test reads a published object with a deadline over the simulated
//! device, delays the read's command past the deadline, polls the volume at
//! the deadline and again once the device clock reaches the delayed terminal.
//! Each run gathers what it saw into plain values, ends the scene, and the
//! test judges the values.

use super::ReadStatus;
use super::device::PoolKind;
use super::device::sim::Event;
use super::grace_tests::refs;
use super::hit_tests::published;
use super::media_fault_tests::ends;
use super::owner_fixture::last_read;
use super::publish_tests::key;
use super::volume_fixture::{Device, arena, drive, settle};
use super::writable_tests::{bytes, wide};

/// Payload bytes of the object: three full 8,192-byte chunks and part of a fourth.
const PAYLOAD: usize = 3 * 8192 + 100;

/// The read's deadline on the device clock.
const DEADLINE: u64 = 10;

/// The object's reference count, the read-response pool's free buffers and the commands the device holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Custody {
    refs: usize,
    free: u32,
    outstanding: usize,
}

/// What one read showed.
#[derive(Debug)]
struct Seen {
    /// Before the read: the anchor and the caller's lease hold the object, and the device holds nothing.
    before: Custody,
    /// The reads that ended by the first poll phase, and the custody after it.
    first: Vec<ReadStatus>,
    then: Custody,
    /// When the device reports a delayed command next due, after the first phase.
    next_due: Option<u64>,
    /// The reads that ended once the device clock reached the delayed terminal, and the custody after it.
    second: Vec<ReadStatus>,
    last: Custody,
    /// Whether the device recorded the read's command as ended by its delay at `until`.
    delayed: bool,
}

/// Reads a published object with [`DEADLINE`]. With `until`, the read's command is delayed to that device time and the clock moves to the deadline before the first poll phase, then to `until` before the second. Without it nothing is delayed, the clock stays put and the first phase drives the read to its end. The scene then drops its lease and settles.
fn read(until: Option<u64>) -> Seen {
    let storage = wide(2, 8);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let lease = published(&storage, &mut dev, &key(1), 0, &bytes(PAYLOAD, 4));
    let slot = lease.id().slot_index();
    let custody = |dev: &Device<'_, '_>| Custody {
        refs: refs(&storage, slot),
        free: buffers.report(PoolKind::ReadResponse).free,
        outstanding: dev.control.outstanding(),
    };
    let before = custody(&dev);
    let op = dev.volume.read(lease.duplicate(), DEADLINE);
    let started = op.is_ok();
    let token = last_read(&dev.control);
    let first = match (until, op) {
        (Some(until), _) => {
            if let Some(token) = token {
                dev.control.delay(token, until);
                dev.control.advance_to(DEADLINE);
            }
            ends(&mut dev, 8)
        }
        // An undelayed read runs to its end only when its caller grants each next command, as the fixture's `drive` does.
        (None, Ok(op)) => vec![drive(&mut dev.volume, &dev.control, op).status],
        (None, Err(_)) => Vec::new(),
    };
    let then = custody(&dev);
    let next_due = dev.control.next_due();
    if let Some(until) = until {
        dev.control.advance_to(until);
    }
    let second = ends(&mut dev, 8);
    let last = custody(&dev);
    let delayed = token.zip(until).is_some_and(|(token, elapsed)| {
        (dev.control.events()).contains(&Event::Delayed { token, elapsed })
    });
    drop(lease);
    settle(&mut dev.volume, &dev.control);
    assert!(started, "premise: the volume admitted the read");
    assert!(
        token.is_some(),
        "premise: the device accepted a read command"
    );
    Seen {
        before,
        first,
        then,
        next_due,
        second,
        last,
        delayed,
    }
}

#[unit_fixture]
/// The judgments of a gray read whose command is delayed to `until`, past the deadline.
fn judge_gray(seen: &Seen, until: u64) {
    assert!(until > DEADLINE, "premise: the delay passes the deadline");
    assert_eq!(
        (seen.before.refs, seen.before.outstanding),
        (2, 0),
        "premise: the anchor and the lease hold the object and the device is idle"
    );
    assert_eq!(
        seen.then.outstanding, 1,
        "premise: the device still holds the delayed command at the deadline"
    );
    assert_eq!(
        seen.next_due,
        Some(until),
        "premise: the device reports the delayed command next due at its delay"
    );
    assert_eq!(
        seen.first,
        [ReadStatus::TimedOut],
        "the read ends TimedOut at its deadline, once"
    );
    assert_eq!(
        seen.then.refs,
        seen.before.refs + 1,
        "the read keeps its right while the device holds its command"
    );
    assert_eq!(
        seen.then.free + 1,
        seen.before.free,
        "the read keeps its buffer while the device holds its command"
    );
    assert!(
        seen.second.is_empty(),
        "the delayed terminal delivers nothing more, got {:?}",
        seen.second
    );
    assert!(
        seen.delayed,
        "the delayed command terminates at the time the device reported"
    );
    assert_eq!(
        seen.last, seen.before,
        "the terminal releases the right and the buffer"
    );
}

/// A command delayed far past the deadline: the read ends `TimedOut` at 10 with its right and buffer kept, and the terminal at 50 releases both and delivers nothing.
#[test]
fn a_read_delayed_far_past_its_deadline_keeps_its_right_and_buffer_until_the_terminal() {
    let seen = read(Some(50));
    judge_gray(&seen, 50);
}

/// A command delayed one tick past the deadline: the same holds at the nearest delay that passes the deadline.
#[test]
fn a_read_delayed_one_tick_past_its_deadline_keeps_its_right_and_buffer_until_the_terminal() {
    let seen = read(Some(DEADLINE + 1));
    judge_gray(&seen, DEADLINE + 1);
}

/// The control without the delay: the same read completes before its deadline, and its right and buffer return with its own terminal.
#[test]
fn the_same_read_without_a_delay_completes_and_returns_its_right_and_buffer() {
    let seen = read(None);
    assert_eq!(
        (seen.before.refs, seen.before.outstanding),
        (2, 0),
        "premise: the anchor and the lease hold the object and the device is idle"
    );
    assert_eq!(seen.first, [ReadStatus::Complete]);
    assert_eq!(seen.next_due, None, "premise: nothing is delayed");
    assert_eq!(seen.then, seen.before, "the completed read holds nothing");
    assert!(seen.second.is_empty(), "one Done per read");
    assert_eq!(seen.last, seen.before);
    assert!(!seen.delayed);
}
