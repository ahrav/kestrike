//! A read whose driver submit unwound, until the stop is proven.
//!
//! "A read or write whose driver submit unwound stays counted until a proven stop, so its
//! right is never released while the device may still touch the extent." The write's half is
//! `lifecycle_tests::an_unwound_write_submit_keeps_its_sets_right_until_the_proven_stop`.
//!
//! The read runs publish an object and read it through a duplicate of the publisher's lease, so the read's
//! right is one count of the object's slot above the anchor and the lease. The first submit's driver call
//! unwinds inside `read`. Through four ticks on the lost volume, with the deadline never reached, the read
//! must stay undrained, keep its right and get no `Done`. After the proven stop the first tick must deliver
//! one `Done`, `Lost`, drain the read and release its right, and later ticks must deliver nothing; `release`
//! in the tick's place must release the right as well.
//!
//! The twin runs the same steps without the unwind: the read ends `Complete` within the four ticks, and the
//! volume is never lost.
//!
//! Each run decides its readings into values, releases the volume and lets the fixtures go, and asserts
//! afterwards.

use std::panic::{AssertUnwindSafe, catch_unwind};

use super::super::device::sim::{QuiesceMode, Unwind};
use super::super::device::{QuiesceProgress, Quiesced};
use super::super::grace_tests::refs;
use super::super::publication_tests::publish;
use super::super::publish_tests::key;
use super::super::volume_fixture::{Device, arena_with};
use super::journal_tests::storage_with;
use super::lifecycle_tests::{dones, step};
use super::{ReadOp, ReadStatus};

/// Ticks each run makes on the volume between the submit and the device's reset.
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
    /// After each tick before the reset: whether the read is drained, and the slot's count.
    ticked: Vec<(bool, usize)>,
    /// The `Done` events of those ticks.
    early: Vec<(ReadOp, ReadStatus)>,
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
/// unwinds when `fault`, ticks, resets the device, closes and ends as `stop` says.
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
    let drained = |volume: &super::volume_tests::TestVolume<'_, '_>| {
        op.is_none_or(|(op, _)| volume.read_drained(op))
    };
    let mut out = Vec::with_capacity(8);
    let mut ticked = Vec::new();
    let mut early = Vec::new();
    for _ in 0..TICKS {
        step(&mut volume, &control, 0, &mut out);
        early.extend(dones(&mut out));
        ticked.push((drained(&volume), refs(&storage, slot)));
    }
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
            run.proof
        ),
        (
            true,
            true,
            1,
            Some(true),
            run.base + 1,
            QuiesceProgress::Quiesced(Quiesced::DeviceStopped)
        ),
        "premise: the read's first submit unwound, lost the volume and left the read admitted with its right, and the reset proved the stop: {run:?}"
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
/// on the lost volume; the first tick after the proven stop ends it `Lost` once and releases the right.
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
