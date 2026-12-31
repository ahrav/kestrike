//! Frames against bytes that this file lays out itself, with a CRC-32C of its own, and each refusal of a frame that does not fit.

use super::frame::{ANSWER, ASK, BEAT, FAMILY, Format, FrameId, Kind, Reject, Seat, next_serial};
use crate::block_volume::format::Lineage;
use crate::storage::Crc32c;

pub(super) const LOCAL: Seat = Seat(0);
pub(super) const ONE: Seat = Seat(1);
pub(super) const TWO: Seat = Seat(2);
pub(super) const VOLUME: Lineage = Lineage([0xa5; 16]);
pub(super) const RUN: u64 = 0x6142;
pub(super) const HEAD: usize = 47;
pub(super) const OPAQUE: &[u8] = b"\x00\xfd\x03";

pub(super) fn fixture_head(
    family: &[u8; 4],
    version: u16,
    lineage: Lineage,
    seat: Seat,
    serial: u64,
    body: &[u8],
) -> [u8; HEAD] {
    let mut bytes = [0; HEAD];
    bytes[..4].copy_from_slice(&(body.len() as u32).to_le_bytes());
    bytes[4..8].copy_from_slice(family);
    bytes[8..10].copy_from_slice(&version.to_le_bytes());
    bytes[10..26].copy_from_slice(&lineage.0);
    bytes[26] = seat.0;
    bytes[27..35].copy_from_slice(&RUN.to_le_bytes());
    bytes[35..43].copy_from_slice(&serial.to_le_bytes());
    // Reflected Castagnoli bit fold, independent of the stream encoder and its CRC backend.
    let mut word = !0u32;
    for &byte in bytes[..43].iter().chain(body) {
        word ^= u32::from(byte);
        for _ in 0..8 {
            word = (word >> 1) ^ (0x82f6_3b78 * (word & 1));
        }
    }
    bytes[43..].copy_from_slice(&(!word).to_le_bytes());
    bytes
}

pub(super) fn fixture(
    family: &[u8; 4],
    version: u16,
    lineage: Lineage,
    seat: Seat,
    serial: u64,
    body: &[u8],
) -> Vec<u8> {
    [
        &fixture_head(family, version, lineage, seat, serial, body),
        body,
    ]
    .concat()
}

pub(super) fn frame(seat: Seat, serial: u64, body: &[u8]) -> Vec<u8> {
    fixture(b"KSLK", 1, VOLUME, seat, serial, body)
}

pub(super) fn beat(seat: Seat, serial: u64, body: &[u8]) -> Vec<u8> {
    fixture(b"KSLD", 1, VOLUME, seat, serial, body)
}

pub(super) fn question(seat: Seat, serial: u64) -> [u8; HEAD] {
    fixture_head(b"KSLQ", 1, VOLUME, seat, serial, b"")
}

pub(super) fn answer(seat: Seat, serial: u64) -> [u8; HEAD] {
    fixture_head(b"KSLA", 1, VOLUME, seat, serial, b"")
}

pub(super) fn format(local: Seat) -> Format {
    Format {
        crc: Crc32c::detect(),
        local,
        lineage: VOLUME,
        run: RUN,
        max_body: 8,
    }
}

#[test]
fn each_family_has_the_bytes_of_the_layout() {
    for (family, name) in [
        (FAMILY, b"KSLK"),
        (BEAT, b"KSLD"),
        (ASK, b"KSLQ"),
        (ANSWER, b"KSLA"),
    ] {
        for (seat, serial, body) in [(ONE, 1, OPAQUE), (TWO, 0x0102_0304_0506_0708, b"")] {
            let id = FrameId { run: RUN, serial };
            assert_eq!(
                format(seat).header(family, id, body),
                fixture_head(name, 1, VOLUME, seat, serial, body)
            );
        }
    }
}

#[test]
fn a_frame_is_whole_with_its_last_byte_and_a_length_over_the_limit_with_its_fourth() {
    let whole = frame(ONE, 8, b"12345678");
    let over = frame(ONE, 8, b"123456789");
    let format = format(LOCAL);
    for n in 0..whole.len() {
        assert_eq!(format.extent(&whole[..n]), None, "{n} bytes");
        assert!(!format.whole(&whole[..n]), "{n} bytes");
        let refused = (n >= 4).then_some(Err(Reject::OverLimit));
        assert_eq!(format.extent(&over[..n]), refused, "{n} bytes");
    }
    assert!(
        format
            .extent(&over[..4])
            .unwrap()
            .unwrap_err()
            .loses_boundary()
    );
    let next = [&whole[..], &over].concat();
    for bytes in [whole.as_slice(), next.as_slice()] {
        assert_eq!(format.extent(bytes), Some(Ok(HEAD + 8)));
        assert!(format.whole(bytes));
    }
}

/// Each case differs from a frame that fits in the one field that its refusal names, under the right seal for its bytes. One bit off under the old seal is the seal's to name, in whichever field it stands.
#[test]
fn a_frame_that_does_not_fit_is_refused_by_the_field() {
    for at in [0, 4, 8, 10, 26, 27, 35, 43, HEAD] {
        let mut damaged = frame(ONE, 13, OPAQUE);
        damaged[at] ^= 1;
        let n = format(LOCAL).extent(&damaged).unwrap().unwrap();
        let said = format(LOCAL).check(ONE, &damaged[..n]).err();
        let said = said.map(|why| (why, why.loses_boundary()));
        assert_eq!(said, Some((Reject::Seal, true)), "byte {at}");
    }
    let other = Lineage([0xb5; 16]);
    for (bytes, reason) in [
        (fixture(b"OTHR", 1, VOLUME, ONE, 13, OPAQUE), Reject::Family),
        (
            fixture(b"KSLK", 2, VOLUME, ONE, 13, OPAQUE),
            Reject::Version,
        ),
        (fixture(b"KSLK", 1, other, ONE, 13, OPAQUE), Reject::Lineage),
        (frame(TWO, 13, OPAQUE), Reject::Seat),
        (
            fixture(b"KSLQ", 1, VOLUME, ONE, 13, OPAQUE),
            Reject::Control,
        ),
        (
            fixture(b"KSLA", 1, VOLUME, ONE, 13, OPAQUE),
            Reject::Control,
        ),
        (question(ONE, 0).to_vec(), Reject::Control),
        (answer(ONE, 0).to_vec(), Reject::Control),
        (beat(ONE, 0, OPAQUE), Reject::Control),
    ] {
        let said = format(LOCAL).check(ONE, &bytes).map(|word| word.id);
        assert_eq!(said, Err(reason), "{bytes:x?}");
        assert!(!reason.loses_boundary(), "{reason:?}");
    }
}

#[test]
fn a_frame_that_fits_gives_its_name_and_a_beat_or_an_ask_its_question() {
    let asks = |bytes: &[u8]| {
        let word = format(LOCAL).check(ONE, bytes).unwrap();
        assert_eq!((word.id.run, word.id.serial), (RUN, 13));
        (word.kind, word.question().map(|ask| ask.0))
    };
    assert!(matches!(asks(&frame(ONE, 13, b"")), (Kind::Member, None)));
    assert!(matches!(
        asks(&beat(ONE, 13, OPAQUE)),
        (Kind::Beat, Some(13))
    ));
    assert!(matches!(asks(&question(ONE, 13)), (Kind::Ask, Some(13))));
    assert!(matches!(asks(&answer(ONE, 13)), (Kind::Answer, None)));
}

#[test]
fn serials_end_without_a_repeat() {
    let mut last = u64::MAX - 1;
    assert_eq!(next_serial(&mut last), Some(u64::MAX));
    assert_eq!([next_serial(&mut last), next_serial(&mut last)], [None; 2]);
}
