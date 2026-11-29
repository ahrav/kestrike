//! A read through a lease on another key's object of the same fingerprint.
//!
//! The oracle's rule "a colliding candidate passed header verification". A lookup matches an
//! object by its fingerprint alone, so a lookup of key J may return a lease on key K's object when both keys
//! have one fingerprint. The read through that lease must end at the header's key check, before any chunk is
//! judged: `HeaderMismatch(Key)` with no byte exposed.
//!
//! The scenario runs the production storage, volume and simulated disk under a hasher that gives the keys
//! `key(0x11)` (K, the owner) and `key(0x12)` (J, the stranger) one fingerprint (`publish_tests::install_seam`
//! with `one_fingerprint`). It publishes K's four-chunk object, damages 512 bytes of the record's first payload
//! chunk on the device media, looks one key up and reads through the lease the lookup returns. It records the
//! publication, the lookup and the delivery as oracle rows and has the history oracle judge them.
//!
//! - Looked up under J, the read ends `HeaderMismatch(Key)` with no byte, the volume counts one lookup false
//!   positive, and the oracle passes the rows: a lookup of J that acquired K's object and a delivery that
//!   failed at the header.
//! - Looked up under K, the same record ends `ChunkMismatch { index: 0 }` with no byte, and the oracle passes
//!   those rows too. This counterpart shows the premise of the first test: the record's header is intact and its
//!   first chunk is damaged, so a read of J that got past the header's key check would end in that chunk's
//!   mismatch, which the oracle rejects under that rule.

use super::oracle_custody_tests::{META, Watch, allocation, generated, held, lengths};
use super::owner_fixture::{CHUNK_LEN, arena, publish, storage};
use super::publish_tests::{install_seam, key, one_fingerprint};
use super::record::HeaderMismatch;
use super::strength_tests::outcome;
use super::volume::ReadStatus;
use super::volume_fixture::{Device, device_byte, drive};
use crate::index::Key;
use crate::oracle::{
    ActionKind, Geometry, KeyId, Label, Obligation, Recorder, SearchBudget, Verdict, check_within,
};

/// The owner's key in the oracle's rows: the key the object is published under.
const K: KeyId = KeyId(0);
/// The stranger's key in the oracle's rows: another key with the owner's fingerprint.
const J: KeyId = KeyId(1);
/// The label of the one object.
const A: Label = Label(1);

/// Payload of the object: three chunk lengths plus 100 bytes, spanning four chunks.
const PAYLOAD: usize = 3 * CHUNK_LEN as usize + 100;

/// The record geometry the oracle judges deliveries under: the chunk length and the header of a four-chunk
/// record.
const RECORD: Geometry = Geometry {
    chunk: CHUNK_LEN as usize,
    header: 108 + (PAYLOAD.div_ceil(CHUNK_LEN as usize) + 1) * 4,
};

/// What one read through a looked-up lease showed.
#[derive(Debug)]
struct Seen {
    /// Whether the lease the lookup returned names the owner's object.
    acquired_owner_object: bool,
    /// How the read ended.
    status: ReadStatus,
    /// Payload bytes the read handed off.
    exposed: usize,
    /// Lookup false positives the volume counted for this read.
    false_positives: u64,
    /// The oracle's verdict on the recorded publication, lookup and delivery.
    verdict: Verdict,
}

/// Publishes K's object in a storage where K and J have one fingerprint, damages 512 bytes of the record's
/// first payload chunk on the device media, looks up J when `stranger` and K otherwise, and reads through the
/// lease. An `Err` names a premise that did not form.
fn read_damaged_object(stranger: bool) -> Result<Seen, &'static str> {
    let mut storage = storage(8);
    install_seam(&mut storage, one_fingerprint);
    let storage = storage;
    let arena = arena(4);
    let mut device = Device::new(&storage, &arena);
    let mut w = Watch::in_episode(&storage, 1);
    let (owner, other) = (key(0x11), key(0x12));
    let fingerprint = |k: &Key| storage.route(k).map(|route| route.fingerprint());
    if fingerprint(&owner).is_none() || fingerprint(&owner) != fingerprint(&other) {
        return Err("premise: the two keys have one fingerprint");
    }
    let payload = generated(K, A, PAYLOAD);
    publish(&storage, &mut device, &owner, META, &payload);
    let at = w.published((&storage, &device), &owner, (K, A), &payload);
    let locator = storage.live_pool().expect("a live pool").records()[at.0 as usize].locator();
    let start = device_byte(&storage, locator) as u64;
    // The header ends at byte `RECORD.header`, below 512; the first chunk's payload covers the next 8,192.
    device.control.damage(start + 512, 512);

    let (object, requested) = if stranger { (other, J) } else { (owner, K) };
    let mut reader = storage.register().expect("a registration");
    let Some((lease, op)) = w.lookup(&storage, &mut reader, &object, (requested, A)) else {
        return Err("premise: the lookup returns a lease");
    };
    let acquired_owner_object = held(&lease) == at;
    let before = device.volume.report().lookup_false_positives;
    let Ok(read) = device.volume.read(lease.duplicate(), u64::MAX) else {
        return Err("premise: the volume admits the read");
    };
    w.duplicate_taken(at);
    let delivered = drive(&mut device.volume, &device.control, read);
    // The lengths and identity of the verified header, the publication's when no header verified.
    let (lens, identity) = delivered.info.map_or(
        (lengths(PAYLOAD), (device.volume.session(), allocation(at))),
        |info| {
            (
                (info.metadata_len(), u64::from(info.body_len())),
                (info.identity().session, info.identity().allocation),
            )
        },
    );
    let exposed = delivered.bytes.len();
    w.rec.delivered(
        op,
        (requested, A),
        lens,
        identity,
        outcome(delivered.status),
        delivered.bytes,
    );
    w.duplicate_returned(at);
    w.returned(lease);
    let false_positives = device.volume.report().lookup_false_positives - before;

    let mut rows = w.rec.rows().to_vec();
    if stranger {
        // The lookup requested J and acquired K's object: the row names the object's key as its candidate.
        for row in rows
            .iter_mut()
            .filter(|row| row.kind == ActionKind::Lookup && row.op == op)
        {
            row.candidate_key = Some(K);
        }
    }
    let verdict = check_within(
        &Recorder::rebuilt(rows),
        RECORD,
        &mut SearchBudget::per_key(),
    );
    Ok(Seen {
        acquired_owner_object,
        status: delivered.status,
        exposed,
        false_positives,
        verdict,
    })
}

/// Panics unless the oracle passed the rows and judged the delivery's containment; a violation is named by
/// its rule.
fn assert_oracle_passes(seen: &Seen) {
    match &seen.verdict {
        Verdict::Pass(activations) => assert!(
            activations.count(Obligation::Contain) > 0,
            "the oracle passed the rows without judging the delivery: {:?}",
            seen.verdict
        ),
        Verdict::Violation(violation) => panic!(
            "the oracle rejected the read with the rule {:?} (the read ended {:?})",
            violation.rule, seen.status
        ),
        other => panic!("the oracle did not judge the rows: {other:?}"),
    }
}

/// A lookup of J returns K's object, whose first chunk is damaged. The read ends at the header's key check:
/// `HeaderMismatch(Key)`, no byte, one lookup false positive, and the oracle passes the recorded rows.
#[test]
fn a_read_through_another_keys_object_ends_at_the_header_key_check() {
    let seen = read_damaged_object(true);
    let seen = seen.unwrap_or_else(|premise| panic!("{premise}"));
    assert!(
        seen.acquired_owner_object,
        "premise: the lookup of J returns the lease of K's object"
    );
    assert_oracle_passes(&seen);
    assert_eq!(
        (seen.status, seen.exposed),
        (ReadStatus::HeaderMismatch(HeaderMismatch::Key), 0),
        "a read through a colliding candidate ends at the header's key check with no byte exposed"
    );
    assert_eq!(
        seen.false_positives, 1,
        "the volume counts the key mismatch as one lookup false positive"
    );
}

/// The counterpart without the collision: a lookup of K returns K's own object with the same damage. The header
/// verifies, the read ends in the first chunk's mismatch with no byte, and the oracle passes the recorded rows.
#[test]
fn a_read_of_the_owners_key_passes_the_header_and_ends_at_the_damaged_first_chunk() {
    let seen = read_damaged_object(false);
    let seen = seen.unwrap_or_else(|premise| panic!("{premise}"));
    assert!(
        seen.acquired_owner_object,
        "premise: the lookup of K returns the lease of K's object"
    );
    assert_oracle_passes(&seen);
    assert_eq!(
        (seen.status, seen.exposed),
        (ReadStatus::ChunkMismatch { index: 0 }, 0),
        "the record's header is intact and its first chunk is damaged"
    );
    assert_eq!(
        seen.false_positives, 0,
        "the owner's own read is no false positive"
    );
}
