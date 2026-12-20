//! A [`HashedTag`]'s tag against HMAC-SHA256 built from the `sha2` crate's SHA-256 over POLYVAL from the `polyval` crate, and the separations the tag's input and keys carry.

use polyval::universal_hash::UniversalHash;
use sha2::{Digest, Sha256};

use crate::storage::seeded::SplitMix64;

use super::frame::{AUTHENTICATED_LEN, Direction, MacInput};
use super::hashed_tag::HashedTag;

const KEY: [u8; 32] = [0x4B; 32];
const ENDPOINT: u32 = 0x0102_0304;
const NONCES: ([u8; 16], [u8; 16]) = ([0xA1; 16], [0xC2; 16]);

fn bytes(rng: &mut SplitMix64, len: usize) -> Vec<u8> {
    (0..len).map(|_| rng.next_u64() as u8).collect()
}

fn header(rng: &mut SplitMix64) -> [u8; AUTHENTICATED_LEN] {
    std::array::from_fn(|_| rng.next_u64() as u8)
}

/// HMAC-SHA256 by RFC 2104's definition for a key of at most one block.
fn hand_hmac(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut block = [0u8; 64];
    block[..key.len()].copy_from_slice(key);
    let pad = |byte: u8| block.map(|k| k ^ byte);
    let inner = Sha256::new()
        .chain_update(pad(0x36))
        .chain_update(data)
        .finalize();
    Sha256::new()
        .chain_update(pad(0x5C))
        .chain_update(inner)
        .finalize()
        .into()
}

/// The `polyval` crate's POLYVAL of `message`, zero-padded to whole blocks, under `key`.
fn polyval(key: &[u8], message: &[u8]) -> [u8; 16] {
    let key: [u8; 16] = key.try_into().expect("a POLYVAL key holds 16 bytes");
    let mut hash = polyval::Polyval::new(&key.into());
    hash.update_padded(message);
    hash.finalize().into()
}

/// TAG-VALUE computed from its statement: the derivation message, the two POLYVAL levels and the HMAC of the frame level's value and the nonce, the header's bytes 64 to 71 and 168 to 175 and the direction byte.
fn reference(
    key: &[u8; 32],
    endpoint: u32,
    (owner, client): ([u8; 16], [u8; 16]),
    input: &MacInput<'_>,
) -> [u8; 16] {
    let mut derivation = b"IMGNET01TAG HASH".to_vec();
    derivation.extend(endpoint.to_be_bytes());
    derivation.extend(owner);
    derivation.extend(client);
    let derived = hand_hmac(key, &derivation);
    let body = input.body.concat();
    let mut frame = input.header.to_vec();
    frame.extend(polyval(&derived[..16], &body));
    frame.extend(input.endpoint.to_be_bytes());
    frame.extend([input.direction as u8, 0, 0, 0]);
    frame.extend((body.len() as u64).to_be_bytes());
    assert_eq!(frame.len(), 13 * 16);
    let mut message = polyval(&derived[16..], &frame).to_vec();
    message.extend(&input.header[64..72]);
    message.extend(&input.header[168..176]);
    message.push(input.direction as u8);
    hand_hmac(key, &message)[..16]
        .try_into()
        .expect("a digest holds 32 bytes")
}

fn input<'b>(
    direction: Direction,
    header: &'b [u8; AUTHENTICATED_LEN],
    body: [&'b [u8]; 2],
) -> MacInput<'b> {
    MacInput {
        endpoint: ENDPOINT,
        direction,
        header,
        body,
    }
}

/// Lengths 0 to 80 cover an empty body, a partial block and five whole blocks; 1024 and 1040 a whole step of the aarch64 POLYVAL engine and one block past it; 8192 a full PUT DATA fragment. Each body is cut at its start, at three places inside it and at its end. A tag that swaps the two keys' halves, leaves the endpoint, the direction or the length out of the frame level, leaves the sequence, the epoch or the direction out of the HMAC message, orders its blocks otherwise or takes other bytes of the HMAC differs from the reference.
#[test]
fn a_tag_is_the_hmac_of_the_two_level_polyval_at_every_length_and_split() {
    let mut rng = SplitMix64::new(0x7A6_0001);
    let tags = HashedTag::new(&KEY, ENDPOINT, NONCES);
    for len in (0..=80).chain([255, 256, 1024, 1040, 8191, 8192]) {
        let header = header(&mut rng);
        let body = bytes(&mut rng, len);
        for cut in [0, len / 3, len / 2, len.saturating_sub(1), len] {
            let (first, second) = body.split_at(cut);
            for direction in [Direction::ClientToOwner, Direction::OwnerToClient] {
                let input = input(direction, &header, [first, second]);
                assert_eq!(
                    tags.tag(&input),
                    reference(&KEY, ENDPOINT, NONCES, &input),
                    "{len} bytes cut at {cut}, {direction:?}"
                );
            }
        }
    }
}

/// INPUT-SEPARATION by example: each input differs from the base in one field. The bodies `[7]` and `[7, 0]` pad to the same block, so only the length in the frame level tells them apart, and the empty body and one zero byte both hash to zero at the body level.
#[test]
fn inputs_that_differ_in_one_field_have_different_tags() {
    let mut rng = SplitMix64::new(0x7A6_0002);
    let tags = HashedTag::new(&KEY, ENDPOINT, NONCES);
    let header = header(&mut rng);
    let mut other_header = header;
    other_header[AUTHENTICATED_LEN - 1] ^= 1;
    let base = input(Direction::ClientToOwner, &header, [&[7], &[]]);
    let variants = [
        MacInput {
            endpoint: ENDPOINT + 1,
            ..base
        },
        MacInput {
            direction: Direction::OwnerToClient,
            ..base
        },
        MacInput {
            header: &other_header,
            ..base
        },
        MacInput {
            body: [&[8], &[]],
            ..base
        },
        MacInput {
            body: [&[7, 0], &[]],
            ..base
        },
        MacInput {
            body: [&[7], &[0]],
            ..base
        },
    ];
    let tag = tags.tag(&base);
    for (at, variant) in variants.iter().enumerate() {
        assert_ne!(tags.tag(variant), tag, "variant {at}");
    }
    let empty = input(Direction::ClientToOwner, &header, [&[], &[]]);
    let zero = input(Direction::ClientToOwner, &header, [&[0], &[]]);
    assert_ne!(tags.tag(&empty), tags.tag(&zero));
}

/// TWO-KEYS: the header's tenth block, bytes 144 to 159, which hold no field of the nonce, and the body's block before its last change by the same bits. With one POLYVAL key for both levels the two changes multiply the same power of the key, its fourth, and cancel, so that tag function gives both inputs one HMAC message and one tag.
#[test]
fn the_same_bits_changed_in_a_header_block_and_the_body_block_of_its_power_change_the_tag() {
    let mut rng = SplitMix64::new(0x7A6_0003);
    let tags = HashedTag::new(&KEY, ENDPOINT, NONCES);
    for blocks in [2, 3, 64, 65] {
        let header = header(&mut rng);
        let body = bytes(&mut rng, 16 * blocks);
        let (mut changed_header, mut changed_body) = (header, body.clone());
        for at in 0..16 {
            let bits = (rng.next_u64() as u8) | 1;
            changed_header[144 + at] ^= bits;
            changed_body[16 * (blocks - 2) + at] ^= bits;
        }
        let before = input(Direction::ClientToOwner, &header, [&body, &[]]);
        let after = input(
            Direction::ClientToOwner,
            &changed_header,
            [&changed_body, &[]],
        );
        assert_ne!(tags.tag(&before), tags.tag(&after), "{blocks} blocks");
    }
}

/// A batch of zero to nine inputs, which covers no group, one partial group, whole groups of four and a partial group behind them. Each input has its own header, a body of its own length cut at its own place and the direction its position gives it, so a batch path that writes a tag to another input's position, leaves the last partial group out, hashes one input's block in another chain, reads one slice of a body or gives every input one direction differs from the reference at that position.
#[test]
fn each_tag_of_a_batch_is_the_tag_of_its_input() {
    let mut rng = SplitMix64::new(0x7A6_0005);
    let tags = HashedTag::new(&KEY, ENDPOINT, NONCES);
    let lengths = [0, 16, 1, 8192, 64, 0, 1024, 17, 100];
    let headers: Vec<_> = lengths.iter().map(|_| header(&mut rng)).collect();
    let bodies: Vec<_> = lengths.iter().map(|&len| bytes(&mut rng, len)).collect();
    let inputs: Vec<_> = headers
        .iter()
        .zip(&bodies)
        .enumerate()
        .map(|(at, (header, body))| {
            let direction = if at % 2 == 0 {
                Direction::ClientToOwner
            } else {
                Direction::OwnerToClient
            };
            let (first, second) = body.split_at(body.len() / 3);
            input(direction, header, [first, second])
        })
        .collect();
    for count in 0..=inputs.len() {
        let mut out = vec![[0xA5; 16]; count];
        tags.tags(&inputs[..count], &mut out);
        for (at, (tag, input)) in out.iter().zip(&inputs).enumerate() {
            assert_eq!(
                *tag,
                reference(&KEY, ENDPOINT, NONCES, input),
                "input {at} of {count}"
            );
        }
    }
}

/// KEY-SEPARATION by example: one input under another peer key, another owner endpoint or another boot nonce of either end has another tag, each equal to the reference under the same values.
#[test]
fn another_key_endpoint_or_session_gives_another_tag() {
    let mut rng = SplitMix64::new(0x7A6_0004);
    let header = header(&mut rng);
    let body = bytes(&mut rng, 100);
    let input = input(Direction::OwnerToClient, &header, [&body, &[]]);
    let mut other_key = KEY;
    other_key[31] ^= 1;
    let sessions = [
        (KEY, ENDPOINT, NONCES),
        (other_key, ENDPOINT, NONCES),
        (KEY, ENDPOINT + 1, NONCES),
        (KEY, ENDPOINT, ([0xA0; 16], NONCES.1)),
        (KEY, ENDPOINT, (NONCES.0, [0xC3; 16])),
    ];
    let tags = sessions.map(|(key, endpoint, nonces)| {
        let tag = HashedTag::new(&key, endpoint, nonces).tag(&input);
        assert_eq!(tag, reference(&key, endpoint, nonces, &input));
        tag
    });
    for (at, tag) in tags.iter().enumerate() {
        assert!(!tags[..at].contains(tag), "session {at}");
    }
}
