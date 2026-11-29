//! The version field holds `VERSION`: a frame with any other value, version 2 included,
//! fails with `FrameError::Version` after the magic and header-length checks.
//!
//! The golden fixtures in `net/frame_tests.rs` encode fields byte by byte at the specification's offsets with
//! a bitwise crc32c that is independent of the crate's. The tests run on those frames and on the version 3
//! vectors of the fuzz corpus, which together cover all 28 frame kinds. Each rejection test
//! rewrites fields of those bytes at literal offsets (magic 0..8, version 8..10, header length 12..14) and
//! reads the verdict of `frame::parse`, the entry every receive path uses. The expected error is the value
//! the test wrote, never a value read back from the parser.
//!
//! - `every_frame_parses_at_version_3`: the control. The unedited frames parse and hold every kind, so each
//!   refusal below comes from the edited field alone.
//! - `a_version_2_frame_of_every_kind_fails_with_version`: the version field rewritten to 2, with the
//!   header crc recomputed and with it left stale. Both must fail `Version { found: 2 }`: the version
//!   check precedes the header crc. This is the test a build that accepts version 2 fails.
//! - `every_other_version_fails_with_the_value_written`: 0, 1, 4, a byte-swapped 3 and 0xFFFF.
//! - `magic_and_header_length_are_checked_before_the_version`: a version 2 frame with a wrong magic fails
//!   `Magic`, with a wrong header length `HeaderLen`, with both `Magic`, and with neither `Version`.
//!
//! No test holds a fixture with a destructor, so an assertion ends the test with a result line.

use super::frame::{FrameError, Kind, VERSION, parse};
use super::frame_tests::{crc, goldens, reseal};

/// What `parse` returns for `bytes`, without the borrowed frame.
fn verdict(bytes: &[u8]) -> Result<(), FrameError> {
    parse(crc(), bytes, false).map(|_| ())
}

fn recast(frame: &[u8], version: u16, resealed: bool) -> Vec<u8> {
    let mut bytes = frame.to_vec();
    bytes[8..10].copy_from_slice(&version.to_be_bytes());
    if resealed {
        reseal(&mut bytes);
    }
    bytes
}

const KIND_AT: usize = 10;

fn frames() -> Vec<(String, Vec<u8>)> {
    let mut frames: Vec<(String, Vec<u8>)> = goldens()
        .into_iter()
        .map(|(name, raw)| (format!("golden {name}"), raw.bytes()))
        .collect();
    frames.extend(
        super::frame::tests::vectors()
            .into_iter()
            .map(|(name, bytes)| (name.to_string(), bytes)),
    );
    let mut kinds: Vec<u8> = frames.iter().map(|(_, frame)| frame[KIND_AT]).collect();
    kinds.sort_unstable();
    kinds.dedup();
    assert_eq!(
        kinds,
        Kind::ALL.map(|kind| kind as u8),
        "premise: the frames hold every kind"
    );
    frames
}
#[test]
fn every_frame_parses_at_version_3() {
    assert_eq!(VERSION, 3, "the wire version of this tree");
    for (name, frame) in frames() {
        assert_eq!(
            frame[8..10],
            VERSION.to_be_bytes(),
            "{name}: the frame is a version 3 frame"
        );
        assert_eq!(verdict(&frame), Ok(()), "{name}: the unedited frame parses");
        // Rewriting the version field to the value it holds changes nothing.
        assert_eq!(
            verdict(&recast(&frame, VERSION, true)),
            Ok(()),
            "{name}: recast to version 3"
        );
    }
}

#[test]
fn a_version_2_frame_of_every_kind_fails_with_version() {
    for (name, frame) in frames() {
        for resealed in [true, false] {
            // a frame whose version field holds 2 fails with `FrameError::Version`.
            assert_eq!(
                verdict(&recast(&frame, 2, resealed)),
                Err(FrameError::Version { found: 2 }),
                "{name} (kind {}) at version 2, header crc recomputed: {resealed}",
                frame[KIND_AT]
            );
        }
    }
}

#[test]
fn every_other_version_fails_with_the_value_written() {
    for (name, frame) in frames() {
        for version in [0u16, 1, 4, 0x0300, 0xFFFF] {
            for resealed in [true, false] {
                // any value other than `VERSION` fails with `FrameError::Version`, naming it.
                assert_eq!(
                    verdict(&recast(&frame, version, resealed)),
                    Err(FrameError::Version { found: version }),
                    "{name} (kind {}) at version {version}, header crc recomputed: {resealed}",
                    frame[KIND_AT]
                );
            }
        }
    }
}

#[test]
fn magic_and_header_length_are_checked_before_the_version() {
    for (name, frame) in frames() {
        for version in [2u16, 4] {
            let base = recast(&frame, version, false);
            let edited = |magic: bool, header_len: Option<u16>| {
                let mut bytes = base.clone();
                if magic {
                    bytes[7] ^= 0x01;
                }
                if let Some(len) = header_len {
                    bytes[12..14].copy_from_slice(&len.to_be_bytes());
                }
                reseal(&mut bytes);
                bytes
            };
            // the version check follows the magic check.
            assert_eq!(
                verdict(&edited(true, None)),
                Err(FrameError::Magic),
                "{name} at version {version} with a wrong magic"
            );
            for len in [0u16, 191, 193, 0xC000] {
                // the version check follows the header-length check.
                assert_eq!(
                    verdict(&edited(false, Some(len))),
                    Err(FrameError::HeaderLen { found: len }),
                    "{name} at version {version} with header length {len}"
                );
                assert_eq!(
                    verdict(&edited(true, Some(len))),
                    Err(FrameError::Magic),
                    "{name} at version {version} with a wrong magic and header length {len}"
                );
            }
            // With the magic and the header length right, the version is the first failure.
            assert_eq!(
                verdict(&edited(false, None)),
                Err(FrameError::Version { found: version }),
                "{name} at version {version} with the magic and the header length right"
            );
        }
    }
}
