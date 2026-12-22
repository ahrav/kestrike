//! A new storage's allocator starts with every payload unit free and its index starts
//! empty, every attach makes its tenure's session durable before its first payload write, and every read checks the
//! record's session against the slot's record generation, which `bind` sets to that session.
//!
//! The scenario: a prior storage publishes two objects and its device image is copied under a second storage, whose
//! volume attaches with a later session of the same generation. The second storage starts with every payload unit
//! free and finds neither prior key. It publishes one object, and a record is then written at that object's extent
//! with the object's key, allocation word and cache version. Forged under the prior volume's session, the record
//! ends the read `HeaderMismatch(Session { expected: the new session, found: the prior session })` with no chunk.
//! The sibling forges the same record under the new session, and the read delivers the forged payload `Complete`,
//! so the session alone decides the refusal.

use super::device::IO_UNIT;
use super::hit_tests::published;
use super::ledger::EngineBudget;
use super::lookup::LookupError;
use super::lookup_tests::lookup;
use super::publish_tests::{RETRIES, key};
use super::record::HeaderMismatch;
use super::volume_fixture::{
    BUFFER, DEPTH, Device, TICK, arena, bootstrap, device_with, drive, place, record_bytes,
};
use super::writable_tests::{bytes, wide};
use super::{ReadStatus, Volume};

/// The device bytes the prior storage's image is copied over.
const IMAGE: usize = 1 << 22;

/// Which session the forged record's header names.
#[derive(Clone, Copy)]
enum Forged {
    Prior,
    New,
}

/// What one run showed, read after every fixture was dropped.
#[derive(Debug)]
struct Seen {
    /// The prior volume's session and the new volume's.
    sessions: (u64, u64),
    /// The prior storage's free raw bytes after its two publications.
    prior_free: usize,
    /// The new storage's free raw bytes before its first reservation, and the bytes of all its payload units.
    free: (usize, usize),
    /// The new storage's lookup of each prior key before it published anything.
    lookups: Vec<Option<LookupError>>,
    status: ReadStatus,
    /// The payload bytes and the chunk ranges the read delivered, and whether its `Done` carried a verified header.
    delivered: (Vec<u8>, usize, bool),
    /// `header_mismatch` and `lookup_false_positives` of the new volume's report.
    mismatches: (u64, u64),
    /// The forged record's payload.
    forged: Vec<u8>,
}

/// Runs the history once: the prior storage's two publications, the image copied under a new storage and session,
/// the new storage's first looks, one publication, the forged record at its extent, and the read of it.
fn history(forged: Forged) -> Seen {
    let keys = [key(1), key(2)];
    let (payload, other) = (bytes(3000, 9), bytes(3000, 11));
    let prior = wide(2, 8);
    let prior_buffers = arena();
    let (image, old, prior_free) = {
        let mut dev = Device::new(&prior, &prior_buffers);
        for k in &keys {
            drop(published(&prior, &mut dev, k, 0, &payload));
        }
        dev.persist_journal();
        let free = prior.pool_report().unwrap().ledger.unwrap().raw.free;
        (dev.control.device(0, IMAGE), dev.volume.session(), free)
    };
    let storage = wide(2, 8);
    let buffers = arena();
    let (disk, control) = device_with(8, BUFFER);
    control.write_device(0, &image);
    let mut volume = Volume::attach(
        &storage,
        &buffers,
        disk,
        crate::storage::portable::scripted::ScriptedClock::trusted(),
        crate::storage::ServingAuthority::fixture(),
        DEPTH,
        TICK,
        &mut EngineBudget::new(1 << 24),
    )
    .map_err(|(error, _)| error)
    .expect("the new storage attaches its volume");
    bootstrap(&mut volume, &control);
    let fresh = volume.session();
    let mut dev = Device { volume, control };
    let units = storage.pool().descriptor().geometry.payload_units() as usize;
    let free = (
        storage.pool_report().unwrap().ledger.unwrap().raw.free,
        units * IO_UNIT,
    );
    let mut reader = storage.register().unwrap();
    let lookups = (keys.iter())
        .map(|k| lookup(&mut reader, k, RETRIES).err())
        .collect();
    let lease = published(&storage, &mut dev, &keys[0], 0, &payload);
    let locator = storage.live_pool().unwrap().records()[lease.id().slot_index()].locator();
    let session = match forged {
        Forged::Prior => old,
        Forged::New => fresh,
    };
    let record = record_bytes(&storage, keys[0], lease.id(), session, &[], &other);
    place(&storage, &dev.control, locator, &record);
    let op = dev
        .volume
        .read(lease, u64::MAX)
        .expect("the read is admitted");
    let read = drive(&mut dev.volume, &dev.control, op);
    let report = dev.volume.report();
    let seen = Seen {
        sessions: (old, fresh),
        prior_free,
        free,
        lookups,
        status: read.status,
        delivered: (read.bytes, read.ranges.len(), read.info.is_some()),
        mismatches: (report.header_mismatch, report.lookup_false_positives),
        forged: other,
    };
    drop(reader);
    drop(dev);
    seen
}

#[unit_fixture]
/// The premises both runs share: the image came from a storage that held records, and the prior session is one the
/// new reader's session predicate accepts in every clause but the comparison with the slot's record generation: the
/// same generation, an even nonzero epoch below the reader's.
fn premises(seen: &Seen) {
    let (old, fresh) = seen.sessions;
    let epoch = |session: u64| session & 0xFFFF_FFFF;
    assert!(
        seen.prior_free < seen.free.1,
        "premise: the prior storage held published records, {seen:?}"
    );
    assert_eq!(old >> 32, fresh >> 32, "premise: one generation, {seen:?}");
    assert!(
        epoch(old) != 0 && epoch(old) % 2 == 0 && epoch(old) < epoch(fresh),
        "premise: the prior session's epoch is even, nonzero and below the new one's, {seen:?}"
    );
    assert_eq!(
        seen.forged.len(),
        3000,
        "premise: the forged payload, {seen:?}"
    );
}

#[test]
fn a_record_of_the_prior_session_at_a_new_objects_extent_ends_the_read_session_mismatch() {
    let seen = history(Forged::Prior);
    premises(&seen);
    let (old, fresh) = seen.sessions;
    assert_eq!(
        seen.free.0, seen.free.1,
        "COLD-START: every payload unit of the new storage starts free, {seen:?}"
    );
    assert_eq!(
        seen.lookups,
        [Some(LookupError::Missing), Some(LookupError::Missing)],
        "COLD-START: the new storage's index starts empty, {seen:?}"
    );
    assert_eq!(
        seen.status,
        ReadStatus::HeaderMismatch(HeaderMismatch::Session {
            expected: fresh,
            found: old,
        }),
        "COLD-START: the read checks the record's session against the slot's record generation, {seen:?}"
    );
    assert_eq!(
        (seen.delivered.0.len(), seen.delivered.1, seen.delivered.2),
        (0, 0, false),
        "the refused record exposes no byte, no chunk and no verified header, {seen:?}"
    );
    assert_eq!(
        seen.mismatches,
        (1, 0),
        "one header mismatch, not a lookup false positive, {seen:?}"
    );
}

/// The sibling: the same record forged under the new session is the slot's record generation, and the read delivers
/// its payload.
#[test]
fn the_same_record_under_the_new_session_reads_complete() {
    let seen = history(Forged::New);
    premises(&seen);
    assert_eq!(seen.free.0, seen.free.1, "{seen:?}");
    assert_eq!(
        seen.lookups,
        [Some(LookupError::Missing), Some(LookupError::Missing)],
        "{seen:?}"
    );
    assert_eq!(seen.status, ReadStatus::Complete, "{seen:?}");
    assert!(
        seen.delivered.0 == seen.forged && seen.delivered.2,
        "the read delivers the forged record's payload under its verified header, {seen:?}"
    );
    assert_eq!(seen.mismatches, (0, 0), "{seen:?}");
}
