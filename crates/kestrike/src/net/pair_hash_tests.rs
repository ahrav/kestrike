//! At each tested length and split, both pair-digest engines must match the digest's definition computed block by block with the `polyval` crate's product, whether the slices share a buffer or occupy separate buffers; and pairs worked by hand from the field's definition pin that definition.

use polyval::universal_hash::UniversalHash;

use crate::storage::seeded::SplitMix64;

use super::data_hash_tests::{GUARD, apart, bytes};
use super::pair_hash::{PAIR_KEY_LEN, PairHash};

/// Bytes of a span, 64 pairs of 16-byte blocks, and of a key's mask blocks.
const SPAN: usize = 2048;

/// `a * b * x^-128` modulo POLYVAL's polynomial: the `polyval` crate's POLYVAL of the one block `a` under the key `b`.
fn dot(a: [u8; 16], b: [u8; 16]) -> [u8; 16] {
    let mut product = polyval::Polyval::new(&b.into());
    product.update_padded(&a);
    product.finalize().into()
}

fn sum(a: [u8; 16], b: [u8; 16]) -> [u8; 16] {
    std::array::from_fn(|at| a[at] ^ b[at])
}

fn block(bytes: &[u8]) -> [u8; 16] {
    bytes.try_into().expect("a block is 16 bytes")
}

/// The pair digest of `body` under `key` as the module states it: the body zero-padded to whole pairs, each span's value the sum of its pairs' products of masked blocks, and the spans' values the coefficients of a polynomial in `H`.
fn reference(key: &[u8; PAIR_KEY_LEN], body: &[u8]) -> [u8; 16] {
    let mut stream = body.to_vec();
    stream.resize(body.len().next_multiple_of(32), 0);
    let h = block(&key[SPAN..]);
    stream.chunks(SPAN).fold([0; 16], |acc, span| {
        let value = span
            .chunks(32)
            .enumerate()
            .fold([0; 16], |value, (at, pair)| {
                let a = sum(block(&pair[..16]), block(&key[32 * at..][..16]));
                let b = sum(block(&pair[16..]), block(&key[32 * at + 16..][..16]));
                sum(value, dot(a, b))
            });
        sum(dot(acc, h), value)
    })
}

/// Whether this host has the vector engine's CPU features.
fn vector() -> bool {
    #[cfg(target_arch = "aarch64")]
    let vector = std::arch::is_aarch64_feature_detected!("neon")
        && std::arch::is_aarch64_feature_detected!("aes")
        && std::arch::is_aarch64_feature_detected!("sha3");
    #[cfg(not(target_arch = "aarch64"))]
    let vector = false;
    vector
}

/// The block whose polynomial is `x^power`.
fn x(power: usize) -> [u8; 16] {
    let mut block = [0; 16];
    block[power / 8] = 1 << (power % 8);
    block
}

/// The key whose mask blocks are zero but for `masks`, each a mask's index and block, and whose last block is `h`.
fn key(masks: &[(usize, [u8; 16])], h: [u8; 16]) -> [u8; PAIR_KEY_LEN] {
    let mut key = [0; PAIR_KEY_LEN];
    for (at, mask) in masks {
        key[16 * at..][..16].copy_from_slice(mask);
    }
    key[SPAN..].copy_from_slice(&h);
    key
}

/// The vector engine takes whole 1,024-byte strides without a branch and the rest of a span 64 bytes a pass, and a span closes at 2,048 bytes, so lengths 0 to 1100 give empty bodies, a partial last pair, an odd pair behind the passes and a whole stride; 1984 to 2120 give the bytes around a span's close; and the longer ones give two to four spans with a byte less and a byte more. A body under 1,024 bytes whose second slice is empty takes the engine's short entry, pair by pair, which the split at the body's length reaches; every other split takes the entry of the passes.
#[test]
fn both_engines_match_the_definition_at_every_length_and_split() {
    let mut rng = SplitMix64::new(0x0BA1_7000);
    let lengths = (0..=1100usize).chain(1984..=2120).chain([
        3071, 3072, 3073, 4064, 4095, 4096, 4097, 4128, 6144, 6176, 8191, 8192, 8193,
    ]);
    for len in lengths {
        let key: [u8; PAIR_KEY_LEN] = bytes(&mut rng);
        let body: Vec<u8> = (0..len).map(|_| rng.next_u64() as u8).collect();
        let expected = reference(&key, &body);
        let hashes = [PairHash::new(&key), PairHash::portable(&key)];
        assert_eq!(
            hashes[0].is_vector(),
            vector(),
            "the vector engine runs where the CPU has it"
        );
        assert!(!hashes[1].is_vector());
        let splits = [
            0,
            1,
            15,
            16,
            17,
            31,
            32,
            33,
            len / 2,
            len.saturating_sub(1),
            len,
        ]
        .into_iter()
        .chain((0..len).step_by(97))
        .chain([(rng.next_u64() as usize) % (len + 1)])
        .filter(|&split| split <= len);
        for split in splits {
            let (first, second) = body.split_at(split);
            let (first_apart, second_apart) = (apart(&body, 0..split), apart(&body, split..len));
            let separate = [
                &first_apart[GUARD..GUARD + split],
                &second_apart[GUARD..GUARD + len - split],
            ];
            for hash in &hashes {
                for slices in [[first, second], separate] {
                    assert_eq!(
                        hash.digest(slices),
                        expected,
                        "length {len} split {split} vector {}",
                        hash.is_vector()
                    );
                }
            }
        }
    }
}

/// A digest worked by hand: what the case shows, the key, the body and the digest.
type Worked = (&'static str, [u8; PAIR_KEY_LEN], Vec<u8>, [u8; 16]);

/// Pairs whose products the field's definition gives by hand, `dot(x^i, x^j) = x^(i + j - 128)`, with x^-1 from the polynomial itself: x^128 + x^127 + x^126 + x^121 + 1 = 0 gives 1 = x·(x^127 + x^126 + x^125 + x^120), so x^-1 has byte 15 equal to 0xE1 and the others zero.
#[test]
fn pairs_of_powers_of_x_have_the_digests_the_field_gives_by_hand() {
    let inverse_x = sum(sum(x(127), x(126)), sum(x(125), x(120)));
    assert_eq!(
        inverse_x,
        [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xE1]
    );
    // x^128 = x^127 + x^126 + x^121 + 1, the identity of the product.
    let identity = sum(sum(x(127), x(126)), sum(x(121), x(0)));
    let pair = |a: [u8; 16], b: [u8; 16]| [a, b].concat();
    let span_then = |first: Vec<u8>, next: Vec<u8>| {
        let mut body = first;
        body.resize(SPAN, 0);
        body.extend(next);
        body
    };
    let none = key(&[], [0; 16]);
    let cases: [Worked; 11] = [
        ("x^64 by x^64 is 1", none, pair(x(64), x(64)), x(0)),
        ("x^64 by x^65 is x", none, pair(x(64), x(65)), x(1)),
        (
            "x^127 by x^127 is x^126",
            none,
            pair(x(127), x(127)),
            x(126),
        ),
        ("x^64 by x^63 is x^-1", none, pair(x(64), x(63)), inverse_x),
        (
            "the masks alone multiply under a zero pair",
            key(&[(0, x(64)), (1, x(64))], [0; 16]),
            vec![0; 32],
            x(0),
        ),
        (
            "a mask equal to its block makes the pair's product zero",
            key(&[(0, x(64))], [0; 16]),
            pair(x(64), x(5)),
            [0; 16],
        ),
        (
            "the second pair takes the third and fourth masks",
            key(&[(2, x(64)), (3, x(65))], [0; 16]),
            vec![0; 64],
            x(1),
        ),
        (
            "two spans under the identity sum their values",
            key(&[], identity),
            span_then(pair(x(64), x(64)), pair(x(64), x(65))),
            sum(x(0), x(1)),
        ),
        (
            "the first span's value is multiplied by H",
            key(&[], x(127)),
            span_then(pair(x(64), x(64)), pair(x(64), x(65))),
            sum(inverse_x, x(1)),
        ),
        (
            "a second span takes the masks from the first again",
            key(&[(0, x(64))], identity),
            span_then(pair(x(64), x(64)), pair(x(64), x(65))),
            [0; 16],
        ),
        (
            "an empty body has the zero digest",
            key(&[(0, x(3))], x(9)),
            vec![],
            [0; 16],
        ),
    ];
    for (name, key, body, expected) in cases {
        for hash in [PairHash::new(&key), PairHash::portable(&key)] {
            assert_eq!(
                hash.digest([&body, &[]]),
                expected,
                "{name}, vector {}",
                hash.is_vector()
            );
        }
    }
}

/// A digest depends on every body byte, on the masks and, past one span, on `H`: changing one bit of any of them changes the digest on both engines, and a body of one span has one digest under every `H`.
#[test]
fn a_changed_key_or_body_bit_changes_the_digest() {
    let mut rng = SplitMix64::new(0x0BA1_7001);
    let key: [u8; PAIR_KEY_LEN] = bytes(&mut rng);
    let body: [u8; 4200] = bytes(&mut rng);
    let engine = |vector: bool, key: &[u8; PAIR_KEY_LEN]| match vector {
        true => PairHash::new(key),
        false => PairHash::portable(key),
    };
    for vector in [true, false] {
        let hash = engine(vector, &key);
        let digest = hash.digest([&body[..300], &body[300..]]);
        for at in [0, 15, 16, 31, 32, 63, 2047, 2048, 2079, 4095, 4096, 4199] {
            let mut changed = body;
            changed[at] ^= 1 << (at % 8);
            assert_ne!(
                hash.digest([&changed[..300], &changed[300..]]),
                digest,
                "byte {at}"
            );
        }
        // A mask of the first pair, of the span's last pair, and `H`.
        for at in [7, SPAN - 1, SPAN + 7] {
            let mut other = key;
            other[at] ^= 0x10;
            let rekeyed = engine(vector, &other);
            assert_ne!(
                rekeyed.digest([&body[..300], &body[300..]]),
                digest,
                "key byte {at}"
            );
            // `H` multiplies only an earlier span's value.
            assert_eq!(
                rekeyed.digest([&body[..SPAN], &[]]) == hash.digest([&body[..SPAN], &[]]),
                at >= SPAN,
                "key byte {at} over one span"
            );
        }
    }
}

/// The stream is the body zero-padded to whole pairs, so a body and the same body followed by the zeros that complete its last pair have one digest; the DATA header's length tells them apart.
#[test]
fn zeros_that_complete_the_last_pair_keep_the_digest() {
    let mut rng = SplitMix64::new(0x0BA1_7002);
    let key: [u8; PAIR_KEY_LEN] = bytes(&mut rng);
    let body: [u8; 2100] = bytes(&mut rng);
    for hash in [PairHash::new(&key), PairHash::portable(&key)] {
        for len in [1, 15, 16, 17, 31, 33, 1000, 2047, 2049, 2090] {
            let mut padded = body[..len].to_vec();
            padded.resize(len.next_multiple_of(32), 0);
            assert_eq!(
                hash.digest([&body[..len], &[]]),
                hash.digest([&padded, &[]]),
                "length {len}"
            );
            // One more pair of zeros is another stream: its masks' product joins the span's value.
            padded.resize(padded.len() + 32, 0);
            assert_ne!(
                hash.digest([&body[..len], &[]]),
                hash.digest([&padded, &[]])
            );
        }
    }
}

/// On aarch64 hosts with `neon`, `aes` and `sha3`, `PairHash::new` selects the `pmull` engine.
#[test]
fn the_pmull_engine_runs_and_matches_the_definition() {
    use crate::isa_witness::{Kernel, detected, runs, witness};
    witness(
        "pair-pmull",
        detected!(aarch64: "neon", "aes", "sha3"),
        || runs(Kernel::PairPmull),
        both_engines_match_the_definition_at_every_length_and_split,
    );
}
