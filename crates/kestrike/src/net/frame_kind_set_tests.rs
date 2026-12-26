//! `Kind` and `Status` are closed sets: an unlisted value rejects the
//! frame. The kinds are the bytes 1 to 29 and the statuses the values 1 to 28.
//!
//! The inputs are the byte-assembled version 3 vectors of `fuzz/corpus/frame`,
//! one for each kind byte 1 to 29. Each kind and status test edits the kind
//! byte, or the status field, of a vector at its literal offset and
//! recomputes the header crc with the bitwise crc of `net::frame_tests`, so
//! the edited field is the only one that is wrong. Every expected value is
//! computed from the byte the test wrote: a kind exactly for 1 to 29 on a
//! header of that kind's shape, and otherwise `FrameError::Kind` naming that
//! byte. A listed kind byte written on a header of another kind's shape
//! fails on the first field the written kind's rule refuses.
//!
//! PARKED, kind 29, carries the request and the key and nothing else: the
//! case of its field rule edits the fields beside the kind byte, writing
//! each other field of its vector, and a body byte, and names the field the
//! frame fails with.

use super::datagram::HEADER_LEN;
use super::frame::tests::{vector, vectors};
use super::frame::{
    Direction, Field, FrameError, Kind, Status, VERSION, canonical, checked, parse,
};
use super::frame_tests::{crc, reseal};
use super::tag_input_tests::{ENDPOINT, PEER, ring};

/// The header offset of the kind byte.
const KIND_AT: usize = 10;
/// The header offset of the big-endian request field.
const REQUEST_AT: usize = 56;
/// The header offset of the big-endian allocation field, the first of the object fields.
const ALLOCATION_AT: usize = 72;
/// The header offset of the key, which the status, reserved and duration fields precede.
const KEY_AT: usize = 128;
/// The header offset of the big-endian status field.
const STATUS_AT: usize = 120;

/// Whether the property lists `byte` as a kind.
fn listed(byte: u8) -> bool {
    (1..=29).contains(&byte)
}

/// One corpus vector for each kind byte 1 to 29, in that order.
fn one_vector_of_each_kind() -> Vec<Vec<u8>> {
    let all = vectors();
    (1..=29u8)
        .map(|byte| {
            all.iter()
                .find(|(_, bytes)| bytes[KIND_AT] == byte)
                .unwrap_or_else(|| panic!("premise: no corpus vector has the kind byte {byte}"))
                .1
                .clone()
        })
        .collect()
}

/// `frame` with its kind byte set to `byte` and its header crc recomputed.
fn with_kind_byte(frame: &[u8], byte: u8) -> Vec<u8> {
    let mut edited = frame.to_vec();
    edited[KIND_AT] = byte;
    reseal(&mut edited);
    edited
}

/// What the three readers make of `bytes`: the kind byte `parse` and the ordered checks name, or their error, and the kind byte of the branch-light path.
fn read(bytes: &[u8]) -> (Result<u8, FrameError>, Result<u8, FrameError>, Option<u8>) {
    let (head, body) = bytes
        .split_first_chunk::<HEADER_LEN>()
        .expect("premise: a vector holds a whole header");
    (
        parse(crc(), bytes, false).map(|frame| frame.header().kind as u8),
        checked(crc(), bytes, false).map(|frame| frame.header().kind as u8),
        canonical(head, body).map(|kind| kind as u8),
    )
}

/// For every byte, `Kind::from_wire` gives a kind exactly for 1 to 29, and that kind's discriminant is the byte.
#[test]
fn from_wire_names_a_kind_exactly_for_the_bytes_1_to_29() {
    let wrong: Vec<(u8, Option<u8>)> = (0..=255u8)
        .map(|byte| (byte, Kind::from_wire(byte).map(|kind| kind as u8)))
        .filter(|&(byte, found)| found != listed(byte).then_some(byte))
        .collect();
    assert!(
        wrong.is_empty(),
        "the kind set is not the bytes 1 to 29; (byte, kind byte named): {wrong:?}"
    );
}

/// KINDS-BY-VERSION: the set of kinds and the direction of each kind change only under a new version number.
#[test]
fn the_kinds_of_the_version_and_their_directions_are_those_of_its_committed_vectors() {
    let ring = ring();
    let mut committed = std::collections::BTreeSet::new();
    for (name, bytes) in vectors() {
        assert_eq!(
            u16::from_be_bytes([bytes[8], bytes[9]]),
            VERSION,
            "{name}: the version field"
        );
        let frame = parse(crc(), &bytes, false).expect("canonical");
        let admitted: Vec<u8> = [Direction::ClientToOwner, Direction::OwnerToClient]
            .into_iter()
            .filter(|&direction| ring.authenticate(&frame, PEER, ENDPOINT, direction).is_ok())
            .map(|direction| direction as u8)
            .collect();
        assert_eq!(admitted.len(), 1, "{name}: its tag admits one direction");
        committed.insert((bytes[KIND_AT], admitted[0]));
    }
    let listed: Vec<(u8, u8)> = (0..=255u8)
        .filter_map(|byte| Kind::from_wire(byte).map(|kind| (byte, kind.direction() as u8)))
        .collect();
    assert_eq!(
        listed,
        Vec::from_iter(committed),
        "(kind byte, direction byte): `Kind` against the vectors of version {VERSION}"
    );
    let toward_owner: Vec<u8> = listed
        .iter()
        .filter(|&&(_, direction)| direction == Direction::ClientToOwner as u8)
        .map(|&(kind, _)| kind)
        .collect();
    assert_eq!(
        (VERSION, listed.len(), toward_owner),
        (4, 29, vec![1, 3, 5, 8, 11, 12, 14, 16, 20, 21, 25, 27]),
        "version 4: the kinds 1 to 29 and those a client sends"
    );
}

/// The control without the fault: a header canonical for each listed kind parses to that kind, before and after its crc is recomputed.
#[test]
fn a_canonical_header_of_each_listed_kind_parses_to_that_kind() {
    for (byte, frame) in (1..=29u8).zip(one_vector_of_each_kind()) {
        assert_eq!(
            with_kind_byte(&frame, byte),
            frame,
            "premise: recomputing the crc of the vector of kind byte {byte} keeps its bytes"
        );
        assert_eq!(
            read(&frame),
            (Ok(byte), Ok(byte), Some(byte)),
            "the canonical header of the listed kind byte {byte} parses to that kind"
        );
    }
}

/// On a header canonical for each of the 29 kinds, every unlisted kind byte fails `parse` and the ordered checks with `FrameError::Kind` naming the byte, and the branch-light path names no kind.
#[test]
fn an_unlisted_kind_byte_fails_with_the_kind_error_on_every_canonical_header() {
    let mut wrong = Vec::new();
    for (canonical_for, frame) in (1..=29u8).zip(one_vector_of_each_kind()) {
        for byte in (0..=255u8).filter(|&byte| !listed(byte)) {
            let found = read(&with_kind_byte(&frame, byte));
            let refused = Err(FrameError::Kind { found: byte });
            if found != (refused, refused, None) {
                wrong.push((canonical_for, byte, found));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} unlisted kind bytes did not fail with FrameError::Kind; the first (header's kind, byte written, what parse, the ordered checks and the branch-light path gave): {:?}",
        wrong.len(),
        wrong.first()
    );
}

/// A header canonical for INVALIDATED, kind 28, fails with `FrameError::Kind` once its kind byte is 30, 0 or 255; the bytes 27 and 28, which share the header's shape, parse to INVALIDATE and INVALIDATED, and the byte 29 reads as PARKED and fails on the allocation field, where the vector holds its interval's low end.
#[test]
fn the_kind_byte_30_on_an_invalidated_header_fails_with_the_kind_error() {
    let invalidated = vector("v4-invalidated");
    assert_eq!(
        invalidated[KIND_AT],
        Kind::Invalidated as u8,
        "premise: the vector is INVALIDATED"
    );
    for byte in [27u8, 28] {
        assert_eq!(
            read(&with_kind_byte(&invalidated, byte)),
            (Ok(byte), Ok(byte), Some(byte)),
            "the listed kind byte {byte} on the INVALIDATED header parses to that kind"
        );
    }
    for byte in [30u8, 0, 255] {
        let refused = Err(FrameError::Kind { found: byte });
        assert_eq!(
            read(&with_kind_byte(&invalidated, byte)),
            (refused, refused, None),
            "the unlisted kind byte {byte} on the INVALIDATED header fails with FrameError::Kind"
        );
    }
    assert_ne!(
        invalidated[ALLOCATION_AT..ALLOCATION_AT + 8],
        [0; 8],
        "premise: the INVALIDATED vector holds a nonzero low end"
    );
    let refused = Err(FrameError::Field {
        kind: Kind::Parked,
        field: Field::Allocation,
    });
    assert_eq!(
        read(&with_kind_byte(&invalidated, 29)),
        (refused, refused, None),
        "the kind byte 29 on the INVALIDATED header fails PARKED's rule for the allocation field"
    );
}

/// PARKED's field rule on its vector: the frame travels owner to client, parses with any request and any key, and fails once any other object, length, fragment, grant, status or duration field holds a one, or once it carries a body byte, naming that field. The fields are written at their literal offsets, in the order the ordered checks read them.
#[test]
fn a_parked_frame_carries_its_request_and_key_and_fails_on_every_other_field() {
    let parked = vector("v4-parked");
    assert_eq!(
        parked[KIND_AT],
        Kind::Parked as u8,
        "premise: the vector is PARKED"
    );
    assert_eq!(parked.len(), HEADER_LEN, "the vector carries no body");
    assert_eq!(Kind::Parked.direction(), Direction::OwnerToClient);
    assert_eq!(read(&parked), (Ok(29), Ok(29), Some(29)));
    assert!(
        parked[ALLOCATION_AT..KEY_AT].iter().all(|&byte| byte == 0),
        "every field from the allocation to the key is zero on the vector"
    );
    for at in (REQUEST_AT..REQUEST_AT + 8).chain(KEY_AT..KEY_AT + 32) {
        let mut edited = parked.clone();
        edited[at] ^= 0x5A;
        reseal(&mut edited);
        assert_eq!(
            read(&edited),
            (Ok(29), Ok(29), Some(29)),
            "a PARKED frame with another request or key byte at {at} parses"
        );
    }
    for zeroed in [REQUEST_AT..REQUEST_AT + 8, KEY_AT..KEY_AT + 32] {
        let mut edited = parked.clone();
        edited[zeroed.clone()].fill(0);
        reseal(&mut edited);
        assert_eq!(
            read(&edited),
            (Ok(29), Ok(29), Some(29)),
            "a PARKED frame with zero bytes at {zeroed:?}, a zero request or a zero key, parses"
        );
    }
    let fields = [
        (STATUS_AT + 1, Field::Status),
        (ALLOCATION_AT + 7, Field::Allocation),
        (80 + 7, Field::Total),
        (88 + 3, Field::MetadataLen),
        (92 + 3, Field::BodyLen),
        (96 + 3, Field::Index),
        (100 + 3, Field::Count),
        (104 + 7, Field::Offset),
        (116 + 3, Field::Grant),
        (124 + 3, Field::Remaining),
    ];
    for (at, field) in fields {
        let mut edited = parked.clone();
        edited[at] = 1;
        reseal(&mut edited);
        let refused = Err(FrameError::Field {
            kind: Kind::Parked,
            field,
        });
        assert_eq!(
            read(&edited),
            (refused, refused, None),
            "a PARKED frame with a one at byte {at} fails on {field:?}"
        );
    }
    let mut bodied = parked.clone();
    bodied[112 + 3] = 1;
    bodied.push(0);
    reseal(&mut bodied);
    let refused = Err(FrameError::Field {
        kind: Kind::Parked,
        field: Field::DatagramLen,
    });
    assert_eq!(
        read(&bodied),
        (refused, refused, None),
        "a PARKED frame that declares and carries one body byte fails on its datagram length"
    );
}

/// The status half: `Status::from_wire` names a status exactly for 1 to 28, and an ERROR or a PUT ERROR whose status is 0, 29 or 65535 fails with `Field::Status`, while its vector's own status parses.
#[test]
fn an_unlisted_status_fails_error_and_put_error_with_the_status_field() {
    let wrong: Vec<(u16, Option<u16>)> = (0..=u16::MAX)
        .map(|value| (value, Status::from_wire(value).map(|status| status as u16)))
        .filter(|&(value, found)| found != (1..=28).contains(&value).then_some(value))
        .collect();
    assert!(
        wrong.is_empty(),
        "the status set is not the values 1 to 28; (value, status named): {wrong:?}"
    );
    let vectors = one_vector_of_each_kind();
    for kind in [Kind::Error, Kind::PutError] {
        let frame = &vectors[kind as usize - 1];
        let byte = kind as u8;
        assert_eq!(
            read(frame),
            (Ok(byte), Ok(byte), Some(byte)),
            "premise: the vector of {kind:?} parses with its own status"
        );
        for status in [0u16, 29, u16::MAX] {
            let mut edited = frame.clone();
            edited[STATUS_AT..STATUS_AT + 2].copy_from_slice(&status.to_be_bytes());
            reseal(&mut edited);
            let refused = Err(FrameError::Field {
                kind,
                field: Field::Status,
            });
            assert_eq!(
                read(&edited),
                (refused, refused, None),
                "the unlisted status {status} on {kind:?} fails with Field::Status"
            );
        }
    }
}
