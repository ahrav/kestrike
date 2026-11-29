//! A PUT BEGIN with a zero authority duration in remaining_ms is refused by the encoder and the parser;
//! its cache version in the offset field may be any value.
//!
//! PUT BEGIN carries the request, the key and the
//! authority duration in `remaining_ms`, nonzero, with the allocation,
//! manifest, fragment and grant fields zero, and the FILL's cache version in
//! the offset field; any value, 0 included, is canonical.
//!
//! The tests build a canonical PUT BEGIN from the golden GET of
//! `net::frame_tests` and drive `encode` and `parse`. The encoder refuses a
//! zero duration, so the parser's half writes the zero into
//! the bytes of an accepted BEGIN at 124..128 and recomputes the header crc
//! with `net::frame_tests::reseal`; a premise of that test is that resealing
//! an untouched frame changes no byte. Each test collects what it saw before
//! it asserts.

use super::HEADER_LEN;
use super::frame::{Field, FrameError, Header, Kind, encode, parse};
use super::frame_tests::{Raw, crc, put_frame, reseal};

/// The cache versions the offset field carries in these tests.
const VERSIONS: [u64; 3] = [0, 1, u64::MAX];

/// The filler `encode` must leave in place when it refuses a header.
const UNWRITTEN: [u8; HEADER_LEN] = [0xEE; HEADER_LEN];

/// The refusal of a PUT BEGIN's `field`.
fn refused(field: Field) -> FrameError {
    FrameError::Field {
        kind: Kind::PutBegin,
        field,
    }
}

/// A canonical PUT BEGIN with the session, request and key of the golden GET, a one-second authority duration and
/// cache version `version`.
fn begin(version: u64) -> Header {
    let get = Raw::get().bytes();
    let base = match parse(crc(), &get, false) {
        Ok(frame) => frame.header(),
        Err(error) => panic!("premise: the golden GET parses, got {error:?}"),
    };
    Header {
        offset: version,
        ..put_frame(Kind::PutBegin, &base).0
    }
}

/// `encode` of `header` with no body, and the header bytes it left.
fn encoded(header: &Header) -> (Result<(), FrameError>, [u8; HEADER_LEN]) {
    let mut out = UNWRITTEN;
    let result = encode(crc(), header, [&[], &[]], &mut out);
    (result, out)
}

#[test]
fn a_begin_with_a_nonzero_duration_carries_any_cache_version() {
    let seen = VERSIONS.map(|version| {
        let header = begin(version);
        let (result, bytes) = encoded(&header);
        let parsed = parse(crc(), &bytes, false).map(|frame| {
            let parsed = frame.header();
            (
                parsed.kind,
                parsed.offset,
                parsed.remaining_ms,
                (parsed.request, parsed.key) == (header.request, header.key),
            )
        });
        (result, parsed)
    });
    assert_eq!(
        seen,
        VERSIONS.map(|version| (Ok(()), Ok((Kind::PutBegin, version, 1_000, true)))),
        "each version encodes, parses and comes back with the request, the key and the duration"
    );
}

#[test]
fn the_encoder_refuses_a_zero_duration_and_writes_no_byte() {
    let seen = VERSIONS.map(|version| {
        encoded(&Header {
            remaining_ms: 0,
            ..begin(version)
        })
    });
    assert_eq!(
        seen,
        [(Err(refused(Field::Remaining)), UNWRITTEN); 3],
        "a zero authority duration is refused whatever the cache version, with the output untouched"
    );
}

#[test]
fn the_parser_refuses_a_zero_duration() {
    let seen = VERSIONS.map(|version| {
        let (accepted, bytes) = encoded(&begin(version));
        let mut resealed = bytes;
        reseal(&mut resealed);
        let mut zeroed = bytes;
        zeroed[124..128].fill(0);
        reseal(&mut zeroed);
        (
            accepted,
            parse(crc(), &bytes, false).err(),
            resealed == bytes,
            parse(crc(), &zeroed, false).err(),
        )
    });
    assert_eq!(
        seen,
        [(Ok(()), None, true, Some(refused(Field::Remaining))); 3],
        "premises: the BEGIN encodes, parses, and resealing it changes nothing; then the same bytes with a zero duration are refused"
    );
}

#[test]
fn each_field_a_begin_keeps_zero_is_refused_under_its_own_name() {
    let base = begin(1);
    let headers = [
        (
            Field::Allocation,
            Header {
                allocation: 1,
                ..base
            },
        ),
        (Field::Total, Header { total: 1, ..base }),
        (
            Field::MetadataLen,
            Header {
                metadata_len: 1,
                ..base
            },
        ),
        (
            Field::BodyLen,
            Header {
                body_len: 1,
                ..base
            },
        ),
        (Field::Index, Header { index: 1, ..base }),
        (Field::Count, Header { count: 1, ..base }),
        (Field::Grant, Header { grant: 1, ..base }),
    ];
    let by_encoder = headers.map(|(field, header)| (field, encoded(&header)));
    // The same faults in the bytes of the accepted BEGIN: the last byte of each field set to one.
    let (accepted, bytes) = encoded(&base);
    let by_parser = [
        (Field::Allocation, 79),
        (Field::Total, 87),
        (Field::MetadataLen, 91),
        (Field::BodyLen, 95),
        (Field::Index, 99),
        (Field::Count, 103),
        (Field::Grant, 119),
    ]
    .map(|(field, at)| {
        let mut edited = bytes;
        edited[at] = 1;
        reseal(&mut edited);
        (field, parse(crc(), &edited, false).err())
    });
    // A BEGIN carries no body: one body byte, declared in the datagram length, is refused by both.
    let mut out = UNWRITTEN;
    let long = Header {
        datagram_len: 1,
        ..base
    };
    let long_encoded = (encode(crc(), &long, [b"x", &[]], &mut out), out);
    let mut long_bytes = bytes.to_vec();
    long_bytes[115] = 1;
    reseal(&mut long_bytes);
    long_bytes.push(b'x');
    let long_parsed = parse(crc(), &long_bytes, false).err();

    assert_eq!(
        accepted,
        Ok(()),
        "premise: the BEGIN the edits start from encodes"
    );
    assert_eq!(
        by_encoder,
        by_encoder.map(|(field, _)| (field, (Err(refused(field)), UNWRITTEN))),
        "the encoder names each nonzero field and writes no byte"
    );
    assert_eq!(
        by_parser,
        by_parser.map(|(field, _)| (field, Some(refused(field)))),
        "the parser names each nonzero field"
    );
    assert_eq!(
        (long_encoded, long_parsed),
        (
            (Err(refused(Field::DatagramLen)), UNWRITTEN),
            Some(refused(Field::DatagramLen))
        ),
        "a body byte is refused as the datagram length"
    );
}
