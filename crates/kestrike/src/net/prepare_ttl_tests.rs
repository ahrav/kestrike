//! A PUT PREPARE carries the manifest (the two lengths, their sum as the total and its fragment count)
//! and a nonzero time to live in `remaining_ms`. These tests take the canonical PREPARE of the frame
//! tests' golden set and change one field at a time. A time to live of 1 ms or of the field's maximum
//! parses and encodes. If the total or the count differs from the value computed from the manifest's two
//! lengths, both the parser and the encoder reject the frame and name the field. The tests compute each
//! expected value from the manifest's two lengths. The golden's total and its body need the same three
//! fragments, so one more PREPARE, built here, has a total that needs a fragment more than its body: both
//! entries refuse it with the body's count.

use super::datagram::HEADER_LEN;
use super::frame::{Field, FrameError, Header, Kind, encode, parse};
use super::frame_tests::{Raw, crc, goldens, header_of, reseal};
use super::geometry::FRAGMENT_LEN;

/// Where the header keeps the total, the fragment count and the time to live, big-endian.
const TOTAL_AT: usize = 80;
const COUNT_AT: usize = 100;
const REMAINING_AT: usize = 124;

/// The golden PREPARE's manifest: 10 metadata bytes and 20,000 body bytes, which three 8192-byte
/// fragments carry.
const METADATA_LEN: u32 = 10;
const BODY_LEN: u32 = 20_000;
const TOTAL: u64 = METADATA_LEN as u64 + BODY_LEN as u64;
const COUNT: u32 = TOTAL.div_ceil(FRAGMENT_LEN as u64) as u32;

/// The header's bytes as the encoder writes them, or its refusal. A PREPARE has no body.
fn encoded(header: &Header) -> Result<[u8; HEADER_LEN], FrameError> {
    let mut out = [0u8; HEADER_LEN];
    encode(crc(), header, [&[], &[]], &mut out).map(|()| out)
}

/// The header the parser reads from `bytes`, or its refusal.
fn parsed(bytes: &[u8]) -> Result<Header, FrameError> {
    parse(crc(), bytes, false).map(|frame| frame.header())
}

/// The refusal that names `field` of a PREPARE.
fn refused<T>(field: Field) -> Result<T, FrameError> {
    Err(FrameError::Field {
        kind: Kind::PutPrepare,
        field,
    })
}

#[unit_fixture]
/// The canonical PREPARE and its encoded bytes. The premises: the golden set holds it, it states the
/// manifest above with a nonzero time to live, the encoder writes it, and the parser reads back the
/// header that was encoded.
fn canonical_prepare() -> (Header, [u8; HEADER_LEN]) {
    let golden = goldens()
        .into_iter()
        .find(|(name, _)| *name == "put prepare")
        .map(|(_, raw)| header_of(&raw));
    let Some(header) = golden else {
        panic!("premise: the golden set holds a PUT PREPARE");
    };
    assert_eq!(
        (
            header.kind,
            header.metadata_len,
            header.body_len,
            header.total,
            header.count,
            header.datagram_len,
        ),
        (Kind::PutPrepare, METADATA_LEN, BODY_LEN, TOTAL, COUNT, 0),
        "premise: the golden PREPARE states the manifest of 10 and 20,000 bytes and has no body"
    );
    assert_ne!(
        header.remaining_ms, 0,
        "premise: the golden PREPARE has a time to live"
    );
    let bytes = match encoded(&header) {
        Ok(bytes) => bytes,
        Err(error) => panic!("premise: the canonical PREPARE encodes: {error:?}"),
    };
    assert_eq!(
        parsed(&bytes),
        Ok(header),
        "premise: the canonical PREPARE parses to the header that was encoded"
    );
    (header, bytes)
}

#[unit_fixture]
/// `bytes` with the big-endian `value` written at `at` and the header checksum recomputed, so the
/// written field is the only difference from the canonical frame.
fn resealed<const N: usize>(
    bytes: &[u8; HEADER_LEN],
    at: usize,
    value: [u8; N],
) -> [u8; HEADER_LEN] {
    let mut bytes = *bytes;
    bytes[at..at + N].copy_from_slice(&value);
    reseal(&mut bytes);
    bytes
}

/// At both TTLs (1 ms and the field maximum), the resealed frame parses to the canonical header with that
/// time to live, and encoding that header reproduces the resealed frame byte for byte.
/// `net::frame_tests::every_constrained_field_of_every_put_kind_is_checked` and
/// `net::frame_tests::the_encoder_refuses_noncanonical_put_headers` cover the refusal of zero.
#[test]
fn a_put_prepare_with_a_time_to_live_of_one_or_the_maximum_parses_and_encodes() {
    let (header, bytes) = canonical_prepare();
    for remaining_ms in [1, u32::MAX] {
        let wanted = Header {
            remaining_ms,
            ..header
        };
        let edited = resealed(&bytes, REMAINING_AT, remaining_ms.to_be_bytes());
        assert_eq!(parsed(&edited), Ok(wanted), "remaining_ms {remaining_ms}");
        assert_eq!(encoded(&wanted), Ok(edited), "remaining_ms {remaining_ms}");
    }
}

/// The manifest half. A PREPARE whose total is not the sum of its two lengths fails naming the
/// total, and one whose count is not the fragment count of its total fails naming the count, at the
/// parser and at the encoder. The time to live stays the canonical one throughout.
#[test]
fn a_put_prepare_whose_manifest_disagrees_fails_naming_the_total_or_the_count() {
    let (header, bytes) = canonical_prepare();
    let answers = [
        (
            "the total one above the sum",
            Field::Total,
            parsed(&resealed(&bytes, TOTAL_AT, (TOTAL + 1).to_be_bytes())),
            encoded(&Header {
                total: TOTAL + 1,
                ..header
            }),
        ),
        (
            "the total one below the sum",
            Field::Total,
            parsed(&resealed(&bytes, TOTAL_AT, (TOTAL - 1).to_be_bytes())),
            encoded(&Header {
                total: TOTAL - 1,
                ..header
            }),
        ),
        (
            "one fragment more than the total needs",
            Field::Count,
            parsed(&resealed(&bytes, COUNT_AT, (COUNT + 1).to_be_bytes())),
            encoded(&Header {
                count: COUNT + 1,
                ..header
            }),
        ),
        (
            "one fragment fewer than the total needs",
            Field::Count,
            parsed(&resealed(&bytes, COUNT_AT, (COUNT - 1).to_be_bytes())),
            encoded(&Header {
                count: COUNT - 1,
                ..header
            }),
        ),
    ];
    for (case, field, received, sent) in answers {
        assert_eq!(received, refused(field), "parse: {case}");
        assert_eq!(sent.map(|_| ()), refused(field), "encode: {case}");
    }
}

/// The count is the fragment count of the total and not of the body alone. A PREPARE of 300 metadata bytes
/// ahead of two full fragments of body has a total of three fragments; it parses and encodes with that count,
/// and with the body's count of two the parser and the encoder each refuse it naming the count.
#[test]
fn a_put_prepare_with_the_fragment_count_of_its_body_alone_fails_naming_the_count() {
    const METADATA: u32 = 300;
    const BODY: u32 = 2 * FRAGMENT_LEN;
    const OF_TOTAL: u32 = (METADATA + BODY).div_ceil(FRAGMENT_LEN);
    const OF_BODY: u32 = BODY.div_ceil(FRAGMENT_LEN);
    const _: () = assert!(
        OF_TOTAL != OF_BODY,
        "the total's fragment count differs from the body's"
    );
    let mut raw = Raw::put(Kind::PutPrepare as u8, METADATA, BODY);
    raw.remaining = 1;
    let header = header_of(&raw);
    assert_eq!(
        (header.kind, header.metadata_len, header.body_len),
        (Kind::PutPrepare, METADATA, BODY),
        "premise: the frame is a PREPARE of the two lengths"
    );
    assert_eq!(
        (header.total, header.count, header.remaining_ms),
        (u64::from(METADATA + BODY), OF_TOTAL, 1),
        "premise: the frame states the sum, the sum's fragment count and a time to live"
    );
    let bytes = raw.bytes();
    assert_eq!(
        (parsed(&bytes), encoded(&header).map(|out| out.to_vec())),
        (Ok(header), Ok(bytes)),
        "premise: the PREPARE with its total's fragment count parses and encodes"
    );
    let received = parsed(&raw.edited(|b| {
        b[COUNT_AT..COUNT_AT + 4].copy_from_slice(&OF_BODY.to_be_bytes());
    }));
    let sent = encoded(&Header {
        count: OF_BODY,
        ..header
    });
    assert_eq!(
        (received, sent.map(|_| ())),
        (refused(Field::Count), refused(Field::Count)),
        "the parser and the encoder refuse the body's fragment count"
    );
}
