//! Lookups of two keys that share one bucket and one tag.
//!
//! Tags only filter. A candidate whose fingerprint differs from the key's moves the lookup
//! on to the next candidate, so two keys of one bucket that share a tag each find their own object, at the
//! cost of one record read and no device read.
//!
//! Each test publishes two keys with their own bodies on a storage whose hash seam is
//! `publish_tests::one_chain`, attaches a volume over the simulated device, places both records on it, and
//! looks both keys up through one registration. It then reads each lease back through the volume. Under the
//! seam, keys that share their first byte's high nibble share one base bucket and one tag and keep their own
//! fingerprints: `[0x11; 32]`, `[0x12; 32]` and `[0x13; 32]` do, and `[0x21; 32]` and `[0x31; 32]` each get
//! another base bucket and tag.
//!
//! - `two_keys_of_one_bucket_and_tag_...`: the keys share a tag. The key published second lies behind the
//!   first key's pair, so its lookup passes over a candidate with another fingerprint. It must still return
//!   a lease on its own object. A third key of the same bucket and tag, never published, is `Missing`.
//! - `two_keys_with_their_own_tags_...`: the counterpart, the same steps over keys that share no tag.
//!
//! A test copies what it reads into values and asserts once the leases, the volume and the storage are gone,
//! so a failed assertion unwinds with no fixture alive.

use super::AllocationId;
use super::device::Operation;
use super::lookup::LookupError;
use super::lookup_tests::{body, key, place_record, publish, ticks};
use super::publish_tests::{RETRIES, budget, index_config, install_seam, one_chain, refs, storage};
use super::volume::ReadStatus;
use super::volume_fixture::{Device, arena, read_back};

/// A deadline 100 seconds into the engine's nanosecond timeline, far past every sample the tests take.
const DEADLINE: u64 = 100 * 1_000_000_000;

/// What the lookup of one published key showed.
#[derive(Debug)]
struct Hit {
    /// The object the publication of the key returned.
    published: AllocationId,
    /// The payload a read of that object delivers: four zero metadata bytes, then the key's body.
    payload: Vec<u8>,
    /// The object the lookup's lease names, or the lookup's refusal.
    found: Result<AllocationId, LookupError>,
    /// The comparisons the lookup debited.
    comparisons: usize,
    /// The references on the published object while the lookup's lease is held.
    refs: usize,
    /// The status and the bytes of the read of the lookup's lease, when the lookup returned one.
    read: Option<(ReadStatus, Vec<u8>)>,
}

/// What one storage showed for two published keys and one key never published.
#[derive(Debug)]
struct Seen {
    /// The key published first, then the key published second.
    hits: [Hit; 2],
    /// The outcome of the lookup of the key never published: the object its lease names, or its refusal.
    absent: Result<AllocationId, LookupError>,
    /// Read commands the device accepted before the first lookup and after the last one.
    device_reads: (usize, usize),
}

/// Publishes the keys `[first; 32]` and `[second; 32]` in that order under the one-chain seam, looks both
/// up and then `[absent; 32]`, and reads both leases back through the volume. Every fixture is gone when it
/// returns.
fn looked_up(first: u8, second: u8, absent: u8) -> Seen {
    let limits = [8usize];
    let mut storage = storage(8, &index_config(&limits, (1, 1), 1));
    install_seam(&mut storage, one_chain);
    ticks(&storage, &[Some(1)]);
    let names = [first, second];
    let published = names.map(|name| publish(&storage, key(name), DEADLINE, &body(name)));
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let payloads = [0, 1].map(|at| {
        place_record(
            &storage,
            &dev,
            key(names[at]),
            published[at],
            &body(names[at]),
        )
    });
    let mut reader = storage.register().expect("premise: a registration is free");
    let reads_before = dev.control.accepted(Operation::Read);
    let mut spent = [budget(), budget()];
    let leases = [0, 1].map(|at| reader.lookup(&key(names[at]), RETRIES, &mut spent[at]));
    let absent = reader
        .lookup(&key(absent), RETRIES, &mut budget())
        .map(|lease| lease.id());
    let reads_after = dev.control.accepted(Operation::Read);
    let held = published.map(|id| refs(&storage, id));
    let mut hits = Vec::with_capacity(2);
    for (at, payload) in payloads.into_iter().enumerate() {
        let read = leases[at].as_ref().ok().map(|lease| {
            let delivered = read_back(&mut dev.volume, &dev.control, lease);
            (delivered.status, delivered.bytes)
        });
        hits.push(Hit {
            published: published[at],
            payload,
            found: leases[at]
                .as_ref()
                .map(|lease| lease.id())
                .map_err(|error| *error),
            comparisons: spent[at].counters().comparisons,
            refs: held[at],
            read,
        });
    }
    drop(leases);
    let second = hits.pop().expect("two hits");
    let first = hits.pop().expect("two hits");
    Seen {
        hits: [first, second],
        absent,
        device_reads: (reads_before, reads_after),
    }
}

/// Each lookup returned a lease on its own key's object, holding one more reference on it, and the read of
/// that lease delivered that key's bytes; the key never published was `Missing`; no lookup submitted a
/// device read.
fn assert_each_found_its_own(seen: &Seen) {
    assert_ne!(
        seen.hits[0].published, seen.hits[1].published,
        "premise: the two keys published two objects: {seen:?}"
    );
    for hit in &seen.hits {
        assert_eq!(
            hit.found,
            Ok(hit.published),
            "a mismatching fingerprint moves the lookup to the next candidate, so each key finds its own object: {seen:?}"
        );
        assert_eq!(
            hit.refs, 2,
            "the lease holds one reference on its object: {seen:?}"
        );
        assert_eq!(
            hit.read,
            Some((ReadStatus::Complete, hit.payload.clone())),
            "the lease reads its own key's bytes: {seen:?}"
        );
    }
    assert_eq!(
        seen.absent,
        Err(LookupError::Missing),
        "a key that was never published is missing: {seen:?}"
    );
    assert_eq!(
        seen.device_reads.0, seen.device_reads.1,
        "a lookup submits no device read: {seen:?}"
    );
}

/// Two keys of one bucket that share a tag each find their own object. The lookup of the key published
/// second passes over the first key's pair: it pays that candidate's validation and fingerprint
/// comparison, two comparisons more than the first key's lookup, and no device read.
#[test]
fn two_keys_of_one_bucket_and_tag_each_find_their_own_object() {
    let seen = looked_up(0x11, 0x12, 0x13);
    assert_each_found_its_own(&seen);
    assert_eq!(
        seen.hits[1].comparisons,
        seen.hits[0].comparisons + 2,
        "the shared tag costs the lookup behind it one more candidate's comparisons: {seen:?}"
    );
}

/// The counterpart: two keys with their own tags each find their own object, and a key never published is
/// missing.
#[test]
fn two_keys_with_their_own_tags_each_find_their_own_object() {
    let seen = looked_up(0x11, 0x21, 0x31);
    assert_each_found_its_own(&seen);
}
