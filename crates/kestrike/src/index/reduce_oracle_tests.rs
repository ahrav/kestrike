//! The route reduction maps a 64-bit fingerprint to a shard position by the high part of the
//! product of the fingerprint's low 57 bits with the shard count; it is bounded but not
//! unbiased. The module documentation of `index/hash.rs` gives the width as 57 bits;
//! `ROUTE_BITS` is private there, so this file writes 57 itself. The high seven bits of a
//! fingerprint are the ones the reduction must not read: a reduction that multiplied all 64
//! bits would return up to `count * 128 - 1`.
//!
//! The first test calls `reduce` with extreme and generated words with one or all of their high
//! seven bits set, against counts from 1 upward, and requires each result below its count and
//! equal to the widening-multiply reduction of the low 57 bits, computed here without `reduce`.
//! The second compares `reduce` on the same words, after clearing their high seven bits, with that
//! reduction, and checks that `reduce` returns the same position for each word with its high
//! seven bits cleared or set. The
//! third routes generated keys over an index of five enabled shards and checks each route's
//! position by the same independent reduction of the route's own fingerprint, so a route that
//! names an enabled shard but not the one its low 57 bits select is refused. Nothing here
//! measures uniformity, which is not promised.

use crate::storage::WorkBudget;
use crate::storage::seeded::SplitMix64;

use super::hash::tests::geometry;
use super::{Key, KeyHasher, reduce};

/// The width the route reduces, as the module documentation of index/hash.rs states it.
const WIDTH: u32 = 57;

/// The seven bits above the reduced width.
const HIGH: u64 = !0 << WIDTH;

/// The counts: 1 upward, and one near `usize::MAX / 2`.
const COUNTS: [usize; 8] = [1, 2, 3, 5, 7, 64, 1000, usize::MAX >> 1];

/// Generated words per run.
const GENERATED: usize = 4096;

/// The reduction of `word`'s low 57 bits to `0..count`, by division and remainder on 128-bit values, so it
/// shares no step with `reduce`.
fn expected(word: u64, count: usize) -> usize {
    let low = u128::from(word) % (1u128 << WIDTH);
    (low * count as u128 / (1u128 << WIDTH)) as usize
}

/// Extreme words, then generated ones, each with every one of its high seven bits forced by `high`.
fn words(high: impl Fn(u64) -> u64) -> Vec<u64> {
    let low_max = (1u64 << WIDTH) - 1;
    let mut words = vec![
        0,
        1,
        low_max - 1,
        low_max,
        low_max / 2,
        low_max / 3,
        1 << (WIDTH - 1),
        u64::MAX / 2,
        u64::MAX - 1,
        u64::MAX,
    ];
    let mut generator = SplitMix64::new(0x0909);
    words.extend((0..GENERATED).map(|_| generator.next_u64()));
    words.into_iter().map(high).collect()
}

#[unit_fixture]
/// Reduces every word against every count and returns the first result that is out of range or differs
/// from the independent reduction, with how many results reached the last third of their range.
fn reduce_all(words: &[u64]) -> (Option<(u64, usize, usize)>, usize) {
    let mut first = None;
    let mut upper = 0;
    for &count in &COUNTS {
        for &word in words {
            let position = reduce(word, count);
            if first.is_none() && (position >= count || position != expected(word, count)) {
                first = Some((word, count, position));
            }
            upper += usize::from(count >= 3 && expected(word, count) >= count / 3 * 2);
        }
    }
    (first, upper)
}

#[test]
fn a_word_with_its_high_seven_bits_set_reduces_below_every_count() {
    // Each of the seven high bits alone, then all of them, over the same low 57 bits.
    let mut wrong = None;
    let mut reduced = 0;
    for bit in (WIDTH..u64::BITS).map(|bit| 1u64 << bit).chain([HIGH]) {
        let words = words(|word| (word & !HIGH) | bit);
        assert!(
            words.iter().all(|word| word & HIGH == bit),
            "premise: every word carries the forced high bits and no other"
        );
        let (first, upper) = reduce_all(&words);
        wrong = wrong.or(first);
        reduced += upper;
    }
    assert!(
        reduced > GENERATED,
        "premise: results reach the upper part of their range, where a wider product would leave it: {reduced}"
    );
    assert_eq!(
        wrong, None,
        "the reduction is bounded: (word, count, position) lies at or past its count, or is not the \
         reduction of the word's low 57 bits"
    );
    // All 64 bits set against three shards select the last shard.
    assert_eq!(reduce(u64::MAX, 3), 2, "reduce(u64::MAX, 3)");
    assert_eq!(
        reduce(HIGH, 3),
        0,
        "the high seven bits alone select shard 0"
    );
}

#[test]
fn the_same_words_with_clear_high_bits_reduce_to_the_same_positions() {
    let words = words(|word| word & !HIGH);
    assert!(
        words.iter().all(|word| word & HIGH == 0),
        "premise: no word carries a high bit"
    );
    let (first, upper) = reduce_all(&words);
    assert!(
        upper > GENERATED,
        "premise: results reach the upper part of their range: {upper}"
    );
    assert_eq!(
        first, None,
        "the reduction of a 57-bit word is bounded and exact"
    );
    // Two words that differ only in their high seven bits select one shard.
    for &count in &COUNTS {
        for &word in &words {
            assert_eq!(
                reduce(word | HIGH, count),
                reduce(word, count),
                "the high seven bits of {word:#x} moved its position among {count}"
            );
        }
    }
}

#[test]
fn a_route_selects_the_shard_its_fingerprints_low_57_bits_reduce_to() {
    const SHARDS: usize = 5;
    const KEYS: usize = 2048;
    let index = geometry(&[16; SHARDS]);
    let enabled = index.enabled();
    assert_eq!(enabled.len(), SHARDS, "premise: five shards are enabled");
    let hasher = KeyHasher::with_key_pair(0x0909_0909_0909_0909, 0x5757_5757_5757_5757);
    let mut generator = SplitMix64::new(0x57);
    let mut wrong = None;
    let mut high = 0;
    let mut before_last = 0;
    let mut seen = [0usize; SHARDS];
    for _ in 0..KEYS {
        let mut key: Key = [0; 32];
        for chunk in key.chunks_mut(8) {
            chunk.copy_from_slice(&generator.next_u64().to_le_bytes());
        }
        let route = hasher
            .route(&key, &index, &mut WorkBudget::new(8))
            .expect("premise: the route's charge is paid and a shard is enabled");
        let word = route.fingerprint();
        let position = expected(word, SHARDS);
        high += usize::from(word & HIGH != 0);
        before_last += usize::from(word & HIGH != 0 && position < SHARDS - 1);
        seen[position] += 1;
        if wrong.is_none()
            && (route.position() != position || route.shard() != enabled[position].shard)
        {
            wrong = Some((word, route.position(), position));
        }
    }
    assert!(
        high > KEYS / 2 && before_last > KEYS / 2,
        "premise: most fingerprints carry a high bit and reduce below the last shard: {high} {before_last}"
    );
    assert!(
        seen.iter().all(|&routes| routes > 0),
        "premise: the generated keys reach every shard: {seen:?}"
    );
    assert_eq!(
        wrong, None,
        "a route's position (word, route position, expected) is the reduction of its fingerprint's low \
         57 bits over the enabled shards"
    );
}
