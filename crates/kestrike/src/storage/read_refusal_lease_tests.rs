//! `Volume::read` consumes the lease: once the read is admitted, its record takes over the
//! lease's right and the lease's credit goes back to its source. A refusal before admission returns the
//! lease whole.
//!
//! Each test builds its own storage, one volume over the simulated device and an arena with one response
//! buffer (`volume_fixture::arena_with(1, 5)`), as `storage::hit_tests::every_refused_read_owns_nothing`
//! does. An object's count is `Pool::refs` of its slot and the reserved lease credits are
//! `Storage::lease_report().reserved`. Each test reads what it judges into one value, drops the leases, the
//! volume and the storage, then asserts.
//!
//! - `a_read_refused_for_the_only_response_buffer_returns_the_lease_whole`: the fault. The caller holds the
//!   chunk of an earlier read, so the pool has no response buffer and a read of a second object is refused
//!   `PoolExhausted`. The refusal carries the lease, and the object's count and the reserved credits are
//!   what they were before the call. Once the chunk is dropped, the returned lease reads the object's exact
//!   bytes.
//! - `the_same_read_with_the_buffer_free_is_admitted_and_consumes_the_lease`: the same steps without the
//!   fault. The earlier read's chunk is dropped before the second read, which is admitted: the count is
//!   unchanged, the reserved credits are one lower at once, and the read delivers the object's exact bytes.
//! - `reads_refused_before_any_check_of_the_object_return_the_lease_whole`: a lease of another storage's
//!   object (`ForeignLease`) and a read after `Volume::close` (`Closed`) each return the lease, with the
//!   count and the reserved credits of the lease's own storage as they were and the response buffer still
//!   in its pool.
//! - `a_first_submit_the_device_refuses_ends_the_lease`: the read is admitted and the device refuses its
//!   first command for an invalid range: the refusal carries no lease, the count is one lower, the credit is
//!   returned, the response buffer is back in its pool and no command is pending.

use super::device::{PoolKind, RefusalReason, SubmitRefusal};
use super::hit_tests::published;
use super::lookup_tests::lookup;
use super::owner::Storage;
use super::publish_tests::{RETRIES, key};
use super::test_platform::TestPlatform;
use super::volume_fixture::{Device, arena, arena_with, drive, step};
use super::writable_tests::{bytes, wide};
use super::{ReadEvent, ReadRefusal, ReadStatus};

/// The object's count and the storage's reserved lease credits.
type Held = (usize, usize);

fn held(storage: &Storage<TestPlatform>, slot: usize) -> Held {
    (
        storage.live_pool().unwrap().refs(slot),
        storage.lease_report().unwrap().reserved,
    )
}

/// What one read of the second object showed.
#[derive(Debug)]
struct Second {
    /// The refusal, `None` for an admitted read.
    refusal: Option<ReadRefusal>,
    /// Whether the refusal carried the lease.
    lease_returned: bool,
    /// The count and credits before the call.
    before: Held,
    /// The count and credits when the call returned.
    after: Held,
    /// The bytes the lease then read, or the admitted read delivered, and the read's status.
    read: Option<(Vec<u8>, ReadStatus)>,
}

#[unit_fixture]
/// Publishes two objects, reads the first through a looked-up lease and takes its chunk, then reads the
/// second through its publisher's lease. With `hold_chunk` the chunk is still held at that read, so the
/// pool's one response buffer is with the caller; without it the chunk is dropped first. A lease the
/// refusal returns is read again once the chunk is dropped.
fn second_read(hold_chunk: bool) -> (Second, Vec<u8>) {
    let storage = wide(4, 2);
    let buffers = arena_with(1, 5);
    let mut dev = Device::new(&storage, &buffers);
    let first = published(&storage, &mut dev, &key(1), 0, &bytes(100, 1));
    let payload = bytes(100, 2);
    let other = published(&storage, &mut dev, &key(2), 0, &payload);
    let slot = other.id().slot_index();
    let mut reader = storage.register().unwrap();
    let hit = lookup(&mut reader, &key(1), RETRIES).unwrap();
    let op = dev.volume.read(hit, u64::MAX).unwrap();
    let mut out = Vec::with_capacity(4);
    let (mut chunk, mut done) = (None, None);
    for _ in 0..8 {
        step(&mut dev.volume, &dev.control, &mut out);
        for event in out.drain(..) {
            match event {
                ReadEvent::Chunk { chunk: taken, .. } => chunk = Some(taken),
                ReadEvent::Done { op: of, status, .. } => done = Some((of, status)),
            }
        }
    }
    assert_eq!(
        done,
        Some((op, ReadStatus::Complete)),
        "premise: the first read completed"
    );
    assert!(chunk.is_some(), "premise: the first read delivered a chunk");
    assert_eq!(
        buffers.report(PoolKind::ReadResponse).free,
        0,
        "premise: the chunk is the pool's one response buffer"
    );
    if !hold_chunk {
        chunk = None;
    }
    let before = held(&storage, slot);
    let result = dev.volume.read(other, u64::MAX);
    let after = held(&storage, slot);
    drop(chunk);
    let (refusal, lease_returned, read) = match result {
        Ok(op) => (None, false, Some(drive(&mut dev.volume, &dev.control, op))),
        Err(refused) => {
            let read = refused.lease.map(|lease| {
                let op = dev
                    .volume
                    .read(lease, u64::MAX)
                    .expect("the returned lease reads once a buffer is free");
                drive(&mut dev.volume, &dev.control, op)
            });
            (Some(refused.refusal), read.is_some(), read)
        }
    };
    let second = Second {
        refusal,
        lease_returned,
        before,
        after,
        read: read.map(|delivered| (delivered.bytes, delivered.status)),
    };
    drop(first);
    (second, payload)
}

#[test]
fn a_read_refused_for_the_only_response_buffer_returns_the_lease_whole() {
    let (second, payload) = second_read(true);
    assert_eq!(
        second.refusal,
        Some(ReadRefusal::PoolExhausted),
        "premise: the read was refused for the response buffer"
    );
    assert!(
        second.lease_returned,
        "a refusal before admission returns the lease in ReadRefused::lease: {second:?}"
    );
    assert_eq!(
        second.after, second.before,
        "the returned lease is whole: the object's count and the reserved credits are unchanged"
    );
    assert_eq!(
        second.read,
        Some((payload, ReadStatus::Complete)),
        "the returned lease reads the object's exact bytes"
    );
}

#[test]
fn the_same_read_with_the_buffer_free_is_admitted_and_consumes_the_lease() {
    let (second, payload) = second_read(false);
    assert_eq!(second.refusal, None, "the read was admitted: {second:?}");
    assert_eq!(
        second.after,
        (second.before.0, second.before.1 - 1),
        "the read's record took over the lease's right and the credit went back at once"
    );
    assert_eq!(
        second.read,
        Some((payload, ReadStatus::Complete)),
        "the admitted read delivers the object's exact bytes"
    );
}

#[test]
fn reads_refused_before_any_check_of_the_object_return_the_lease_whole() {
    let observed = {
        let foreign = wide(2, 2);
        let foreign_buffers = arena();
        let mut foreign_dev = Device::new(&foreign, &foreign_buffers);
        let stranger = published(&foreign, &mut foreign_dev, &key(3), 0, &bytes(100, 3));
        let stranger_slot = stranger.id().slot_index();
        let storage = wide(4, 2);
        let buffers = arena_with(1, 5);
        let mut dev = Device::new(&storage, &buffers);
        let own = published(&storage, &mut dev, &key(1), 0, &bytes(100, 1));
        let slot = own.id().slot_index();
        // A lease over another storage's object.
        let before = (held(&foreign, stranger_slot), held(&storage, slot));
        let refused = dev.volume.read(stranger, u64::MAX).unwrap_err();
        let after = (held(&foreign, stranger_slot), held(&storage, slot));
        let foreign_case = (
            refused.refusal,
            refused.lease.is_some(),
            before,
            after,
            buffers.report(PoolKind::ReadResponse).free,
        );
        // Any read after close.
        let _ = dev.volume.close();
        let before = held(&storage, slot);
        let refused = dev.volume.read(own, u64::MAX).unwrap_err();
        let after = held(&storage, slot);
        let closed_case = (
            refused.refusal,
            refused.lease.is_some(),
            before,
            after,
            buffers.report(PoolKind::ReadResponse).free,
        );
        (foreign_case, closed_case)
    };
    let ((refusal, returned, before, after, free), closed) = observed;
    assert_eq!(refusal, ReadRefusal::ForeignLease);
    assert!(returned, "a ForeignLease refusal returns the lease");
    assert_eq!(after, before, "neither storage's count or credits moved");
    assert_eq!(free, 1, "the response buffer stayed in its pool");
    let (refusal, returned, before, after, free) = closed;
    assert_eq!(refusal, ReadRefusal::Closed);
    assert!(returned, "a Closed refusal returns the lease");
    assert_eq!(
        after, before,
        "the object's count and the reserved credits are unchanged"
    );
    assert_eq!(
        free, 1,
        "the response buffer stayed in its pool after the close"
    );
}

#[test]
fn a_first_submit_the_device_refuses_ends_the_lease() {
    let observed = {
        let storage = wide(4, 2);
        let buffers = arena_with(1, 5);
        let mut dev = Device::new(&storage, &buffers);
        let lease = published(&storage, &mut dev, &key(1), 0, &bytes(100, 1));
        let slot = lease.id().slot_index();
        dev.control.refuse_next(SubmitRefusal {
            reason: RefusalReason::InvalidRange,
            code: None,
        });
        let before = held(&storage, slot);
        let refused = dev.volume.read(lease, u64::MAX).unwrap_err();
        let after = held(&storage, slot);
        (
            matches!(refused.refusal, ReadRefusal::Submit(_)),
            refused.lease.is_none(),
            before,
            after,
            buffers.report(PoolKind::ReadResponse).free,
            dev.volume.table_report().pending,
        )
    };
    let (submit, ended, before, after, free, pending) = observed;
    assert!(submit, "premise: the device refused the first command");
    assert!(
        ended,
        "an admitted read consumed the lease, so its refusal carries none"
    );
    assert_eq!(
        after,
        (before.0 - 1, before.1 - 1),
        "the read released the right it took over, and the lease's credit is returned"
    );
    assert_eq!(free, 1, "the response buffer is back in its pool");
    assert_eq!(pending, 0, "no command is pending");
}
