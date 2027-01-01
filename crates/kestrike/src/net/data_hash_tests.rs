//! At each tested length and split, both data-key hash engines must match the `polyval` crate's POLYVAL of the joined, zero-padded body, whether the slices share a buffer or occupy separate buffers.
//! A stream absorbed in pieces must finish to the same POLYVAL, and its checksum to the bitwise crc32c of the body.

use std::ops::Range;

use polyval::universal_hash::UniversalHash;

use crate::storage::record::mechanisms;
use crate::storage::seeded::SplitMix64;
use crate::storage::{Crc32c, LinuxPlatform, Platform};

use super::data_hash::{Absorbed, DataHash};
use super::frame_reference::bitwise_crc32c;
use super::geometry::FRAGMENT_LEN;

/// The `polyval` crate's POLYVAL of `body`, zero-padded to whole blocks, under `key`.
fn reference(key: [u8; 16], body: &[u8]) -> [u8; 16] {
    let mut hash = polyval::Polyval::new(&key.into());
    hash.update_padded(body);
    hash.finalize().into()
}

fn bytes<const N: usize>(rng: &mut SplitMix64) -> [u8; N] {
    std::array::from_fn(|_| rng.next_u64() as u8)
}

/// Guard bytes on each side of a slice in [`apart`]: one 64-byte AVX-512 register.
const GUARD: usize = 64;

/// A copy of `body[range]` in its own buffer with [`GUARD`] bytes on each side. Each guard byte differs from the corresponding `body` byte or, beyond `body`, from zero padding. Hashing a guard byte in place of either changes the digest input.
fn apart(body: &[u8], range: Range<usize>) -> Vec<u8> {
    let guard = |at: Option<usize>| at.and_then(|at| body.get(at)).map_or(0xA5, |byte| !byte);
    let before = (0..GUARD).map(|ahead| guard((range.start + ahead).checked_sub(GUARD)));
    let after = (0..GUARD).map(|past| guard(Some(range.end + past)));
    before
        .chain(body[range.clone()].iter().copied())
        .chain(after)
        .collect()
}

/// The x86_64 vector engine absorbs 512-byte steps and the aarch64 one 1024-byte steps, so lengths 0 to 1600 give empty bodies, a partial last block, every block count of a step shorter than a whole one, and whole steps; 2047 to 2049, 3071 to 3073, 4095 to 4097 and 8191 to 8193 give bodies a byte short of, at, and a byte past 2, 3, 4 and 8 aarch64 steps and twice as many x86_64 steps, and 3056 gives a 63-block step ahead of two whole aarch64 steps. Splits land on and off block boundaries, at both ends and at random, so a straddling block and an empty first or second slice each occur, and the middle splits of bodies of 2048 bytes or more leave whole steps in both slices. Each split is digested as the two halves of one buffer and again with each slice [`apart`] in a buffer of its own. In one buffer the bytes after the first slice are the second slice's, so only the separate buffers detect an engine that completes a straddling block from memory past the first slice.
#[test]
fn both_engines_match_the_reference_polyval_at_every_length_and_split() {
    let mut rng = SplitMix64::new(0x00DA_7A00);
    #[cfg(target_arch = "x86_64")]
    let wide = std::arch::is_x86_feature_detected!("avx512f")
        && std::arch::is_x86_feature_detected!("avx512bw")
        && std::arch::is_x86_feature_detected!("avx512vbmi2")
        && std::arch::is_x86_feature_detected!("vpclmulqdq");
    #[cfg(all(target_arch = "aarch64", target_endian = "little"))]
    let wide = std::arch::is_aarch64_feature_detected!("neon")
        && std::arch::is_aarch64_feature_detected!("aes")
        && std::arch::is_aarch64_feature_detected!("sha3");
    #[cfg(not(any(
        target_arch = "x86_64",
        all(target_arch = "aarch64", target_endian = "little")
    )))]
    let wide = false;
    let lengths = (0..=1600usize).chain([
        2047, 2048, 2049, 3056, 3071, 3072, 3073, 4095, 4096, 4097, 8191, 8192, 8193,
    ]);
    for len in lengths {
        let key: [u8; 16] = if len == 3056 {
            // The identity of POLYVAL's product, x^128 modulo the field polynomial: 1 in the low byte and 0xC2 in the high byte.
            let mut one = [0; 16];
            one[0] = 1;
            one[15] = 0xC2;
            one
        } else {
            bytes(&mut rng)
        };
        let body: Vec<u8> = (0..len).map(|_| rng.next_u64() as u8).collect();
        let expected = reference(key, &body);
        let hashes = [DataHash::new(key), DataHash::portable(key)];
        assert_eq!(
            hashes[0].is_wide(),
            wide,
            "the vector engine runs where the CPU has it"
        );
        assert!(!hashes[1].is_wide());
        let splits = [0, 1, 15, 16, 17, len / 2, len.saturating_sub(1), len]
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
                assert_eq!(
                    hash.digest([first, second]),
                    expected,
                    "length {len} split {split} wide {}",
                    hash.is_wide()
                );
                assert_eq!(
                    hash.digest(separate),
                    expected,
                    "length {len} split {split} in separate buffers wide {}",
                    hash.is_wide()
                );
            }
        }
    }
}

/// A digest depends on the key and on every body byte: changing one key bit or one body bit changes the digest on both engines.
#[test]
fn a_changed_key_or_body_bit_changes_the_digest() {
    let mut rng = SplitMix64::new(0x00DA_7A01);
    let key: [u8; 16] = bytes(&mut rng);
    let body: [u8; 1025] = bytes(&mut rng);
    for hash in [DataHash::new(key), DataHash::portable(key)] {
        let digest = hash.digest([&body[..300], &body[300..]]);
        for at in [0, 15, 16, 511, 512, 1024] {
            let mut changed = body;
            changed[at] ^= 1 << (at % 8);
            assert_ne!(
                hash.digest([&changed[..300], &changed[300..]]),
                digest,
                "byte {at}"
            );
        }
        let mut other = key;
        other[7] ^= 0x10;
        let rekeyed = if hash.is_wide() {
            DataHash::new(other)
        } else {
            DataHash::portable(other)
        };
        assert_ne!(rekeyed.digest([&body[..300], &body[300..]]), digest);
    }
}

/// On aarch64 hosts with `neon`, `aes` and `sha3`, `DataHash::new` selects the `pmull` engine.
#[test]
fn the_pmull_engine_runs_and_matches_the_reference() {
    use crate::isa_witness::{Kernel, detected, runs, witness};
    let mut engine = detected!(aarch64: "neon", "aes", "sha3");
    engine.present &= cfg!(target_endian = "little");
    witness(
        "polyval-pmull",
        engine,
        || runs(Kernel::PolyvalPmull),
        both_engines_match_the_reference_polyval_at_every_length_and_split,
    );
}

/// `DataHash::finish` resets `absorbed`, so a second call returns the empty stream's digest.
fn stream_matches(key: [u8; 16], body: &[u8], cuts: &[usize], expected: ([u8; 16], u32)) {
    for hash in [DataHash::new(key), DataHash::portable(key)] {
        for (name, mechanism) in mechanisms() {
            let mut absorbed = Absorbed::default();
            let mut crc = mechanism.start();
            let mut from = 0;
            for &cut in cuts.iter().chain([&body.len()]) {
                hash.absorb_and_fold(&mut absorbed, &mut crc, &body[from..cut]);
                from = cut;
            }
            let context = format!(
                "length {} cuts {cuts:?} wide {} crc {name}",
                body.len(),
                hash.is_wide()
            );
            assert_eq!(hash.finish(&mut absorbed), expected.0, "{context}");
            assert_eq!(crc.finish(), expected.1, "{context}");
            assert_eq!(hash.finish(&mut absorbed), [0; 16], "{context}");
        }
    }
}

/// Offsets 0 through 15 vary the body's starting position within the buffer. Short pieces exercise partial blocks across calls.
///
/// POLYVAL processes the pieces as one block sequence and pads only the final partial block. CRC32C covers every body byte.
#[test]
fn a_stream_in_pieces_finishes_to_the_digest_and_the_checksum_of_the_body() {
    let mut rng = SplitMix64::new(0x00DA_7A02);
    let lengths = (0..=2100usize).chain([
        3071, 3072, 3073, 4095, 4096, 4097, 8043, 8044, 8045, 8191, 8192, 8193, 16_389,
    ]);
    for len in lengths {
        let key: [u8; 16] = bytes(&mut rng);
        let shift = len % 16;
        let buffer: Vec<u8> = (0..shift + len).map(|_| rng.next_u64() as u8).collect();
        let body = &buffer[shift..];
        let expected = (reference(key, body), bitwise_crc32c(body));
        stream_matches(key, body, &[], expected);
        let splits = [0, 1, 15, 16, 17, len / 2, len.saturating_sub(1), len]
            .into_iter()
            .chain((0..len).step_by(97))
            .chain([(rng.next_u64() as usize) % (len + 1)])
            .filter(|&split| split <= len);
        for split in splits {
            stream_matches(key, body, &[split], expected);
            let second = split + (rng.next_u64() as usize) % (len - split + 1);
            stream_matches(key, body, &[split, second], expected);
        }
        let mut small = Vec::new();
        let mut at = 0;
        while at < len {
            at = (at + (rng.next_u64() as usize) % 41).min(len);
            small.push(at);
        }
        stream_matches(key, body, &small, expected);
    }
}

#[test]
fn a_fragment_cut_116_to_368_bytes_before_its_end_finishes_to_its_digest_and_checksum() {
    let mut rng = SplitMix64::new(0x00DA_7A03);
    let key: [u8; 16] = bytes(&mut rng);
    let body: Vec<u8> = (0..8192).map(|_| rng.next_u64() as u8).collect();
    let expected = (reference(key, &body), bitwise_crc32c(&body));
    for second in (116..=368).step_by(4) {
        stream_matches(key, &body, &[8192 - second], expected);
    }
}

/// On aarch64 hosts with `neon`, `aes`, `sha3` and `crc`, the stream test exercises `Kernel::PolyvalCrc` at least once.
#[test]
fn the_joined_kernel_runs_and_matches_the_references() {
    use crate::isa_witness::{Kernel, detected, runs, witness};
    let mut joined = detected!(aarch64: "neon", "aes", "sha3", "crc");
    joined.present &= cfg!(target_endian = "little");
    witness(
        "polyval-crc",
        joined,
        || runs(Kernel::PolyvalCrc),
        || {
            a_stream_in_pieces_finishes_to_the_digest_and_the_checksum_of_the_body();
            digest_with_crc_matches_the_references_at_every_length_and_alignment();
        },
    );
}

/// A fragment's longest body, in bytes.
const FRAGMENT: usize = FRAGMENT_LEN as usize;

/// Entry `len` holds the `polyval` crate's digest and the bitwise crc32c of `source[..len]`.
fn references(key: [u8; 16], source: &[u8]) -> Vec<([u8; 16], u32)> {
    (0..=source.len())
        .map(|len| {
            let body = &source[..len];
            (reference(key, body), bitwise_crc32c(body))
        })
        .collect()
}

fn folds_crc() -> bool {
    cfg!(target_endian = "little")
        && crate::isa_witness::detected!(aarch64: "neon", "aes", "sha3", "crc").present
}

/// `digest_with_crc` returns the reference digest for each body length from 1 to 8,192 bytes at each start address from 0 to 63 modulo 64. It returns the bitwise crc32c exactly where [`folds_crc`] holds. The `0xA5` prefix and source suffix help expose boundary errors: the references cover only `source[..len]`. At alignment 0 the separate digest and crc32c kernels return the same references.
#[test]
fn digest_with_crc_matches_the_references_at_every_length_and_alignment() {
    let mut rng = SplitMix64::new(0x00DA_7A02);
    let key: [u8; 16] = bytes(&mut rng);
    let source: Vec<u8> = (0..FRAGMENT).map(|_| rng.next_u64() as u8).collect();
    let expected = references(key, &source);
    let (hash, crc, folds) = (DataHash::new(key), Crc32c::detect(), folds_crc());
    let mut buffer = vec![0xA5u8; FRAGMENT + 4 * 64];
    let aligned = buffer.as_ptr().align_offset(64) + 64;
    for alignment in 0..64 {
        let start = aligned + alignment;
        buffer.fill(0xA5);
        buffer[start..start + FRAGMENT].copy_from_slice(&source);
        for len in 1..=FRAGMENT {
            let body = &buffer[start..start + len];
            let (digest, checksum) = expected[len];
            assert_eq!(
                hash.digest_with_crc(body),
                (digest, folds.then_some(checksum)),
                "length {len} alignment {alignment}"
            );
            if alignment == 0 {
                assert_eq!(hash.digest([body, &[]]), digest, "length {len}");
                assert_eq!(crc.checksum(body), checksum, "length {len}");
            }
        }
    }
}

#[test]
fn digest_with_crc_into_copies_the_body_and_returns_the_copy_s_digest_and_checksum() {
    let mut rng = SplitMix64::new(0x00DA_7A03);
    let key: [u8; 16] = bytes(&mut rng);
    let source: Vec<u8> = (0..FRAGMENT).map(|_| rng.next_u64() as u8).collect();
    let expected = references(key, &source);
    let hashes = [DataHash::new(key), DataHash::portable(key)];
    let mut buffer = vec![0xA5u8; FRAGMENT + 4 * 64];
    let aligned = buffer.as_ptr().align_offset(64) + 64;
    let mut target = vec![0x5Au8; FRAGMENT + 4 * 64];
    let target_aligned = target.as_ptr().align_offset(64) + 64;
    let vector = [0, 1, 7, 8, 15, 16, 31, 33, 63].map(|alignment| (&hashes[0], alignment));
    let portable = [0, 33].map(|alignment| (&hashes[1], alignment));
    for (hash, alignment) in vector.into_iter().chain(portable) {
        let start = aligned + alignment;
        buffer.fill(0xA5);
        buffer[start..start + FRAGMENT].copy_from_slice(&source);
        let to = target_aligned + (alignment * 5 + 3) % 64;
        for len in 1..=FRAGMENT {
            let body = &buffer[start..start + len];
            let (digest, checksum) = expected[len];
            assert_eq!(
                hash.digest_with_crc_into(body, &mut target[to..to + len]),
                (digest, checksum),
                "length {len} alignment {alignment}"
            );
            let (before, rest) = target.split_at(to);
            let (written, after) = rest.split_at(len);
            let kept = |bytes: &[u8]| bytes.iter().all(|&byte| byte == 0x5A);
            assert!(
                written == body,
                "length {len} alignment {alignment}: the target"
            );
            assert!(
                kept(before) && kept(after),
                "length {len} alignment {alignment}: the bytes beside the target"
            );
            target[to..to + len].fill(0x5A);
        }
    }
}

#[test]
fn the_copying_loop_runs_and_matches_the_references() {
    use crate::isa_witness::{Kernel, detected, runs, witness};
    let mut copy = detected!(aarch64: "neon", "aes", "sha3", "crc");
    copy.present &= cfg!(target_endian = "little");
    witness(
        "polyval-copy",
        copy,
        || runs(Kernel::PolyvalCopy),
        digest_with_crc_into_copies_the_body_and_returns_the_copy_s_digest_and_checksum,
    );
}

/// The mutation loop covers 30 leading blocks, three whole steps and a last step of 1,013 bytes. At byte `at` it flips bit `at % 8`, and the digest and, when present, the checksum must each differ from the original's.
#[test]
fn a_changed_body_bit_changes_the_digest_and_the_checksum_of_digest_with_crc() {
    const LEN: usize = 30 * 16 + 3 * 1024 + 1013;
    let mut rng = SplitMix64::new(0x00DA_7A03);
    let key: [u8; 16] = bytes(&mut rng);
    let body: [u8; LEN] = bytes(&mut rng);
    let hash = DataHash::new(key);
    let (digest, checksum) = hash.digest_with_crc(&body);
    assert_eq!(
        checksum.is_some(),
        folds_crc(),
        "premise: a CPU that folds the checksum returns one for this body"
    );
    for at in 0..LEN {
        let mut changed = body;
        changed[at] ^= 1 << (at % 8);
        let (moved, moved_checksum) = hash.digest_with_crc(&changed);
        assert_ne!(moved, digest, "byte {at}");
        assert_eq!(moved_checksum.is_some(), checksum.is_some(), "byte {at}");
        assert!(
            moved_checksum.is_none() || moved_checksum != checksum,
            "byte {at}"
        );
    }
}

/// An inaccessible page borders the body or copy target at the edge under test. A load or store across that edge faults and terminates the test process.
#[cfg(not(miri))]
#[test]
fn digest_with_crc_loads_no_byte_of_a_page_next_to_the_body() {
    let mut rng = SplitMix64::new(0x00DA_7A04);
    let key: [u8; 16] = bytes(&mut rng);
    let source: Vec<u8> = (0..FRAGMENT).map(|_| rng.next_u64() as u8).collect();
    let expected = references(key, &source);
    let (hash, folds) = (DataHash::new(key), folds_crc());
    let page = LinuxPlatform.page_size().expect("premise: the page size");
    let span = FRAGMENT.next_multiple_of(page);
    let total = span + 2 * page;
    let base = LinuxPlatform
        .map_inaccessible(total)
        .expect("premise: the mapping");
    // SAFETY: `base + page` is inside the mapping of `total` bytes at `base`.
    let middle = unsafe { base.add(page) };
    // SAFETY: `middle..middle + span` is a page-aligned range inside the live mapping at `base`, and no reference into the mapping exists.
    let enabled = unsafe {
        libc::mprotect(
            middle.as_ptr().cast(),
            span,
            libc::PROT_READ | libc::PROT_WRITE,
        )
    };
    assert_eq!(
        enabled,
        0,
        "premise: the readable pages: {}",
        std::io::Error::last_os_error()
    );
    {
        // SAFETY: the `span` bytes at `middle` are readable, writable and zero-filled, and `readable` is their only reference.
        let readable = unsafe { std::slice::from_raw_parts_mut(middle.as_ptr(), span) };
        let want = |len: usize| {
            let (digest, checksum) = expected[len];
            (digest, folds.then_some(checksum))
        };
        let mut copy = vec![0u8; FRAGMENT];
        for len in 1..=FRAGMENT {
            let body = &mut readable[span - len..];
            body.copy_from_slice(&source[..len]);
            assert_eq!(
                hash.digest_with_crc(body),
                want(len),
                "length {len} at the end"
            );
            assert_eq!(
                hash.digest_with_crc_into(body, &mut copy[..len]),
                expected[len],
                "length {len} copied from the end"
            );
            assert!(copy[..len] == source[..len], "length {len}");
        }
        readable[..FRAGMENT].copy_from_slice(&source);
        for len in 1..=FRAGMENT {
            let body = &readable[..len];
            assert_eq!(
                hash.digest_with_crc(body),
                want(len),
                "length {len} at the start"
            );
            assert_eq!(
                hash.digest_with_crc_into(body, &mut copy[..len]),
                expected[len],
                "length {len} copied from the start"
            );
        }
        for len in 1..=FRAGMENT {
            for at in [span - len, 0] {
                let to = &mut readable[at..at + len];
                to.fill(0);
                assert_eq!(
                    hash.digest_with_crc_into(&source[..len], to),
                    expected[len],
                    "length {len} copied to {at}"
                );
                assert!(*to == source[..len], "length {len} at {at}");
            }
        }
    }
    // SAFETY: `base..base + total` is the whole mapping, and no reference into it is live.
    unsafe { LinuxPlatform.unmap(base, total) }.expect("premise: the unmapping");
}
