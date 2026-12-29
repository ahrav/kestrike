//! A PUT ACK's cumulative grant lies from its base to the count and at most MAX_WINDOW above the base,
//! and its mask names only fragments below the grant, in parser and encoder alike.
//!
//! The contract: "PUT ACK carries the manifest, the cumulative receipt base, a receipt mask naming only fragments below
//! the grant, and the cumulative grant, from the base to the count and at most [`MAX_WINDOW`] above the base."
//!
//! Every case is a PUT ACK over one manifest of 5,000 fragments, more than `MAX_WINDOW`, so the window bound and
//! the count bound are different bounds. Each case gives its header to the three entry points of `net::frame`:
//! `encode` takes the header, and `parse` and `checked` take 192 bytes this file writes itself. The bytes start
//! from the encoder's bytes of the ACK with base 0, grant 0 and an empty mask, which is canonical, then carry the
//! case's base, mask and grant at their offsets and a header crc computed bit by bit (`frame_tests::reseal`), so a
//! header the encoder refuses still reaches the parser.
//!
//! The refused cases: a grant below the base, a grant above the count and a grant more than `MAX_WINDOW` above the
//! base name `Field::Grant` at all three entry points; a mask bit that names a fragment at or above the grant
//! names `Field::Offset`. The accepted cases: the grant at the base, at the count and exactly `MAX_WINDOW` above the
//! base; a mask whose highest bit names fragment `grant - 1`; and a full mask under a grant more than 64 fragments
//! above the base, where every bit names a fragment below the grant. For an accepted case the
//! encoder's bytes equal the bytes this file wrote, which checks the offsets and the crc the refused cases rest on.

use super::datagram::HEADER_LEN;
use super::frame::{Field, FrameError, Header, Kind, MAX_WINDOW, checked, encode, parse};
use super::frame_tests::{crc, reseal};
use super::geometry::FRAGMENT_LEN;

/// Fragments of the manifest every case acknowledges.
const COUNT: u32 = 5000;
const _: () = assert!(COUNT > MAX_WINDOW);

/// Where the header carries an ACK's receipt base, receipt mask and cumulative grant, each big-endian.
const BASE_AT: usize = 96;
const MASK_AT: usize = 104;
const GRANT_AT: usize = 116;

/// A PUT ACK over the manifest of `COUNT` full fragments with receipt base `base`, cumulative grant `grant` and
/// receipt mask `mask`; every other field is canonical.
fn ack(base: u32, grant: u32, mask: u64) -> Header {
    let total = COUNT * FRAGMENT_LEN;
    Header {
        flags: 0,
        put_ahead: 0,
        cut_ahead: 0,
        kind: Kind::PutAck,
        principal: 0x0102_0304,
        key_epoch: 9,
        owner_nonce: [0xA0; 16],
        client_nonce: [0xC0; 16],
        request: 0x0003_0000_0000_0011,
        sequence: 41,
        allocation: 5,
        total: u64::from(total),
        metadata_len: 0,
        body_len: total,
        index: base,
        count: COUNT,
        offset: mask,
        datagram_len: 0,
        grant,
        status: 0,
        remaining_ms: 0,
        key: [0x07; 32],
        epoch: 3,
        tag: [0; 16],
    }
}

/// The 192 bytes of `header` on the wire, written without asking the encoder about `header` itself.
fn wire(header: &Header) -> [u8; HEADER_LEN] {
    let mut bytes = [0u8; HEADER_LEN];
    let carrier = ack(0, 0, 0);
    encode(crc(), &carrier, [&[], &[]], &mut bytes).expect("the carrier ACK is canonical");
    bytes[BASE_AT..BASE_AT + 4].copy_from_slice(&header.index.to_be_bytes());
    bytes[MASK_AT..MASK_AT + 8].copy_from_slice(&header.offset.to_be_bytes());
    bytes[GRANT_AT..GRANT_AT + 4].copy_from_slice(&header.grant.to_be_bytes());
    reseal(&mut bytes);
    bytes
}

/// What the three entry points answered for one header.
#[derive(Debug, PartialEq, Eq)]
struct Seen {
    /// The encoder's answer and, when it accepted, whether its bytes equal the bytes `wire` wrote.
    encode: Result<bool, FrameError>,
    /// The parser's answer over the written bytes: the header it decoded.
    parse: Result<Header, FrameError>,
    /// The ordered checks' answer over the same bytes.
    checked: Result<Header, FrameError>,
}

fn seen(header: &Header) -> Seen {
    let bytes = wire(header);
    let mut out = [0u8; HEADER_LEN];
    Seen {
        encode: encode(crc(), header, [&[], &[]], &mut out).map(|()| out == bytes),
        parse: parse(crc(), &bytes, false).map(|frame| frame.header()),
        checked: checked(crc(), &bytes, false).map(|frame| frame.header()),
    }
}

/// All three entry points refusing a PUT ACK on `field`.
fn refused(field: Field) -> Seen {
    let error = FrameError::Field {
        kind: Kind::PutAck,
        field,
    };
    Seen {
        encode: Err(error),
        parse: Err(error),
        checked: Err(error),
    }
}

/// All three entry points accepting `header`: the encoder wrote the bytes `wire` wrote, and both parsers decoded
/// the header back.
fn accepted(header: Header) -> Seen {
    Seen {
        encode: Ok(true),
        parse: Ok(header),
        checked: Ok(header),
    }
}

/// What each `(base, grant, mask)` case showed, beside what it must show.
fn judged(
    cases: &[(u32, u32, u64)],
    expected: impl Fn(Header) -> Seen,
) -> Vec<((u32, u32, u64), bool)> {
    cases
        .iter()
        .map(|&(base, grant, mask)| {
            let header = ack(base, grant, mask);
            let agrees = seen(&header) == expected(header);
            ((base, grant, mask), agrees)
        })
        .collect()
}

/// The cases of `judged` that did not show what they must.
fn disagreeing(judged: Vec<((u32, u32, u64), bool)>) -> Vec<(u32, u32, u64)> {
    judged
        .into_iter()
        .filter(|&(_, agrees)| !agrees)
        .map(|(case, _)| case)
        .collect()
}

/// A grant more than `MAX_WINDOW` fragments above the base is refused on the grant, although it lies between the
/// base and the count: one past the window from base 10 and from base 0, and the count itself from a base 4,097
/// below it.
#[test]
fn a_grant_more_than_the_window_above_the_base_is_refused_on_the_grant() {
    let cases = [
        (10, 10 + MAX_WINDOW + 1, 0),
        (0, MAX_WINDOW + 1, 0),
        (COUNT - MAX_WINDOW - 1, COUNT, 0),
    ];
    let wrong = disagreeing(judged(&cases, |_| refused(Field::Grant)));
    assert_eq!(
        wrong,
        [],
        "(base, grant, mask) cases not refused on the grant"
    );
}

/// A grant below the base and a grant above the count are refused on the grant.
#[test]
fn a_grant_below_the_base_or_above_the_count_is_refused_on_the_grant() {
    let cases = [
        (10, 9, 0),
        (COUNT, COUNT - 1, 0),
        (COUNT - 1, COUNT + 1, 0),
        (COUNT, COUNT + 1, 0),
    ];
    let wrong = disagreeing(judged(&cases, |_| refused(Field::Grant)));
    assert_eq!(
        wrong,
        [],
        "(base, grant, mask) cases not refused on the grant"
    );
}

/// A mask bit that names a fragment at or above the grant is refused on the mask: bit `i` names fragment
/// `base + 1 + i`, so with base 0 and grant 3 bit 2 names fragment 3, and with the grant at the base every bit
/// names a fragment at or above it.
#[test]
fn a_mask_bit_at_or_above_the_grant_is_refused_on_the_mask() {
    let cases = [
        (0, 3, 0b100),
        (0, 3, 1 << 63),
        (10, 10, 1),
        (COUNT, COUNT, 1),
        (0, 64, 1 << 63),
    ];
    let wrong = disagreeing(judged(&cases, |_| refused(Field::Offset)));
    assert_eq!(
        wrong,
        [],
        "(base, grant, mask) cases not refused on the mask"
    );
}

/// The cases on the bounds are accepted by all three entry points and decode to the header that was encoded: the
/// grant at the base, at the count, exactly `MAX_WINDOW` above the base, and masks whose highest bit names
/// fragment `grant - 1`. A full mask is accepted too under a grant more than 64 fragments above the base: its
/// highest bit names fragment `base + 64`, below the grant.
#[test]
fn grants_and_masks_on_their_bounds_are_accepted() {
    let cases = [
        (0, 0, 0),
        (10, 10, 0),
        (COUNT, COUNT, 0),
        (10, 10 + MAX_WINDOW, 0),
        (0, MAX_WINDOW, 0),
        (COUNT - MAX_WINDOW, COUNT, 0),
        (0, 3, 0b10),
        (0, 65, 1 << 63),
        (0, 100, u64::MAX),
        (COUNT - 2, COUNT, 1),
    ];
    let wrong = disagreeing(judged(&cases, accepted));
    assert_eq!(wrong, [], "(base, grant, mask) cases not accepted");
}
