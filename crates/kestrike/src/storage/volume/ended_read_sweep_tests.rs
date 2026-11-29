//! A read that ended while its command is outstanding keeps its record, and only a sweep visits
//! that record. On a volume over the simulated device two raw reads have their commands held,
//! with deadlines 20 and 30. The first read ends at 20, by its deadline or by a cancel before
//! it, and no later tick delivers another `Done` for it, the sweep at 30 included, which
//! delivers only the second read's `TimedOut`; after both commands are released no `Done`
//! follows and no read record stays live. A third history lets the first read's command return
//! after its `TimedOut` and before the later sweep.
//!
//! Every `Done` of a history passes through `Census::round`, which requires that it names an
//! identity listed in `Volume::minted_reads()` that no earlier `Done` named. Each history's
//! steps that only set the state up are asserted as premises and say so.

use super::super::device::sim::SimControl;
use super::lifecycle_tests::{dones, step};
use super::volume_tests::{
    CHUNK, SESSION, TICK, TestVolume, arena_with, attach, last_submitted, place, record, storage,
};
use super::{ReadEvent, ReadOp, ReadStatus};

/// The census over one history: the identity of every `Done` delivered so far, in order.
#[derive(Default)]
struct Census {
    ended: Vec<ReadOp>,
}

impl Census {
    /// One controller round at `now`, a device step and then one tick, whose `Done`s are each checked
    /// before they are returned: the identity is one the volume minted, and no earlier `Done` named it.
    fn round<'a>(
        &mut self,
        volume: &mut TestVolume<'_, 'a>,
        control: &SimControl,
        now: u64,
        out: &mut Vec<ReadEvent<'a>>,
    ) -> Vec<(ReadOp, ReadStatus)> {
        step(volume, control, now, out);
        let done = dones(out);
        let minted = volume.minted_reads();
        for (op, status) in &done {
            assert!(
                minted.contains(&(op.slot, op.generation)),
                "the tick at {now} delivered a Done ({status:?}) for {op:?}, an identity the volume \
                 never minted; minted {minted:?}"
            );
            assert!(
                !self.ended.contains(op),
                "the tick at {now} delivered a second Done ({status:?}) for {op:?}; the earlier \
                 Dones named {:?}",
                self.ended
            );
            self.ended.push(*op);
        }
        done
    }
}

/// Two reads are held at the device with deadlines 20 and 30. The first ends `TimedOut` at
/// 20 and keeps its record, since its command is outstanding. The tick at 30 sweeps every live record: it
/// ends the second read and delivers nothing more for the first, whose deadline it also finds passed.
#[test]
fn a_timed_out_read_with_its_command_held_gets_no_second_done_at_the_sweep_of_a_later_deadline() {
    let storage = storage(2);
    let arena = arena_with(4, 4);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let (first, second) = (
        record(0, 0, CHUNK, SESSION, 30),
        record(16, 0, CHUNK, SESSION, 31),
    );
    place(&storage, &control, &first);
    place(&storage, &control, &second);
    let early = volume
        .read_raw(&first.read, 20)
        .expect("premise: the first read is admitted");
    let early_command = last_submitted(&control);
    control.hold(early_command);
    let late = volume
        .read_raw(&second.read, 30)
        .expect("premise: the second read is admitted");
    let late_command = last_submitted(&control);
    control.hold(late_command);
    assert!(early != late, "premise: the reads are two operations");
    let mut census = Census::default();
    let mut out = Vec::with_capacity(8);

    let done = census.round(&mut volume, &control, 19, &mut out);
    assert!(
        done.is_empty(),
        "premise: before either deadline both reads wait, got {done:?}"
    );
    let done = census.round(&mut volume, &control, 20, &mut out);
    assert_eq!(
        done,
        [(early, ReadStatus::TimedOut)],
        "premise: the tick at the first deadline ends the first read TimedOut"
    );
    assert_eq!(
        volume.reads.live(),
        2,
        "premise: the ended read keeps its record while its command is outstanding"
    );

    for now in [21, 29] {
        let done = census.round(&mut volume, &control, now, &mut out);
        assert!(
            done.is_empty(),
            "between the deadlines no Done follows, got {done:?} at {now}"
        );
    }
    let done = census.round(&mut volume, &control, 30, &mut out);
    assert_eq!(
        done,
        [(late, ReadStatus::TimedOut)],
        "the sweep at the second deadline delivers the second read's Done alone"
    );
    for now in [31, 1 << 40] {
        let done = census.round(&mut volume, &control, now, &mut out);
        assert!(
            done.is_empty(),
            "after both reads ended no Done follows, got {done:?} at {now}"
        );
    }

    control.release(early_command);
    control.release(late_command);
    for _ in 0..4 {
        let done = census.round(&mut volume, &control, 1 << 40, &mut out);
        assert!(
            done.is_empty(),
            "the late terminals deliver no Done, got {done:?}"
        );
    }
    assert_eq!(census.ended, [early, late], "one Done for each read");
    assert_eq!(
        volume.reads.live(),
        0,
        "no read record stays live once both commands returned"
    );
}

/// The same history with another ending: the first read is cancelled while its command is held, so it ends
/// `Cancelled` and keeps its record with its deadline of 20 still ahead. The sweep at 30 finds that deadline
/// passed and delivers no `TimedOut` for the read that already ended.
#[test]
fn a_cancelled_read_with_its_command_held_gets_no_second_done_at_the_sweep_of_a_later_deadline() {
    let storage = storage(2);
    let arena = arena_with(4, 4);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let (first, second) = (
        record(0, 0, CHUNK, SESSION, 32),
        record(16, 0, CHUNK, SESSION, 33),
    );
    place(&storage, &control, &first);
    place(&storage, &control, &second);
    let early = volume
        .read_raw(&first.read, 20)
        .expect("premise: the first read is admitted");
    let early_command = last_submitted(&control);
    control.hold(early_command);
    let late = volume
        .read_raw(&second.read, 30)
        .expect("premise: the second read is admitted");
    let late_command = last_submitted(&control);
    control.hold(late_command);
    let mut census = Census::default();
    let mut out = Vec::with_capacity(8);

    volume
        .cancel_read(early)
        .expect("premise: the first read is live and undecided");
    let done = census.round(&mut volume, &control, 5, &mut out);
    assert_eq!(
        done,
        [(early, ReadStatus::Cancelled)],
        "premise: the tick after the cancel ends the first read Cancelled"
    );
    assert_eq!(
        volume.reads.live(),
        2,
        "premise: the cancelled read keeps its record while its command is outstanding"
    );

    for now in [20, 29] {
        let done = census.round(&mut volume, &control, now, &mut out);
        assert!(
            done.is_empty(),
            "the cancelled read's own deadline delivers no Done, got {done:?} at {now}"
        );
    }
    let done = census.round(&mut volume, &control, 30, &mut out);
    assert_eq!(
        done,
        [(late, ReadStatus::TimedOut)],
        "the sweep at the second deadline delivers the second read's Done alone"
    );
    let done = census.round(&mut volume, &control, 1 << 40, &mut out);
    assert!(
        done.is_empty(),
        "after both reads ended no Done follows, got {done:?}"
    );

    control.release(early_command);
    control.release(late_command);
    for _ in 0..4 {
        let done = census.round(&mut volume, &control, 1 << 40, &mut out);
        assert!(
            done.is_empty(),
            "the late terminals deliver no Done, got {done:?}"
        );
    }
    assert_eq!(census.ended, [early, late], "one Done for each read");
    assert_eq!(
        volume.reads.live(),
        0,
        "no read record stays live once both commands returned"
    );
}

/// Without the held command: the first read's command returns after its `TimedOut` and before
/// the sweep, so its terminal frees the record and the sweep at 30 has only the second read to visit. The
/// same census passes, with one record live at the sweep.
#[test]
fn a_timed_out_read_whose_command_returned_is_freed_before_the_sweep_of_a_later_deadline() {
    let storage = storage(2);
    let arena = arena_with(4, 4);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let (first, second) = (
        record(0, 0, CHUNK, SESSION, 34),
        record(16, 0, CHUNK, SESSION, 35),
    );
    place(&storage, &control, &first);
    place(&storage, &control, &second);
    let early = volume
        .read_raw(&first.read, 20)
        .expect("premise: the first read is admitted");
    let early_command = last_submitted(&control);
    control.hold(early_command);
    let late = volume
        .read_raw(&second.read, 30)
        .expect("premise: the second read is admitted");
    let late_command = last_submitted(&control);
    control.hold(late_command);
    let mut census = Census::default();
    let mut out = Vec::with_capacity(8);

    let done = census.round(&mut volume, &control, 20, &mut out);
    assert_eq!(
        done,
        [(early, ReadStatus::TimedOut)],
        "premise: the tick at the first deadline ends the first read TimedOut"
    );
    control.release(early_command);
    for now in [21, 22, 23, 24] {
        let done = census.round(&mut volume, &control, now, &mut out);
        assert!(
            done.is_empty(),
            "the late terminal delivers no Done, got {done:?} at {now}"
        );
    }
    assert_eq!(
        volume.reads.live(),
        1,
        "premise: the first read's terminal freed its record before the sweep"
    );
    let done = census.round(&mut volume, &control, 30, &mut out);
    assert_eq!(
        done,
        [(late, ReadStatus::TimedOut)],
        "the sweep at the second deadline delivers the second read's Done alone"
    );

    control.release(late_command);
    for _ in 0..4 {
        let done = census.round(&mut volume, &control, 1 << 40, &mut out);
        assert!(
            done.is_empty(),
            "the late terminal delivers no Done, got {done:?}"
        );
    }
    assert_eq!(census.ended, [early, late], "one Done for each read");
    assert_eq!(
        volume.reads.live(),
        0,
        "no read record stays live once both commands returned"
    );
}
