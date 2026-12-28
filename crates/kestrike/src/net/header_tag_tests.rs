//! The version 5 PUT DATA vector anchors the header-tag checks to an OpenSSL result.

use super::auth::{AuthError, FRESH_FIRST_BLOCKS};
use super::datagram::HEADER_LEN;
use super::frame::tests::vector;
use super::frame::{
    Direction, HEADER_TAG_INPUT_LEN, HEADER_TAG_LABEL, HeaderTagInput, Kind, MacInput, parse,
};
use super::frame_tests::{crc, reseal};
use super::tag_input_tests::{ENDPOINT, PEER, drawn, ring};
use super::tag_reference;

const KEY: [u8; 32] = [0x11; 32];

/// OpenSSL computed the expected tag over the bytes encoded by [`OPENSSL_INPUT`].
const OPENSSL_TAG: [u8; 16] = [
    0x02, 0x47, 0xf6, 0xa4, 0xd1, 0xf7, 0x48, 0x21, 0x07, 0xba, 0xbc, 0x12, 0x22, 0x3a, 0x6c, 0x59,
];

const OPENSSL_INPUT: &str = "00e100010100000000000000034800000005100000c000000102030400000009\
     a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0\
     000300000000001100000000000000290000000a00004e200000000000004000\
     8913d4202058eac8965fb1cf6ff0607b22210ea8";

fn unhex(text: &str) -> Vec<u8> {
    let digits: Vec<u8> = text.bytes().filter(u8::is_ascii_hexdigit).collect();
    digits
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

fn header_of(datagram: &[u8]) -> [u8; HEADER_LEN] {
    datagram[..HEADER_LEN].try_into().expect("a header")
}

fn input(direction: Direction, header: &[u8; HEADER_LEN]) -> HeaderTagInput<'_> {
    HeaderTagInput {
        endpoint: ENDPOINT,
        direction,
        header,
    }
}

fn bytes_of(input: &HeaderTagInput<'_>) -> Vec<u8> {
    let (first, last) = input.blocks();
    [&first[..], &last[..]].concat()
}

#[test]
fn the_vector_carries_the_header_tag_openssl_computed() {
    let datagram = vector("v5-put-data");
    let header = header_of(&datagram);
    let sent = input(Direction::ClientToOwner, &header);
    assert_eq!(bytes_of(&sent), unhex(OPENSSL_INPUT), "the input's layout");
    assert_eq!(
        tag_reference::header_tag_input(ENDPOINT, 1, &header),
        unhex(OPENSSL_INPUT)
    );
    assert_eq!(datagram[192..208], OPENSSL_TAG, "the vector's bytes");
    let ring = ring();
    assert_eq!(ring.header_tag(PEER, &sent), Some(OPENSSL_TAG));
    assert_eq!(
        tag_reference::header_tag(&KEY, ENDPOINT, 1, &header),
        OPENSSL_TAG
    );
    let frame = parse(crc(), &datagram, false).expect("canonical");
    assert_eq!(frame.header_tag(), Some(OPENSSL_TAG));
    assert_eq!(
        frame.raw_body(),
        &datagram[208..],
        "the body follows the tag"
    );
    let [opened] = ring.authenticate_headers([(&frame, PEER)], ENDPOINT, Direction::ClientToOwner);
    assert!(opened.is_ok());
    assert!(
        ring.authenticate(&frame, PEER, ENDPOINT, Direction::ClientToOwner)
            .is_ok()
    );
}

/// Byte 13 of a header tag's input holds the label and byte 13 of every other input under the key holds zero: every kind byte, both directions, three covered-body lengths and the data key's derivation. The lengths differ as well.
#[test]
fn no_header_tag_input_equals_another_input_under_the_key() {
    assert_ne!(HEADER_TAG_LABEL, 0);
    let mut seed = 0x51ED_2701_9E37_79B9u64;
    let covered = [0x5Au8; 64];
    for kind in 0..=255u8 {
        let drawn = drawn(kind, &mut seed);
        let mut header = [0u8; HEADER_LEN];
        header[..176].copy_from_slice(&drawn);
        for direction in [Direction::ClientToOwner, Direction::OwnerToClient] {
            let tagged = input(direction, &header);
            let own = bytes_of(&tagged);
            assert_eq!(own.len(), HEADER_TAG_INPUT_LEN);
            assert_eq!(own[13], HEADER_TAG_LABEL, "kind {kind}");
            assert_eq!(
                own,
                tag_reference::header_tag_input(ENDPOINT, direction as u8, &header),
                "kind {kind}"
            );
            for other in [Direction::ClientToOwner, Direction::OwnerToClient] {
                for len in [0, 16, 64] {
                    let theirs =
                        tag_reference::mac_input(ENDPOINT, other as u8, &drawn, &covered[..len]);
                    assert_eq!(theirs[13], 0, "kind {kind}, {len} covered bytes");
                    assert!(theirs.len() >= 180, "kind {kind}, {len} covered bytes");
                    let produced = MacInput {
                        endpoint: ENDPOINT,
                        direction: other,
                        header: &drawn,
                        body: [&covered[..len], &[]],
                    };
                    assert_eq!(produced.domain()[13], 0, "kind {kind}");
                    assert_eq!(&theirs[..16], &produced.domain()[..], "kind {kind}");
                }
            }
            // The label is the one byte in which the two domain blocks of one frame differ.
            let mut unlabelled = tagged.domain();
            unlabelled[13] = 0;
            let produced = MacInput {
                endpoint: ENDPOINT,
                direction,
                header: &drawn,
                body: [&[], &[]],
            };
            assert_eq!(unlabelled, produced.domain(), "kind {kind}");
        }
    }
    let mut block = [0u8; 176];
    block[..16].copy_from_slice(b"IMGNET01DATA KEY");
    let derivation = tag_reference::mac_input(ENDPOINT, 2, &block, &[]);
    assert_eq!((derivation[13], derivation.len()), (0, 180));
}

/// The header bytes whose change moves the header tag are `[8, 72)`, `[88, 96)`, `[104, 112)` and `[164, 192)`, the last range through the session epoch of the domain block and the frame's tag. A change of any other header byte leaves the tag as it was.
#[test]
fn the_header_tag_moves_with_exactly_its_covered_bytes() {
    let ring = ring();
    let header = header_of(&vector("v5-put-data"));
    let sent = ring
        .header_tag(PEER, &input(Direction::ClientToOwner, &header))
        .unwrap();
    for at in 0..HEADER_LEN {
        let covered = (8..72).contains(&at)
            || (88..96).contains(&at)
            || (104..112).contains(&at)
            || (164..192).contains(&at);
        let mut changed = header;
        changed[at] ^= 0x40;
        let tag = ring
            .header_tag(PEER, &input(Direction::ClientToOwner, &changed))
            .unwrap();
        assert_eq!(tag != sent, covered, "header byte {at}");
        assert_eq!(
            tag,
            tag_reference::header_tag(&KEY, ENDPOINT, 1, &changed),
            "header byte {at}"
        );
    }
    let reversed = ring.header_tag(PEER, &input(Direction::OwnerToClient, &header));
    assert_ne!(reversed, Some(sent), "the direction");
}

/// Header tags computed one to nine at a time equal the lone tags and the reference, under the detected kernels and the portable ones.
#[test]
fn header_tags_side_by_side_equal_the_lone_tags() {
    let mut seed = 0x0BAD_5EED_0123_4567u64;
    let headers: Vec<[u8; HEADER_LEN]> = (0..9)
        .map(|at| {
            let mut header = header_of(&vector("v5-put-data"));
            header[64..72].copy_from_slice(&(at as u64 + 1).to_be_bytes());
            header[176..192].copy_from_slice(&drawn(16, &mut seed)[..16]);
            header
        })
        .collect();
    for ring in [ring(), ring().with_portable_lanes()] {
        for count in 1..=headers.len() {
            let mut tags = vec![[0u8; 16]; count];
            assert_eq!(
                ring.header_tags(PEER, ENDPOINT, &headers[..count], &mut tags),
                Some(())
            );
            for (header, tag) in headers.iter().zip(&tags) {
                assert_eq!(
                    *tag,
                    tag_reference::header_tag(&KEY, ENDPOINT, 1, header),
                    "{count} side by side"
                );
                let lone = ring.header_tag(PEER, &input(Direction::ClientToOwner, header));
                assert_eq!(lone, Some(*tag), "{count} side by side");
            }
        }
        let mut short = [[0u8; 16]; 2];
        assert_eq!(
            ring.header_tags(PEER, ENDPOINT, &headers[..3], &mut short),
            None
        );
    }
}

/// The first block of a header tag and the first block of the same frame's tag are memoized apart: each is compressed once, and neither serves the other.
#[test]
fn the_header_tag_and_the_tag_keep_their_first_blocks_apart() {
    let fresh = || FRESH_FIRST_BLOCKS.with(std::cell::Cell::get);
    let ring = ring();
    let datagram = vector("v5-put-data");
    let frame = parse(crc(), &datagram, false).expect("canonical");
    let verify = || {
        ring.authenticate(&frame, PEER, ENDPOINT, Direction::ClientToOwner)
            .is_ok()
    };
    let before = fresh();
    assert!(verify());
    // The data key's derivation, the tag and the header tag each compress a first block of their own.
    assert_eq!(fresh() - before, 3);
    let before = fresh();
    assert!(verify());
    assert_eq!(fresh() - before, 0, "every first block is memoized");
    let header = header_of(&datagram);
    let before = fresh();
    let again = ring.header_tag(PEER, &input(Direction::ClientToOwner, &header));
    assert_eq!((again, fresh() - before), (frame.header_tag(), 0));
}

/// A PUT DATA frame with a true header and tag and a changed body passes its header's check and fails its tag's. A changed header tag or a changed tag fails the header's check. Every whole authentication refuses a frame that fails either.
#[test]
fn each_tag_of_a_put_data_frame_is_checked() {
    let ring = ring();
    let inbound = Direction::ClientToOwner;
    let sent = vector("v5-put-data");
    let altered = |at: usize| {
        let mut bytes = sent.clone();
        bytes[at] ^= 1;
        bytes
    };
    let headers = |bytes: &[u8]| {
        let frame = parse(crc(), bytes, false).expect("canonical");
        let [opened] = ring.authenticate_headers([(&frame, PEER)], ENDPOINT, inbound);
        opened.map(|opened| opened.header().sequence).err()
    };
    let tagged = |bytes: &[u8]| {
        let frame = parse(crc(), bytes, false).expect("canonical");
        let reference =
            tag_reference::put_data_tag(&KEY, ENDPOINT, &bytes[..176], frame.raw_body());
        frame.header().tag == reference
    };
    let whole = |bytes: &[u8]| {
        let frame = parse(crc(), bytes, false).expect("canonical");
        let alone = ring.authenticate(&frame, PEER, ENDPOINT, inbound).err();
        let folded = ring.authenticate_with_crc(&frame, PEER, ENDPOINT, inbound, None);
        let [grouped] = ring.authenticate_group([(&frame, PEER)], ENDPOINT, inbound);
        let (paired, _) = ring.authenticate_pair((&frame, PEER), (&frame, PEER), ENDPOINT, inbound);
        assert_eq!(folded.err(), alone);
        assert_eq!(grouped.err(), alone);
        assert_eq!(paired.err(), alone);
        alone
    };
    assert_eq!(
        (headers(&sent), tagged(&sent), whole(&sent)),
        (None, true, None)
    );
    let body = altered(208 + 100);
    assert_eq!(headers(&body), None, "the header of a changed body");
    assert!(!tagged(&body), "the tag covers the body");
    assert_eq!(whole(&body), Some(AuthError::Tag));
    let header_tag = altered(192 + 5);
    assert_eq!(headers(&header_tag), Some(AuthError::Tag));
    assert!(tagged(&header_tag), "the tag covers no header tag");
    assert_eq!(whole(&header_tag), Some(AuthError::Tag));
    let tag = altered(176 + 5);
    assert_eq!(
        headers(&tag),
        Some(AuthError::Tag),
        "the header tag covers the tag"
    );
    assert_eq!(whole(&tag), Some(AuthError::Tag));
    let frame = parse(crc(), &sent, false).expect("canonical");
    let [reversed] =
        ring.authenticate_headers([(&frame, PEER)], ENDPOINT, Direction::OwnerToClient);
    assert_eq!(reversed.err(), Some(AuthError::Tag));
    let carried = frame.header().tag;
    assert_eq!(
        ring.authenticate_tagged(&frame, PEER, carried).err(),
        Some(AuthError::Tag),
        "a tag the caller computed admits no PUT DATA frame"
    );
    let get = vector("v5-get");
    let get = parse(crc(), &get, false).expect("canonical");
    let [other] = ring.authenticate_headers([(&get, PEER)], ENDPOINT, inbound);
    assert_eq!(
        other.err(),
        Some(AuthError::Tag),
        "a kind with no header tag"
    );
}

/// A PUT DATA datagram holds its header, 16 bytes and exactly the body its header declares.
#[test]
fn a_put_data_datagram_s_length_counts_its_header_tag() {
    use super::frame::FrameError;
    let sent = vector("v5-put-data");
    let declared = (sent.len() - 208) as u32;
    let refused = |bytes: &[u8]| parse(crc(), bytes, false).err();
    assert_eq!(refused(&sent), None);
    let mut untagged = sent.clone();
    untagged.drain(192..208);
    assert_eq!(
        refused(&untagged),
        Some(FrameError::DatagramLen {
            declared,
            received: declared as usize - 16
        })
    );
    let mut long = sent.clone();
    long.push(0);
    assert_eq!(
        refused(&long),
        Some(FrameError::DatagramLen {
            declared,
            received: declared as usize + 1
        })
    );
    assert_eq!(
        refused(&sent[..200]),
        Some(FrameError::DatagramLen {
            declared,
            received: 0
        })
    );
    let mut resealed = sent.clone();
    reseal(&mut resealed);
    assert_eq!(
        resealed, sent,
        "the header crc covers no byte of the header tag"
    );
    assert_eq!(Kind::PutData as u8, sent[10]);
}
