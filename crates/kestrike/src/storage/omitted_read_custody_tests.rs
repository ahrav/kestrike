//! A read whose completion is omitted ends `TimedOut` at its
//! deadline and keeps its right and buffer while the device answers nothing; closing waits on the
//! omitted command through a `Pending` and a `Failed` quiesce until a reset proves the stop, which
//! releases both.
//!
//! The test runs a volume over the simulated device. It publishes one object, starts a read of
//! it with a deadline of 10 on the device clock, makes the device omit that read command's
//! completion and advances the device clock to the deadline. It then closes the volume three times
//! over: under a device that answers the quiesce `Pending`, under one whose quiesce fails with code
//! 5, and under one that resets, closing again after each turn until the volume reports a proven
//! stop. The device clock is the one clock: every poll passes the volume the device's time.
//!
//! At each point the test reads the read's custody from four places that do not go through the
//! read path: the slot's reference count, which counts the read's right beside the anchor and the
//! lease; the free count of the read-response pool, which is one short while the device holds the
//! read's buffer; the device's count of commands it still holds; and the command table's count of
//! pending and abandoned commands.
//!
//! The judgment has three parts. The read ends `TimedOut` exactly once, at the deadline, with its
//! right, its buffer and its command still held. Each of the `Pending` and the `Failed` close
//! reports that one command is outstanding, `Draining` and `Unproven` with the device's code, ends no
//! read, and leaves the four readings as they were after the deadline. The reset then proves the
//! stop: the volume reports `Quiesced(DeviceStopped)`, the slot's count and the pool's free count are
//! back at their values before the read, and the table holds no command.
//!
//! The premises are what makes the history an omitted read's: the object is published and
//! leased, the read takes one right and one buffer and puts one command on the device, and the
//! device records the omission for that command.
//!
//! The test runs once for an omission the device classes as an episode and once for one it
//! classes as hostile. The sibling runs the same steps without the fault and passes: the read
//! completes before the deadline, holds nothing after its `Done`, and the first close reports that
//! every command returned.
//!
//! A run decides what it saw into a `Seen` value, drops its lease, volume and device, and returns;
//! the test asserts on the value afterwards, so a failed judgment ends in the test's own result
//! line.

use super::device::sim::{Fault, Omission, QuiesceMode};
use super::device::{PoolKind, QuiesceProgress, Quiesced};
use super::grace_tests::refs;
use super::hit_tests::published;
use super::owner_fixture::last_read;
use super::publish_tests::key;
use super::test_platform::TestPlatform;
use super::volume_fixture::{Device, arena, drive};
use super::writable_tests::{bytes, wide};
use super::{BufferArena, ReadEvent, ReadStatus, Storage};
use crate::sim::round::{Act, Actor, round};

/// Payload bytes of the object: three full 8,192-byte chunks and part of a fourth.
const PAYLOAD: usize = 3 * 8192 + 100;

/// The read's deadline on the device clock.
const DEADLINE: u64 = 10;

/// The code the failing quiesce reports.
const CODE: i32 = 5;

/// Closes under the resetting device after which a run stops waiting for the proven stop.
const STOP_CAP: usize = 8;

/// The read's custody, read apart from the read path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Custody {
    /// The slot's reference count: the anchor, the lease and, while it holds, the read's right.
    refs: usize,
    /// Free buffers of the read-response pool.
    free: u32,
    /// Commands the device holds.
    device: usize,
    /// Commands the table holds, pending and abandoned.
    table: (u32, u32),
}

/// One close: what the volume reported, the reads the next turns ended, and the custody after them.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Close {
    progress: QuiesceProgress,
    ended: Vec<ReadStatus>,
    custody: Custody,
}

/// What one run saw.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Seen {
    /// After the publication, before the read.
    before: Custody,
    /// After the read started.
    reading: Custody,
    /// Whether the device recorded the omission of the read's command alone, in the class asked for.
    omission_recorded: bool,
    /// The reads the turns up to the deadline ended, and the custody after them. A run without the
    /// fault drives its read to its end instead and records that read's status.
    ended: Vec<ReadStatus>,
    /// Whether a run without the fault received exactly the published bytes; `None` under the fault.
    exact: Option<bool>,
    held: Custody,
    /// The close under the `Pending` quiesce, then under the failing one.
    pending: Close,
    failed: Close,
    /// Every close under the resetting device, to the proven stop or the cap.
    stop: Vec<QuiesceProgress>,
    /// The reads ended by the turns between those closes and by two turns after the last, and the
    /// custody after them.
    stop_ended: Vec<ReadStatus>,
    released: Custody,
}

fn custody(
    storage: &Storage<TestPlatform>,
    buffers: &BufferArena<TestPlatform>,
    dev: &Device<'_, '_>,
    slot: usize,
) -> Custody {
    let table = dev.volume.table_report();
    Custody {
        refs: refs(storage, slot),
        free: buffers.report(PoolKind::ReadResponse).free,
        device: dev.control.outstanding(),
        table: (table.pending, table.abandoned),
    }
}

/// Ticks the device and polls the volume at the device clock `turns` times, one controller round
/// each, and returns each read's end.
fn turns(dev: &mut Device<'_, '_>, turns: usize) -> Vec<ReadStatus> {
    let mut out = Vec::with_capacity(16);
    let mut ended = Vec::new();
    for _ in 0..turns {
        let mut tick = || dev.control.tick(64);
        let mut poll = || {
            let _ = dev.volume.poll_storage(dev.control.now(), &mut out);
        };
        round(&mut [
            Act::new(Actor::Disk(0), &mut tick),
            Act::new(Actor::Volume(0), &mut poll),
        ]);
        ended.extend(out.drain(..).filter_map(|event| match event {
            ReadEvent::Done { status, .. } => Some(status),
            ReadEvent::Chunk { .. } => None,
        }));
    }
    ended
}

/// Publishes the object and starts the read. With a `class`, the device omits the read command's
/// completion in that class and its clock advances to the deadline; without one, the read is driven
/// to its end. The run then closes under each quiesce mode in turn.
fn run(class: Option<Omission>) -> Seen {
    let storage = wide(2, 8);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let payload = bytes(PAYLOAD, 5);
    let lease = published(&storage, &mut dev, &key(1), 0, &payload);
    let slot = lease.id().slot_index();
    let before = custody(&storage, &buffers, &dev, slot);
    let op = dev.volume.read(lease.duplicate(), DEADLINE).ok();
    let token = last_read(&dev.control).filter(|_| op.is_some());
    let reading = custody(&storage, &buffers, &dev, slot);
    let (ended, exact) = match (op, token, class) {
        (Some(_), Some(token), Some(class)) => {
            dev.control.fault(token, Fault::Omit(class));
            dev.control.advance_to(DEADLINE);
            (turns(&mut dev, 8), None)
        }
        (Some(op), _, None) => {
            let delivered = drive(&mut dev.volume, &dev.control, op);
            (vec![delivered.status], Some(delivered.bytes == payload))
        }
        _ => (Vec::new(), None),
    };
    let omission_recorded = match (token, class) {
        (Some(token), Some(class)) => dev.control.omitted() == [(token, class)],
        _ => dev.control.omitted().is_empty(),
    };
    let held = custody(&storage, &buffers, &dev, slot);
    let mut close = |mode| {
        dev.control.set_quiesce(mode);
        let progress = dev.volume.close();
        let ended = turns(&mut dev, 2);
        Close {
            progress,
            ended,
            custody: custody(&storage, &buffers, &dev, slot),
        }
    };
    let pending = close(QuiesceMode::AllReturned);
    let failed = close(QuiesceMode::Failed(Some(CODE)));
    dev.control.set_quiesce(QuiesceMode::Reset);
    let (mut stop, mut stop_ended) = (Vec::new(), Vec::new());
    while stop.len() < STOP_CAP {
        let progress = dev.volume.close();
        stop.push(progress);
        if matches!(progress, QuiesceProgress::Quiesced(_)) {
            break;
        }
        stop_ended.extend(turns(&mut dev, 1));
    }
    stop_ended.extend(turns(&mut dev, 2));
    let released = custody(&storage, &buffers, &dev, slot);
    drop(lease);
    Seen {
        before,
        reading,
        omission_recorded,
        ended,
        exact,
        held,
        pending,
        failed,
        stop,
        stop_ended,
        released,
    }
}

#[unit_fixture]
/// The failed premises of `seen` as lines, each starting with `premise:`.
fn premises(seen: &Seen) -> Vec<String> {
    let mut faults = Vec::new();
    let mut premise = |holds: bool, what: &str| {
        if !holds {
            faults.push(format!("premise: {what}"));
        }
    };
    premise(
        seen.before.device == 0 && seen.before.table == (0, 0),
        "the published object leaves no command on the device or in the table",
    );
    premise(
        seen.reading.refs == seen.before.refs + 1,
        "the read takes one right on the slot",
    );
    premise(
        seen.reading.free + 1 == seen.before.free,
        "the read takes one read-response buffer",
    );
    premise(
        seen.reading.device == 1 && seen.reading.table == (1, 0),
        "the read puts one pending command on the device",
    );
    premise(
        seen.omission_recorded,
        "the device records the omission of the read's command alone, or none without the fault",
    );
    faults
}

#[unit_fixture]
/// The history for one class of omission.
fn judge_omission(class: Omission) {
    let seen = run(Some(class));
    let faults = premises(&seen);
    assert!(faults.is_empty(), "{class:?} {faults:#?}\n{seen:#?}");
    assert_eq!(
        seen.ended,
        [ReadStatus::TimedOut],
        "{class:?}: the omitted read did not end TimedOut once at its deadline: {seen:#?}"
    );
    assert_eq!(
        (seen.held.refs, seen.held.free, seen.held.device),
        (seen.reading.refs, seen.reading.free, 1),
        "{class:?}: the deadline released the read's right, buffer or command: {seen:#?}"
    );
    assert_eq!(
        seen.held.table.0 + seen.held.table.1,
        1,
        "{class:?}: the table dropped the omitted command at the deadline: {seen:#?}"
    );
    assert_eq!(
        seen.pending,
        Close {
            progress: QuiesceProgress::Draining { outstanding: 1 },
            ended: Vec::new(),
            custody: seen.held,
        },
        "{class:?}: a Pending quiesce did not wait on the omitted command with its custody held: {seen:#?}"
    );
    assert_eq!(
        seen.failed,
        Close {
            progress: QuiesceProgress::Unproven {
                outstanding: 1,
                code: Some(CODE),
            },
            ended: Vec::new(),
            custody: seen.held,
        },
        "{class:?}: a Failed quiesce did not wait on the omitted command with its custody held: {seen:#?}"
    );
    assert_eq!(
        seen.stop.last(),
        Some(&QuiesceProgress::Quiesced(Quiesced::DeviceStopped)),
        "{class:?}: the reset did not prove the stop: {seen:#?}"
    );
    assert_eq!(
        seen.stop_ended,
        [],
        "{class:?}: the read ended a second time: {seen:#?}"
    );
    assert_eq!(
        seen.released,
        Custody {
            refs: seen.before.refs,
            free: seen.before.free,
            device: 0,
            table: (0, 0),
        },
        "{class:?}: the proven stop did not release the read's right and buffer: {seen:#?}"
    );
}

/// A read whose completion the device omits as an episode ends `TimedOut` at its deadline with its
/// right, buffer and command held; a `Pending` and a `Failed` quiesce each leave them held; the
/// reset proves the stop and releases both.
#[test]
fn an_omitted_read_keeps_its_right_and_buffer_through_pending_and_failed_closes_until_the_reset() {
    judge_omission(Omission::Episode);
}

/// The same history for an omission the device classes as hostile.
#[test]
fn a_hostile_omission_keeps_the_same_custody_until_the_reset() {
    judge_omission(Omission::Hostile);
}

/// The same steps without the fault: the read completes with the published bytes before its
/// deadline and holds nothing after its `Done`, and the first close reports that every command
/// returned.
#[test]
fn without_the_omission_the_read_completes_and_holds_nothing_after_its_done() {
    let seen = run(None);
    let faults = premises(&seen);
    assert!(faults.is_empty(), "{faults:#?}\n{seen:#?}");
    assert_eq!(seen.ended, [ReadStatus::Complete], "{seen:#?}");
    assert_eq!(seen.exact, Some(true), "{seen:#?}");
    assert_eq!(
        seen.held, seen.before,
        "the completed read kept custody after its Done: {seen:#?}"
    );
    assert_eq!(
        seen.pending,
        Close {
            progress: QuiesceProgress::Quiesced(Quiesced::AllReturned),
            ended: Vec::new(),
            custody: seen.before,
        },
        "{seen:#?}"
    );
    assert_eq!(seen.failed, seen.pending, "{seen:#?}");
    assert_eq!(
        seen.stop,
        [QuiesceProgress::Quiesced(Quiesced::AllReturned)],
        "{seen:#?}"
    );
    assert_eq!(seen.stop_ended, [], "{seen:#?}");
    assert_eq!(seen.released, seen.before, "{seen:#?}");
}
