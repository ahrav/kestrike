//! PUT RESULT carries the request, the key, the serial and the manifest of the published
//! object, with `remaining_ms` zero.
//!
//! Each test builds a PUT RESULT header and its 192 bytes by hand from the layout the module documentation of
//! `net/frame.rs` states, header crc included, so the bytes do not come from the encoder under test. The
//! encoder (`encode`), the parser (`parse`) and the ordered checks (`checked`) are then asked about the same
//! header: the canonical one is written and read back field for field, one with a duration is refused by all
//! three naming the duration field, and, in the control, one whose manifest disagrees with its lengths is
//! refused by all three naming the manifest field. A refusal by the encoder leaves its output as it was.
//!
//! The zero-duration and the duration tests read three headers: the object built here, and the headers of the
//! two PUT RESULT goldens of the codec's golden set, `put result` and `put result empty`, whose hand-built
//! bytes are the golden datagrams. The durations are every one-bit value of the 32-bit field and a few mixed
//! ones: whichever byte of the field a check skips, a one-bit duration sets only that byte, and the check
//! accepts it.
//!
//! Each test reads the three verdicts into a value and asserts afterwards.

use crate::storage::Crc32c;

use super::datagram::HEADER_LEN;
use super::frame::{Field, FrameError, Header, Kind, MAGIC, VERSION, checked, encode, parse};
use super::frame_tests::{Raw, header_of};
use super::geometry::FRAGMENT_LEN;

const METADATA_LEN: u32 = 300;
const BODY_LEN: u32 = 2 * FRAGMENT_LEN;
const _: () = assert!(
    (METADATA_LEN + BODY_LEN).div_ceil(FRAGMENT_LEN) != BODY_LEN.div_ceil(FRAGMENT_LEN),
    "the total's fragment count differs from the body's"
);

#[unit_fixture]
/// The fragments of a `total`-byte object: every full fragment and one more for a remainder.
fn fragment_count(total: u64) -> u32 {
    let fragment = u64::from(FRAGMENT_LEN);
    (total / fragment + u64::from(!total.is_multiple_of(fragment))) as u32
}

#[unit_fixture]
/// A PUT RESULT of request 41 under serial 5 for a published object of [`METADATA_LEN`] metadata bytes and
/// [`BODY_LEN`] body bytes, with `remaining_ms` as given: the manifest's total is the lengths' sum and its count
/// the total's fragment count.
fn result(remaining_ms: u32) -> Header {
    let total = u64::from(METADATA_LEN) + u64::from(BODY_LEN);
    Header {
        kind: Kind::PutResult,
        principal: 7,
        key_epoch: 2,
        owner_nonce: [0xA1; 16],
        client_nonce: [0xC2; 16],
        request: 41,
        sequence: 9,
        allocation: 5,
        total,
        metadata_len: METADATA_LEN,
        body_len: BODY_LEN,
        index: 0,
        count: fragment_count(total),
        offset: 0,
        datagram_len: 0,
        grant: 0,
        status: 0,
        remaining_ms,
        key: [0x4B; 32],
        epoch: 3,
        tag: [0x7A; 16],
    }
}

#[unit_fixture]
/// The PUT RESULT goldens, read from the codec's golden set by name. The premise: the set holds both.
fn goldens() -> [(&'static str, Raw); 2] {
    ["put result", "put result empty"].map(|name| {
        let found = super::frame_tests::goldens()
            .into_iter()
            .find(|(golden, _)| *golden == name);
        let Some(golden) = found else {
            panic!("premise: the golden set holds {name}");
        };
        golden
    })
}

#[unit_fixture]
/// The PUT RESULT headers the duration tests read, each with `remaining_ms` as given: the object of [`result`]
/// and the header of each of [`goldens`].
fn results(remaining_ms: u32) -> [(&'static str, Header); 3] {
    let [object, empty] = goldens().map(|(name, raw)| {
        let header = Header {
            remaining_ms,
            ..header_of(&raw)
        };
        (name, header)
    });
    [
        ("the object built here", result(remaining_ms)),
        object,
        empty,
    ]
}

#[unit_fixture]
/// The nonzero durations: each bit of the field alone, then mixed values up to the field's maximum.
fn durations() -> Vec<u32> {
    let mut durations: Vec<u32> = (0..u32::BITS).map(|bit| 1 << bit).collect();
    durations.extend([3, 1000, 60_000, 0x0102_0304, u32::MAX - 1, u32::MAX]);
    durations
}

/// The 192 bytes of `header` with an empty body, big-endian at the offsets the module documentation of
/// `net/frame.rs` gives, with the header crc folded over bytes `[0, 176)` while its own field reads zero. The
/// body crc of an empty body is zero.
fn wire(crc: Crc32c, header: &Header) -> [u8; HEADER_LEN] {
    let mut bytes = [0; HEADER_LEN];
    bytes[0..8].copy_from_slice(&MAGIC);
    bytes[8..10].copy_from_slice(&VERSION.to_be_bytes());
    bytes[10] = header.kind as u8;
    bytes[12..14].copy_from_slice(&(HEADER_LEN as u16).to_be_bytes());
    bytes[16..20].copy_from_slice(&header.principal.to_be_bytes());
    bytes[20..24].copy_from_slice(&header.key_epoch.to_be_bytes());
    bytes[24..40].copy_from_slice(&header.owner_nonce);
    bytes[40..56].copy_from_slice(&header.client_nonce);
    bytes[56..64].copy_from_slice(&header.request.to_be_bytes());
    bytes[64..72].copy_from_slice(&header.sequence.to_be_bytes());
    bytes[72..80].copy_from_slice(&header.allocation.to_be_bytes());
    bytes[80..88].copy_from_slice(&header.total.to_be_bytes());
    bytes[88..92].copy_from_slice(&header.metadata_len.to_be_bytes());
    bytes[92..96].copy_from_slice(&header.body_len.to_be_bytes());
    bytes[96..100].copy_from_slice(&header.index.to_be_bytes());
    bytes[100..104].copy_from_slice(&header.count.to_be_bytes());
    bytes[104..112].copy_from_slice(&header.offset.to_be_bytes());
    bytes[112..116].copy_from_slice(&header.datagram_len.to_be_bytes());
    bytes[116..120].copy_from_slice(&header.grant.to_be_bytes());
    bytes[120..122].copy_from_slice(&header.status.to_be_bytes());
    bytes[124..128].copy_from_slice(&header.remaining_ms.to_be_bytes());
    bytes[128..160].copy_from_slice(&header.key);
    bytes[168..176].copy_from_slice(&header.epoch.to_be_bytes());
    bytes[176..192].copy_from_slice(&header.tag);
    let header_crc = crc.checksum(&bytes[..176]);
    bytes[160..164].copy_from_slice(&header_crc.to_be_bytes());
    bytes
}

/// The byte the encoder's buffer holds before the call, which no encoded header repeats in every position.
const UNWRITTEN: u8 = 0xEE;

/// What the encoder, the parser and the ordered checks each say of one header: the encoder's result beside the
/// bytes it left in a buffer that started as [`UNWRITTEN`], whether it wrote the header or refused it, and the
/// header each reader returns for the hand-built bytes.
type Verdicts = (
    (Result<(), FrameError>, [u8; HEADER_LEN]),
    Result<Header, FrameError>,
    Result<Header, FrameError>,
);

#[unit_fixture]
fn verdicts(header: &Header) -> Verdicts {
    let crc = Crc32c::detect();
    let mut out = [UNWRITTEN; HEADER_LEN];
    let encoded = encode(crc, header, [&[], &[]], &mut out);
    let bytes = wire(crc, header);
    let parsed = parse(crc, &bytes, false).map(|frame| frame.header());
    let ordered = checked(crc, &bytes, false).map(|frame| frame.header());
    ((encoded, out), parsed, ordered)
}

#[unit_fixture]
/// All three accept `header`: the encoder writes exactly the hand-built bytes, and each reader returns every
/// field as built.
fn accepted(header: Header) -> Verdicts {
    let written = wire(Crc32c::detect(), &header);
    ((Ok(()), written), Ok(header), Ok(header))
}

/// All three refuse through `field` of a PUT RESULT, and the encoder's buffer is as it was before the call.
fn refused(field: Field) -> Verdicts {
    let error = FrameError::Field {
        kind: Kind::PutResult,
        field,
    };
    (
        (Err(error), [UNWRITTEN; HEADER_LEN]),
        Err(error),
        Err(error),
    )
}

/// A PUT RESULT with the request, the key, a nonzero serial, a canonical manifest and `remaining_ms` zero is
/// canonical, the object built here and each golden alike: the encoder writes exactly the hand-built bytes,
/// and the parser and the ordered checks accept those bytes and return every field as built, `remaining_ms`
/// zero among them. The hand-built bytes of a golden's header are the golden datagram.
#[test]
fn a_result_with_its_manifest_and_no_duration_is_written_and_read_back() {
    let crc = Crc32c::detect();
    let built = goldens().map(|(name, raw)| (name, wire(crc, &header_of(&raw)).to_vec()));
    let golden = goldens().map(|(name, raw)| (name, raw.bytes()));
    let found = results(0).map(|(name, header)| (name, verdicts(&header)));
    let expected = results(0).map(|(name, header)| (name, accepted(header)));
    assert_eq!(built, golden);
    assert_eq!(found, expected);
}

/// A PUT RESULT that names a duration is not canonical, whichever bits of the field the duration sets: for
/// each header of [`results`] under each duration of [`durations`], the encoder refuses the header and writes
/// nothing, and the parser and the ordered checks refuse its 192 bytes under a correct header crc, each naming
/// the duration field of PUT RESULT.
#[test]
fn a_result_with_a_duration_is_refused_by_the_encoder_and_both_readers() {
    let durations = durations();
    let found: Vec<_> = durations
        .iter()
        .flat_map(|&remaining_ms| {
            results(remaining_ms).map(|(name, header)| (name, remaining_ms, verdicts(&header)))
        })
        .collect();
    let unrefused: Vec<_> = found
        .iter()
        .filter(|(_, _, verdicts)| *verdicts != refused(Field::Remaining))
        .collect();
    assert_eq!(
        (durations.len(), found.len()),
        (38, 3 * 38),
        "every one-bit duration and six mixed ones, on each of the three headers"
    );
    assert!(
        unrefused.is_empty(),
        "a PUT RESULT's remaining_ms is zero, so all three refuse a nonzero one through the duration field \
         and the encoder writes nothing; {} of {} cases went otherwise: {unrefused:#?}",
        unrefused.len(),
        found.len()
    );
}

/// The control, on the manifest half with `remaining_ms` zero: a PUT RESULT whose total differs from the sum
/// of its lengths is refused through the total, and one whose count differs from the total's fragment count
/// through the count, by the encoder, the parser and the ordered checks alike.
#[test]
fn a_result_whose_manifest_disagrees_with_its_lengths_is_refused_by_all_three() {
    let canonical = result(0);
    let cases = [
        (
            "the total one above the lengths' sum",
            Header {
                total: canonical.total + 1,
                ..canonical
            },
            Field::Total,
        ),
        (
            "the total one below the lengths' sum",
            Header {
                total: canonical.total - 1,
                ..canonical
            },
            Field::Total,
        ),
        (
            "one fragment more than the total holds",
            Header {
                count: canonical.count + 1,
                ..canonical
            },
            Field::Count,
        ),
        (
            "one fragment fewer than the total holds",
            Header {
                count: canonical.count - 1,
                ..canonical
            },
            Field::Count,
        ),
    ];
    let found = cases.map(|(case, header, _)| (case, verdicts(&header)));
    let expected = cases.map(|(case, _, field)| (case, refused(field)));
    assert_eq!(found, expected);
}
