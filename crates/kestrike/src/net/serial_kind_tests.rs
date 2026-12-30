//! "A PUT's error or cancel may precede its serial, so its allocation
//! field is free. [...] A PUT kind after BEGIN names its fill attempt by a
//! nonzero serial in the allocation field."
//!
//! Each input is the canonical frame `net::frame_tests::put_frame` builds for
//! one PUT kind over the session fields of the corpus GET vector, encoded by
//! `encode`. A test then writes the allocation field at its literal offset and
//! recomputes the header crc with the bitwise crc of `net::frame_tests`, so the
//! allocation is the only field that differs from a canonical frame. Every
//! expected value is computed from the kind and the allocation the test wrote.
//! The readers checked are `parse` and the ordered checks; the branch-light
//! path is read beside them and compared only for agreement. The tests hold no
//! fixture with a destructor, so a failed check ends in the test's own result
//! line.

use super::datagram::HEADER_LEN;
use super::frame::tests::vectors;
use super::frame::{Field, FrameError, Header, Kind, canonical, checked, encode, parse};
use super::frame_tests::{crc, put_frame, reseal};

/// The header offset of the kind byte.
const KIND_AT: usize = 10;
/// The header bytes of the big-endian allocation field.
const ALLOCATION_AT: std::ops::Range<usize> = 72..80;

/// The PUT kinds after BEGIN that the property requires a nonzero serial of.
const SERIAL_KINDS: [Kind; 6] = [
    Kind::PutAuthority,
    Kind::PutPrepare,
    Kind::PutReady,
    Kind::PutData,
    Kind::PutAck,
    Kind::PutResult,
];
/// The PUT kinds whose allocation field the property leaves free.
const FREE_KINDS: [Kind; 2] = [Kind::PutError, Kind::PutCancel];
/// Nonzero allocations: the least, the one `put_frame` writes, one bit in the second lowest byte, one in the fifth and one in the highest, and the greatest.
const NONZERO: [u64; 6] = [1, 5, 1 << 8, 1 << 32, 1 << 63, u64::MAX];

/// What `parse`, the ordered checks and the branch-light path make of one datagram.
type Reading = (
    Result<Header, FrameError>,
    Result<Header, FrameError>,
    Option<Kind>,
);

/// The header of the corpus GET vector, whose session and request fields every frame here keeps.
fn get_header() -> Header {
    let all = vectors();
    let (_, bytes) = all
        .iter()
        .find(|(_, bytes)| bytes[KIND_AT] == Kind::Get as u8)
        .expect("premise: the corpus holds a GET vector");
    parse(crc(), bytes, false)
        .expect("premise: the corpus GET vector parses")
        .header()
}

/// The canonical header of PUT `kind`, its body, and the datagram `encode` makes of them.
fn canonical_put(kind: Kind) -> (Header, Vec<u8>, Vec<u8>) {
    let (header, body) = put_frame(kind, &get_header());
    let mut out = [0u8; HEADER_LEN];
    encode(crc(), &header, [&body, &[]], &mut out).unwrap_or_else(|error| {
        panic!("premise: the canonical {kind:?} header encodes: {error:?}")
    });
    assert_eq!(
        out[ALLOCATION_AT],
        header.allocation.to_be_bytes(),
        "premise: the allocation field of {kind:?} is the header bytes 72..80"
    );
    let mut datagram = out.to_vec();
    if kind == Kind::PutData {
        datagram.extend_from_slice(&[0; 16]);
    }
    datagram.extend_from_slice(&body);
    (header, body, datagram)
}

/// `datagram` with its allocation field set to `allocation` and its header crc recomputed.
fn with_allocation(datagram: &[u8], allocation: u64) -> Vec<u8> {
    let mut edited = datagram.to_vec();
    edited[ALLOCATION_AT].copy_from_slice(&allocation.to_be_bytes());
    reseal(&mut edited);
    edited
}

fn read(bytes: &[u8]) -> Reading {
    let (head, body) = bytes
        .split_first_chunk::<HEADER_LEN>()
        .expect("premise: a datagram holds a whole header");
    (
        parse(crc(), bytes, false).map(|frame| frame.header()),
        checked(crc(), bytes, false).map(|frame| frame.header()),
        canonical(head, body),
    )
}

/// The encoder's answer for `header` over `body`: the header bytes it wrote, or its error and whether it left its output as it found it.
fn encoded(header: &Header, body: &[u8]) -> Result<[u8; HEADER_LEN], (FrameError, bool)> {
    const BEFORE: [u8; HEADER_LEN] = [0xEE; HEADER_LEN];
    let mut out = BEFORE;
    match encode(crc(), header, [body, &[]], &mut out) {
        Ok(()) => Ok(out),
        Err(error) => Err((error, out == BEFORE)),
    }
}

/// The refusal the property's assertion names for `kind`.
fn allocation_refused(kind: Kind) -> FrameError {
    FrameError::Field {
        kind,
        field: Field::Allocation,
    }
}

/// The kinds the tests cover are every PUT kind: BEGIN, the six serial kinds, then ERROR and CANCEL.
#[test]
fn the_kinds_covered_are_every_put_kind() {
    let put: Vec<Kind> = Kind::ALL.into_iter().filter(|kind| kind.is_put()).collect();
    let covered: Vec<Kind> = [Kind::PutBegin]
        .into_iter()
        .chain(SERIAL_KINDS)
        .chain(FREE_KINDS)
        .collect();
    assert_eq!(
        put, covered,
        "premise: the PUT kinds are BEGIN, AUTHORITY, PREPARE, READY, DATA, ACK, RESULT, ERROR and CANCEL"
    );
}

/// The control: each of the six kinds, canonical with a nonzero serial, parses to its header with that serial and encodes to the same bytes.
#[test]
fn a_serial_kind_with_a_nonzero_serial_parses_and_encodes() {
    let mut wrong = Vec::new();
    for kind in SERIAL_KINDS {
        let (header, body, datagram) = canonical_put(kind);
        for serial in NONZERO {
            let bytes = with_allocation(&datagram, serial);
            let expected = Header {
                allocation: serial,
                ..header
            };
            let found = (
                read(&bytes),
                encoded(&expected, &body).map(|out| out.to_vec()),
            );
            let wanted = (
                (Ok(expected), Ok(expected), Some(kind)),
                Ok(bytes[..HEADER_LEN].to_vec()),
            );
            if found != wanted {
                wrong.push((kind, serial, found.0, found.1.is_ok()));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} canonical frames with a nonzero serial were not taken; the first (kind, serial, what parse, the ordered checks and the branch-light path gave, whether the encoder took it): {:?}",
        wrong.len(),
        wrong.first()
    );
}

/// Each of PUT AUTHORITY, PREPARE, READY, DATA, ACK and RESULT, canonical except for a zero allocation field, fails `parse` and the ordered checks with the allocation field's error, and the encoder refuses the same header with that error.
#[test]
fn a_serial_kind_with_a_zero_allocation_fails_parse_and_encode() {
    let mut wrong = Vec::new();
    for kind in SERIAL_KINDS {
        let (header, body, datagram) = canonical_put(kind);
        let refused = allocation_refused(kind);
        let (parsed, ordered, light) = read(&with_allocation(&datagram, 0));
        let zero = Header {
            allocation: 0,
            ..header
        };
        let encoder = encoded(&zero, &body).map(|_| ());
        let found = (parsed, ordered, encoder);
        if found != (Err(refused), Err(refused), Err((refused, true))) || light.is_some() {
            wrong.push((kind, found, light));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of the six PUT kinds after BEGIN were taken, or refused for another field, with a zero serial; (kind, what parse, the ordered checks and the encoder gave, the branch-light path's kind): {wrong:?}",
        wrong.len()
    );
}

/// PUT ERROR and PUT CANCEL parse and encode with the allocation zero and with it nonzero.
#[test]
fn put_error_and_put_cancel_leave_the_allocation_free() {
    let mut wrong = Vec::new();
    for kind in FREE_KINDS {
        let (header, body, datagram) = canonical_put(kind);
        for allocation in [0].into_iter().chain(NONZERO) {
            let bytes = with_allocation(&datagram, allocation);
            let expected = Header {
                allocation,
                ..header
            };
            let found = (
                read(&bytes),
                encoded(&expected, &body).map(|out| out.to_vec()),
            );
            let wanted = (
                (Ok(expected), Ok(expected), Some(kind)),
                Ok(bytes[..HEADER_LEN].to_vec()),
            );
            if found != wanted {
                wrong.push((kind, allocation, found.0, found.1.is_ok()));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} PUT ERROR or PUT CANCEL frames were not taken; the first (kind, allocation, what parse, the ordered checks and the branch-light path gave, whether the encoder took it): {:?}",
        wrong.len(),
        wrong.first()
    );
}

/// PUT BEGIN, which precedes every serial, parses and encodes with the allocation zero and fails with the allocation field's error once it is nonzero.
#[test]
fn put_begin_is_taken_only_with_the_allocation_zero() {
    let kind = Kind::PutBegin;
    let (header, body, datagram) = canonical_put(kind);
    assert_eq!(
        header.allocation, 0,
        "premise: the canonical PUT BEGIN carries a zero allocation"
    );
    let taken = (
        read(&datagram),
        encoded(&header, &body).map(|out| out.to_vec()),
    );
    let refused = allocation_refused(kind);
    let mut wrong = Vec::new();
    for allocation in NONZERO {
        let (parsed, ordered, light) = read(&with_allocation(&datagram, allocation));
        let nonzero = Header {
            allocation,
            ..header
        };
        let found = (parsed, ordered, encoded(&nonzero, &body).map(|_| ()));
        if found != (Err(refused), Err(refused), Err((refused, true))) || light.is_some() {
            wrong.push((allocation, found, light));
        }
    }
    assert_eq!(
        taken,
        (
            (Ok(header), Ok(header), Some(kind)),
            Ok(datagram[..HEADER_LEN].to_vec())
        ),
        "the canonical PUT BEGIN, whose allocation is zero, parses and encodes"
    );
    assert!(
        wrong.is_empty(),
        "PUT BEGIN was taken, or refused for another field, with a nonzero allocation; (allocation, what parse, the ordered checks and the encoder gave, the branch-light path's kind): {wrong:?}"
    );
}
