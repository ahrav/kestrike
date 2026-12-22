//! A device return that names another incarnation leaves a device-held buffer out of reuse. A
//! read buffer whose handle dropped while a device holds one reference to it stays out of the
//! pool's free stack until that reference returns. A raw return (`BufferArena::nic_return`)
//! that names another incarnation of the same index names no live reference: the pool counts it
//! mismatched and changes nothing, so no acquire hands the buffer out while the device still
//! holds its incarnation. The oracle's rule for it is "a resource was reused while a custodian
//! held an earlier incarnation".
//!
//! A run acquires one buffer of a four-buffer read pool, detaches one device reference from it
//! (`source(..).hold().into_raw()`) and drops the handle. The device then returns the next
//! incarnation of that index, which it never held. The run acquires every buffer the pool hands
//! out, returns them, makes the true return and acquires every buffer again. The rows are built
//! from what production answered: each take and release by the owner under the `(index,
//! incarnation)` the handle names, the device's take, each device return under the identity it
//! named, and the pool's held and mismatched counts. The pool is reported only after the
//! buffers acquired behind the stale return are recorded, so a buffer handed out under a new
//! incarnation while the device holds the earlier one is judged as a reuse.
//!
//! The judgment is the oracle's verdict over those rows, Custody and Resources. A run also
//! keeps the return's answers, the identities each round of acquires handed out and the pool's
//! reports. The contrast runs the same steps without the stale return and is judged the same
//! way.

use super::device::{BufferArena, BufferPoolReport, PoolKind};
use super::oracle_custody_tests::buffer;
use super::owner_fixture::arena;
use super::test_platform::TestPlatform;
use crate::oracle::{
    Checkpoint, Custodian, Obligation, Recorder, ReportKind, ReportState, ResourceKind, Verdict,
    check,
};

const READ: PoolKind = PoolKind::ReadResponse;
/// Read buffers of the pool.
const COUNT: u32 = 4;

struct Run {
    verdict: Verdict,
    /// The buffer the device holds a reference to, as its handle named it.
    held: (u32, u64),
    /// The pool once the handle dropped with the device's reference out.
    detached: BufferPoolReport,
    /// What the return naming the next incarnation answered; `None` for the run that makes none.
    stale: Option<bool>,
    /// The pool after the stale return, before any acquire.
    after_stale: BufferPoolReport,
    /// The buffers the pool handed out while the device held its reference.
    while_held: Vec<(u32, u64)>,
    /// What the return naming the held incarnation answered.
    matched: bool,
    /// The buffers the pool handed out after the true return.
    after_return: Vec<(u32, u64)>,
    last: BufferPoolReport,
}

/// Records the pool's held and mismatched counts as production reports them.
fn report(rec: &mut Recorder, arena: &BufferArena<TestPlatform>) {
    let report = arena.report(READ);
    let held = report.count - report.free - report.retired;
    rec.report(
        ResourceKind::Buffer,
        ReportKind::Pool,
        ReportState::Value(u64::from(held)),
    );
    rec.report(
        ResourceKind::Buffer,
        ReportKind::Mismatched,
        ReportState::Value(report.mismatched),
    );
}

/// Acquires read buffers until the pool refuses, recording each take, then reports the pool, drops the
/// handles, recording each release, and reports the pool again. Returns the identities handed out.
fn acquire_all(rec: &mut Recorder, arena: &BufferArena<TestPlatform>) -> Vec<(u32, u64)> {
    let mut handles = Vec::new();
    for _ in 0..=COUNT {
        let Ok(handle) = arena.acquire(READ) else {
            break;
        };
        rec.take(buffer(handle.identity()), Custodian::Owner, None);
        handles.push(handle);
    }
    report(rec, arena);
    let identities: Vec<_> = handles.iter().map(|handle| handle.identity()).collect();
    for handle in handles {
        let identity = handle.identity();
        drop(handle);
        rec.release(buffer(identity), Custodian::Owner);
    }
    report(rec, arena);
    identities
}

/// Hands one buffer's reference to the device and drops its handle; when `stale`, the device first returns
/// the next incarnation of that index. Then the pool is acquired whole, the true return is made, and the
/// pool is acquired whole again.
fn run(stale: bool) -> Run {
    let arena = arena(COUNT);
    let mut rec = Recorder::new(1);
    let handle = arena.acquire(READ).expect("a free buffer");
    let held = handle.identity();
    rec.take(buffer(held), Custodian::Owner, None);
    let (kind, index, incarnation) = handle
        .source(0..16)
        .expect("a source range")
        .hold()
        .expect("a device reference")
        .into_raw();
    assert_eq!(
        (kind, index, incarnation),
        (READ, held.0, held.1),
        "premise: the reference names the handle's buffer"
    );
    rec.take(buffer(held), Custodian::Nic, None);
    drop(handle);
    rec.release(buffer(held), Custodian::Owner);
    report(&mut rec, &arena);
    let detached = arena.report(READ);

    let answered = stale.then(|| {
        let named = incarnation + 1;
        // SAFETY: the device holds one reference, to `incarnation`; `named` is another incarnation and names no live reference.
        let answered = unsafe { arena.nic_return(READ, index, named) };
        rec.release(buffer((index, named)), Custodian::Nic);
        answered
    });
    let after_stale = arena.report(READ);
    let while_held = acquire_all(&mut rec, &arena);

    // SAFETY: the one live reference, detached once with `into_raw` above, returns here once.
    let matched = unsafe { arena.nic_return(READ, index, incarnation) };
    rec.release(buffer(held), Custodian::Nic);
    report(&mut rec, &arena);
    let after_return = acquire_all(&mut rec, &arena);
    rec.checkpoint(Checkpoint::Released);
    Run {
        verdict: check(&rec.finish()),
        held,
        detached,
        stale: answered,
        after_stale,
        while_held,
        matched,
        after_return,
        last: arena.report(READ),
    }
}

#[unit_fixture]
/// The oracle passes Custody and Resources over the rows of `run`.
fn judge(run: &Run) {
    assert_eq!(
        run.verdict.violated(),
        None,
        "the oracle judges the recorded history: the device held {:?}, the pool handed out {:?} meanwhile",
        run.held,
        run.while_held
    );
    assert!(
        run.verdict
            .satisfies(&[Obligation::Custody, Obligation::Resources]),
        "the oracle passes Custody and Resources: {:?}",
        run.verdict
    );
}

#[unit_fixture]
/// What both runs see once the true return is made: it matches, and the pool then hands out every buffer,
/// the returned one under its next incarnation.
fn returned_whole(run: &Run) {
    assert!(
        run.matched,
        "the return naming the held incarnation matches"
    );
    assert_eq!(
        run.after_return.len(),
        COUNT as usize,
        "after the true return the pool hands out every buffer: {:?}",
        run.after_return
    );
    assert!(
        run.after_return.contains(&(run.held.0, run.held.1 + 1)),
        "the returned buffer comes back as its next incarnation: {:?}",
        run.after_return
    );
    assert_eq!(
        (run.last.free, run.last.nic_held),
        (COUNT, 0),
        "the pool ends whole"
    );
}

/// A device return that names another incarnation of a device-held buffer is refused and counted, and no
/// acquire hands the buffer out until the true return.
#[test]
fn a_return_naming_another_incarnation_leaves_the_held_buffer_out_of_reuse() {
    let run = run(true);
    assert_eq!(
        (
            run.detached.free,
            run.detached.nic_held,
            run.detached.mismatched
        ),
        (COUNT - 1, 1, 0),
        "premise: the dropped handle left its buffer held by the device alone"
    );
    judge(&run);
    assert_eq!(run.stale, Some(false), "the stale return is refused");
    assert_eq!(
        (
            run.after_stale.free,
            run.after_stale.nic_held,
            run.after_stale.mismatched
        ),
        (COUNT - 1, 1, 1),
        "the stale return is counted and frees nothing"
    );
    assert_eq!(
        run.while_held.len(),
        COUNT as usize - 1,
        "the pool hands out the other buffers only: {:?}",
        run.while_held
    );
    assert!(
        run.while_held.iter().all(|&(index, _)| index != run.held.0),
        "no acquire hands out the device-held buffer: {:?}",
        run.while_held
    );
    returned_whole(&run);
    assert_eq!(run.last.mismatched, 1, "one return matched nothing");
}

/// The contrast: the same steps with no stale return. The device-held buffer stays out of reuse until its
/// true return, and nothing is counted mismatched.
#[test]
fn with_no_stale_return_the_held_buffer_returns_once() {
    let run = run(false);
    assert_eq!(
        (
            run.detached.free,
            run.detached.nic_held,
            run.detached.mismatched
        ),
        (COUNT - 1, 1, 0),
        "premise: the dropped handle left its buffer held by the device alone"
    );
    judge(&run);
    assert_eq!(run.stale, None, "premise: this run makes no stale return");
    assert_eq!(
        (
            run.after_stale.free,
            run.after_stale.nic_held,
            run.after_stale.mismatched
        ),
        (COUNT - 1, 1, 0),
        "nothing changed before the acquires"
    );
    assert_eq!(
        run.while_held.len(),
        COUNT as usize - 1,
        "the pool hands out the other buffers only: {:?}",
        run.while_held
    );
    assert!(
        run.while_held.iter().all(|&(index, _)| index != run.held.0),
        "no acquire hands out the device-held buffer: {:?}",
        run.while_held
    );
    returned_whole(&run);
    assert_eq!(run.last.mismatched, 0, "every return matched");
}
