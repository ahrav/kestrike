//! The version field holds `VERSION`: a frame with any other value,
//! version 2 included, fails with `FrameError::Version` after the magic and
//! header-length checks.

use super::datagram::{HEADER_LEN, HEADER_TAG_LEN};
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

/// `OTHER_VERSIONS` tests whether a reader accepts a value with 5 in either byte and probes the boundary between `0x7FFF` and `0x8000`.
const OTHER_VERSIONS: [u16; 12] = [
    0, 1, 2, 3, 4, 6, 0x0105, 0x0500, 0x0505, 0x7FFF, 0x8000, 0xFFFF,
];

/// Kind bytes outside the listed kinds 1 to 29.
const UNLISTED_KINDS: [u8; 5] = [0, 6, 9, 30, 0xFF];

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

/// The golden frames as received datagrams, each with its name and its fields.
fn golden_frames() -> Vec<(&'static str, Raw, Vec<u8>)> {
    assert_eq!(VERSION, 5, "premise: these tests are about version 5");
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

fn corpus_frames() -> Vec<(&'static str, Vec<u8>)> {
    let frames = super::frame::tests::vectors();
    let mut kinds: Vec<u8> = frames.iter().map(|(_, bytes)| bytes[KIND_AT]).collect();
    kinds.sort_unstable();
    kinds.dedup();
    let listed: Vec<u8> = (super::frame::tests::listed().iter())
        .map(|kind| *kind as u8)
        .collect();
    assert_eq!(
        kinds, listed,
        "premise: the corpus holds a version 5 vector of every kind"
    );
    frames
}

fn frames() -> Vec<(&'static str, Vec<u8>)> {
    golden_frames()
        .into_iter()
        .map(|(name, _, frame)| (name, frame))
        .chain(corpus_frames())
        .collect()
}

/// Across all 29 frame kinds, both readers report the supplied non-5 version at the version field with either a recomputed or retained header CRC.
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
                "premise: the header crc of version 5 is stale for {name} at version {version}"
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
        "a frame whose version is not 5 did not fail with FrameError::Version naming it, or one recast to 5 was not taken as its kind; (frame, version written, header crc, [parse, checked]): {wrong:?}"
    );
}

/// For all 65,535 non-5 GET versions, the reader reports the supplied value in an error at the version field.
#[test]
fn every_version_other_than_4_fails_on_a_get() {
    let frame = Raw::get().bytes();
    let mut failures = 0u32;
    let mut first = Vec::new();
    for version in (0..=u16::MAX).filter(|&version| version != VERSION) {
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
        "{failures} versions other than 5 did not fail with FrameError::Version naming them; the first (version written, [parse, checked]): {first:?}"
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

/// Both readers report a non-5 version before any fault in the kind, flags, either reserved field, datagram length, kind-specific fields, or header CRC. With version 5, both readers report the paired fault.
#[test]
fn a_wrong_version_is_reported_before_an_unlisted_kind_and_every_later_fault() {
    let mut wrong = Vec::new();
    for (name, frame) in frames() {
        let kind = Kind::from_wire(frame[KIND_AT]).expect("premise: the frame holds a listed kind");
        let lead = if kind == Kind::PutData {
            HEADER_TAG_LEN
        } else {
            0
        };
        let declared = (frame.len() - HEADER_LEN - lead) as u32;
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
            if kind != Kind::Ready {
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
            }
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
        "a frame whose version is not 5 did not fail at the version before its later fault, or a version 5 frame did not fail at that fault; (frame, version written, field also wrong, [parse, checked]): {wrong:?}"
    );
}

/// Writing version 5 preserves each golden's bytes. Both readers recover the golden's fields, and the encoder emits version 5.
#[test]
fn the_same_goldens_recast_to_the_version_parse_to_their_fields() {
    let mut wrong = Vec::new();
    for (name, raw, frame) in golden_frames() {
        let bytes = recast(&frame, VERSION, |_| {});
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
        if encoded[VERSION_AT..VERSION_AT + 2] != VERSION.to_be_bytes() {
            wrong.push((name, "the encoder wrote another version than 5"));
        }
    }
    assert!(
        wrong.is_empty(),
        "control: a version 5 golden is not accepted as written; (golden, what differed): {wrong:?}"
    );
}
