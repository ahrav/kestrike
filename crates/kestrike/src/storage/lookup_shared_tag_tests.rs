//! Lookups of two keys that share one bucket and one tag.
//!
//! Tags only filter. A candidate whose fingerprint differs from the key's moves the lookup
//! on to the next candidate, so two keys of one bucket that share a tag each find their own object, at the
//! cost of one record read and no device read.
//!
//! Each test publishes two keys with their own bodies on a storage whose hash seam is
//! `publish_tests::one_chain`, attaches a volume over the simulated device, places both records on it, and
//! looks both keys up through one registration. It then drops the leases and reads both keys, and a key
//! never published, through `Volume::read_key`, counting the read commands the device accepts for each.
//! Under the seam, keys that share their first byte's high nibble share one base bucket and one tag and keep
//! their own fingerprints: `[0x11; 32]`, `[0x12; 32]` and `[0x13; 32]` do. The storage has two base buckets,
//! so the nibble's low bit chooses the bucket and the bits above it are the tag: `[0x31; 32]` and
//! `[0x51; 32]` lie in the bucket of `[0x11; 32]`, each under a tag of its own. Each test asserts the routes
//! it stands on as premises.
//!
//! - `two_keys_of_one_bucket_and_tag_...`: the keys share a tag. The key published second lies behind the
//!   first key's pair, so its lookup passes over a candidate with another fingerprint. It must still return
//!   a lease on its own object, and its key read must deliver its own bytes on the device reads the first
//!   key's read takes. A third key of the same bucket and tag, never published, is `Missing`, and its key
//!   read submits no device read.
//! - `two_keys_with_their_own_tags_...`: the counterpart, the same steps over keys of one bucket under their
//!   own tags. The first key's pair is no candidate of the second key's lookup, which pays the comparisons
//!   the first key's lookup pays.
//!
//! A test copies what it reads into values and asserts once the leases, the volume and the storage are gone,
//! so a failed assertion unwinds with no fixture alive.

use super::AllocationId;
use super::Registration;
use super::device::Operation;
use super::lookup::LookupError;
use super::lookup_tests::{body, key, place_record, publish, ticks};
use super::owner::Storage;
use super::publish_tests::{RETRIES, budget, index_config, install_seam, one_chain, refs, storage};
use super::test_platform::TestPlatform;
use super::volume::{KeyReadError, ReadStatus};
use super::volume_fixture::{Device, arena, drive};
use crate::index::KeyRoute;

/// A deadline 100 seconds into the engine's nanosecond timeline, far past every sample the tests take.
const DEADLINE: u64 = 100 * 1_000_000_000;

#[unit_fixture]
/// Where the storage's hash routes `[name; 32]`.
fn route(storage: &Storage<TestPlatform>, name: u8) -> KeyRoute {
    storage
        .route(&key(name))
        .expect("premise: the index routes every key")
}

/// Whether no two of the three values are equal.
fn distinct<T: PartialEq>(of: [T; 3]) -> bool {
    of[0] != of[1] && of[0] != of[2] && of[1] != of[2]
}

/// What one key read through the volume showed.
#[derive(Debug)]
struct KeyRead {
    /// The status and the bytes the read delivered, or the refusal that started no read.
    outcome: Result<(ReadStatus, Vec<u8>), KeyReadError>,
    /// Read commands the device accepted from the call to the read's `Done`, or to the refusal.
    device_reads: usize,
}

#[unit_fixture]
/// Reads `[name; 32]` through `Volume::read_key` and drives the read it starts to its `Done`.
fn key_read<'s>(
    dev: &mut Device<'s, '_>,
    reader: &mut Registration<'s, TestPlatform>,
    name: u8,
) -> KeyRead {
    let before = dev.control.accepted(Operation::Read);
    let outcome = dev
        .volume
        .read_key(reader, &key(name), RETRIES, &mut budget(), u64::MAX)
        .map(|op| {
            let delivered = drive(&mut dev.volume, &dev.control, op);
            (delivered.status, delivered.bytes)
        });
    KeyRead {
        outcome,
        device_reads: dev.control.accepted(Operation::Read) - before,
    }
}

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
    /// The key read of the published key, made once the lookup's lease is dropped.
    read: KeyRead,
}

/// What one storage showed for two published keys and one key never published.
#[derive(Debug)]
struct Seen {
    /// The key published first, then the key published second.
    hits: [Hit; 2],
    /// The routes of the key published first, the key published second and the key never published.
    routes: [KeyRoute; 3],
    /// The outcome of the lookup of the key never published: the object its lease names, or its refusal.
    absent: Result<AllocationId, LookupError>,
    /// The key read of the key never published.
    absent_read: KeyRead,
}

#[unit_fixture]
/// Publishes the keys `[first; 32]` and `[second; 32]` in that order under the one-chain seam, reads the
/// routes of both and of `[absent; 32]`, looks both up and then `[absent; 32]`, drops the leases, and reads
/// the three keys through the volume. Every fixture is gone when it returns.
fn looked_up(first: u8, second: u8, absent: u8) -> Seen {
    let limits = [8usize];
    let mut storage = storage(8, &index_config(&limits, (1, 1), 1));
    install_seam(&mut storage, one_chain);
    ticks(&storage, &[Some(1)]);
    let names = [first, second];
    let published = names.map(|name| publish(&storage, key(name), DEADLINE, &body(name)));
    let routes = [first, second, absent].map(|name| route(&storage, name));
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
    let mut spent = [budget(), budget()];
    let leases = [0, 1].map(|at| reader.lookup(&key(names[at]), RETRIES, &mut spent[at]));
    let missed = reader
        .lookup(&key(absent), RETRIES, &mut budget())
        .map(|lease| lease.id());
    let held = published.map(|id| refs(&storage, id));
    let found = leases.map(|lease| lease.map(|lease| lease.id()));
    let mut hits = Vec::with_capacity(2);
    for (at, payload) in payloads.into_iter().enumerate() {
        hits.push(Hit {
            published: published[at],
            payload,
            found: found[at],
            comparisons: spent[at].counters().comparisons,
            refs: held[at],
            read: key_read(&mut dev, &mut reader, names[at]),
        });
    }
    let absent_read = key_read(&mut dev, &mut reader, absent);
    let second = hits.pop().expect("two hits");
    let first = hits.pop().expect("two hits");
    Seen {
        hits: [first, second],
        routes,
        absent: missed,
        absent_read,
    }
}

#[unit_fixture]
/// Each lookup returned a lease on its own key's object, holding one more reference on it, and the key never
/// published was `Missing`. Each key read delivered its own key's bytes, the second on the device reads the
/// first took; the key read of the key never published was refused as missing and submitted no device read.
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
            hit.read.outcome,
            Ok((ReadStatus::Complete, hit.payload.clone())),
            "the key read delivers its own key's bytes: {seen:?}"
        );
    }
    assert_eq!(
        seen.absent,
        Err(LookupError::Missing),
        "a key that was never published is missing: {seen:?}"
    );
    assert_eq!(
        seen.absent_read.outcome,
        Err(KeyReadError::Lookup(LookupError::Missing)),
        "the key read of a key that was never published is refused as missing: {seen:?}"
    );
    assert!(
        seen.hits[0].read.device_reads > 0,
        "premise: a key read that delivers bytes submits device reads: {seen:?}"
    );
    assert_eq!(
        seen.hits[1].read.device_reads, seen.hits[0].read.device_reads,
        "the second key's read submits the device reads the first key's does, none for a candidate its lookup passed over: {seen:?}"
    );
    assert_eq!(
        seen.absent_read.device_reads, 0,
        "a key read that finds no object submits no device read: {seen:?}"
    );
}

/// Two keys of one bucket that share a tag each find their own object. The lookup of the key published
/// second passes over the first key's pair: it pays that candidate's validation and fingerprint
/// comparison, two comparisons more than the first key's lookup, and its key read submits no device read
/// for that candidate.
#[test]
fn two_keys_of_one_bucket_and_tag_each_find_their_own_object() {
    let seen = looked_up(0x11, 0x12, 0x13);
    let [first, second, absent] = seen.routes;
    assert_eq!(
        [second, absent].map(|route| (route.shard(), route.bucket(), route.tag())),
        [(first.shard(), first.bucket(), first.tag()); 2],
        "premise: the three keys share one shard, one bucket and one tag: {seen:?}"
    );
    assert!(
        distinct([first, second, absent].map(|route| route.fingerprint())),
        "premise: the three keys have three fingerprints: {seen:?}"
    );
    assert_each_found_its_own(&seen);
    assert_eq!(
        seen.hits[1].comparisons,
        seen.hits[0].comparisons + 2,
        "the shared tag costs the lookup behind it one more candidate's comparisons: {seen:?}"
    );
}

/// The counterpart: two keys of one bucket with their own tags each find their own object, and a key never
/// published, under a third tag of that bucket, is missing. The first key's pair lies in front of the second
/// key's and is no candidate of its lookup, so the second lookup debits the comparisons the first one does.
#[test]
fn two_keys_with_their_own_tags_each_find_their_own_object() {
    let seen = looked_up(0x11, 0x31, 0x51);
    let [first, second, absent] = seen.routes;
    assert_eq!(
        [second, absent].map(|route| (route.shard(), route.bucket())),
        [(first.shard(), first.bucket()); 2],
        "premise: the three keys share one shard and one bucket: {seen:?}"
    );
    assert!(
        distinct([first, second, absent].map(|route| route.tag())),
        "premise: the three keys have three tags: {seen:?}"
    );
    assert_each_found_its_own(&seen);
    assert_eq!(
        seen.hits[1].comparisons, seen.hits[0].comparisons,
        "a pair under another tag costs the lookup behind it no candidate: {seen:?}"
    );
}
