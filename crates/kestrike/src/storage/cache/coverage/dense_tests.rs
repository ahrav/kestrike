//! A dense page decodes to the entries it was encoded from and to nothing else, and blocks what the page of whole
//! keys under the same writes blocks.

use std::collections::BTreeMap;

use super::super::super::seeded::SplitMix64;
use super::dense::{Dense, blocks, blocks_all, decode, encode, fingerprint, merged};
use super::tests::interval;
use super::{Interval, Limits, decode_entries, page_len};
use crate::failover::records::CoveragePage;
use crate::index::{KeyHasher, KeyPair};
use crate::storage::CacheVersion;

fn hasher() -> KeyHasher {
    KeyHasher::keyed(KeyPair::new(0x0706_0504_0302_0100, 0x0F0E_0D0C_0B0A_0908))
}

fn key(rng: &mut SplitMix64) -> [u8; 32] {
    let mut key = [0; 32];
    for word in key.chunks_mut(8) {
        word.copy_from_slice(&rng.next_u64().to_le_bytes());
    }
    key
}

/// Entries in the canonical order, built without the module's merge: each fingerprint's versions as a set of
/// points, cut into runs of consecutive versions.
fn canonical(rng: &mut SplitMix64, prints: usize, points: u64) -> Vec<Dense> {
    let mut versions: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for _ in 0..prints {
        let print = match rng.below(8) {
            0 => rng.below(4),
            1 => u64::MAX - rng.below(4),
            _ => rng.next_u64(),
        };
        let base =
            [0, 1, 250, u64::MAX - 40, rng.next_u64() >> rng.below(64)][rng.below(5) as usize];
        let held = versions.entry(print).or_default();
        held.extend((0..=rng.below(points)).map(|_| base.saturating_add(rng.below(40))));
    }
    let mut entries = Vec::new();
    for (print, mut held) in versions {
        held.sort_unstable();
        held.dedup();
        for run in held.chunk_by(|a, b| a + 1 == *b) {
            entries.push((print, interval(run[0], run[run.len() - 1])));
        }
    }
    entries
}

/// Three fingerprints take two bucket bits and 62 lower bits each. Their buckets 0, 1 and 3 set the upper bits
/// 0, 2 and 5, and their lower values 5, 1 and 2 start at bits 0, 62 and 124. One fingerprint takes no bucket
/// bit, so its 64 bits are its lower bits.
#[test]
fn a_page_encodes_to_the_bytes_its_layout_states() {
    let three = [
        (0x0000_0000_0000_0005, interval(1, 7)),
        (0x4000_0000_0000_0001, interval(0, u64::MAX)),
        (0xC000_0000_0000_0002, interval(300, 300)),
    ];
    let mut bytes = vec![3, 0, 0, 0, 0b0010_0101];
    let mut lower = [0; 24];
    (lower[0], lower[7], lower[15]) = (0x05, 0x40, 0x20);
    bytes.extend(lower);
    bytes.extend([0x01, 0x07, 0x00, 0x00, 0xAC, 0x02, 0x01]);
    assert_eq!(encode(&three), Some(bytes.clone()));
    assert_eq!(decode(&bytes), Some(three.to_vec()));

    let one = [(0x0123_4567_89AB_CDEF, interval(5, u64::MAX - 1))];
    let mut bytes = vec![1, 0, 0, 0, 0b01];
    bytes.extend(0x0123_4567_89AB_CDEFu64.to_le_bytes());
    bytes.extend([
        0x05, 0xFA, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x01,
    ]);
    assert_eq!(encode(&one), Some(bytes.clone()));
    assert_eq!(decode(&bytes), Some(one.to_vec()));

    assert_eq!(encode(&[]), Some(Vec::new()));
    assert_eq!(decode(&[]), Some(Vec::new()));
}

/// 42,655 entries, five times the 8,531 that a page of 409,554 bytes holds as whole keys, take 16 bucket bits and
/// 48 lower bits each: 13,524 bytes of upper bits, 255,930 of lower bits and two bytes an interval.
#[test]
fn five_times_a_full_key_page_s_entries_fit_the_same_page() {
    let entries: Vec<Dense> = (0..42_655u64)
        .map(|at| (at * 0x0000_6257_1D2B_3C4F, interval(1, 1 + at % 100)))
        .collect();
    let bytes = encode(&entries).unwrap();
    assert_eq!(bytes.len(), 4 + 13_524 + 255_930 + 2 * 42_655);
    assert!(page_len(0) + bytes.len() <= 409_554);
    assert_eq!(page_len(8_531), 409_507);
    assert!(page_len(8_532) > 409_554);
    assert_eq!(decode(&bytes), Some(entries));
}

#[test]
fn decode_returns_the_entries_a_page_was_encoded_from() {
    let mut rng = SplitMix64::new(0x5EED_0001);
    for round in 0..300 {
        let points = 1 + rng.below(6);
        let entries = canonical(&mut rng, 1 + round % 97, points);
        let bytes = encode(&entries).unwrap();
        assert_eq!(decode(&bytes), Some(entries));
    }
}

/// CANONICAL: a byte string that differs from an encoded page in one bit, in its length or in one appended byte
/// either is refused or is itself the encoding of the entries it decodes to. A decoder that passed a set padding
/// bit, a longer integer or bytes behind the last entry would decode two byte strings to one page.
#[test]
fn bytes_that_no_page_encodes_to_are_refused() {
    let mut rng = SplitMix64::new(0x5EED_0002);
    let own = |bytes: &[u8]| {
        decode(bytes).is_none_or(|entries| encode(&entries).as_deref() == Some(bytes))
    };
    let mut refused = 0;
    for round in 0..60 {
        let bytes = encode(&canonical(&mut rng, 1 + round % 23, 3)).unwrap();
        for bit in 0..bytes.len() * 8 {
            let mut changed = bytes.clone();
            changed[bit / 8] ^= 1 << (bit % 8);
            assert!(own(&changed), "bit {bit} of {bytes:02x?}");
            refused += usize::from(decode(&changed).is_none());
        }
        for len in 1..bytes.len() {
            assert_eq!(
                decode(&bytes[..len]),
                None,
                "the first {len} bytes of {bytes:02x?}"
            );
        }
        for byte in [0x00, 0x01, 0x80, 0xFF] {
            let mut longer = bytes.clone();
            longer.push(byte);
            assert_eq!(decode(&longer), None, "{byte:#04x} behind {bytes:02x?}");
        }
        // A set upper bit at another place leaves the count of set bits as stated, which no single changed bit
        // does: the page names another fingerprint, or a bucket past the last.
        let count = u32::from_le_bytes(*bytes.first_chunk().unwrap()) as usize;
        let upper = 32..32 + (count + count.next_power_of_two()).div_ceil(8) * 8;
        let (set, clear): (Vec<usize>, Vec<usize>) =
            upper.partition(|bit| bytes[bit / 8] >> (bit % 8) & 1 == 1);
        for (&from, &to) in set
            .iter()
            .flat_map(|from| clear.iter().map(move |to| (from, to)))
        {
            let mut moved = bytes.clone();
            moved[from / 8] ^= 1 << (from % 8);
            moved[to / 8] ^= 1 << (to % 8);
            assert!(own(&moved), "bit {from} at {to} of {bytes:02x?}");
        }
        for _ in 0..200 {
            let mut changed = bytes.clone();
            for _ in 0..2 + rng.below(5) {
                let bit = rng.below(8 * bytes.len() as u64) as usize;
                changed[bit / 8] ^= 1 << (bit % 8);
            }
            assert!(own(&changed), "{changed:02x?} from {bytes:02x?}");
        }
    }
    assert!(refused > 10_000, "{refused} changed pages were refused");
    // One entry of fingerprint 0 with the bytes `integers` behind it. An integer in two bytes that one byte states,
    // an integer past `u64`, a count of versions that passes the last version and one that ends at it, which 0
    // states, are each refused.
    let head = [1, 0, 0, 0, 0b01, 0, 0, 0, 0, 0, 0, 0, 0];
    let one = |integers: &[u8]| decode(&[&head[..], integers].concat());
    let most = [0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF];
    assert_eq!(one(&[0x05, 0x03]), Some(vec![(0, interval(5, 7))]));
    assert_eq!(one(&[0x85, 0x00, 0x03]), None);
    assert_eq!(one(&[0x05, 0x83, 0x00]), None);
    assert_eq!(one(&[&[0x05][..], &most, &[0x02]].concat()), None);
    assert_eq!(one(&[&[0x05][..], &most, &[0x01]].concat()), None);
    assert_eq!(one(&[&[0x01][..], &most, &[0x01]].concat()), None);
    let below = Some(vec![(0, interval(1, u64::MAX - 1))]);
    assert_eq!(
        one(&[&[0x01, 0xFE][..], &most[1..], &[0x01]].concat()),
        below
    );
    assert_eq!(one(&[0x01, 0x00]), Some(vec![(0, interval(1, u64::MAX))]));
    // One entry numbers one bucket, so its upper bits are bit 0 set and bit 1 clear. A set bit past bit 0 names
    // a bucket past the last, in the bit that ends the bucket or in the padding, and two set bits or none are
    // another count than the stated one. A decoder that took the bucket's low bits alone would read each moved
    // bit as the entry of bit 0.
    let upper = |bits: u8| decode(&[1, 0, 0, 0, bits, 0, 0, 0, 0, 0, 0, 0, 0, 0x05, 0x03]);
    assert_eq!(upper(0b01), Some(vec![(0, interval(5, 7))]));
    for bits in [0b10, 0b100, 0b1000_0000, 0b11, 0b00] {
        assert_eq!(upper(bits), None, "upper bits {bits:#010b}");
    }
    // Two entries number two buckets in four upper bits. The fingerprints 0 and 2^63 + 5 set bits 0 and 2. The
    // second bit at the fourth place names bucket 2: a decoder that shifted that number without a check would
    // read the second entry as the fingerprint 5.
    let two = |bits: u8| {
        let mut bytes = vec![2, 0, 0, 0, bits];
        let mut lower = [0; 16];
        (lower[7], lower[8]) = (0x80, 0x02);
        bytes.extend(lower);
        bytes.extend([0x01, 0x01, 0x01, 0x01]);
        decode(&bytes)
    };
    let held = vec![(0, interval(1, 1)), ((1 << 63) | 5, interval(1, 1))];
    assert_eq!(two(0b0101), Some(held));
    assert_eq!(two(0b1001), None);
    // A count of zero, an entry out of order and two touching intervals of one fingerprint state no page.
    assert_eq!(decode(&[0, 0, 0, 0]), None);
    assert_eq!(encode(&[(2, interval(1, 1)), (1, interval(1, 1))]), None);
    assert_eq!(encode(&[(1, interval(1, 4)), (1, interval(5, 9))]), None);
    assert_eq!(
        encode(&[(1, interval(1, u64::MAX)), (1, interval(0, 0))]),
        None
    );
    assert!(encode(&[(1, interval(1, 4)), (1, interval(6, 9))]).is_some());
}

/// NEVER-NARROWER, against the page of whole keys: under the same writes and the same limits, the dense page blocks
/// a version of a key exactly when the key page holds it in an interval of that key. The keys' fingerprints differ,
/// so the dense page blocks nothing more.
#[test]
fn a_dense_page_blocks_what_the_key_page_of_the_same_writes_blocks() {
    let hasher = hasher();
    for (seed, intervals, top) in [(1, 1, 0), (2, 2, 0), (3, 4, 0), (4, 4, u64::MAX - 80)] {
        let mut rng = SplitMix64::new(seed);
        let limits = Limits {
            intervals,
            page_bytes: 1 << 20,
        };
        let keys: Vec<[u8; 32]> = (0..24).map(|_| key(&mut rng)).collect();
        let prints: Vec<u64> = keys.iter().map(|key| fingerprint(&hasher, key)).collect();
        let (mut keyed, mut dense) = (CoveragePage::default(), CoveragePage::default());
        for _ in 0..300 {
            let at = rng.below(24) as usize;
            let low = top + rng.below(60);
            let entry = interval(low, low + rng.below(6));
            keyed = super::merged(&keyed, (keys[at], entry), limits).unwrap();
            let next = merged(&dense, (prints[at], entry), limits).unwrap();
            let (held, prior) = (
                decode(&next.entries).unwrap(),
                decode(&dense.entries).unwrap(),
            );
            assert!(blocks_all(&held, &prior));
            dense = next;
            let by_key = decode_entries(&keyed.entries).unwrap();
            for (key, &print) in keys.iter().zip(&prints) {
                for version in (top..top + 70).map(CacheVersion) {
                    let named =
                        (by_key.iter()).any(|(of, held)| of == key && held.contains(version));
                    assert_eq!(
                        blocks(&held, print, version),
                        named,
                        "{version:?} of {key:02x?}"
                    );
                }
            }
        }
        assert!(!keyed.saturated && !dense.saturated);
    }
}

#[test]
fn keys_of_one_fingerprint_share_their_intervals_and_touching_intervals_join() {
    let limits = Limits {
        intervals: 4,
        page_bytes: 1 << 20,
    };
    let first = merged(&CoveragePage::default(), (7, interval(1, 3)), limits).unwrap();
    let both = merged(&first, (7, interval(10, u64::MAX)), limits).unwrap();
    let held = decode(&both.entries).unwrap();
    assert_eq!(held, [(7, interval(1, 3)), (7, interval(10, u64::MAX))]);
    let versions = [0, 1, 3, 4, 9, 10, u64::MAX].map(CacheVersion);
    let blocked = versions.map(|version| blocks(&held, 7, version));
    assert_eq!(blocked, [false, true, true, false, false, true, true]);
    assert!(!blocks(&held, 6, CacheVersion(1)) && !blocks(&held, 8, CacheVersion(1)));
    assert_eq!(
        merged(&both, (7, interval(11, 12)), limits),
        Some(both.clone())
    );
    let joined = merged(&both, (7, interval(4, 9)), limits).unwrap();
    assert_eq!(
        decode(&joined.entries).unwrap(),
        [(7, interval(1, u64::MAX))]
    );
    // Past one interval a fingerprint keeps the hull, which also blocks the versions between its intervals.
    let hull = Limits {
        intervals: 1,
        ..limits
    };
    let hulled = merged(&first, (7, interval(10, 12)), hull).unwrap();
    assert_eq!(decode(&hulled.entries).unwrap(), [(7, interval(1, 12))]);
}

/// A fingerprint follows every byte of its key and the pair: one that read a part of the key would hold every key
/// that shares that part by one fingerprint, and one pair's page would block another pair's keys.
#[test]
fn a_fingerprint_changes_with_each_bit_of_its_key_and_with_the_pair() {
    let (hasher, other) = (hasher(), KeyHasher::keyed(KeyPair::new(1, 2)));
    let mut rng = SplitMix64::new(0x5EED_0004);
    let mut prints = Vec::new();
    for _ in 0..64 {
        let key = key(&mut rng);
        let print = fingerprint(&hasher, &key);
        assert_eq!(fingerprint(&hasher, &key), print);
        assert_ne!(fingerprint(&other, &key), print);
        for bit in 0..256 {
            let mut changed = key;
            changed[bit / 8] ^= 1 << (bit % 8);
            prints.push(fingerprint(&hasher, &changed));
        }
        prints.push(print);
    }
    let count = prints.len();
    prints.sort_unstable();
    prints.dedup();
    assert_eq!(prints.len(), count);
}

/// A successor that drops an entry or narrows an interval at either end blocks less than its prior page.
#[test]
fn a_page_that_blocks_less_than_its_prior_is_no_successor() {
    let mut rng = SplitMix64::new(0x5EED_0003);
    let bounded =
        |low: u64, high: u64| Interval::new(CacheVersion(low), CacheVersion(high)).unwrap();
    for round in 0..40 {
        let prior = canonical(&mut rng, 2 + round % 30, 4);
        assert!(blocks_all(&prior, &prior));
        for (at, &(print, held)) in prior.iter().enumerate() {
            let mut dropped = prior.clone();
            dropped.remove(at);
            assert!(!blocks_all(&dropped, &prior) && blocks_all(&prior, &dropped));
            if held.low() < held.high() {
                let (low, high) = (held.low().0, held.high().0);
                let mut narrowed = prior.clone();
                narrowed[at] = (print, bounded(low + 1, high));
                assert!(!blocks_all(&narrowed, &prior) && blocks_all(&prior, &narrowed));
                narrowed[at] = (print, bounded(low, high - 1));
                assert!(!blocks_all(&narrowed, &prior) && blocks_all(&prior, &narrowed));
            }
        }
    }
}

/// One entry of versions 1 to 1 takes 15 bytes behind the page's 19: its count, one byte of upper bits, its
/// fingerprint and two integers. Two take 25: one byte of upper bits, 126 lower bits and four integers.
#[test]
fn a_write_past_page_bytes_saturates_the_page_and_keeps_its_fence() {
    let bytes = |page_bytes| Limits {
        intervals: 4,
        page_bytes,
    };
    let page = CoveragePage {
        fence: 9,
        ..CoveragePage::default()
    };
    let one = merged(&page, (5, interval(1, 1)), bytes(34)).unwrap();
    assert_eq!(
        (one.fence, one.saturated, one.entries.len()),
        (9, false, 15)
    );
    let saturated = CoveragePage {
        fence: 9,
        saturated: true,
        entries: Vec::new(),
    };
    assert_eq!(
        merged(&page, (5, interval(1, 1)), bytes(33)),
        Some(saturated.clone())
    );
    let two = merged(&one, (6, interval(1, 1)), bytes(44)).unwrap();
    assert_eq!(
        (two.fence, two.saturated, two.entries.len()),
        (9, false, 25)
    );
    assert_eq!(
        merged(&one, (6, interval(1, 1)), bytes(43)),
        Some(saturated.clone())
    );
    assert_eq!(
        merged(&saturated, (6, interval(1, 1)), bytes(1 << 20)),
        Some(saturated)
    );
    let damaged = CoveragePage {
        entries: vec![1],
        ..page
    };
    assert_eq!(merged(&damaged, (6, interval(1, 1)), bytes(1 << 20)), None);
}
