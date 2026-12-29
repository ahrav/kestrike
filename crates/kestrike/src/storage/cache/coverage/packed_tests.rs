//! The packed form holds its layout, its one form and its names: a word is the base-128 form of its value, `pack`
//! and `unpack` are inverse and refuse every other string, and a coverage of names blocks what the coverage of the
//! whole keys blocks.

use std::num::NonZeroU16;

use super::super::super::seeded::SplitMix64;
use super::packed::{KeyLen, named, pack, packed_len, unpack};
use super::tests::{interval, key_among};
use super::{Coverage, ENTRY_LEN, Entry, Limits, encode_entries, merged, page_of};
use crate::failover::records::CoveragePage;
use crate::storage::CacheVersion;

const PAGES: NonZeroU16 = NonZeroU16::new(4).unwrap();

/// The entry bytes of `key` and `low..=high`, in the whole layout.
fn whole(key: [u8; 32], low: u64, high: u64) -> Vec<u8> {
    encode_entries(&[(key, interval(low, high))])
}

/// A key of bytes 1 to 8, then zeros: its own name under every key length.
fn short_key() -> [u8; 32] {
    let mut key = [0; 32];
    key[..8].copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
    key
}

/// A word is its value in groups of seven bits, the lowest first, each byte but the last with its top bit set:
/// 624,485 is `E5 8E 26`, the worked example of the DWARF format's unsigned LEB128.
#[test]
fn a_word_is_the_base_128_form_of_its_value() {
    let words: [(u64, &[u8]); 7] = [
        (0, &[0x00]),
        (127, &[0x7F]),
        (128, &[0x80, 0x01]),
        (300, &[0xAC, 0x02]),
        (624_485, &[0xE5, 0x8E, 0x26]),
        (
            1 << 63,
            &[0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x01],
        ),
        (
            u64::MAX,
            &[0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x01],
        ),
    ];
    for (value, word) in words {
        // The low bound is `value` and the span zero, so the packed entry is the key, the word and one zero byte.
        let entry = whole(short_key(), value, value);
        let mut packed = short_key()[..8].to_vec();
        packed.extend_from_slice(word);
        packed.push(0);
        assert_eq!(
            pack(&entry, KeyLen::HEAD).as_deref(),
            Some(&packed[..]),
            "{value}"
        );
        assert_eq!(
            unpack(&packed, KeyLen::HEAD).as_deref(),
            Some(&entry[..]),
            "{value}"
        );
    }
}

/// The purge `1..=5` of a key packs as the key's kept bytes, `01` for the low bound and `04` for the span, and a
/// page of `n` purges `1..=v` with `v` at most 128 takes `n` times the key's bytes and two.
#[test]
fn a_purge_from_the_lowest_version_takes_the_key_s_bytes_and_two() {
    let entry = whole(short_key(), 1, 5);
    assert_eq!(
        pack(&entry, KeyLen::HEAD).unwrap(),
        [1, 2, 3, 4, 5, 6, 7, 8, 0x01, 0x04]
    );
    let mut wide = short_key().to_vec();
    wide.extend_from_slice(&[0x01, 0x04]);
    assert_eq!(pack(&entry, KeyLen::WHOLE).unwrap(), wide);

    let mut rng = SplitMix64::new(0x9A61);
    for len in 8..=32 {
        let key_len = KeyLen::new(len).unwrap();
        let count = 1 + rng.below(200) as usize;
        let entries: Vec<Entry> = (0..count)
            .map(|_| {
                let key = named(&key_among(&mut rng, PAGES, 0), key_len);
                (key, interval(1, 1 + rng.below(128)))
            })
            .collect();
        let bytes = encode_entries(&entries);
        assert_eq!(bytes.len(), count * ENTRY_LEN);
        assert_eq!(
            packed_len(&bytes, key_len),
            Some(count * (len + 2)),
            "{len}"
        );
        assert_eq!(pack(&bytes, key_len).unwrap().len(), count * (len + 2));
    }
}

/// An interval over the whole range of versions, or one bound of the range's ends.
fn any_interval(rng: &mut SplitMix64) -> (u64, u64) {
    let bound = |rng: &mut SplitMix64| match rng.below(4) {
        0 => rng.below(200),
        1 => u64::MAX - rng.below(200),
        2 => rng.next_u64() >> rng.below(64),
        _ => rng.next_u64(),
    };
    let (a, b) = (bound(rng), bound(rng));
    (a.min(b), a.max(b))
}

/// ONE-FORM over generated pages: `unpack` returns the entries `pack` took, `packed_len` is the packed length, and
/// a packed page cut by one byte, which cuts its last entry, is refused.
#[test]
fn pack_and_unpack_are_inverse_over_named_entries() {
    let mut rng = SplitMix64::new(0x51DE);
    for case in 0..2_000 {
        let key_len = KeyLen::new(8 + rng.below(25) as usize).unwrap();
        let entries: Vec<Entry> = (0..rng.below(48))
            .map(|_| {
                let (low, high) = any_interval(&mut rng);
                let key = named(&key_among(&mut rng, PAGES, 1), key_len);
                (key, interval(low, high))
            })
            .collect();
        let bytes = encode_entries(&entries);
        let packed = pack(&bytes, key_len).unwrap();
        assert_eq!(packed_len(&bytes, key_len), Some(packed.len()), "{case}");
        assert_eq!(unpack(&packed, key_len), Some(bytes), "case {case}");
        if let Some((_, cut)) = packed.split_last() {
            assert_eq!(unpack(cut, key_len), None, "case {case}: cut");
        }
    }
}

/// `unpack` refuses each string that `pack` writes for no entries: an entry cut inside its key or a word, a word in
/// more bytes than its value needs, a word past ten bytes or above `u64::MAX`, and a span that passes `u64::MAX`.
/// The string beside each, which differs in the named byte alone, unpacks.
#[test]
fn unpack_refuses_each_string_that_no_pack_writes() {
    let key = [1, 2, 3, 4, 5, 6, 7, 8];
    let with = |words: &[u8]| [&key[..], words].concat();
    let max = [0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x01];
    let refused: [(&str, Vec<u8>); 8] = [
        ("a key cut short", key[..7].to_vec()),
        ("no low bound", with(&[])),
        ("no span", with(&[0x05])),
        ("a word that ends on a continued byte", with(&[0x05, 0x80])),
        ("128 as three bytes", with(&[0x80, 0x81, 0x00, 0x00])),
        ("zero as two bytes", with(&[0x80, 0x00, 0x00])),
        (
            "a tenth byte above bit 63",
            with(&[&max[..9], &[0x02, 0x00]].concat()),
        ),
        (
            "a span past the last version",
            with(&[&max[..], &[0x01]].concat()),
        ),
    ];
    for (name, packed) in refused {
        assert_eq!(unpack(&packed, KeyLen::HEAD), None, "{name}");
    }
    // The span from version 1 to the last version is `u64::MAX - 1`: `FE`, eight bytes `FF` and `01`.
    let to_last = [0xFE, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x01];
    let taken: [(&str, Vec<u8>, (u64, u64)); 4] = [
        ("a low bound and a span", with(&[0x05, 0x00]), (5, 5)),
        ("128 as two bytes", with(&[0x80, 0x01, 0x00]), (128, 128)),
        (
            "the last version",
            with(&[&max[..], &[0x00]].concat()),
            (u64::MAX, u64::MAX),
        ),
        (
            "a span to the last version",
            with(&[&[0x01], &to_last[..]].concat()),
            (1, u64::MAX),
        ),
    ];
    for (name, packed, (low, high)) in taken {
        assert_eq!(
            unpack(&packed, KeyLen::HEAD),
            Some(whole(short_key(), low, high)),
            "{name}"
        );
    }
    // Two entries in a row unpack in their order, and a byte behind them is an entry cut short.
    let pair = [with(&[0x01, 0x04]), with(&[0x07, 0x00])].concat();
    let both = [whole(short_key(), 1, 5), whole(short_key(), 7, 7)].concat();
    assert_eq!(unpack(&pair, KeyLen::HEAD), Some(both));
    assert_eq!(unpack(&[&pair[..], &[0x01]].concat(), KeyLen::HEAD), None);
}

/// `pack` refuses entry bytes that are no whole entries, a key with a byte past its name, and an inverted
/// interval; the same key packs under the whole key length.
#[test]
fn pack_refuses_a_key_that_is_not_its_name_and_an_inverted_interval() {
    let mut rng = SplitMix64::new(0x0FF5);
    let entry = whole(short_key(), 1, 5);
    assert_eq!(pack(&entry[..ENTRY_LEN - 1], KeyLen::HEAD), None);
    assert_eq!(packed_len(&entry[..ENTRY_LEN - 1], KeyLen::HEAD), None);
    for len in 8..32 {
        let key_len = KeyLen::new(len).unwrap();
        let mut key = named(&key_among(&mut rng, PAGES, 2), key_len);
        let past = len + rng.below((32 - len) as u64) as usize;
        key[past] = 1 + rng.below(255) as u8;
        let bytes = whole(key, 1, 5);
        assert_eq!(pack(&bytes, key_len), None, "{len}: byte {past}");
        assert_eq!(packed_len(&bytes, key_len), None, "{len}: byte {past}");
        assert_eq!(pack(&bytes, KeyLen::WHOLE).unwrap().len(), 34, "{len}");
    }
    // The whole layout holds the bounds as they are written, so a low bound above the high one reaches `pack`.
    let mut inverted = whole(short_key(), 5, 5);
    inverted[32] = 6;
    assert_eq!(pack(&inverted, KeyLen::HEAD), None);
    assert_eq!(packed_len(&inverted, KeyLen::HEAD), None);
}

/// A name is its key's first bytes and zeros, it lies on its key's page, and a key length is 8 to 32 bytes.
#[test]
fn a_name_keeps_its_key_s_prefix_and_page() {
    assert_eq!(KeyLen::new(7), None);
    assert_eq!(KeyLen::new(8), Some(KeyLen::HEAD));
    assert_eq!(KeyLen::new(32), Some(KeyLen::WHOLE));
    assert_eq!(KeyLen::new(33), None);
    let mut rng = SplitMix64::new(0x4A3E);
    for len in 8..=32 {
        let key_len = KeyLen::new(len).unwrap();
        assert_eq!(key_len.get(), len);
        for _ in 0..64 {
            let pages = NonZeroU16::new(1 + rng.below(2_400) as u16).unwrap();
            let page = rng.below(u64::from(pages.get())) as u16;
            let key = key_among(&mut rng, pages, page);
            let name = named(&key, key_len);
            assert_eq!(name[..len], key[..len]);
            assert!(name[len..].iter().all(|&byte| byte == 0));
            assert_eq!(named(&name, key_len), name);
            assert_eq!(page_of(&name, pages), page_of(&key, pages));
        }
    }
    let key = key_among(&mut rng, PAGES, 3);
    assert_eq!(named(&key, KeyLen::WHOLE), key);
}

/// PREFIX-SUPERSET through the coverage's own merge and membership: pages merged from the names of the purged keys
/// cover every version that pages merged from the whole keys cover, they cover a purged interval for an unpurged
/// key of the same prefix, which the whole keys' pages do not, and each of them packs to fewer bytes and unpacks
/// to itself.
#[test]
fn a_coverage_of_names_blocks_what_the_coverage_of_whole_keys_blocks() {
    let mut rng = SplitMix64::new(0x05E7);
    let limits = Limits {
        intervals: 4,
        page_bytes: 1 << 20,
    };
    let pages = usize::from(PAGES.get());
    for case in 0..64 {
        let len = 8 + rng.below(24) as usize;
        let key_len = KeyLen::new(len).unwrap();
        let mut by_key = vec![CoveragePage::default(); pages];
        let mut by_name = vec![CoveragePage::default(); pages];
        let mut purges: Vec<Entry> = Vec::new();
        for index in 0..48 {
            let key = key_among(&mut rng, PAGES, (index % pages) as u16);
            let low = 1 + rng.below(64);
            let purge = (key, interval(low, low + rng.below(16)));
            let at = usize::from(page_of(&key, PAGES));
            by_key[at] = merged(&by_key[at], purge, limits).unwrap();
            by_name[at] = merged(&by_name[at], (named(&key, key_len), purge.1), limits).unwrap();
            purges.push(purge);
        }
        let mut whole_keys = Coverage::new(PAGES, limits);
        let mut names = Coverage::new(PAGES, limits);
        for at in 0..pages {
            assert!(whole_keys.absorb(at as u16, &by_key[at]), "case {case}");
            assert!(names.absorb(at as u16, &by_name[at]), "case {case}");
            let packed = pack(&by_name[at].entries, key_len).unwrap();
            assert!(packed.len() < by_name[at].entries.len(), "case {case}");
            assert_eq!(
                unpack(&packed, key_len).as_ref(),
                Some(&by_name[at].entries),
                "case {case}"
            );
        }
        for &(key, purged) in &purges {
            // An unpurged key of the purged key's name: the same prefix, with its last byte changed.
            let mut sibling = key;
            sibling[31] ^= 0x80;
            for version in purged.low().0 - 1..=purged.high().0 + 1 {
                let version = CacheVersion(version);
                let blocked = whole_keys.covers(&key, version);
                assert!(blocked || !purged.contains(version), "case {case}");
                assert!(
                    !blocked || names.covers(&named(&key, key_len), version),
                    "case {case}: {len} bytes, {version:?}"
                );
                assert!(!whole_keys.covers(&sibling, version), "case {case}");
            }
            assert!(
                names.covers(&named(&sibling, key_len), purged.low()),
                "case {case}"
            );
        }
    }
}
