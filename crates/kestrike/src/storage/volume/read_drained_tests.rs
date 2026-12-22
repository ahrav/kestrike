//! `read_drained(op)` is true only once the read's record freed. A delivered `Done` proves no
//! drain: after a cancel or a deadline whose command the device still holds, and after a submit
//! whose driver call unwound, the record lives, so the predicate is false and the read's right
//! on the object's slot is still counted. Each test reads one published object through a lease,
//! so the read holds a right, and reads that right as the slot's count in the live pool.

use std::panic::{AssertUnwindSafe, catch_unwind};

use super::super::device::sim::{QuiesceMode, Unwind, media};
use super::super::lookup_tests::lookup;
use super::super::publication_tests::publish;
use super::super::publish_tests::{key, refs};
use super::super::volume_fixture::{Device, MEDIA, arena_with};
use super::super::{ReadEvent, ReadStatus};
use super::ReadOp;
use super::journal_tests::storage_with;
use super::volume_tests::last_submitted;

/// The time of every tick before a deadline.
const NOW: u64 = 1_000;
/// The deadline of the read that times out.
const DEADLINE: u64 = NOW + 5;

/// One storage whose volume, over a simulated disk, holds one published object, and a lease on that object.
macro_rules! published {
    ($storage:ident, $dev:ident, $lease:ident) => {
        let $storage = storage_with(|_| {});
        let buffers = arena_with(4, 5);
        let mut $dev = Device::over(&$storage, &buffers, media(MEDIA));
        drop(
            publish(&$storage, &mut $dev, &key(1), &[7; 40])
                .expect("premise: the object publishes"),
        );
        let mut reader = $storage.register().expect("premise: a registration");
        let $lease =
            lookup(&mut reader, &key(1), 4).expect("premise: the published object is served");
    };
}

/// One device step and one storage poll at `now`: each event's operation, with the status of a `Done`.
fn tick(dev: &mut Device<'_, '_>, now: u64) -> Vec<(ReadOp, Option<ReadStatus>)> {
    let mut out = Vec::with_capacity(8);
    dev.control.tick(8);
    let _ = dev.volume.poll_storage(now, &mut out);
    out.drain(..)
        .map(|event| match event {
            ReadEvent::Chunk { op, .. } => (op, None),
            ReadEvent::Done { op, status, .. } => (op, Some(status)),
        })
        .collect()
}

/// What one held read showed: the right it took, the tick that delivered its `Done`, the ticks after it while
/// the device held the command, and the ticks after the release up to the drain.
struct Held {
    /// The slot's count before the read, and with the read admitted.
    counts: (usize, usize),
    done: Vec<(ReadOp, Option<ReadStatus>)>,
    /// After the `Done` and after each of four more ticks: events, `read_drained`, the slot's count.
    held: Vec<(usize, bool, usize)>,
    /// Events of the ticks after the release.
    late: usize,
    /// `read_drained` and the slot's count once the terminal applied.
    end: (bool, usize),
    op: ReadOp,
}

#[unit_fixture]
/// Admits a read of the published object, holds its command at the device, ends it by a cancel or by its
/// deadline, and releases the command after four more ticks.
fn held_read(timed_out: bool) -> Held {
    published!(storage, dev, lease);
    let before = refs(&storage, lease.id());
    let deadline = if timed_out { DEADLINE } else { u64::MAX };
    let op = dev
        .volume
        .read(lease.duplicate(), deadline)
        .expect("premise: the read is admitted");
    let token = last_submitted(&dev.control);
    dev.control.hold(token);
    let admitted = refs(&storage, lease.id());
    let (quiet, at) = if timed_out {
        (tick(&mut dev, NOW).len(), DEADLINE)
    } else {
        dev.volume
            .cancel_read(op)
            .expect("premise: the read is live");
        (0, NOW)
    };
    assert_eq!(
        quiet, 0,
        "premise: a held command produces no event before the deadline"
    );
    let done = tick(&mut dev, at);
    let mut held = vec![(0, dev.volume.read_drained(op), refs(&storage, lease.id()))];
    for _ in 0..4 {
        let events = tick(&mut dev, at).len();
        held.push((
            events,
            dev.volume.read_drained(op),
            refs(&storage, lease.id()),
        ));
    }
    dev.control.release(token);
    let mut late = 0;
    for _ in 0..8 {
        if dev.volume.read_drained(op) {
            break;
        }
        late += tick(&mut dev, at).len();
    }
    Held {
        counts: (before, admitted),
        done,
        held,
        late,
        end: (dev.volume.read_drained(op), refs(&storage, lease.id())),
        op,
    }
}

#[unit_fixture]
/// Checks one held read: its `Done` is delivered, it is not drained and its right is still counted.
fn judge(seen: &Held, status: ReadStatus) {
    let (before, admitted) = seen.counts;
    assert_eq!(
        admitted,
        before + 1,
        "premise: the read holds a right on the object's slot"
    );
    assert_eq!(
        seen.done,
        [(seen.op, Some(status))],
        "premise: one tick delivers the read's Done"
    );
    assert_eq!(
        seen.held,
        [(0, false, admitted); 5],
        "after the Done and through every tick while the device holds the command the read is not drained and its right is counted"
    );
    assert_eq!(seen.late, 0, "one Done per read");
    assert_eq!(
        seen.end,
        (true, before),
        "the held command's terminal drains the read and releases its right"
    );
}

/// A read whose only command completes is drained at its `Done`'s tick, with
/// its right released.
#[test]
fn a_read_whose_last_terminal_applied_is_drained() {
    published!(storage, dev, lease);
    let before = refs(&storage, lease.id());
    let op = dev
        .volume
        .read(lease.duplicate(), u64::MAX)
        .expect("premise: the read is admitted");
    let admitted = (dev.volume.read_drained(op), refs(&storage, lease.id()));
    let mut status = None;
    for _ in 0..16 {
        for (of, ended) in tick(&mut dev, NOW) {
            assert_eq!(of, op);
            match ended {
                None => {
                    let _ = dev.volume.grant_read(op);
                }
                Some(ended) => status = Some(ended),
            }
        }
        if status.is_some() {
            break;
        }
    }
    assert_eq!(
        admitted,
        (false, before + 1),
        "an admitted read is not drained and holds a right"
    );
    assert_eq!(
        status,
        Some(ReadStatus::Complete),
        "premise: the read completes"
    );
    assert_eq!(
        (dev.volume.read_drained(op), refs(&storage, lease.id())),
        (true, before),
        "a completed read is drained and its right released"
    );
}

/// After `cancel_read` and the tick that delivers `Done { Cancelled }`, a read whose command the device holds
/// is not drained and keeps its right, until the tick that applies the command's terminal.
#[test]
fn a_cancelled_read_is_not_drained_while_the_device_holds_its_command() {
    judge(&held_read(false), ReadStatus::Cancelled);
}

/// After the tick at its deadline that delivers `Done { TimedOut }`, a read whose command the device holds is
/// not drained and keeps its right, until the tick that applies the command's terminal.
#[test]
fn a_timed_out_read_is_not_drained_while_the_device_holds_its_command() {
    judge(&held_read(true), ReadStatus::TimedOut);
}

/// A read whose first submit unwound in the driver stays admitted: it is not drained and keeps its right
/// through later ticks, and the first tick after the proven stop ends it `Lost`, drains it and releases the
/// right.
#[test]
fn a_read_whose_first_submit_unwound_is_not_drained_until_the_proven_stop() {
    published!(storage, dev, lease);
    let before = refs(&storage, lease.id());
    dev.control.unwind_next(Some(Unwind::Submit));
    let unwound = catch_unwind(AssertUnwindSafe(|| {
        dev.volume.read(lease.duplicate(), u64::MAX).map(|_| ())
    }))
    .is_err();
    dev.control.unwind_next(None);
    let (lost, live) = (dev.volume.is_lost(), dev.volume.reads.live());
    // The unwound call returned no handle; the one live record's slot and generation name the read.
    let op = (0..dev.volume.reads.len()).find_map(|slot| {
        let generation = dev.volume.reads.generation_of(slot)?;
        Some(ReadOp { slot, generation })
    });
    assert!(
        unwound && lost,
        "premise: the first submit unwound and lost the volume"
    );
    assert_eq!(live, 1, "premise: the unwound read stays admitted");
    let op = op.expect("premise: the admitted read has a record");
    let mut through = Vec::new();
    for _ in 0..4 {
        let events = tick(&mut dev, NOW).len();
        through.push((
            events,
            dev.volume.read_drained(op),
            refs(&storage, lease.id()),
        ));
    }
    dev.control.set_quiesce(QuiesceMode::Reset);
    let mut ended = Vec::new();
    for _ in 0..4 {
        let _ = dev.volume.close();
        ended.extend(tick(&mut dev, NOW));
    }
    assert_eq!(
        through,
        [(0, false, before + 1); 4],
        "an unwound submit keeps the read undrained and its right counted through every tick before the proven stop"
    );
    assert_eq!(
        ended,
        [(op, Some(ReadStatus::Lost))],
        "the proven stop ends the read once"
    );
    assert_eq!(
        (dev.volume.read_drained(op), refs(&storage, lease.id())),
        (true, before),
        "the tick after the proven stop drains the read and releases its right"
    );
}
