//! The polynomial frame tag against the stated construction built from the reference HMAC-SHA256 and POLYVAL of `tag_reference` and the portable block cipher, on the detected and the portable engines, and the tag's dependence on each covered bit and on the covered length.

use crate::storage::seeded::SplitMix64;

use super::block_cipher::BlockKey;
use super::frame::{AUTHENTICATED_LEN, Direction, KIND_AT, Kind, MacInput};
use super::poly_tag::PolyKey;
use super::tag_reference::{hmac_sha256, polyval};

const KEY: [u8; 32] = [0x5a; 32];
const ENDPOINT: u32 = 0x0A0B_0C0D;

/// The leftmost 16 bytes of the reference HMAC-SHA256 of `label` under [`KEY`].
fn subkey(label: &[u8; 16]) -> [u8; 16] {
    let mut subkey = [0; 16];
    subkey.copy_from_slice(&hmac_sha256(&KEY, label)[..16]);
    subkey
}

/// The tag the module text states for `input` with `stand_in` in the covered body's place: the domain block spelled out field by field, the header, the stand-in and the length block, hashed by the reference POLYVAL under the frames subkey and encrypted under the block subkey.
fn stated(input: &MacInput<'_>, stand_in: [u8; 16]) -> [u8; 16] {
    let mut blocks = Vec::new();
    blocks.extend_from_slice(&input.endpoint.to_be_bytes());
    blocks.push(input.direction as u8);
    blocks.extend_from_slice(&input.header[168..176]);
    blocks.extend_from_slice(&[0; 3]);
    blocks.extend_from_slice(input.header);
    blocks.extend_from_slice(&stand_in);
    blocks.extend_from_slice(&(input.body_len() as u64).to_le_bytes());
    blocks.extend_from_slice(&[0; 8]);
    assert_eq!(blocks.len(), 224);
    let hash = polyval(subkey(b"poly-tag frames\0"), &blocks);
    BlockKey::portable(subkey(b"poly-tag block\0\0")).encrypt(hash)
}

/// The reference POLYVAL of `body` under the bodies subkey.
fn hashed(body: &[u8]) -> [u8; 16] {
    polyval(subkey(b"poly-tag bodies\0"), body)
}

/// A header of drawn bytes with `kind` at the kind byte.
fn header(rng: &mut SplitMix64, kind: Kind) -> [u8; AUTHENTICATED_LEN] {
    let mut header: [u8; AUTHENTICATED_LEN] = std::array::from_fn(|_| rng.next_u64() as u8);
    header[KIND_AT] = kind as u8;
    header
}

fn input<'b>(header: &'b [u8; AUTHENTICATED_LEN], body: [&'b [u8]; 2]) -> MacInput<'b> {
    MacInput {
        endpoint: ENDPOINT,
        direction: Direction::OwnerToClient,
        header,
        body,
    }
}

/// Both engines' tags of `input`.
fn tags(input: &MacInput<'_>) -> [[u8; 16]; 2] {
    [
        PolyKey::derive(&KEY).tag(input),
        PolyKey::portable(&KEY).tag(input),
    ]
}

/// A frame with no covered body takes a zero stand-in and a zero length. A tag that left out the domain block, hashed under the bodies subkey or encrypted under a hash subkey differs from the stated one.
#[test]
fn a_frame_with_no_covered_body_takes_the_stated_tag_on_both_engines() {
    let mut rng = SplitMix64::new(0x7A60_0001);
    for kind in [Kind::Get, Kind::Ack, Kind::PutBegin] {
        let header = header(&mut rng, kind);
        let input = input(&header, [&[], &[]]);
        assert_eq!(tags(&input), [stated(&input, [0; 16]); 2], "{kind:?}");
    }
}

/// A DATA or PUT DATA frame's 16-byte covered body is its digest and stands in for itself, whole or split across the two slices; hashing it a second time under the bodies subkey gives another tag.
#[test]
fn a_digest_stands_in_for_itself_on_both_engines() {
    let mut rng = SplitMix64::new(0x7A60_0002);
    for kind in [Kind::Data, Kind::PutData] {
        let header = header(&mut rng, kind);
        let digest: [u8; 16] = std::array::from_fn(|_| rng.next_u64() as u8);
        for split in [0, 5, 16] {
            let (first, second) = digest.split_at(split);
            let input = input(&header, [first, second]);
            assert_eq!(
                tags(&input),
                [stated(&input, digest); 2],
                "{kind:?} at {split}"
            );
            assert_ne!(stated(&input, digest), stated(&input, hashed(&digest)));
        }
    }
}

/// Every other covered body stands in through its POLYVAL under the bodies subkey, over both slices as one stream: the lengths cover a partial block, a whole one, one byte more and several blocks, each at a split inside a block and at both ends, and a DATA kind's body of another length than a digest's hashes the same way. A tag that hashed the first slice alone, or each slice from a block boundary, differs.
#[test]
fn a_covered_body_stands_in_through_its_hash_on_both_engines() {
    let mut rng = SplitMix64::new(0x7A60_0003);
    for kind in [Kind::PutBegin, Kind::Error, Kind::Data] {
        let header = header(&mut rng, kind);
        for len in [1, 15, 16, 17, 100] {
            if kind == Kind::Data && len == 16 {
                continue;
            }
            let body: Vec<u8> = (0..len).map(|_| rng.next_u64() as u8).collect();
            for split in [0, 1, len / 2, len] {
                let (first, second) = body.split_at(split);
                let input = input(&header, [first, second]);
                assert_eq!(
                    tags(&input),
                    [stated(&input, hashed(&body)); 2],
                    "{kind:?}, {len} bytes at {split}"
                );
            }
        }
    }
}

/// One flipped bit of the endpoint, of the direction, of any authenticated header byte or of any covered body byte changes the tag, so a tag that left a header range or the domain block out of its hash keeps the tag of some flip.
#[test]
fn a_tag_changes_with_a_flipped_bit_of_each_covered_byte() {
    let mut rng = SplitMix64::new(0x7A60_0004);
    let key = PolyKey::derive(&KEY);
    let header = header(&mut rng, Kind::PutBegin);
    let body: Vec<u8> = (0..40).map(|_| rng.next_u64() as u8).collect();
    let base = input(&header, [&body[..7], &body[7..]]);
    let tag = key.tag(&base);
    let mut other = base;
    other.endpoint ^= 1;
    assert_ne!(key.tag(&other), tag, "endpoint");
    let mut other = base;
    other.direction = Direction::ClientToOwner;
    assert_ne!(key.tag(&other), tag, "direction");
    for at in 0..AUTHENTICATED_LEN {
        let mut flipped = header;
        flipped[at] ^= 0x10;
        assert_ne!(
            key.tag(&input(&flipped, base.body)),
            tag,
            "header byte {at}"
        );
    }
    for at in 0..body.len() {
        let mut flipped = body.clone();
        flipped[at] ^= 0x10;
        let (first, second) = flipped.split_at(7);
        assert_ne!(
            key.tag(&input(&header, [first, second])),
            tag,
            "body byte {at}"
        );
    }
}

/// The hash zero-pads a body to whole blocks, and the length block tells such bodies apart: an empty body, one zero byte and sixteen zero bytes all take a zero stand-in, and a body takes another tag with a zero byte behind it. A tag with no length block gives each group one tag.
#[test]
fn covered_bodies_that_differ_in_trailing_zero_bytes_take_different_tags() {
    let mut rng = SplitMix64::new(0x7A60_0005);
    let key = PolyKey::derive(&KEY);
    let header = header(&mut rng, Kind::PutBegin);
    let zeros = [0; 17];
    let tags: Vec<[u8; 16]> = [0, 1, 16, 17]
        .into_iter()
        .map(|len| key.tag(&input(&header, [&zeros[..len], &[]])))
        .collect();
    for (at, tag) in tags.iter().enumerate() {
        assert!(!tags[..at].contains(tag), "zero bodies {at}");
    }
    let body = *b"covered\0";
    assert_ne!(
        key.tag(&input(&header, [&body[..7], &[]])),
        key.tag(&input(&header, [&body, &[]]))
    );
}
