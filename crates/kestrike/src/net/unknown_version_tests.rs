//! The version field holds `VERSION`: a frame with any other value,
//! version 2 included, fails with `FrameError::Version` after the magic and
//! header-length checks.
//!
//! The inputs are the byte-assembled golden frames of `net::frame_tests`, one or
//! more for each shape of the bootstrap, GET and PUT kinds 1 to 20, and the
//! version 3 vectors of the corpus, which hold a frame of each of the 29 kinds.
//! Each test writes the version field of a frame
//! at its literal offset and recomputes the header crc with the bitwise crc of
//! `net::frame_tests`, so the fields a test names are the only ones that are
//! wrong. The first test also reads each frame with the crc of its version 3
//! header left in place, where the version and the header crc are both wrong.
//! Every expected value is computed from the bytes the test wrote: the
//! error names the version written, for the values above 3 as for those below.
//! The tests hold no fixture with a destructor, so a failed check ends in the
//! test's own result line.

use super::datagram::HEADER_LEN;
use super::frame::{Field, FrameError, Kind, VERSION, checked, encode, parse};
use super::frame_tests::{Raw, crc, goldens, header_of, reseal};

/// The header offset of the big-endian version field.
const VERSION_AT: usize = 8;
/// The header offset of the kind byte.
const KIND_AT: usize = 10;
/// The header offset of the flags byte.
const FLAGS_AT: usize = 11;
/// The header offset of the big-endian header-length field.
const HEADER_LEN_AT: usize = 12;
/// The header offset of the reserved field after the header length.
const RESERVED_AT: usize = 14;
/// The header offset of the client nonce.
const CLIENT_NONCE_AT: usize = 40;
/// The header offset of the reserved field after the status.
const STATUS_RESERVED_AT: usize = 122;
/// The header offset of the header crc.
const HEADER_CRC_AT: usize = 160;

/// Versions on both sides of 3: zero, the two retired versions, the next two, 3 in the high byte or in both bytes, the signed boundary and the largest.
const OTHER_VERSIONS: [u16; 11] = [
    0, 1, 2, 4, 5, 0x0103, 0x0300, 0x0303, 0x7FFF, 0x8000, 0xFFFF,
];

/// Kind bytes outside the listed kinds 1 to 29.
const UNLISTED_KINDS: [u8; 3] = [0, 30, 0xFF];

#[unit_fixture]
/// `frame` with `version` in its version field, `edit` applied, and the header crc recomputed.
fn recast(frame: &[u8], version: u16, edit: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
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

#[unit_fixture]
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

#[unit_fixture]
/// The version 3 vectors of the corpus as received datagrams, each with its name. They hold a frame of every kind,
/// the ownership and invalidation kinds 21 to 28 and PARKED, kind 29, among them, which the goldens lack.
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

#[unit_fixture]
/// The golden frames, then the version 3 vectors of the corpus, as received datagrams, each with its name; a vector's name starts with `v3-`. The goldens hold kinds 1 to 20 and the vectors every kind.
fn frames() -> Vec<(&'static str, Vec<u8>)> {
    golden_frames()
        .into_iter()
        .map(|(name, _, frame)| (name, frame))
        .chain(corpus_frames())
        .collect()
}

/// A golden or a corpus vector, of each of the 29 kinds, with another value in its version field fails at the version with the value written, for both readers: with the header crc recomputed, so nothing else is wrong, and with the crc of the version 3 header left in place, since the version check precedes the header crc. The control in the same loop writes 3: the bytes are the frame's again and both readers take the frame as its kind.
#[test]
fn a_frame_of_every_kind_with_another_version_fails_naming_that_version() {
    let mut wrong = Vec::new();
    for (name, frame) in frames() {
        let kind = frame[KIND_AT];
        let control = recast(&frame, VERSION, |_| {});
        let taken = read(&control);
        if control != frame || taken != [Ok(kind), Ok(kind)] {
            wrong.push((name, VERSION, "recomputed", taken));
        }
        for version in OTHER_VERSIONS {
            let sealed = recast(&frame, version, |_| {});
            let mut stale = frame.clone();
            stale[VERSION_AT..VERSION_AT + 2].copy_from_slice(&version.to_be_bytes());
            assert_ne!(
                stale[HEADER_CRC_AT..HEADER_CRC_AT + 4],
                sealed[HEADER_CRC_AT..HEADER_CRC_AT + 4],
                "premise: the header crc of version 3 is stale for {name} at version {version}"
            );
            let expected = Err(FrameError::Version { found: version });
            for (header_crc, bytes) in [("recomputed", sealed), ("stale", stale)] {
                let found = read(&bytes);
                if found != [expected, expected] {
                    wrong.push((name, version, header_crc, found));
                }
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "a frame whose version is not 3 did not fail with FrameError::Version naming it, or one recast to 3 was not taken as its kind; (frame, version written, header crc, [parse, checked]): {wrong:?}"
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

/// The version is checked after the magic and the header length: a frame of any kind that is wrong in its version and in one of those two reports that one, and a frame wrong in all three reports the magic.
#[test]
fn a_wrong_magic_or_header_length_is_reported_before_a_wrong_version() {
    let mut wrong = Vec::new();
    for (name, frame) in frames() {
        for version in OTHER_VERSIONS {
            // The first and the last byte of the magic.
            for at in [0, 7] {
                let magic = recast(&frame, version, |bytes| bytes[at] ^= 0x01);
                let expected = Err(FrameError::Magic);
                let found = read(&magic);
                if found != [expected, expected] {
                    wrong.push((name, version, "magic", found));
                }
            }
            for header_len in [0u16, 191, 193, 0xC000] {
                let write = |bytes: &mut Vec<u8>| {
                    bytes[HEADER_LEN_AT..HEADER_LEN_AT + 2]
                        .copy_from_slice(&header_len.to_be_bytes());
                };
                let length = recast(&frame, version, write);
                let expected = Err(FrameError::HeaderLen { found: header_len });
                let found = read(&length);
                if found != [expected, expected] {
                    wrong.push((name, version, "header length", found));
                }
                let both = recast(&frame, version, |bytes| {
                    bytes[7] ^= 0x01;
                    write(bytes);
                });
                let expected = Err(FrameError::Magic);
                let found = read(&both);
                if found != [expected, expected] {
                    wrong.push((name, version, "magic and header length", found));
                }
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "a wrong version was reported before a wrong magic or header length, or a wrong header length before a wrong magic; (frame, version written, field also wrong, [parse, checked]): {wrong:?}"
    );
}

/// The version is checked before the kind is decoded and before each of the six checks that follow it: the kind, the flags, the two reserved fields, the datagram length, the kind's field constraints and the header crc. A frame of any kind that is wrong in its version and in one of those reports the version. The control in the same loop writes 3 beside the same fault, and both readers then report that fault, so each case holds a second fault of its own.
#[test]
fn a_wrong_version_is_reported_before_an_unlisted_kind_and_every_later_fault() {
    let mut wrong = Vec::new();
    for (name, frame) in frames() {
        let kind = Kind::ALL
            .into_iter()
            .find(|kind| *kind as u8 == frame[KIND_AT])
            .expect("premise: the frame holds a listed kind");
        let declared = (frame.len() - HEADER_LEN) as u32;
        for version in OTHER_VERSIONS.into_iter().chain([VERSION]) {
            // What both readers report for a frame at `version` whose later fault alone gives `alone`.
            let reported = |alone: FrameError| -> Result<u8, FrameError> {
                Err(if version == VERSION {
                    alone
                } else {
                    FrameError::Version { found: version }
                })
            };
            let mut cases = Vec::new();
            for unlisted in UNLISTED_KINDS {
                cases.push((
                    "kind",
                    recast(&frame, version, |bytes| bytes[KIND_AT] = unlisted),
                    reported(FrameError::Kind { found: unlisted }),
                ));
            }
            cases.push((
                "flags",
                recast(&frame, version, |bytes| bytes[FLAGS_AT] = 0x80),
                reported(FrameError::Flags { found: 0x80 }),
            ));
            cases.push((
                "reserved at 14",
                recast(&frame, version, |bytes| bytes[RESERVED_AT] = 1),
                reported(FrameError::Reserved),
            ));
            cases.push((
                "reserved at 122",
                recast(&frame, version, |bytes| bytes[STATUS_RESERVED_AT] = 1),
                reported(FrameError::Reserved),
            ));
            // One body byte the header does not declare.
            cases.push((
                "datagram length",
                recast(&frame, version, |bytes| bytes.push(0)),
                reported(FrameError::DatagramLen {
                    declared,
                    received: declared as usize + 1,
                }),
            ));
            // The client nonce is the first field the constraints of every kind test.
            cases.push((
                "client nonce",
                recast(&frame, version, |bytes| {
                    bytes[CLIENT_NONCE_AT..CLIENT_NONCE_AT + 16].fill(0);
                }),
                reported(FrameError::Field {
                    kind,
                    field: Field::ClientNonce,
                }),
            ));
            let mut stale_crc = recast(&frame, version, |_| {});
            let computed = u32::from_be_bytes([
                stale_crc[HEADER_CRC_AT],
                stale_crc[HEADER_CRC_AT + 1],
                stale_crc[HEADER_CRC_AT + 2],
                stale_crc[HEADER_CRC_AT + 3],
            ]);
            stale_crc[HEADER_CRC_AT] ^= 0x01;
            cases.push((
                "header crc",
                stale_crc,
                reported(FrameError::HeaderCrc {
                    stored: computed ^ 0x0100_0000,
                    computed,
                }),
            ));
            for (fault, bytes, expected) in cases {
                let found = read(&bytes);
                if found != [expected, expected] {
                    wrong.push((name, version, fault, found));
                }
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "a frame whose version is not 3 did not fail at the version before its later fault, or a version 3 frame did not fail at that fault; (frame, version written, field also wrong, [parse, checked]): {wrong:?}"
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
        if checked(crc(), &bytes, false).map(|frame| frame.header()) != Ok(header) {
            wrong.push((
                name,
                "the fields of the ordered checks differ from the golden's",
            ));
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
