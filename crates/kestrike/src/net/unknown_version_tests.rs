//! The version field holds `VERSION`: a frame with any other value,
//! version 2 included, fails with `FrameError::Version` after the magic and
//! header-length checks.
//!
//! The inputs are the byte-assembled golden frames of `net::frame_tests`, one or
//! more for each shape of the bootstrap, GET and PUT kinds 1 to 20, and the
//! version 3 vectors of the corpus, which hold a frame of each of the 28 kinds.
//! Each test writes the version field of a frame
//! at its literal offset and recomputes the header crc with the bitwise crc of
//! `net::frame_tests`, so the fields a test names are the only ones that are
//! wrong. Every expected value is computed from the bytes the test wrote: the
//! error names the version written, for the values above 3 as for those below.
//! The tests hold no fixture with a destructor, so a failed check ends in the
//! test's own result line.

use super::datagram::HEADER_LEN;
use super::frame::{FrameError, Kind, VERSION, checked, encode, parse};
use super::frame_tests::{Raw, crc, goldens, header_of, reseal};

/// The header offset of the big-endian version field.
const VERSION_AT: usize = 8;
/// The header offset of the kind byte.
const KIND_AT: usize = 10;
/// The header offset of the flags byte.
const FLAGS_AT: usize = 11;
/// The header offset of the big-endian header-length field.
const HEADER_LEN_AT: usize = 12;
/// The header offset of the header crc.
const HEADER_CRC_AT: usize = 160;

/// Versions on both sides of 3: zero, the two retired versions, the next two, 3 in the high byte or in both bytes, the signed boundary and the largest.
const OTHER_VERSIONS: [u16; 11] = [
    0, 1, 2, 4, 5, 0x0103, 0x0300, 0x0303, 0x7FFF, 0x8000, 0xFFFF,
];

/// Kind bytes outside the listed kinds 1 to 28.
const UNLISTED_KINDS: [u8; 3] = [0, 29, 0xFF];

/// `frame` with `version` in its version field, `edit` applied, and the header crc recomputed.
fn recast(frame: &[u8], version: u16, edit: impl FnOnce(&mut [u8])) -> Vec<u8> {
    let mut bytes = frame.to_vec();
    bytes[VERSION_AT..VERSION_AT + 2].copy_from_slice(&version.to_be_bytes());
    edit(&mut bytes);
    reseal(&mut bytes);
    bytes
}

/// What `parse` and the ordered checks make of `bytes`: the kind byte of the frame they accept, or their error.
fn read(bytes: &[u8]) -> [Result<u8, FrameError>; 2] {
    [
        parse(crc(), bytes, false).map(|frame| frame.header().kind as u8),
        checked(crc(), bytes, false).map(|frame| frame.header().kind as u8),
    ]
}

/// The golden frames as received datagrams, each with its name and its fields.
fn golden_frames() -> Vec<(&'static str, Raw, Vec<u8>)> {
    assert_eq!(VERSION, 3, "premise: these tests are about version 3");
    let frames: Vec<_> = goldens()
        .into_iter()
        .map(|(name, raw)| {
            let bytes = raw.bytes();
            (name, raw, bytes)
        })
        .collect();
    assert!(
        frames.len() >= 20,
        "premise: the goldens hold frames of several kinds"
    );
    frames
}

/// A golden with another value in its version field, and nothing else changed but the header crc, fails at the version with the value written, for both readers.
#[test]
fn a_golden_of_every_kind_with_another_version_fails_naming_that_version() {
    let mut wrong = Vec::new();
    for (name, _, frame) in golden_frames() {
        for version in OTHER_VERSIONS {
            let bytes = recast(&frame, version, |_| {});
            let expected = Err(FrameError::Version { found: version });
            let found = read(&bytes);
            if found != [expected, expected] {
                wrong.push((name, version, found));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "a frame whose version is not 3 did not fail with FrameError::Version naming it; (golden, version written, [parse, checked]): {wrong:?}"
    );
}

/// The version 3 vectors of the corpus as received datagrams, each with its name. They hold a frame of every kind,
/// the ownership and invalidation kinds 21 to 28 among them, which the goldens lack.
fn corpus_frames() -> Vec<(&'static str, Vec<u8>)> {
    let frames = super::frame::tests::vectors();
    let mut kinds: Vec<u8> = frames.iter().map(|(_, bytes)| bytes[KIND_AT]).collect();
    kinds.sort_unstable();
    kinds.dedup();
    assert_eq!(
        kinds,
        Kind::ALL.map(|kind| kind as u8),
        "premise: the corpus holds a version 3 vector of every kind"
    );
    frames
}

/// A corpus vector of each of the 28 kinds with another value in its version field, and nothing else changed but
/// the header crc, fails at the version with the value written, for both readers. The control in the same loop
/// writes 3: the bytes are the vector's again and both readers take the frame as its kind.
#[test]
fn a_vector_of_every_kind_with_another_version_fails_naming_that_version() {
    let mut wrong = Vec::new();
    for (name, frame) in corpus_frames() {
        let kind = frame[KIND_AT];
        let control = recast(&frame, VERSION, |_| {});
        let taken = read(&control);
        if control != frame || taken != [Ok(kind), Ok(kind)] {
            wrong.push((name, VERSION, taken));
        }
        for version in OTHER_VERSIONS {
            let bytes = recast(&frame, version, |_| {});
            let expected = Err(FrameError::Version { found: version });
            let found = read(&bytes);
            if found != [expected, expected] {
                wrong.push((name, version, found));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "a corpus vector whose version is not 3 did not fail with FrameError::Version naming it, or one recast to 3 was not taken as its kind; (vector, version written, [parse, checked]): {wrong:?}"
    );
}

/// Every one of the 65535 values other than 3 in a GET's version field fails at the version with that value.
#[test]
fn every_version_other_than_3_fails_on_a_get() {
    let frame = Raw::get().bytes();
    let mut failures = 0u32;
    let mut first = Vec::new();
    for version in (0..=u16::MAX).filter(|&version| version != 3) {
        let bytes = recast(&frame, version, |_| {});
        let expected = Err(FrameError::Version { found: version });
        let found = read(&bytes);
        if found != [expected, expected] {
            failures += 1;
            if first.len() < 4 {
                first.push((version, found));
            }
        }
    }
    assert!(
        failures == 0,
        "{failures} versions other than 3 did not fail with FrameError::Version naming them; the first (version written, [parse, checked]): {first:?}"
    );
}

/// The version is checked after the magic and the header length: a frame wrong in its version and in one of those two reports that one.
#[test]
fn a_wrong_magic_or_header_length_is_reported_before_a_wrong_version() {
    let mut wrong = Vec::new();
    for (name, _, frame) in golden_frames() {
        for version in OTHER_VERSIONS {
            let magic = recast(&frame, version, |bytes| bytes[0] ^= 0x01);
            let expected = Err(FrameError::Magic);
            let found = read(&magic);
            if found != [expected, expected] {
                wrong.push((name, version, "magic", found));
            }
            for header_len in [0u16, 191, 193, 0xC000] {
                let length = recast(&frame, version, |bytes| {
                    bytes[HEADER_LEN_AT..HEADER_LEN_AT + 2]
                        .copy_from_slice(&header_len.to_be_bytes());
                });
                let expected = Err(FrameError::HeaderLen { found: header_len });
                let found = read(&length);
                if found != [expected, expected] {
                    wrong.push((name, version, "header length", found));
                }
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "a wrong version was reported before a wrong magic or header length; (golden, version written, field also wrong, [parse, checked]): {wrong:?}"
    );
}

/// The version is checked before the kind is decoded and before every later check: a frame wrong in its version and in its kind byte, its flags or its header crc reports the version.
#[test]
fn a_wrong_version_is_reported_before_an_unlisted_kind_and_every_later_fault() {
    let mut wrong = Vec::new();
    for (name, _, frame) in golden_frames() {
        for version in OTHER_VERSIONS {
            let expected = Err(FrameError::Version { found: version });
            for kind in UNLISTED_KINDS {
                let bytes = recast(&frame, version, |bytes| bytes[KIND_AT] = kind);
                let found = read(&bytes);
                if found != [expected, expected] {
                    wrong.push((name, version, "kind", found));
                }
            }
            let flags = recast(&frame, version, |bytes| bytes[FLAGS_AT] = 0x80);
            let found = read(&flags);
            if found != [expected, expected] {
                wrong.push((name, version, "flags", found));
            }
            let mut stale_crc = recast(&frame, version, |_| {});
            stale_crc[HEADER_CRC_AT] ^= 0x01;
            let found = read(&stale_crc);
            if found != [expected, expected] {
                wrong.push((name, version, "header crc", found));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "a frame whose version is not 3 did not fail at the version before its later fault; (golden, version written, field also wrong, [parse, checked]): {wrong:?}"
    );
}

/// The control: the same steps with 3 written leave each golden's bytes as they were, both readers accept the frame with the golden's fields, and the encoder writes 3 into the version field of the same header.
#[test]
fn the_same_goldens_recast_to_version_3_parse_to_their_fields() {
    let mut wrong = Vec::new();
    for (name, raw, frame) in golden_frames() {
        let bytes = recast(&frame, 3, |_| {});
        if bytes != frame {
            wrong.push((name, "the recast bytes differ from the golden's"));
        }
        if read(&bytes) != [Ok(raw.kind), Ok(raw.kind)] {
            wrong.push((name, "a reader refused the frame or named another kind"));
        }
        let header = header_of(&raw);
        if parse(crc(), &bytes, false).map(|frame| frame.header()) != Ok(header) {
            wrong.push((name, "the parsed fields differ from the golden's"));
        }
        let mut encoded = [0u8; HEADER_LEN];
        if encode(crc(), &header, [&raw.payload, &[]], &mut encoded) != Ok(()) {
            wrong.push((name, "the encoder refused the golden's header"));
        }
        if encoded[VERSION_AT..VERSION_AT + 2] != [0, 3] {
            wrong.push((name, "the encoder wrote another version than 3"));
        }
    }
    assert!(
        wrong.is_empty(),
        "control: a version 3 golden is not accepted as written; (golden, what differed): {wrong:?}"
    );
}
