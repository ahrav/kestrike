//! The page function is SipHash-1-3 of the whole key under a pair of its own: it gives the stored vectors, and it
//! spreads the keys of one prefix, and the keys of one slot, over the pages.

use std::num::NonZeroU16;

use super::{PAGE_PASS, page_of};
use crate::net::driver::key_number;

fn pages(count: u16) -> NonZeroU16 {
    NonZeroU16::new(count).unwrap()
}

/// The stored vectors' page counts: `VECTORS` gives a key's page under each, in this order.
pub(super) const COUNTS: [u16; 7] = [2, 3, 4, 5, 64, 1024, 65535];

/// Keys with their 64-bit words and their pages under [`COUNTS`]. The words and the pages were computed once,
/// outside this tree, with the reference implementation of SipHash by its authors, built for one compression round
/// and three finalization rounds and a 64-bit output, under the 16-byte key `kestrikecoverage`. The same build
/// gives the word `0x4d54b9e57a8ff9bf` for the message `0, 1, ..., 32` under the key `0, 1, ..., 15`, the vector
/// `index::hash::tests::a_pass_is_siphash13_over_exactly_the_key` holds the index's pass to.
///
/// The rows: the all-zero key, the key `0, 1, ..., 31`, the all-ones key, four keys that share their first 31
/// bytes, and four that share their first 8 bytes, the bytes the placement of format 1 read.
pub(super) const VECTORS: [(&[u8; 32], u64, [u16; 7]); 11] = [
    (&[0; 32], 0xea95_d2a2_102f_e582, [0, 1, 2, 2, 2, 386, 45802]),
    (
        b"\x00\x01\x02\x03\x04\x05\x06\x07\x08\x09\x0a\x0b\x0c\x0d\x0e\x0f\
          \x10\x11\x12\x13\x14\x15\x16\x17\x18\x19\x1a\x1b\x1c\x1d\x1e\x1f",
        0x64f7_b81a_c0c0_29d7,
        [1, 0, 3, 2, 23, 471, 1962],
    ),
    (&[0xff; 32], 0xf34a_022d_06f9_56f5, [1, 2, 1, 0, 53, 757, 21350]),
    (
        b"common-prefix-of-31-bytes-long!\x00",
        0x37ae_f5a4_714b_33c1,
        [1, 2, 1, 0, 1, 961, 53855],
    ),
    (
        b"common-prefix-of-31-bytes-long!\x01",
        0xfe34_430c_cfef_0223,
        [1, 1, 3, 3, 35, 547, 4948],
    ),
    (
        b"common-prefix-of-31-bytes-long!\x02",
        0x0d57_1c38_eec4_10e4,
        [0, 1, 0, 2, 36, 228, 10552],
    ),
    (
        b"common-prefix-of-31-bytes-long!\x03",
        0x4d4a_1a26_b35e_0fe0,
        [0, 1, 0, 2, 32, 992, 10927],
    ),
    (
        b"sameHEAD\x11\x11\x11\x11\x11\x11\x11\x11\x11\x11\x11\x11\x11\x11\x11\x11\x11\x11\x11\x11\x11\x11\x11\x11",
        0xde09_2060_3b41_b102,
        [0, 2, 2, 2, 2, 258, 60077],
    ),
    (
        b"sameHEAD\x22\x22\x22\x22\x22\x22\x22\x22\x22\x22\x22\x22\x22\x22\x22\x22\x22\x22\x22\x22\x22\x22\x22\x22",
        0xe84b_c92d_7ef4_b25d,
        [1, 0, 1, 4, 29, 605, 58059],
    ),
    (
        b"sameHEAD\x33\x33\x33\x33\x33\x33\x33\x33\x33\x33\x33\x33\x33\x33\x33\x33\x33\x33\x33\x33\x33\x33\x33\x33",
        0x4e24_e982_5709_af06,
        [0, 1, 2, 4, 6, 774, 15799],
    ),
    (
        b"sameHEAD\x44\x44\x44\x44\x44\x44\x44\x44\x44\x44\x44\x44\x44\x44\x44\x44\x44\x44\x44\x44\x44\x44\x44\x44",
        0xfc5a_b5ee_721f_269c,
        [0, 2, 0, 0, 28, 668, 19205],
    ),
];

/// `page_of` gives each stored vector's page under each page count, and page 0 of one page, and its pass gives
/// each stored word whole. A function under another pair, with other rounds, over another part of the key or
/// reduced another way gives other pages: the keys of one prefix lie on pages 1, 1, 0 and 0 of 2, and those of one
/// head on pages 0, 1, 0 and 0. The stored pages fix a word modulo the least common multiple of the counts alone,
/// 67,107,840, so the word is compared as well: a pass that differed from the reference in its upper bits would
/// place keys elsewhere under a page count the vectors do not hold.
#[test]
fn page_of_gives_the_stored_vectors_of_its_own_pair() {
    for (key, word, on) in VECTORS {
        assert_eq!(PAGE_PASS.word(key), word, "{key:?}");
        for (count, page) in COUNTS.into_iter().zip(on) {
            assert_eq!(
                u64::from(page),
                word % u64::from(count),
                "{word:#x} mod {count}"
            );
            assert_eq!(page_of(key, pages(count)), page, "{key:?} of {count}");
        }
        assert_eq!(page_of(key, pages(1)), 0, "{key:?} of 1");
        // A count outside the stored ones, which divides no power of two and not 65,535.
        assert_eq!(u64::from(page_of(key, pages(7))), word % 7, "{key:?}");
    }
}

/// The pages `keys` lie on, as the count of the keys on each page of `count`.
fn loads(keys: impl Iterator<Item = [u8; 32]>, count: u16) -> Vec<usize> {
    let mut loads = vec![0; usize::from(count)];
    for key in keys {
        loads[usize::from(page_of(&key, pages(count)))] += 1;
    }
    loads
}

/// 4,096 keys share their first 8 bytes and differ in the 8 behind them. Under each page count they reach every
/// page, and no page holds more than twice its even share: at 64 pages the even share is 64 keys, and a count of
/// 128 lies eight standard deviations above it for a function that places keys evenly. The placement of format 1
/// read the shared bytes alone and put all 4,096 keys on one page.
#[test]
fn the_keys_of_one_eight_byte_prefix_spread_over_the_pages() {
    const KEYS: u64 = 4096;
    let keys = || {
        (0..KEYS).map(|n| {
            let mut key = [0x5a; 32];
            key[..8].copy_from_slice(b"tenant-A");
            key[8..16].copy_from_slice(&n.to_le_bytes());
            key
        })
    };
    for count in [2, 3, 4, 5, 64] {
        let loads = loads(keys(), count);
        let share = KEYS as usize / usize::from(count);
        assert!(loads.iter().all(|&load| load > 0), "{count}: {loads:?}");
        assert!(
            loads.iter().all(|&load| load <= 2 * share),
            "{count}: {loads:?}"
        );
    }
}

/// The cluster profiles build key number `k` as the key whose first byte reads `100 + k` and whose last byte reads
/// seven times that, the other bytes zero, and their key function sends it to slot `k mod slots`. Under 2 and under
/// 4 slots, the keys of each slot reach every page of 2, 3, 4 and 5. Format 1 placed such a key by its first 8
/// bytes, which read `100 + k`, so under 2 slots it put every key of a slot on one page of 2: a slot's keys spent
/// one page together.
#[test]
fn the_keys_of_one_slot_reach_every_page() {
    let keys = |slots: u32, slot: u32| {
        (u8::MIN..=u8::MAX)
            .map(|first| {
                let mut key = [0; 32];
                (key[0], key[31]) = (first, first.wrapping_mul(7));
                key
            })
            .filter(move |key| key_number(key, slots) == slot)
    };
    for slots in [2, 4] {
        for slot in 0..slots {
            assert_eq!(keys(slots, slot).count(), 256 / slots as usize);
            for count in [2, 3, 4, 5] {
                let loads = loads(keys(slots, slot), count);
                assert!(
                    loads.iter().all(|&load| load > 0),
                    "slot {slot} of {slots}, {count} pages: {loads:?}"
                );
            }
        }
    }
}
