//! What a refused first submit of a read leaves behind.
//!
//! A refusal of a read's first command other than a full read share, table
//! or device queue returns `Submit` with the table's refusal, with the lease ended. `Volume::read` and
//! `Volume::read_raw` state what that refusal leaves: the record is freed, the buffer is back in its pool and
//! the right is released, while a full device queue keeps the read waiting under its grant.
//!
//! Each test builds its own storage, one volume over the simulated device and an arena with one response
//! buffer, scripts the device's answer to the next submit with `SimControl::refuse_next`, makes one read
//! call and samples what the call left: the read records the volume stores (`Volume::reads`), the waiting
//! set, the free response buffers, the table's pending commands and, for a read of an object, the count of
//! its slot (`Pool::refs`). Each test then makes the next read. It reads all of that into one value, drops
//! the volume and the storage, then asserts.
//!
//! - `a_lease_read_whose_first_submit_the_device_refuses_frees_its_record_and_releases_its_right`: the
//!   fault, for a read that holds an object's right. `Volume::read` of the publisher's lease is refused
//!   `InvalidRange` by the device: the call returns `Submit` with that refusal and no lease, the volume
//!   stores no read record, the buffer is free, no command is pending and the slot's count is one lower, the
//!   right the record took over from the lease. A lease looked up afterwards reads the object's exact bytes.
//! - `a_raw_read_whose_first_submit_the_device_refuses_frees_the_only_read_record`: the fault, for a raw
//!   read on a volume of one read record. The call returns `Submit` with the refusal, the record and the
//!   buffer are free and no command is pending, so the next raw read is admitted and delivers the record's
//!   exact payload.
//! - `a_first_submit_refused_for_a_full_device_queue_keeps_the_read_waiting_with_its_right`: the counterpart,
//!   the same steps with the refusal `QueueFull`. Neither read is refused: each keeps its record, in the
//!   waiting set, with the buffer back in its pool, no command pending and the object's count unchanged, and
//!   later ticks submit it and deliver the exact bytes.
//! - `the_same_reads_with_no_refusal_are_admitted_and_complete`: the same steps with no scripted answer.

use super::super::device::{PoolKind, Refusal, RefusalReason, SubmitRefusal};
use super::super::hit_tests::published;
use super::super::lookup_tests::lookup;
use super::super::publish_tests::{RETRIES, key};
use super::super::volume_fixture::{Device, arena_with, drive};
use super::super::writable_tests::{bytes, wide};
use super::volume_tests::{CHUNK, SESSION, TICK, attach, place, queue_full, record, storage};
use super::{ReadRefusal, ReadStatus};

#[unit_fixture]
/// The refusal of a first command that is not a full read share, table or device queue.
fn invalid_range() -> SubmitRefusal {
    SubmitRefusal {
        reason: RefusalReason::InvalidRange,
        code: None,
    }
}

/// What a read call left in its volume when it returned.
#[derive(Debug, PartialEq, Eq)]
struct Left {
    /// The read records the volume stores.
    records: u32,
    /// Whether a read waits for room.
    waiting: bool,
    /// The free response buffers of the pool's one.
    free: u32,
    /// The table's pending commands.
    pending: u32,
}

/// What one read call and the read after it showed.
#[derive(Debug)]
struct Observed {
    /// The call's refusal, `None` for an admitted read.
    refusal: Option<ReadRefusal>,
    /// Whether the refusal carried the lease; `false` for a raw read.
    lease_returned: bool,
    /// The object's count before the call and when it returned; zeros for a raw read, which takes no right.
    count: (usize, usize),
    left: Left,
    /// The bytes and status the admitted read delivered once ticks drove it.
    delivered: Option<(Vec<u8>, ReadStatus)>,
    /// The read records stored and the object's count once the admitted read was done.
    after_done: Option<(u32, usize)>,
    /// The next read of the same bytes: its refusal, or what it delivered.
    next: Result<(Vec<u8>, ReadStatus), ReadRefusal>,
}

#[unit_fixture]
/// Publishes one object, scripts `answer` for the device's next submit and reads the object through its
/// publisher's lease; then reads it again through a looked-up lease. Returns the observation and the
/// object's bytes.
fn lease_read(answer: Option<SubmitRefusal>) -> (Observed, Vec<u8>) {
    let storage = wide(4, 2);
    let buffers = arena_with(1, 5);
    let mut dev = Device::new(&storage, &buffers);
    let payload = bytes(100, 1);
    let lease = published(&storage, &mut dev, &key(1), 0, &payload);
    let slot = lease.id().slot_index();
    let refs = || storage.live_pool().unwrap().refs(slot);
    if let Some(answer) = answer {
        dev.control.refuse_next(answer);
    }
    let before = refs();
    let result = dev.volume.read(lease, u64::MAX);
    let count = (before, refs());
    let left = Left {
        records: dev.volume.reads.live(),
        waiting: dev.volume.waiting.any(),
        free: buffers.report(PoolKind::ReadResponse).free,
        pending: dev.volume.table_report().pending,
    };
    let (refusal, lease_returned, delivered) = match result {
        Ok(op) => {
            let delivered = drive(&mut dev.volume, &dev.control, op);
            (None, false, Some((delivered.bytes, delivered.status)))
        }
        Err(refused) => (Some(refused.refusal), refused.lease.is_some(), None),
    };
    let after_done = delivered
        .is_some()
        .then(|| (dev.volume.reads.live(), refs()));
    let mut reader = storage.register().unwrap();
    let hit =
        lookup(&mut reader, &key(1), RETRIES).expect("premise: the object is still published");
    let next = match dev.volume.read(hit, u64::MAX) {
        Ok(op) => {
            let delivered = drive(&mut dev.volume, &dev.control, op);
            Ok((delivered.bytes, delivered.status))
        }
        Err(refused) => Err(refused.refusal),
    };
    let observed = Observed {
        refusal,
        lease_returned,
        count,
        left,
        delivered,
        after_done,
        next,
    };
    (observed, payload)
}

#[unit_fixture]
/// Places one record on the device of a volume with one read record, scripts `answer` for the device's next
/// submit and reads the record raw; then reads it raw again. Returns the observation and the record's
/// payload.
fn raw_read(answer: Option<SubmitRefusal>) -> (Observed, Vec<u8>) {
    let storage = storage(1);
    let buffers = super::volume_tests::arena_with(1, 1);
    let (mut volume, control) = attach(&storage, &buffers, TICK);
    let record = record(0, 0, CHUNK, SESSION, 12);
    place(&storage, &control, &record);
    if let Some(answer) = answer {
        control.refuse_next(answer);
    }
    let result = volume.read_raw(&record.read, u64::MAX);
    let left = Left {
        records: volume.reads.live(),
        waiting: volume.waiting.any(),
        free: buffers.report(PoolKind::ReadResponse).free,
        pending: volume.table_report().pending,
    };
    let (refusal, delivered) = match result {
        Ok(op) => {
            let delivered = drive(&mut volume, &control, op);
            (None, Some((delivered.bytes, delivered.status)))
        }
        Err(refusal) => (Some(refusal), None),
    };
    let after_done = delivered.is_some().then(|| (volume.reads.live(), 0));
    let next = volume.read_raw(&record.read, u64::MAX).map(|op| {
        let delivered = drive(&mut volume, &control, op);
        (delivered.bytes, delivered.status)
    });
    let observed = Observed {
        refusal,
        lease_returned: false,
        count: (0, 0),
        left,
        delivered,
        after_done,
        next,
    };
    (observed, record.payload)
}

/// What a refused first submit that does not wait leaves: nothing of the read.
const NOTHING: Left = Left {
    records: 0,
    waiting: false,
    free: 1,
    pending: 0,
};

/// What a first submit refused for a full queue leaves: the record, waiting, and nothing else of the read.
const WAITING: Left = Left {
    records: 1,
    waiting: true,
    free: 1,
    pending: 0,
};

#[test]
fn a_lease_read_whose_first_submit_the_device_refuses_frees_its_record_and_releases_its_right() {
    let (observed, payload) = lease_read(Some(invalid_range()));
    assert_eq!(
        observed.refusal,
        Some(ReadRefusal::Submit(Refusal::Device(invalid_range()))),
        "a first command refused for an invalid range returns Submit with the table's refusal"
    );
    assert!(
        !observed.lease_returned,
        "the refusal of the first command ends the lease: {observed:?}"
    );
    assert_eq!(
        observed.left, NOTHING,
        "the refused read's record is freed, its buffer is back in the pool and no command is pending"
    );
    assert_eq!(
        observed.count.1 + 1,
        observed.count.0,
        "the right the read took over from the lease is released, so the slot counts no right of the \
         read: count before and after {:?}",
        observed.count
    );
    assert_eq!(
        observed.next,
        Ok((payload, ReadStatus::Complete)),
        "the next read of the object is admitted and delivers its exact bytes"
    );
}

#[test]
fn a_raw_read_whose_first_submit_the_device_refuses_frees_the_only_read_record() {
    let (observed, payload) = raw_read(Some(invalid_range()));
    assert_eq!(
        observed.refusal,
        Some(ReadRefusal::Submit(Refusal::Device(invalid_range()))),
        "a first command refused for an invalid range returns Submit with the table's refusal"
    );
    assert_eq!(
        observed.left, NOTHING,
        "the refused read's record is freed, its buffer is back in the pool and no command is pending"
    );
    assert_eq!(
        observed.next,
        Ok((payload, ReadStatus::Complete)),
        "the refused read freed the volume's one read record, so the next read is admitted and \
         delivers the record's exact payload"
    );
}

#[test]
fn a_first_submit_refused_for_a_full_device_queue_keeps_the_read_waiting_with_its_right() {
    let (leased, object) = lease_read(Some(queue_full()));
    let (raw, payload) = raw_read(Some(queue_full()));
    assert_eq!(
        (leased.refusal, raw.refusal),
        (None, None),
        "a full device queue refuses neither read"
    );
    assert_eq!(
        (&leased.left, &raw.left),
        (&WAITING, &WAITING),
        "each read keeps its record in the waiting set, with its buffer back in the pool"
    );
    assert_eq!(
        leased.count.1, leased.count.0,
        "the waiting read keeps the right it took over from the lease"
    );
    assert_eq!(
        (leased.delivered, raw.delivered),
        (
            Some((object.clone(), ReadStatus::Complete)),
            Some((payload.clone(), ReadStatus::Complete))
        ),
        "later ticks submit each waiting read, which delivers the exact bytes"
    );
    assert_eq!(
        (leased.after_done, raw.after_done),
        (Some((0, leased.count.0 - 1)), Some((0, 0))),
        "a finished read frees its record and releases its right"
    );
    assert_eq!(
        (leased.next, raw.next),
        (
            Ok((object, ReadStatus::Complete)),
            Ok((payload, ReadStatus::Complete))
        ),
        "the next read of each is admitted and complete"
    );
}

#[test]
fn the_same_reads_with_no_refusal_are_admitted_and_complete() {
    let (leased, object) = lease_read(None);
    let (raw, payload) = raw_read(None);
    let submitted = Left {
        records: 1,
        waiting: false,
        free: 0,
        pending: 1,
    };
    assert_eq!((leased.refusal, raw.refusal), (None, None));
    assert_eq!(
        (&leased.left, &raw.left),
        (&submitted, &submitted),
        "an accepted first command holds the record, the buffer and one table slot"
    );
    assert_eq!(
        leased.count.1, leased.count.0,
        "the admitted read keeps the right it took over from the lease"
    );
    assert_eq!(
        (leased.delivered, raw.delivered),
        (
            Some((object.clone(), ReadStatus::Complete)),
            Some((payload.clone(), ReadStatus::Complete))
        )
    );
    assert_eq!(
        (leased.after_done, raw.after_done),
        (Some((0, leased.count.0 - 1)), Some((0, 0))),
        "a finished read frees its record and releases its right"
    );
    assert_eq!(
        (leased.next, raw.next),
        (
            Ok((object, ReadStatus::Complete)),
            Ok((payload, ReadStatus::Complete))
        )
    );
}
