//! Reads that end in a header mismatch, judged by the oracle's delivery rule.
//!
//! The oracle names the violation "bytes were exposed before a header mismatch": a read that
//! ends in a header mismatch has handed out no byte of the record.
//!
//! Each test publishes two one-extent objects of four chunks through the production fill and volume
//! over the simulated disk, reads both through `Volume::read`, records each read as a delivery row
//! with the bytes its `Chunk` events carried, and judges the rows with `oracle::check_within`, whose
//! rule for a delivery `Damaged(HeaderMismatch)` is that one. The faulted test damages the first
//! sector of one object's record, which holds its header, and one sector of the other object's
//! second chunk before the reads; its counterpart reads the same two objects undamaged.
//!
//! The read of the damaged header is the witness that a header mismatch was reached. The read of the
//! damaged chunk hands out its verified first chunk and must end `ChunkMismatch`: a change that ends
//! it under the header's status reports a header mismatch after exposing bytes.

use super::oracle_custody_tests::{META, Watch, generated};
use super::owner_fixture::{arena, publish, storage};
use super::publish_tests::key;
use super::strength_tests::{PAYLOAD, RECORD, delivered};
use super::volume::ReadStatus;
use super::volume_fixture::{Device, device_byte};
use crate::oracle::{KeyId, Label, Obligation, Recorder, SearchBudget, Verdict, check_within};

const CHUNK: usize = RECORD.chunk;
/// The record's header: 108 bytes and five 4-byte checksums. A chunk is one `CHUNK`-byte window of
/// the record, so the first chunk holds `CHUNK - HEADER` payload bytes.
const HEADER: usize = RECORD.header;
/// The object whose record header the faulted test damages.
const HEADER_OBJECT: (KeyId, Label) = (KeyId(0), Label(1));
/// The object whose second chunk the faulted test damages. The oracle admits a label under one key
/// only, so the two objects carry different labels.
const CHUNK_OBJECT: (KeyId, Label) = (KeyId(1), Label(2));

/// How one read ended and how many bytes its `Chunk` events handed out before its `Done`; `None`
/// when the lookup missed, the volume refused the read or no `Done` arrived within the read's ticks.
type Ending = Option<(ReadStatus, usize)>;

/// What one run of the two reads left behind.
struct Seen {
    header_object: Ending,
    chunk_object: Ending,
    /// The oracle's verdict on the run's rows.
    verdict: Verdict,
}

/// Publishes the two objects, damages the header object's first record sector and the second
/// sector of the chunk object's second chunk when `damaged`, reads both and judges the rows.
fn run(damaged: bool) -> Seen {
    let (storage, arena) = (storage(8), arena(4));
    let mut device = Device::new(&storage, &arena);
    let mut w = Watch::in_episode(&storage, 1);
    let objects = [(key(1), HEADER_OBJECT), (key(2), CHUNK_OBJECT)];
    let mut starts = [0u64; 2];
    for (start, (object, owner)) in starts.iter_mut().zip(&objects) {
        let payload = generated(owner.0, owner.1, PAYLOAD);
        publish(&storage, &mut device, object, META, &payload);
        let at = w.published((&storage, &device), object, *owner, &payload);
        let locator =
            storage.live_pool().expect("premise: a live pool").records()[at.0 as usize].locator();
        *start = device_byte(&storage, locator) as u64;
    }
    if damaged {
        device.control.damage(starts[0], 512);
        device.control.damage(starts[1] + (CHUNK + 512) as u64, 512);
    }
    let mut endings = [None; 2];
    for (ending, (object, owner)) in endings.iter_mut().zip(&objects) {
        let mut reader = storage.register().expect("premise: a registration");
        if let Some((lease, op)) = w.lookup(&storage, &mut reader, object, *owner) {
            let ended = delivered(
                &mut w,
                (&mut device, &arena),
                &lease,
                (op, *owner, PAYLOAD),
                None,
            );
            *ending = ended.map(|ended| (ended.status, ended.bytes));
            w.returned(lease);
        }
    }
    let verdict = check_within(
        &Recorder::rebuilt(w.rec.rows().iter().cloned()),
        RECORD,
        &mut SearchBudget::per_key(),
    );
    drop(device);
    drop((storage, arena));
    Seen {
        header_object: endings[0],
        chunk_object: endings[1],
        verdict,
    }
}

#[unit_fixture]
/// The bytes a read that ended `HeaderMismatch` handed out, `None` for any other ending.
fn exposed_before_header_mismatch(ending: Ending) -> Option<usize> {
    match ending {
        Some((ReadStatus::HeaderMismatch(_), bytes)) => Some(bytes),
        _ => None,
    }
}

/// A read of a record whose header is damaged ends in a header mismatch with no byte handed out,
/// and the read of a record whose second chunk is damaged, which hands out its first chunk, does
/// not end in a header mismatch.
#[test]
fn a_read_that_ends_in_a_header_mismatch_has_handed_out_no_byte() {
    let seen = run(true);
    assert!(
        matches!(seen.header_object, Some((ReadStatus::HeaderMismatch(_), _))),
        "premise: the read of the damaged header ends in a header mismatch, got {:?}",
        seen.header_object
    );
    assert!(
        seen.chunk_object.is_some(),
        "premise: the read of the damaged chunk reaches its Done"
    );
    for (name, ending) in [
        ("damaged header", seen.header_object),
        ("damaged chunk", seen.chunk_object),
    ] {
        assert!(
            matches!(exposed_before_header_mismatch(ending), None | Some(0)),
            "bytes were exposed before a header mismatch: the read of the {name} ended \
             {ending:?} (status, bytes handed out); the oracle judged the rows {:?}",
            seen.verdict
        );
    }
    assert!(
        matches!(seen.verdict, Verdict::Pass(activations) if activations.count(Obligation::Contain) > 0),
        "the oracle judges the two deliveries and passes them, got {:?}",
        seen.verdict
    );
    assert_eq!(
        seen.chunk_object,
        Some((ReadStatus::ChunkMismatch { index: 1 }, CHUNK - HEADER)),
        "the read of the damaged chunk ends in that chunk's mismatch after exactly its verified \
         first chunk"
    );
}

/// Counterpart without the damage: the same two objects read the same way complete with every byte,
/// and the oracle passes their deliveries.
#[test]
fn the_same_reads_of_the_undamaged_objects_complete_with_every_byte() {
    let seen = run(false);
    assert_eq!(
        (seen.header_object, seen.chunk_object),
        (
            Some((ReadStatus::Complete, PAYLOAD)),
            Some((ReadStatus::Complete, PAYLOAD))
        )
    );
    assert!(
        matches!(seen.verdict, Verdict::Pass(_)),
        "the oracle passes two complete deliveries, got {:?}",
        seen.verdict
    );
}
