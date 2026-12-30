//! The compact page's codec holds SUPERSET, ONE-FORM and BOUNDED-DECODE of `compact`: a page of runs blocks exactly
//! the versions that the entries of each mark hold, `decode` returns what `encode` took and refuses a page cut
//! short, grown or written in a second form, and a page of spread marks stays within the bytes its layout gives.

use super::super::super::seeded::SplitMix64;
use super::compact::{Run, blocks, decode, encode, mark_of, runs_of};
use super::{ENTRY_LEN, Entry, Interval, decode_entries, encode_entries};
use crate::index::{KeyHasher, LANES};
use crate::storage::CacheVersion;

/// The page of the module's layout, worked by hand for marks of 8 bits: mark 3 with the runs `1..=5` and
/// `9..=u64::MAX`, and mark 10 with the run `0..=0`.
///
/// The distances are 3 and 6, their mean is 4, and of the parameters 1, 2 and 3 the code of 2 is the shortest:
/// 7 bits against 8. Mark 3 writes `0 11`, then `10` for its two runs and `0 1` for their ends, the second at
/// `u64::MAX`; mark 10 writes `10 10`, then `0` for its one run and `0` for its end: the 13 bits
/// `0111 0011 0100 0`, two bytes. The runs then write 1 and 4, 2 past the floor of 7, and 0 and 0.
const WORKED: [u8; 11] = [
    0x08, 0x02, 0x02, 0x02, 0x73, 0x40, 0x01, 0x04, 0x02, 0x00, 0x00,
];

fn worked_runs() -> Vec<Run> {
    let run = |mark, low, high| Run { mark, low, high };
    vec![run(3, 1, 5), run(3, 9, u64::MAX), run(10, 0, 0)]
}

fn interval(low: u64, high: u64) -> Interval {
    Interval::new(CacheVersion(low), CacheVersion(high))
        .expect("the low bound is at most the high one")
}

/// The fingerprint of `key` under `hasher`, by the pass that the index routes a key with.
fn fingerprint(hasher: &KeyHasher, key: &[u8; 32]) -> u64 {
    let mut words = [0; LANES];
    hasher.fingerprints(std::slice::from_ref(key), &mut words);
    words[0]
}

/// The runs of the entries that `bytes` hold, under `hasher` and marks of `bits` bits.
fn page_runs(bytes: &[u8], hasher: &KeyHasher, bits: u32) -> Vec<Run> {
    let entries = decode_entries(bytes).expect("the entry bytes decode");
    runs_of(entries.iter().map(|(key, interval)| Run {
        mark: mark_of(fingerprint(hasher, key), bits),
        low: interval.low().0,
        high: interval.high().0,
    }))
}

/// Entries of the shapes an INVALIDATE names: versions counted from 1 up to a small or a large version, a key
/// ended for good, a lone interval inside the versions, and the two ends of the version space.
fn drawn_entries(rng: &mut SplitMix64, count: usize) -> Vec<Entry> {
    let mut entries = Vec::with_capacity(count);
    for _ in 0..count {
        let mut key = [0; 32];
        for word in key.as_chunks_mut::<8>().0 {
            *word = rng.next_u64().to_le_bytes();
        }
        let low = rng.below(40);
        entries.push((
            key,
            match rng.below(6) {
                0 => interval(1, 1 + rng.below(200)),
                1 => interval(1, rng.next_u64() >> 12),
                2 => interval(rng.below(2), u64::MAX),
                3 => interval(low, low + rng.below(8)),
                4 => interval(0, 0),
                _ => interval(u64::MAX - rng.below(3), u64::MAX),
            },
        ));
        // A second and a third interval of one key, apart from, touching or inside its first.
        if rng.below(4) == 0 {
            let again = low + rng.below(24);
            entries.push((key, interval(again, again + rng.below(4))));
            entries.push((key, interval(again + 6, again + 9)));
        }
    }
    entries
}

#[test]
fn the_worked_page_is_the_bytes_its_layout_gives() {
    assert_eq!(encode(&worked_runs(), 8).as_deref(), Some(&WORKED[..]));
    assert_eq!(decode(&WORKED), Some(worked_runs()));
}

/// With marks of 9 bits, 400 keys share 512 marks, so many marks hold the entries of two keys or more; 40 and 64
/// bits are widths a page would store.
#[test]
fn a_decoded_page_blocks_the_versions_its_marks_entries_hold_and_no_other() {
    let hasher = KeyHasher::with_key_pair(0x0123_4567_89ab_cdef, 0xfedc_ba98_7654_3210);
    for (bits, seed) in [(9, 0x51), (9, 0x52), (40, 0x53), (64, 0x54)] {
        let mut rng = SplitMix64::new(seed);
        let entries = drawn_entries(&mut rng, 400);
        let runs = page_runs(&encode_entries(&entries), &hasher, bits);
        let page = encode(&runs, bits).expect("the runs of entries stand in the codec's form");
        let decoded = decode(&page).expect("an encoded page decodes");
        let mark = |key: &[u8; 32]| mark_of(fingerprint(&hasher, key), bits);
        // The versions an entry of the mark holds, by the entries alone.
        let held = |of: u64, version: u64| {
            (entries.iter())
                .any(|(key, interval)| mark(key) == of && interval.contains(CacheVersion(version)))
        };
        for (key, interval) in &entries {
            let (low, high) = (interval.low().0, interval.high().0);
            for version in [low, high, low + (high - low) / 2] {
                assert!(
                    blocks(&decoded, mark(key), version),
                    "bits {bits}: an entry's version {version}"
                );
            }
            let near = [
                low.wrapping_sub(1),
                low.wrapping_sub(2),
                high.wrapping_add(1),
                high.wrapping_add(2),
            ];
            for version in near.into_iter().chain([0, 1, 7, u64::MAX, rng.next_u64()]) {
                assert_eq!(
                    blocks(&decoded, mark(key), version),
                    held(mark(key), version),
                    "bits {bits}: version {version} of mark {}",
                    mark(key)
                );
            }
        }
        for _ in 0..400 {
            let (of, version) = (mark_of(rng.next_u64(), bits), rng.below(64));
            assert_eq!(
                blocks(&decoded, of, version),
                held(of, version),
                "bits {bits}: mark {of}"
            );
        }
    }
}

#[test]
fn decode_returns_the_runs_encode_took() {
    let run = |mark, low, high| Run { mark, low, high };
    let top = u64::MAX;
    let cases: [(u32, Vec<Run>); 8] = [
        (1, vec![]),
        (1, vec![run(0, 0, top), run(1, 0, 0)]),
        (7, vec![run(127, top, top)]),
        (8, worked_runs()),
        (
            33,
            vec![
                run(0, 0, 0),
                run(0, 2, 2),
                run(0, 4, top - 1),
                run((1 << 33) - 1, 5, top - 1),
            ],
        ),
        (
            40,
            vec![
                run(1 << 39, 1, 1 << 40),
                run((1 << 39) + 1, 0, top - 2),
                run((1 << 39) + 1, top, top),
            ],
        ),
        (64, vec![run(0, 3, 3), run(top, 1, 2)]),
        (64, vec![run(top - 1, 0, 0), run(top, 0, top)]),
    ];
    for (bits, runs) in cases {
        let page = encode(&runs, bits).expect("each case stands in the codec's form");
        assert_eq!(decode(&page), Some(runs), "marks of {bits} bits");
    }
    let hasher = KeyHasher::with_key_pair(7, 11);
    for (bits, seed) in [(12, 0x61), (40, 0x62), (64, 0x63)] {
        let entries = drawn_entries(&mut SplitMix64::new(seed), 3_000);
        let runs = page_runs(&encode_entries(&entries), &hasher, bits);
        let page = encode(&runs, bits).expect("the runs of entries stand in the codec's form");
        assert_eq!(decode(&page), Some(runs), "marks of {bits} bits");
    }
}

#[test]
fn encode_refuses_runs_outside_its_form() {
    let run = |mark, low, high| Run { mark, low, high };
    assert_eq!(encode(&[run(256, 0, 0)], 8), None, "a mark past its width");
    assert_eq!(
        encode(&[run(2, 0, 0), run(1, 0, 0)], 8),
        None,
        "marks that descend"
    );
    assert_eq!(
        encode(&[run(1, 5, 4)], 8),
        None,
        "a run that holds no version"
    );
    assert_eq!(
        encode(&[run(1, 0, 4), run(1, 5, 9)], 8),
        None,
        "two runs of a mark that touch"
    );
    assert_eq!(
        encode(&[run(1, 0, u64::MAX), run(1, 3, 9)], 8),
        None,
        "a run behind the last version"
    );
    assert_eq!(encode(&[], 0), None, "no width");
    assert_eq!(encode(&[], 65), None, "a width past a fingerprint's");
    // `runs_of` gives the form from the same runs in any order.
    let joined = runs_of([run(1, 5, 9), run(2, 0, 0), run(1, 0, 4), run(1, 5, 4)].into_iter());
    assert_eq!(joined, [run(1, 0, 9), run(2, 0, 0)]);
}

#[test]
fn decode_refuses_a_page_cut_short_or_grown() {
    let hasher = KeyHasher::with_key_pair(3, 5);
    let entries = drawn_entries(&mut SplitMix64::new(0x71), 40);
    let page =
        encode(&page_runs(&encode_entries(&entries), &hasher, 40), 40).expect("the runs encode");
    for (name, page) in [
        ("the worked page", &WORKED[..]),
        ("a drawn page", &page[..]),
    ] {
        assert!(decode(page).is_some(), "{name}");
        for len in 0..page.len() {
            assert_eq!(decode(&page[..len]), None, "{name} cut to {len} bytes");
        }
        let grown = [page, &[0]].concat();
        assert_eq!(
            decode(&grown),
            None,
            "{name} with a byte behind its last run"
        );
    }
}

/// Each page is the worked page, or the page of the one run `0..=u64::MAX` of mark 0, with one part written a
/// second way. That run's page is `08 00 01 01 20 00`: no distance bit ahead of the zero bit, the zero bit of
/// one run and the set bit of a run that ends at `u64::MAX`, then the run's low bound.
#[test]
fn decode_refuses_each_second_form_of_a_page() {
    let open = [0x08, 0x00, 0x01, 0x01, 0x20, 0x00];
    let run = |mark, low, high| Run { mark, low, high };
    assert_eq!(decode(&open), Some(vec![run(0, 0, u64::MAX)]));
    assert_eq!(
        encode(&[run(0, 0, u64::MAX)], 8).as_deref(),
        Some(&open[..])
    );
    let with = |at: usize, byte: u8| {
        let mut page = WORKED;
        page[at] = byte;
        page
    };
    assert_eq!(
        decode(&with(5, 0x41)),
        None,
        "a set bit behind the last run's bit"
    );
    assert_eq!(decode(&with(0, 0x03)), None, "mark 10 in a width of 3 bits");
    assert_eq!(decode(&with(0, 0)), None, "no width");
    assert_eq!(decode(&with(0, 65)), None, "a width past a fingerprint's");
    assert_eq!(
        decode(&with(1, 64)),
        None,
        "a parameter that shifts a word away"
    );
    assert_eq!(
        decode(&with(2, 3)),
        None,
        "three marks stated over the bits of two"
    );
    assert_eq!(
        decode(&with(3, 3)),
        None,
        "a bit section stated a byte longer"
    );
    let longer = [&WORKED[..6], &[0x81, 0x00], &WORKED[7..]].concat();
    assert_eq!(decode(&longer), None, "the low bound 1 in two bytes");
    // The run `0..=u64::MAX` of mark 0 with a clear bit and its span written out: nine bytes of seven set bits
    // and the last bit.
    let unmarked = [
        &[0x08, 0x00, 0x01, 0x01, 0x00, 0x00][..],
        &[0xff; 9],
        &[0x01],
    ]
    .concat();
    assert_eq!(
        decode(&unmarked),
        None,
        "a run to the last version that is not marked so"
    );
    // Mark 0 with two runs, the first to the last version: the bits `0 10 1 0`.
    let behind = [0x08, 0x00, 0x01, 0x01, 0x50, 0x00, 0x00, 0x00];
    assert_eq!(decode(&behind), None, "a run behind the last version");
}

/// 6,401 entries are three quarters of the largest page of whole keys. The Rice code of marks whose mean distance
/// is `m` takes, at the parameter `floor(log2 m)`, under `floor(log2 m) + 3` bits a mark, and `encode` chooses a
/// parameter no longer; a mark's run adds two bits. 6,401 marks of 40 bits lie `2^40 / 6,401` apart or closer on
/// the mean, whose logarithm is under 28, so the bit section stays under 32 bits a mark. A run from 1 to a
/// version of at most 128 takes two bytes, and the header seven. The entries take 48 bytes each.
#[test]
fn a_page_of_spread_marks_takes_an_eighth_of_its_entries_bytes() {
    let hasher = KeyHasher::with_key_pair(13, 17);
    let mut rng = SplitMix64::new(0x81);
    let entries: Vec<Entry> = (0..6_401)
        .map(|_| {
            let mut key = [0; 32];
            for word in key.as_chunks_mut::<8>().0 {
                *word = rng.next_u64().to_le_bytes();
            }
            (key, interval(1, 1 + rng.below(128)))
        })
        .collect();
    let bytes = encode_entries(&entries);
    assert_eq!(bytes.len(), 6_401 * ENTRY_LEN);
    let page = encode(&page_runs(&bytes, &hasher, 40), 40).expect("the runs encode");
    assert!(page.len() <= 6_401 * 6 + 7, "{} bytes", page.len());
}
