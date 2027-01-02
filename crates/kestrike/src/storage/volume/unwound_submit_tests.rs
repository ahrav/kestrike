//! A read whose driver submit unwound, until the stop is proven, and a write whose driver submit unwound,
//! through a close that proves no stop.
//!
//! "A read or write whose driver submit unwound stays counted until a proven stop, so its
//! right is never released while the device may still touch the extent." The write's half on a volume whose
//! first `close` proves the stop is
//! `lifecycle_tests::an_unwound_write_submit_keeps_its_sets_right_until_the_proven_stop`.
//!
//! The read runs publish an object and read it through a duplicate of the publisher's lease, so the read's
//! right is one count of the object's slot above the anchor and the lease. The first submit's driver call
//! unwinds inside `read`. Through four ticks on the lost volume, and through one more after a `close` that
//! proves no stop, with the deadline never reached, the read must stay undrained, keep its right and get no
//! `Done`. After the proven stop the first tick must deliver one `Done`, `Lost`, drain the read and release
//! its right, and later ticks must deliver nothing; `release` in the tick's place must release the right as
//! well.
//!
//! The twin runs the same steps without the unwind: the read ends `Complete` within the four ticks, and the
//! volume is never lost.
//!
//! The write run begins a set of two commands' units, holds the command of its first half at the device,
//! unwinds the submit of its second half and closes the volume while the device answers the quiesce as
//! pending and goes on executing. It then lets the first command complete, so a tick applies a terminal on
//! the closed volume: the set must still count the unwound command and its units, must not have failed, must
//! keep its right and must not read ready.
//!
//! The last run unwinds a write's submit behind the driver's acceptance, at the loss query that the table makes of
//! a command that the device holds. The device writes and ends it, no token maps that end, and the close then
//! proves that every command came back with no reset of the device.
//!
//! Each run decides its readings into values, releases the volume and lets the fixtures go, and asserts
//! afterwards.

use std::panic::{AssertUnwindSafe, catch_unwind};

use super::super::device::sim::{QuiesceMode, Unwind};
use super::super::device::{Operation, PoolKind, QuiesceProgress, Quiesced};
use super::super::grace_tests::refs;
use super::super::publication_tests::publish;
use super::super::publish_tests::key;
use super::super::volume_fixture::{Device, arena_with};
use super::journal_tests::storage_with;
use super::lifecycle_tests::{dones, step};
use super::volume_tests::{
    TICK, TestVolume, arena, attach, last_submitted, storage, write, write_set,
};
use super::{ReadOp, ReadStatus};

/// Ticks a run makes in one stretch: a read run before its first `close` and again past the proven stop, the
/// write run on its closed volume.
const TICKS: usize = 4;

/// What follows the proven stop: one tick, or `release` with no tick before it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Stop {
    Tick,
    Release,
}

/// The `Done` events some ticks pushed.
type Dones = Vec<(ReadOp, ReadStatus)>;

/// What one read run read.
#[derive(Debug)]
struct ReadRun {
    /// The slot's count before the read: the anchor and the publisher's lease.
    base: usize,
    /// `read` unwound, and the volume was lost when it returned.
    unwound: bool,
    lost: bool,
    /// Reads live after the call, and the live record's handle with whether its submit unwound.
    live: u32,
    op: Option<(ReadOp, bool)>,
    /// The slot's count after the call.
    held: usize,
    /// After each tick before the first `close`: whether the read is drained, and the slot's count.
    ticked: Vec<(bool, usize)>,
    /// The `Done` events of those ticks.
    early: Vec<(ReadOp, ReadStatus)>,
    /// What `close` answered while the device proved nothing.
    unproven: QuiesceProgress,
    /// The tick after that close: its `Done` events, whether the read is drained and the slot's count.
    closed: (Dones, bool, usize),
    /// What `close` answered after the reset.
    proof: QuiesceProgress,
    /// The first tick past the proven stop: its `Done` events, whether the read is drained and the count.
    stopped: Option<(Dones, bool, usize)>,
    /// The `Done` events of four further ticks.
    later: Vec<(ReadOp, ReadStatus)>,
    /// What `release` answered.
    released: Option<Quiesced>,
    /// The slot's count after `release`.
    right: usize,
}

/// Publishes an object, reads it through a duplicate of the lease with a first submit whose driver call
/// unwinds when `fault`, ticks, closes while the device proves nothing, ticks once, resets the device, closes
/// again and ends as `stop` says.
fn read_run(fault: bool, stop: Stop) -> ReadRun {
    let storage = storage_with(|_| {});
    let buffers = arena_with(4, 5);
    let mut dev = Device::new(&storage, &buffers);
    let lease = publish(&storage, &mut dev, &key(1), &[1; 20]).expect("published");
    let Device {
        mut volume,
        control,
    } = dev;
    let slot = lease.id().slot_index();
    let base = refs(&storage, slot);
    if fault {
        control.unwind_next(Some(Unwind::Submit));
    }
    let unwound = catch_unwind(AssertUnwindSafe(|| {
        volume
            .read(lease.duplicate(), u64::MAX)
            .map(|_| ())
            .map_err(|refused| refused.refusal)
    }))
    .is_err();
    control.unwind_next(None);
    let lost = volume.is_lost();
    let live = volume.reads.live();
    let op = (0..volume.reads.len()).find_map(|slot| {
        volume
            .reads
            .slot_mut(slot)
            .map(|(generation, record)| (ReadOp { slot, generation }, record.unmapped))
    });
    let held = refs(&storage, slot);
    let drained = |volume: &TestVolume<'_, '_>| op.is_none_or(|(op, _)| volume.read_drained(op));
    let mut out = Vec::with_capacity(8);
    let mut ticked = Vec::new();
    let mut early = Vec::new();
    for _ in 0..TICKS {
        step(&mut volume, &control, 0, &mut out);
        early.extend(dones(&mut out));
        ticked.push((drained(&volume), refs(&storage, slot)));
    }
    control.set_quiesce(QuiesceMode::Unproven);
    let unproven = volume.close();
    step(&mut volume, &control, 0, &mut out);
    let closed = (dones(&mut out), drained(&volume), refs(&storage, slot));
    control.set_quiesce(QuiesceMode::Reset);
    let proof = volume.close();
    let mut later = Vec::new();
    let stopped = (stop == Stop::Tick).then(|| {
        step(&mut volume, &control, 0, &mut out);
        let ended = dones(&mut out);
        let after = (drained(&volume), refs(&storage, slot));
        for _ in 0..TICKS {
            step(&mut volume, &control, 0, &mut out);
            later.extend(dones(&mut out));
        }
        (ended, after.0, after.1)
    });
    drop(out);
    let released = volume.release().ok();
    let right = refs(&storage, slot);
    drop(lease);
    ReadRun {
        base,
        unwound,
        lost,
        live,
        op,
        held,
        ticked,
        early,
        unproven,
        closed,
        proof,
        stopped,
        later,
        released,
        right,
    }
}

/// Checks one faulted read run.
fn check_read(stop: Stop) {
    let run = read_run(true, stop);
    assert_eq!(
        (
            run.unwound,
            run.lost,
            run.live,
            run.op.map(|(_, unmapped)| unmapped),
            run.held,
            matches!(run.unproven, QuiesceProgress::Quiesced(_)),
            run.proof
        ),
        (
            true,
            true,
            1,
            Some(true),
            run.base + 1,
            false,
            QuiesceProgress::Quiesced(Quiesced::DeviceStopped)
        ),
        "premise: the read's first submit unwound, lost the volume and left the read admitted with its right, the close before the reset proved no stop, and the reset proved the stop: {run:?}"
    );
    let op = run
        .op
        .map(|(op, _)| op)
        .expect("the premise holds a record");
    let mut faults = Vec::new();
    for (tick, read) in run.ticked.iter().enumerate() {
        if *read != (false, run.base + 1) {
            faults.push(format!(
                "tick {tick} on the lost volume: drained and count {read:?}, not undrained with the right"
            ));
        }
    }
    if !run.early.is_empty() {
        faults.push(format!(
            "a Done before the proven stop, with the deadline not reached: {:?}",
            run.early
        ));
    }
    if run.closed != (vec![], false, run.base + 1) {
        faults.push(format!(
            "the tick after a close that proved no stop: Done events, drained and count {:?}, not undrained with the right and no Done",
            run.closed
        ));
    }
    match (stop, &run.stopped) {
        (Stop::Tick, Some((ended, drained, count))) => {
            if *ended != [(op, ReadStatus::Lost)] || !*drained || *count != run.base {
                faults.push(format!(
                    "the first tick after the proven stop delivered {ended:?}, drained {drained}, count {count}"
                ));
            }
            if !run.later.is_empty() {
                faults.push(format!("a second Done: {:?}", run.later));
            }
        }
        (Stop::Release, None) => {}
        other => faults.push(format!("the run did not end as asked: {other:?}")),
    }
    if run.released != Some(Quiesced::DeviceStopped) || run.right != run.base {
        faults.push(format!(
            "release answered {:?} and the slot's count is {}",
            run.released, run.right
        ));
    }
    assert!(
        faults.is_empty(),
        "a read whose driver submit unwound stays counted, with its right, until the proven stop: {faults:#?}\n{run:?}"
    );
}

/// A read whose first submit unwound is not drained, keeps its right and gets no `Done` through four ticks
/// on the lost volume and one more after a close that proves no stop; the first tick after the proven stop
/// ends it `Lost` once and releases the right.
#[test]
fn an_unwound_read_submit_stays_held_with_its_right_until_the_proven_stop() {
    check_read(Stop::Tick);
}

/// `release` right after the proven stop, with no tick between, releases the read's right as well.
#[test]
fn release_after_the_proven_stop_releases_an_unwound_read_submits_right() {
    check_read(Stop::Release);
}

/// The twin: the same read without the unwind ends `Complete` within the four ticks, drained, with its
/// right released, and the volume is not lost.
#[test]
fn the_same_read_without_the_unwind_ends_complete() {
    let run = read_run(false, Stop::Tick);
    let op = run.op.map(|(op, _)| op);
    assert_eq!(
        (
            run.unwound,
            run.lost,
            run.op.map(|(_, unmapped)| unmapped),
            run.held,
            run.early.as_slice(),
            run.ticked.last().copied(),
        ),
        (
            false,
            false,
            Some(false),
            run.base + 1,
            op.map(|op| (op, ReadStatus::Complete)).as_slice(),
            Some((true, run.base)),
        ),
        "the read is admitted with its right, ends Complete once, drains and releases the right: {run:?}"
    );
}

/// A write set's outstanding commands, outstanding units and completed units, whether it failed, and its
/// slot's count.
type Counted = (u32, u32, u32, bool, usize);

/// What the write run read.
#[derive(Debug)]
struct WriteRun {
    /// The set's second submit unwound, and the volume was lost when it returned.
    unwound: bool,
    lost: bool,
    /// The set after that submit.
    submitted: Option<Counted>,
    /// What `close` answered while the device went on executing and proved nothing.
    unproven: QuiesceProgress,
    /// The set after four ticks on the closed volume, with the first command free to complete.
    closed: Option<Counted>,
    /// Whether the set reads ready there.
    ready: Option<bool>,
    /// What `release` answered after the reset.
    released: Option<Quiesced>,
}

/// Begins a set of eight units, which two commands tile as a fill's do: four units at unit 0 and four at
/// unit 4. Holds the first command at the device, submits the second with a driver call that unwinds, closes
/// while the device answers the quiesce as pending and goes on executing, releases the first command and
/// ticks. The reset after the readings proves the stop, and the volume is released.
fn write_run() -> WriteRun {
    let storage = storage(1);
    let arena = arena();
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let (reservation, set) = write_set(&storage, &mut volume, 8);
    let slot = reservation.id().slot_index();
    let buffer = arena.acquire(PoolKind::ReceiveWrite).expect("free");
    write(&mut volume, set, buffer, 0).expect("submitted");
    let first = last_submitted(&control);
    control.hold(first);
    control.unwind_next(Some(Unwind::Submit));
    let buffer = arena.acquire(PoolKind::ReceiveWrite).expect("free");
    let unwound = catch_unwind(AssertUnwindSafe(|| volume.write_at(set, buffer, 4))).is_err();
    control.unwind_next(None);
    let lost = volume.is_lost();
    let counted = |volume: &TestVolume<'_, '_>| {
        volume.write_progress(set).map(|progress| {
            (
                progress.outstanding_commands,
                progress.outstanding_units,
                progress.completed_units,
                progress.failed,
                refs(&storage, slot),
            )
        })
    };
    let submitted = counted(&volume);
    control.set_quiesce(QuiesceMode::AllReturned);
    let unproven = volume.close();
    control.release(first);
    let mut out = Vec::with_capacity(8);
    for _ in 0..TICKS {
        step(&mut volume, &control, 0, &mut out);
    }
    let closed = counted(&volume);
    let ready = volume
        .write_progress(set)
        .map(|progress| progress.is_ready());
    control.set_quiesce(QuiesceMode::Reset);
    drop(out);
    let released = volume.release().ok();
    drop(reservation);
    WriteRun {
        unwound,
        lost,
        submitted,
        unproven,
        closed,
        ready,
        released,
    }
}

/// A write whose submit unwound stays counted, with its units and its set's right, on a volume whose close
/// proved no stop: a tick that applies the terminal of the set's first command there neither fails the set
/// nor releases the right, and the set, half its units completed, does not read ready.
#[test]
fn an_unwound_write_submit_stays_counted_with_its_right_through_a_close_that_proves_no_stop() {
    let run = write_run();
    assert_eq!(
        (
            run.unwound,
            run.lost,
            run.submitted,
            matches!(run.unproven, QuiesceProgress::Quiesced(_)),
        ),
        (true, true, Some((2, 8, 0, false, 1)), false),
        "premise: the set's second submit unwound and lost the volume with both commands and their eight units counted under the set's one right, and the close proved no stop: {run:?}"
    );
    assert_eq!(
        run.released,
        Some(Quiesced::DeviceStopped),
        "premise: the reset after the readings proved the stop and the volume released: {run:?}"
    );
    assert_eq!(
        (run.closed, run.ready),
        (Some((1, 4, 4, false, 1)), Some(false)),
        "the first command's terminal applied on the closed volume, and the unwound command alone stays counted, with its four units, in an unfailed set that keeps its right and does not read ready: {run:?}"
    );
}

/// A write that the device took and ended, whose submit unwound behind the acceptance, keeps its set's right until
/// the close proves the stop, here with no reset. The first tick behind that proof fails the set, credits none of
/// its units and releases the right.
#[test]
fn a_write_whose_submit_unwound_behind_its_acceptance_ends_failed_with_no_unit_behind_a_stop_without_a_reset()
 {
    let run = |skips: usize| {
        let storage = storage(1);
        let arena = arena();
        let (mut volume, control) = attach(&storage, &arena, TICK);
        let (reservation, set) = write_set(&storage, &mut volume, 4);
        let slot = reservation.id().slot_index();
        let buffer = arena.acquire(PoolKind::ReceiveWrite).expect("free");
        control.unwind_after(skips, Some(Unwind::LossQuery));
        let unwound = catch_unwind(AssertUnwindSafe(|| volume.write_at(set, buffer, 0))).is_err();
        let scripted = control.scripted_unwind().0.is_none();
        control.unwind_next(None);
        let met = unwound && scripted && control.accepted(Operation::Write) == 1;
        let counted = |volume: &TestVolume<'_, '_>| {
            let progress = volume.write_progress(set).expect("a live set");
            (
                progress.outstanding_commands,
                progress.completed_units,
                progress.failed,
                refs(&storage, slot),
            )
        };
        if met {
            let held = (1, 0, false, 1);
            assert_eq!(counted(&volume), held, "behind the unwound submit");
            let mut out = Vec::with_capacity(8);
            for _ in 0..TICKS {
                step(&mut volume, &control, 0, &mut out);
            }
            assert_eq!(counted(&volume), held, "behind the command's own end");
            assert_eq!(
                (volume.close(), control.stopped()),
                (QuiesceProgress::Quiesced(Quiesced::AllReturned), false),
                "premise: every command came back, and the device was not reset"
            );
            assert_eq!(
                (control.delivered(Operation::Write), counted(&volume)),
                (1, held),
                "behind the close: the write's own end is delivered, and no tick has read the proof yet"
            );
            step(&mut volume, &control, 0, &mut out);
            assert_eq!(counted(&volume), (0, 0, true, 0), "behind the proven stop");
        } else {
            control.set_quiesce(QuiesceMode::Reset);
        }
        drop(volume.release());
        drop(reservation);
        met
    };
    assert!(
        (0..8).any(run),
        "premise: a loss query behind the acceptance unwinds"
    );
}
