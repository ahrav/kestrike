//! The MAC input of an encoded header sent with `payload`, the slices `encode` took, is the
//! domain block, `encoded[..176]` and `payload`. There is none when the version is not `VERSION`, the kind is
//! unlisted or is DATA or PUT DATA, or the payload's length differs from the header's datagram body length.
//!
//! Each header here is one `encode` wrote from the codec tests' golden frames. Each test hands
//! `mac_input_for` that header with the slices `encode` took and gets the input back, then hands it the same
//! header with a payload one byte shorter or one byte longer, in one slice or in two, and gets none. A header
//! that declares no body gets none for one stray byte. The controls keep the payload's length right and change
//! one other thing: the version field, the kind byte to one no kind lists, or the kind to DATA or PUT DATA.
//!
//! Every expected value is stated by the test: the domain block from the endpoint and the direction, the
//! covered header from the encoded bytes, and the covered body from the slices the test passed.

use super::datagram::HEADER_LEN;
use super::frame::{Direction, Header, Kind, encode, mac_input_for};
use super::frame_tests::{crc, goldens, header_of, put_frame};

/// The owner endpoint every input here is built for.
const ENDPOINT: u32 = 0x0A0B_0C0D;

/// The header `encode` writes for `header` sent with `payload`.
fn encoded(header: &Header, payload: [&[u8]; 2]) -> [u8; HEADER_LEN] {
    let mut out = [0u8; HEADER_LEN];
    encode(crc(), header, payload, &mut out).unwrap();
    out
}

/// The bytes `mac_input_for` covers for `encoded` and `payload`, in MAC order, or `None` when it yields no input.
fn covered(
    encoded: &[u8; HEADER_LEN],
    payload: [&[u8]; 2],
    direction: Direction,
) -> Option<Vec<u8>> {
    let input = mac_input_for(encoded, payload, ENDPOINT, direction)?;
    let mut bytes = input.domain().to_vec();
    bytes.extend_from_slice(input.header);
    bytes.extend_from_slice(input.body[0]);
    bytes.extend_from_slice(input.body[1]);
    Some(bytes)
}

/// The bytes a tag over `encoded` and `payload` must cover: the endpoint big-endian, the direction byte and eleven zeros, then the header's first 176 bytes, then the payload.
fn expected(encoded: &[u8; HEADER_LEN], payload: [&[u8]; 2], direction: Direction) -> Vec<u8> {
    let mut bytes = vec![0x0A, 0x0B, 0x0C, 0x0D, direction as u8];
    bytes.resize(16, 0);
    bytes.extend_from_slice(&encoded[..176]);
    bytes.extend_from_slice(payload[0]);
    bytes.extend_from_slice(payload[1]);
    bytes
}

/// A PUT DATA header that declares a 100-byte body, and that body.
fn put_data() -> ([u8; HEADER_LEN], Vec<u8>) {
    let (_, get) = goldens()
        .into_iter()
        .find(|(name, _)| *name == "get")
        .unwrap();
    let (header, body) = put_frame(Kind::PutData, &header_of(&get));
    assert_eq!((header.datagram_len, body.len()), (100, 100));
    (encoded(&header, [&body, &[]]), body)
}

/// The golden HELLO header, which declares its 8-byte body, and that body: a kind whose tag covers its whole
/// body.
fn hello() -> ([u8; HEADER_LEN], Vec<u8>) {
    let (_, raw) = goldens()
        .into_iter()
        .find(|(name, _)| *name == "hello")
        .unwrap();
    let header = header_of(&raw);
    assert_eq!((header.datagram_len, raw.payload.len()), (8, 8));
    (encoded(&header, [&raw.payload, &[]]), raw.payload)
}

/// A HELLO header that declares 8 body bytes yields its MAC input for exactly 8 payload bytes, whole or
/// split across the two slices, and none for 7 or 9 bytes however the slices divide them, nor for an empty
/// payload.
#[test]
fn a_payload_one_byte_off_the_declared_body_yields_no_mac_input() {
    let (header, body) = hello();
    let direction = Direction::ClientToOwner;
    let longer = [&body[..], &[0x3C]].concat();
    let whole: [&[u8]; 2] = [&body, &[]];
    let (first, second) = body.split_at(3);

    let seen = [
        covered(&header, whole, direction),
        covered(&header, [first, second], direction),
        covered(&header, [&[], &body], direction),
    ];
    let refused = [
        (
            "7 bytes in one slice",
            covered(&header, [&body[..7], &[]], direction),
        ),
        (
            "9 bytes in one slice",
            covered(&header, [&longer, &[]], direction),
        ),
        (
            "7 bytes in two slices",
            covered(&header, [first, &second[..4]], direction),
        ),
        (
            "9 bytes in two slices",
            covered(&header, [first, &longer[3..]], direction),
        ),
        (
            "7 bytes in the second slice",
            covered(&header, [&[], &body[1..]], direction),
        ),
        ("no payload", covered(&header, [&[], &[]], direction)),
    ];

    assert_eq!(
        seen,
        [
            Some(expected(&header, whole, direction)),
            Some(expected(&header, [first, second], direction)),
            Some(expected(&header, [&[], &body], direction)),
        ],
        "the slices `encode` took give the domain block, the header and the body"
    );
    for (case, input) in refused {
        assert_eq!(
            input, None,
            "{case}: a payload whose length differs from the declared body is no MAC input"
        );
    }
}

/// Every golden frame of a kind other than DATA and PUT DATA yields its MAC input for the payload `encode` took and none
/// for that payload with one byte more or, when it has a body, one byte less. The goldens hold bootstrap,
/// GET-path and PUT kinds with a body and kinds with none, so a kind with no body refuses a stray byte.
#[test]
fn every_golden_header_yields_an_input_for_its_own_payload_length_alone() {
    let mut with_body = 0;
    let mut bodiless = 0;
    let mut wrong = Vec::new();
    for (name, raw) in goldens() {
        let header = header_of(&raw);
        if header.kind.digests_body() {
            continue;
        }
        let direction = header.kind.direction();
        let payload: [&[u8]; 2] = [&raw.payload, &[]];
        let bytes = encoded(&header, payload);
        if covered(&bytes, payload, direction) != Some(expected(&bytes, payload, direction)) {
            wrong.push((name, "its own payload gave no input or another one"));
        }
        let longer = [&raw.payload[..], &[0]].concat();
        if covered(&bytes, [&longer, &[]], direction).is_some() {
            wrong.push((name, "one byte more gave an input"));
        }
        if covered(&bytes, [&raw.payload, &[0]], direction).is_some() {
            wrong.push((name, "one byte more in the second slice gave an input"));
        }
        if let Some((_, shorter)) = raw.payload.split_last() {
            with_body += 1;
            if covered(&bytes, [shorter, &[]], direction).is_some() {
                wrong.push((name, "one byte less gave an input"));
            }
        } else {
            bodiless += 1;
        }
    }
    assert!(
        with_body >= 4 && bodiless >= 4,
        "the goldens cover kinds with a body ({with_body}) and without ({bodiless})"
    );
    assert_eq!(wrong, [], "golden frames whose input broke the length rule");
}

/// With the payload's length right, each other refusal stands alone: the header recast to each of the versions
/// 0, 1, 2, 4, 0x0300 and 0xFFFF, the kind byte set to a value no kind lists, and a DATA or PUT DATA header
/// each yield no input, and the header they were made from yields one.
#[test]
fn a_right_length_payload_is_refused_for_the_version_an_unlisted_kind_and_data() {
    let (header, body) = hello();
    let direction = Direction::ClientToOwner;
    let whole: [&[u8]; 2] = [&body, &[]];
    let control = covered(&header, whole, direction);
    let (put_header, put_body) = put_data();
    let put = covered(&put_header, [&put_body, &[]], direction);

    let recast: Vec<(u16, bool)> = [0u16, 1, 2, 4, 0x0300, u16::MAX]
        .into_iter()
        .map(|version| {
            let mut bytes = header;
            bytes[8..10].copy_from_slice(&version.to_be_bytes());
            (version, covered(&bytes, whole, direction).is_some())
        })
        .collect();

    let unlisted: Vec<(u8, bool)> = [0u8, 30, 255]
        .into_iter()
        .map(|kind| {
            let mut bytes = header;
            bytes[10] = kind;
            (kind, covered(&bytes, whole, direction).is_some())
        })
        .collect();

    let data: Vec<(&str, bool)> = goldens()
        .into_iter()
        .filter(|(_, raw)| raw.kind == Kind::Data as u8)
        .map(|(name, raw)| {
            let payload: [&[u8]; 2] = [&raw.payload, &[]];
            let bytes = encoded(&header_of(&raw), payload);
            (
                name,
                covered(&bytes, payload, Direction::OwnerToClient).is_some(),
            )
        })
        .collect();

    assert_eq!(
        control,
        Some(expected(&header, whole, direction)),
        "the version 3 HELLO header yields its input"
    );
    assert_eq!(
        recast,
        [
            (0, false),
            (1, false),
            (2, false),
            (4, false),
            (0x0300, false),
            (u16::MAX, false)
        ],
        "a version other than 3 yields no input"
    );
    assert_eq!(
        unlisted,
        [(0, false), (30, false), (255, false)],
        "an unlisted kind yields no input"
    );
    assert_eq!(
        data,
        [
            ("data first", false),
            ("data final", false),
            ("data exact", false)
        ],
        "a DATA header's input needs its session's data key"
    );
    assert_eq!(
        put, None,
        "a PUT DATA header's input needs its session's data key"
    );
}
