//! `Pool::extent_payload` decodes the payload length of a held object's last extent from its locator's
//! units and the stored record tail. Valid tails decode to the payload lengths 0, 1, IO_UNIT - 116 and
//! IO_UNIT + 1 - 116, and an extent that is not the last to EXTENT_PAYLOAD; a tail whose record length no payload
//! gives panics, and so does a locator of no unit; the panic under a pool-gate hold poisons the gate.
//!
//! Each decoding runs under `catch_unwind` and ends as a value, a payload length or a panic's message, so a
//! decoding that returns where it must panic fails an assertion on that value and the test ends with its result
//! line. The record length a payload gives is restated here from the record format (108 fixed bytes and a table
//! of 4-byte entries, one and one more per window of the payload), so the expected outcome of every tail comes
//! from that rule and not from the decoder.

use std::panic::{AssertUnwindSafe, catch_unwind};

use super::extent::ExtentLocator;
use super::gate::GateError;
use super::geometry::EXTENT_PAYLOAD;
use super::layout::IO_UNIT;
use super::lookup_tests::ready;
use super::owner::Pool;
use super::owner_tests::{locator, pool};

const NO_PAYLOAD: &str = "a held record's length names no payload";
const NO_UNIT: &str = "a held record's locator spans no unit";

/// How one decoding ended.
#[derive(Debug, PartialEq, Eq)]
enum Decoded {
    Payload(usize),
    Panicked(String),
}

#[unit_fixture]
fn message(payload: Box<dyn std::any::Any + Send>) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|message| (*message).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_default()
}

#[unit_fixture]
/// One call of the decoder, with its panic caught.
fn decode(live: &Pool, locator: ExtentLocator, tail: Option<u16>) -> Decoded {
    match catch_unwind(AssertUnwindSafe(|| live.extent_payload(locator, tail))) {
        Ok(payload) => Decoded::Payload(payload),
        Err(payload) => Decoded::Panicked(message(payload)),
    }
}

/// The length of the record that holds `payload` bytes under `chunk`-byte windows.
fn record_of(payload: u64, chunk: u64) -> u64 {
    108 + 4 * (1 + payload.div_ceil(chunk)) + payload
}

/// What decoding the last extent of `units` units under `tail` must give: the one payload length whose record
/// is that long, or the panic.
fn expected(units: u32, tail: u16, chunk: u64) -> Decoded {
    let last = if tail == 0 {
        IO_UNIT as u64
    } else {
        u64::from(tail)
    };
    let record = (u64::from(units) - 1) * IO_UNIT as u64 + last;
    match (0..=record).find(|&payload| record_of(payload, chunk) == record) {
        Some(payload) => Decoded::Payload(payload as usize),
        None => Decoded::Panicked(NO_PAYLOAD.to_owned()),
    }
}

#[unit_fixture]
/// The property's valid tails: an empty payload's record, a one-byte payload's, a tail of zero filling the last
/// unit, a second unit holding one byte, and an extent that is not the last.
fn valid_tails(live: &Pool) -> [Decoded; 5] {
    [
        decode(live, locator(1), Some(112)),
        decode(live, locator(1), Some(117)),
        decode(live, locator(1), Some(0)),
        decode(live, locator(2), Some(1)),
        decode(live, locator(1), None),
    ]
}

#[unit_fixture]
fn valid_payloads() -> [Decoded; 5] {
    [
        0,
        1,
        IO_UNIT - 116,
        IO_UNIT + 1 - 116,
        EXTENT_PAYLOAD as usize,
    ]
    .map(Decoded::Payload)
}

#[unit_fixture]
/// How the pool gate reads to one quiet try, which the try releases at once when it takes the gate.
fn gate(live: &Pool) -> Option<GateError> {
    live.try_lock_quiet().map(|access| access.release()).err()
}

/// The property's valid tails decode to its payload lengths. Then every tail in the gap between an empty
/// payload's record and a one-byte payload's, tails shorter than a header, and the tails on either side of the
/// next table entry's gap on two units each end as the record format says: a payload length where one gives
/// that record length, the panic where none does. A locator of no unit panics under a tail that is valid on one
/// unit. The valid tails decode again afterwards.
#[test]
fn a_tail_decodes_to_its_payload_or_panics_when_no_payload_gives_its_record_length() {
    let storage = ready(8);
    let live = pool(&storage);
    let chunk = u64::from(storage.record.chunk_len());
    assert_eq!(valid_tails(live), valid_payloads());
    assert_eq!(
        [
            expected(1, 112, chunk),
            expected(1, 117, chunk),
            expected(1, 0, chunk),
            expected(2, 1, chunk)
        ],
        valid_payloads()[..4],
        "premise: the restated record format gives the property's payload lengths"
    );

    let mut refused = 0;
    let one_unit = [
        1, 56, 107, 108, 111, 112, 113, 114, 115, 116, 117, 118, 4095,
    ];
    let two_units = [0, 1, 2, 116, 117, 118, 119, 120, 121, 122, 4095];
    for (units, tails) in [(1, &one_unit[..]), (2, &two_units[..])] {
        for &tail in tails {
            let wanted = expected(units, tail, chunk);
            refused += usize::from(matches!(wanted, Decoded::Panicked(_)));
            assert_eq!(
                decode(live, locator(units), Some(tail)),
                wanted,
                "{units} unit(s), tail {tail}"
            );
        }
    }
    assert!(
        refused >= 9,
        "premise: the tails sample record lengths no payload gives ({refused})"
    );
    for tail in [113, 114, 115, 116, 1, 111] {
        assert_eq!(
            decode(live, locator(1), Some(tail)),
            Decoded::Panicked(NO_PAYLOAD.to_owned()),
            "one unit, tail {tail}"
        );
    }

    assert_eq!(
        decode(live, ExtentLocator::from_bits(0), Some(117)),
        Decoded::Panicked(NO_UNIT.to_owned())
    );
    assert_eq!(valid_tails(live), valid_payloads());
    assert_eq!(gate(live), None, "no decoding here ran under the gate");
}

/// Under a hold of the pool gate, the valid tails decode and the hold ends with the gate open. A tail whose
/// record length no payload gives, decoded under the next hold, panics, and the hold that the panic ends leaves
/// the gate poisoned: a try reads `Poisoned`, a waiting take gets nothing, and the pool report carries no ledger.
#[test]
fn the_panic_of_a_decoding_under_a_pool_gate_hold_poisons_the_gate() {
    let storage = ready(8);
    let live = pool(&storage);

    let held = live.lock().unwrap();
    let valid = valid_tails(live);
    drop(held);
    assert_eq!(valid, valid_payloads());
    assert_eq!(
        gate(live),
        None,
        "the hold over valid tails leaves the gate open"
    );
    assert!(storage.pool_report().unwrap().ledger.is_some());

    let under_the_hold = catch_unwind(AssertUnwindSafe(|| {
        let _held = live.lock().unwrap();
        live.extent_payload(locator(1), Some(114))
    }));
    let ended = match under_the_hold {
        Ok(payload) => Decoded::Payload(payload),
        Err(payload) => Decoded::Panicked(message(payload)),
    };
    let after = gate(live);
    assert_eq!(ended, Decoded::Panicked(NO_PAYLOAD.to_owned()));
    assert_eq!(after, Some(GateError::Poisoned));
    assert!(live.lock().is_none());
    assert_eq!(storage.pool_report().unwrap().ledger, None);
}

/// The same hold over a locator of no unit: the decoding panics and the gate is poisoned.
#[test]
fn the_panic_of_a_locator_of_no_unit_under_a_pool_gate_hold_poisons_the_gate() {
    let storage = ready(8);
    let live = pool(&storage);
    let under_the_hold = catch_unwind(AssertUnwindSafe(|| {
        let _held = live.lock().unwrap();
        live.extent_payload(ExtentLocator::from_bits(0), Some(117))
    }));
    let ended = match under_the_hold {
        Ok(payload) => Decoded::Payload(payload),
        Err(payload) => Decoded::Panicked(message(payload)),
    };
    let after = gate(live);
    assert_eq!(ended, Decoded::Panicked(NO_UNIT.to_owned()));
    assert_eq!(after, Some(GateError::Poisoned));
}
