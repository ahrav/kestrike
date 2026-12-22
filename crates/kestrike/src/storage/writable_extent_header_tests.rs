//! The record header of each extent of a multi-extent fill.
//!
//! `storage::writable`: when an extent's last payload byte arrives the fill encodes its
//! header, carrying the key, the allocation's slot and incarnation, the volume's session, the object's
//! cache version, the extent's index and payload offset and the whole lengths, with its context and header
//! crc32c, into the first buffer and submits that buffer last.
//!
//! The test writes one object of three extents (two full extents and a last one of 3,000 bytes) through a
//! writable fill on the simulated volume, with the fixtures of `storage::sequence_write_tests`, and
//! publishes it. The fill reserves under a nonzero cache version and, while a two-extent fill of another key
//! holds slot 0, on a nonzero slot, so neither the version nor the slot half of the allocation word is the
//! zero an unwritten field holds. It then reads each extent's record from the device at the extent's locator
//! (`Pool::sequence_extent`, `volume_fixture::extent`) and judges the header with `record::verify_header`:
//!
//! - header `i` verifies under the fill's identity (key, allocation word, session, cache version), the
//!   position `ExtentPosition { index: i, offset: i * EXTENT_PAYLOAD }` and the object's whole metadata
//!   and body lengths;
//! - header `i` is refused under each other extent's position, under its own index with another offset
//!   (`HeaderMismatch::Offset`, which names the offset the header carries), under a longer body and
//!   under a longer metadata length (`HeaderMismatch::Lengths`, which names the lengths the header carries);
//! - the published object reads back `Complete` with its exact bytes by the publisher's lease, the same
//!   steps with no check turned against them.
//!
//! The test reads what it judges into values, lets the lease, the device and the storage go, then asserts.
//! It judges each header's fields and not the order of the fill's submits: that an extent's header buffer is
//! submitted last is held by
//! `writable_tests::the_header_submits_after_the_last_payload_byte_under_fragmented_receives` for a record of
//! one extent and by
//! `sequence_write_tests::outstanding_commands_count_each_partial_segment_across_an_extent_boundary` across an
//! extent boundary.

use super::ReadStatus;
use super::attempt::CacheVersion;
use super::geometry::EXTENT_PAYLOAD;
use super::publish_tests::{TRIES, budget};
use super::record::{
    Crc32c, ExpectedHeader, ExtentPosition, HeaderMismatch, RecordIdentity, verify_header,
};
use super::sequence_write_tests::{payload, reserve, storage, stream};
use super::volume_fixture::{Device, SESSION, arena_with, extent, read_back};
use crate::index::Key;

/// The metadata bytes of the object, the count `sequence_write_tests::reserve` gives its fills.
const METADATA: u32 = 24;
const EXTENTS: u32 = 3;
const KEY: Key = [7; 32];
/// The cache version the fill reserves under.
const VERSION: u64 = 0x5EED_0007;

#[unit_fixture]
/// The position the property gives extent `index`: its index and the payload offset of its first byte.
fn position(index: u32) -> ExtentPosition {
    ExtentPosition {
        index,
        offset: u64::from(index) * EXTENT_PAYLOAD,
    }
}

/// What the device holds for one extent's header, judged by `record::verify_header`.
#[derive(Debug, PartialEq, Eq)]
struct Header {
    /// Whether the header verifies under each extent position `0..EXTENTS`, with the whole lengths.
    under_position: [bool; EXTENTS as usize],
    /// The refusal under the extent's own index and an offset one byte on.
    under_moved_offset: Option<HeaderMismatch>,
    /// Whether the header verifies under the extent's own position and a body one byte longer.
    under_longer_body: bool,
    /// The refusal under the extent's own position and a metadata length one byte longer.
    under_longer_metadata: Option<HeaderMismatch>,
}

#[unit_fixture]
/// What extent `index`'s header must show for an object of `body` body bytes.
fn names_its_position(index: u32, body: u32) -> Header {
    let own = position(index);
    Header {
        under_position: std::array::from_fn(|at| at as u32 == index),
        under_moved_offset: Some(HeaderMismatch::Offset {
            expected: own.offset + 1,
            found: own.offset,
        }),
        under_longer_body: false,
        under_longer_metadata: Some(HeaderMismatch::Lengths {
            metadata_len: METADATA,
            body_len: body,
        }),
    }
}

#[test]
fn each_extent_header_of_a_three_extent_fill_names_its_index_offset_and_the_whole_lengths() {
    let storage = storage();
    let buffers = arena_with(4, 4);
    let mut dev = Device::new(&storage, &buffers);
    // A claim without a slot window takes the first free slot from the claim cursor and moves the cursor
    // past it, so the fill under test takes a slot after the one this fill holds.
    let ahead = reserve(&storage, &[9; 32], &payload(2, 0x2001));
    let payload = payload(EXTENTS as usize, 0x1789);
    let body = payload.len() as u32 - METADATA;
    let mut fill = super::writable_tests::reserve_at(
        &storage,
        &KEY,
        CacheVersion(VERSION),
        METADATA as usize,
        body as usize,
    )
    .unwrap();
    let allocation = fill.id().record_tag();
    stream(&mut dev, &mut fill, &payload, |_, _, _| {});
    let ready = fill.is_ready(&dev.volume);
    let lease = fill
        .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
        .unwrap();
    let same_allocation = lease.id().record_tag() == allocation;
    let crc = Crc32c::detect();
    let live = storage.live_pool().unwrap();
    let headers: Vec<Option<Header>> = (0..EXTENTS)
        .map(|index| {
            let locator = live.sequence_extent(lease.id(), index)?;
            let on_device = extent(&storage, &dev.control, locator);
            let verify = |position: ExtentPosition, lengths: (u32, u32)| {
                let expected = ExpectedHeader {
                    identity: RecordIdentity {
                        key: KEY,
                        allocation,
                        session: SESSION,
                        version: VERSION,
                    },
                    reader: SESSION,
                    position,
                    len_units: locator.len_units(),
                    lengths: Some(lengths),
                };
                verify_header(crc, &storage.record, &on_device, &expected).map(|_| ())
            };
            let own = position(index);
            Some(Header {
                under_position: std::array::from_fn(|at| {
                    verify(position(at as u32), (METADATA, body)).is_ok()
                }),
                under_moved_offset: verify(
                    ExtentPosition {
                        offset: own.offset + 1,
                        ..own
                    },
                    (METADATA, body),
                )
                .err(),
                under_longer_body: verify(own, (METADATA, body + 1)).is_ok(),
                under_longer_metadata: verify(own, (METADATA + 1, body)).err(),
            })
        })
        .collect();
    let delivered = read_back(&mut dev.volume, &dev.control, &lease);
    let read = (delivered.status, delivered.bytes == payload);
    ahead.abort();
    drop(lease);
    drop(dev);
    drop(storage);
    assert!(
        ready && same_allocation,
        "premise: the fill was ready before its publish and the lease names the fill's allocation"
    );
    assert_ne!(
        allocation >> 32,
        0,
        "premise: the fill holds a nonzero slot, so its allocation word is more than its incarnation"
    );
    assert_eq!(
        payload.len() as u64,
        2 * EXTENT_PAYLOAD + 3000,
        "premise: the object has two full extents and a last one of 3,000 bytes"
    );
    let required: Vec<Option<Header>> = (0..EXTENTS)
        .map(|index| Some(names_its_position(index, body)))
        .collect();
    assert_eq!(
        headers, required,
        "each extent's header carries that extent's index and payload offset and the object's \
         whole lengths"
    );
    assert_eq!(
        read,
        (ReadStatus::Complete, true),
        "the published three-extent object reads back whole by the publisher's lease"
    );
}
